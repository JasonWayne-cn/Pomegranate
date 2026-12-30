//! Excel / ODS / CSV 导入为文档的 IPC 入口。
//!
//! 仅桌面端：依赖 `excel_parser`（calamine 在 Android target 编译失败），移动端不注册。

#![cfg(desktop)]

use tauri::{Emitter, State};

use crate::models::ImportProgress;
use crate::services::doc_import::DocImportService;
use crate::services::excel_import::ExcelImportResult;
use crate::state::AppState;

/// 批量导入 Excel / ODS / CSV 为 external 文档（SAG 双轨：原文件是唯一真相）。
///
/// - 原文件拷入内置托管根 `sources/`，抽取产物落 `.converted/`
/// - 单个失败不影响其他，错误信息回填到 `error` 字段
/// - 每开始处理一个文件会发一条 `excel:import-progress`，前端右下角悬浮条据此显示 x/N
/// - `truncated_sheets` 保留字段兼容（外部文档不再硬截断正文）
#[tauri::command]
pub async fn import_excel_files(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    paths: Vec<String>,
    folder_id: Option<i64>,
) -> Result<Vec<ExcelImportResult>, String> {
    let total = paths.len();
    Ok(paths
        .iter()
        .enumerate()
        .map(|(i, path)| {
            let _ = app.emit(
                "excel:import-progress",
                ImportProgress {
                    current: i + 1,
                    total,
                    file_name: std::path::Path::new(path)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(path)
                        .to_string(),
                },
            );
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
                    ExcelImportResult {
                        source_path: path.clone(),
                        note_id: Some(done.note_id),
                        title: Some(title),
                        error: None,
                        truncated_sheets: Vec::new(),
                    }
                }
                Err(e) => ExcelImportResult {
                    source_path: path.clone(),
                    note_id: None,
                    title: None,
                    error: Some(e.to_string()),
                    truncated_sheets: Vec::new(),
                },
            }
        })
        .collect())
}
