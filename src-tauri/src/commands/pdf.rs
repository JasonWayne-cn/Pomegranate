use tauri::State;

use crate::services::asset_path;
use crate::services::pdf::{PdfImportResult, PdfService};
use crate::state::AppState;

/// 批量导入 PDF 为文档
///
/// - 每个文件独立抽取文本、创建文档、拷贝原文件
/// - `keep_images` 默认 true：桌面端把 PDF 内嵌插图按页内位置写入文档；
///   扫描件走 OCR 时只保留识别文本，不插入整页图片
/// - `max_images` 默认 200，范围 1..=500
/// - 单个失败不影响其他，错误信息回填到 `error` 字段
#[tauri::command]
pub fn import_pdfs(
    state: State<'_, AppState>,
    paths: Vec<String>,
    folder_id: Option<i64>,
    keep_images: Option<bool>,
    max_images: Option<usize>,
) -> Result<Vec<PdfImportResult>, String> {
    // 默认不复制原文件；用户可在「设置 → 应用设置 → 文档」中开启。
    let copy_source = state
        .db
        .get_config("import_copy_source_file")
        .map_err(|e| e.to_string())?
        .map(|v| matches!(v.trim(), "1" | "true"))
        .unwrap_or(false);

    Ok(PdfService::import_many(
        &state.data_dir,
        &state.db,
        &paths,
        folder_id,
        keep_images.unwrap_or(true),
        max_images.unwrap_or(200).clamp(1, 500),
        copy_source,
    ))
}

/// 获取文档对应 PDF 的**相对 data_dir 的 POSIX 路径**（迁移前叫 get_pdf_absolute_path）。
///
/// 返回值前端拼 `kb-asset://<rel>` 喂给 iframe / 渲染层。
/// 历史命名保留 `absolute` 字样仅为兼容 IPC 调用方，含义已变。
#[tauri::command]
pub fn get_pdf_absolute_path(
    state: State<'_, AppState>,
    note_id: i64,
) -> Result<Option<String>, String> {
    let note = state
        .db
        .get_note(note_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("文档 {} 不存在", note_id))?;

    let Some(rel_legacy) = note.source_file_path else {
        return Ok(None);
    };

    // DB 里 source_file_path 已经是相对路径（可能 Windows 风格反斜杠）。
    // 先 join 还原绝对路径再 abs_to_rel 一次，确保最终输出 POSIX 风格。
    let abs = match PdfService::resolve_pdf_absolute_path(&state.data_dir, &rel_legacy) {
        Some(p) => p,
        None => return Ok(None),
    };
    Ok(asset_path::abs_to_rel(&abs, &state.data_dir))
}
