use tauri::State;

use crate::services::asset_path;
use crate::services::doc_import::DocImportService;
use crate::services::pdf::{PdfImportResult, PdfService};
use crate::state::AppState;

/// 批量导入 PDF 为 external 文档（SAG 双轨：原 PDF 是唯一真相）
///
/// - 原文件拷入内置托管根 `sources/`，`documents` 存元数据，抽取产物落 `.converted/`
/// - `keep_images` / `max_images` 仅为兼容既有前端调用保留（外部文档不做正文图片嵌入）
/// - 单个失败不影响其他，错误信息回填到 `error` 字段
#[tauri::command]
pub fn import_pdfs(
    state: State<'_, AppState>,
    paths: Vec<String>,
    folder_id: Option<i64>,
    keep_images: Option<bool>,
    max_images: Option<usize>,
) -> Result<Vec<PdfImportResult>, String> {
    let _ = (keep_images, max_images);
    Ok(paths
        .iter()
        .map(|path| {
            match DocImportService::import_external(
                &state.db,
                &state.data_dir,
                std::path::Path::new(path),
                folder_id,
            ) {
                Ok(done) => {
                    let title = state
                        .db
                        .get_note(done.note_id)
                        .ok()
                        .flatten()
                        .map(|n| n.title)
                        .unwrap_or_default();
                    PdfImportResult {
                        source_path: path.clone(),
                        note_id: Some(done.note_id),
                        title: Some(title),
                        error: None,
                        image_count: 0,
                        warnings: Vec::new(),
                        extraction: "external".into(),
                    }
                }
                Err(e) => PdfImportResult {
                    source_path: path.clone(),
                    note_id: None,
                    title: None,
                    error: Some(e.to_string()),
                    image_count: 0,
                    warnings: Vec::new(),
                    extraction: "external".into(),
                },
            }
        })
        .collect())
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

    // 旧链路：notes.source_file_path（相对 data_dir）
    if let Some(rel_legacy) = note.source_file_path {
        // DB 里 source_file_path 已经是相对路径（可能 Windows 风格反斜杠）。
        // 先 join 还原绝对路径再 abs_to_rel 一次，确保最终输出 POSIX 风格。
        if let Some(abs) = PdfService::resolve_pdf_absolute_path(&state.data_dir, &rel_legacy) {
            return Ok(asset_path::abs_to_rel(&abs, &state.data_dir));
        }
    }

    // 新模型：documents.source_path（绝对路径）
    if let Some(doc) = state.db.get_document(note_id).map_err(|e| e.to_string())? {
        let abs = std::path::PathBuf::from(&doc.source_path);
        if abs.is_file() {
            return Ok(asset_path::abs_to_rel(&abs, &state.data_dir));
        }
    }
    Ok(None)
}
