use tauri::State;

use crate::services::doc_import::DocImportService;
use crate::services::epub::EpubImportResult;
use crate::state::AppState;

/// 批量导入 EPUB 为 external 文档（SAG 双轨：原文件是唯一真相）。
///
/// - 原文件拷入内置托管根 `sources/`，抽取产物落 `.converted/`；
/// - `image_count` / `chapter_count` 保留字段兼容（外部文档按需从转换产物读取）；
/// - 单个失败不影响其他，错误信息回填 `error` 字段。
#[tauri::command]
pub fn import_epubs(
    state: State<'_, AppState>,
    paths: Vec<String>,
    folder_id: Option<i64>,
) -> Result<Vec<EpubImportResult>, String> {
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
                    EpubImportResult {
                        source_path: path.clone(),
                        note_id: Some(done.note_id),
                        title: Some(title),
                        error: None,
                        image_count: 0,
                        warnings: Vec::new(),
                        chapter_count: 0,
                    }
                }
                Err(e) => EpubImportResult {
                    source_path: path.clone(),
                    note_id: None,
                    title: None,
                    error: Some(e.to_string()),
                    image_count: 0,
                    warnings: Vec::new(),
                    chapter_count: 0,
                },
            }
        })
        .collect())
}
