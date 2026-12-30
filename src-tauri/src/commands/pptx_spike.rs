//! PPTX Spike 的 IPC 入口。
//!
//! 读：返回原始字节（`ArrayBuffer`），避免 JSON 数组膨胀。
//! 写：原始字节走 `InvokeBody::Raw`，路径通过 `x-pptx-path` 头传 base64。

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use tauri::ipc::{InvokeBody, Request, Response};

use crate::error::AppError;
use crate::services::{office_backup, office_preview, pptx_spike};
use crate::state::AppState;
use tauri::State;

#[tauri::command]
pub fn pptx_spike_read(path: String) -> Result<Response, String> {
    pptx_spike::read(&path)
        .map(Response::new)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn pptx_spike_write(
    state: State<'_, AppState>,
    request: Request<'_>,
) -> Result<(), String> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("pptx_spike_write 需要原始字节请求体".into());
    };
    let encoded = request
        .headers()
        .get("x-pptx-path")
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| AppError::InvalidInput("缺少 x-pptx-path 请求头".into()).to_string())?;
    let raw = STANDARD
        .decode(encoded)
        .map_err(|e| AppError::InvalidInput(format!("x-pptx-path 解码失败: {e}")).to_string())?;
    let path = String::from_utf8(raw)
        .map_err(|e| AppError::InvalidInput(format!("x-pptx-path 不是 UTF-8: {e}")).to_string())?;
    office_backup::backup_before_write(std::path::Path::new(&path), &state.data_dir)
        .map_err(|e| e.to_string())?;
    pptx_spike::write_atomic(&path, bytes).map_err(|e| e.to_string())
}

/// 导出产物（PNG/SVG）写入：与文档保存分离，避免把 Office 扩展名校验套到导出文件上。
#[tauri::command]
pub fn office_export_write(request: Request<'_>) -> Result<(), String> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("office_export_write 需要原始字节请求体".into());
    };
    let encoded = request
        .headers()
        .get("x-export-path")
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| AppError::InvalidInput("缺少 x-export-path 请求头".into()).to_string())?;
    let raw = STANDARD
        .decode(encoded)
        .map_err(|e| AppError::InvalidInput(format!("x-export-path 解码失败: {e}")).to_string())?;
    let path = String::from_utf8(raw)
        .map_err(|e| AppError::InvalidInput(format!("x-export-path 不是 UTF-8: {e}")).to_string())?;
    pptx_spike::write_export_atomic(&path, bytes).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn pptx_spike_display_name(path: String) -> Result<String, String> {
    Ok(pptx_spike::display_name(&path))
}

#[tauri::command]
pub fn office_file_size(path: String) -> Result<u64, String> {
    pptx_spike::file_size(&path).map_err(|e| e.to_string())
}

/// 文件指纹（size + mtime 秒）。文件不存在时返回 `null`。
///
/// 前端在成功打开时记录指纹；文件被重命名后据此在同目录里找回同一文件
/// （Windows/Linux 重命名不会改变 size 与 mtime）。
#[derive(serde::Serialize)]
pub struct OfficeFileStat {
    pub size: u64,
    pub mtime: i64,
}

fn mtime_secs(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[tauri::command]
pub fn office_file_stat(path: String) -> Result<Option<OfficeFileStat>, String> {
    match std::fs::metadata(&path) {
        Ok(meta) if meta.is_file() => Ok(Some(OfficeFileStat {
            size: meta.len(),
            mtime: mtime_secs(&meta),
        })),
        _ => Ok(None),
    }
}

/// 文件被重命名/移动后，在**原目录**里按 (扩展名, size, mtime) 找唯一候选。
///
/// 只覆盖「原地改名」这个最常见场景；多个候选时返回 None，交给用户手动重选。
#[tauri::command]
pub fn office_find_renamed(
    path: String,
    size: u64,
    mtime: i64,
) -> Result<Option<String>, String> {
    let original = std::path::Path::new(&path);
    let Some(parent) = original.parent() else {
        return Ok(None);
    };
    let ext = original
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let mut hits: Vec<String> = Vec::new();
    let Ok(reader) = std::fs::read_dir(parent) else {
        return Ok(None);
    };
    for entry in reader.flatten() {
        let candidate = entry.path();
        if candidate == original {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        // Office 临时锁文件 / 隐藏文件不参与匹配
        if name.starts_with("~$") || name.starts_with('.') || name.starts_with("~WRL") {
            continue;
        }
        let cext = candidate
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if cext != ext {
            continue;
        }
        if meta.len() != size {
            continue;
        }
        if mtime > 0 && mtime_secs(&meta) != mtime {
            continue;
        }
        hits.push(candidate.to_string_lossy().to_string());
    }

    if hits.len() == 1 {
        Ok(hits.pop())
    } else {
        Ok(None)
    }
}

#[tauri::command]
pub fn office_xlsx_preview(
    path: String,
) -> Result<Vec<office_preview::XlsxSheetPreview>, String> {
    office_preview::xlsx_preview(&path).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn office_pdf_preview(
    path: String,
    max_pages: Option<u32>,
    password: Option<String>,
) -> Result<Vec<office_preview::PdfPagePreview>, String> {
    office_preview::pdf_preview_pw(&path, max_pages, password.as_deref())
        .map_err(|e| e.to_string())
}

/// PDF 总页数（前端分批加载用）。
#[tauri::command]
pub fn office_pdf_page_count(
    path: String,
    password: Option<String>,
) -> Result<u32, String> {
    office_preview::pdf_page_count_pw(&path, password.as_deref()).map_err(|e| e.to_string())
}

/// 按页范围渲染 PDF（`start` 从 0 开始；单次最多 24 页）。
#[tauri::command]
pub fn office_pdf_render_pages(
    path: String,
    start: u32,
    count: u32,
    password: Option<String>,
) -> Result<Vec<office_preview::PdfPagePreview>, String> {
    office_preview::pdf_render_pages_pw(&path, start, count, password.as_deref())
        .map_err(|e| e.to_string())
}

/// 按范围读取 PDF 页元数据（文本层字符，不含位图）。
#[tauri::command]
pub fn office_pdf_pages_meta(
    path: String,
    start: u32,
    count: u32,
    password: Option<String>,
) -> Result<Vec<office_preview::PdfPageMeta>, String> {
    office_preview::pdf_pages_meta(&path, start, count, password.as_deref())
        .map_err(|e| e.to_string())
}

/// 渲染单页 PDF 并返回原始 PNG 字节（二进制 IPC）。
#[tauri::command]
pub fn office_pdf_render_page(
    path: String,
    page: u32,
    password: Option<String>,
) -> Result<Response, String> {
    office_preview::pdf_render_page_png(&path, page, password.as_deref())
        .map(Response::new)
        .map_err(|e| e.to_string())
}

/// PDF 全文搜索：返回每页命中数量（页码 1-based）。
#[tauri::command]
pub fn office_pdf_search(
    path: String,
    query: String,
    limit: Option<u32>,
    password: Option<String>,
) -> Result<Vec<office_preview::PdfSearchPageHit>, String> {
    office_preview::pdf_search(&path, &query, limit, password.as_deref())
        .map_err(|e| e.to_string())
}

/// 列出某个 Office 文件的自动备份（最新在前）。
#[tauri::command]
pub fn office_backup_list(
    state: State<'_, AppState>,
    path: String,
) -> Result<Vec<office_backup::OfficeBackupInfo>, String> {
    office_backup::list_backups(std::path::Path::new(&path), &state.data_dir)
        .map_err(|e| e.to_string())
}

/// 用指定备份恢复原文件（恢复前自动留底当前版本）。
#[tauri::command]
pub fn office_backup_restore(
    state: State<'_, AppState>,
    path: String,
    backup_path: String,
) -> Result<(), String> {
    office_backup::restore_backup(
        std::path::Path::new(&path),
        &backup_path,
        &state.data_dir,
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn office_xlsx_set_cell(
    state: State<'_, AppState>,
    path: String,
    sheet: String,
    cell: String,
    value: String,
) -> Result<Vec<office_preview::XlsxSheetPreview>, String> {
    office_backup::backup_before_write(std::path::Path::new(&path), &state.data_dir)
        .map_err(|e| e.to_string())?;
    office_preview::xlsx_set_cell(&path, &sheet, &cell, &value).map_err(|e| e.to_string())?;
    office_preview::xlsx_preview(&path).map_err(|e| e.to_string())
}
