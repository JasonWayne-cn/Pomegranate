//! SAG 双轨文档索引 Commands（IPC 入口）
//!
//! 监听启动/停止、全量重建、文档元数据查询。业务逻辑在
//! `services::file_watch` 与 `services::doc_indexer`。

use std::path::PathBuf;

use tauri::{AppHandle, Emitter, State};

use crate::models::DocumentRecord;
use crate::services::chunk_search::{ChunkSearchHit, ChunkSearchService};
use crate::services::doc_import::{DocImportService, ExternalImportOutcome};
use crate::services::doc_indexer::DocIndexService;
use crate::services::file_watch::{self, ScanReport};
use crate::state::AppState;

fn mount_root(state: &AppState, root_id: i64) -> Result<PathBuf, String> {
    let mount = state
        .db
        .get_external_mount_by_id(root_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("挂载根 {} 不存在", root_id))?;
    Ok(PathBuf::from(mount.root_path))
}

/// 启动某个挂载根的监听（notify 事件驱动；失败降级轮询）
#[tauri::command(async)]
pub fn fs_watch_start(
    app: AppHandle,
    state: State<'_, AppState>,
    root_id: i64,
) -> Result<(), String> {
    let root_path = mount_root(&state, root_id)?;
    file_watch::start_watch(
        app,
        state.db.clone(),
        state.data_dir.clone(),
        root_id,
        root_path,
    )
    .map_err(|e| e.to_string())
}

/// 停止某个挂载根的监听
#[tauri::command]
pub fn fs_watch_stop(root_id: i64) -> Result<(), String> {
    file_watch::stop_watch(root_id);
    Ok(())
}

/// 全量/增量扫描一个挂载根，并向前端上报 `fs:progress` / `fs:indexed`
#[tauri::command(async)]
pub fn fs_scan_root(
    app: AppHandle,
    state: State<'_, AppState>,
    root_id: i64,
    force: Option<bool>,
) -> Result<ScanReport, String> {
    let root_path = mount_root(&state, root_id)?;
    file_watch::scan_and_emit(
        &app,
        &state.db,
        &state.data_dir,
        root_id,
        &root_path,
        force.unwrap_or(false),
    )
    .map_err(|e| e.to_string())
}

/// 查询单个外部文档元数据
#[tauri::command(async)]
pub fn fs_get_document(
    state: State<'_, AppState>,
    note_id: i64,
) -> Result<Option<DocumentRecord>, String> {
    state.db.get_document(note_id).map_err(|e| e.to_string())
}

/// 列出一个根下的全部外部文档元数据
#[tauri::command(async)]
pub fn fs_list_documents(
    state: State<'_, AppState>,
    root_id: i64,
) -> Result<Vec<DocumentRecord>, String> {
    state
        .db
        .list_documents_by_root(root_id)
        .map_err(|e| e.to_string())
}

/// chunk 级关键词检索：返回带定位与 `<mark>` 摘要的片段命中
#[tauri::command(async)]
pub fn fs_search_chunks(
    state: State<'_, AppState>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<ChunkSearchHit>, String> {
    ChunkSearchService::search(&state.db, &state.data_dir, &query, limit)
        .map_err(|e| e.to_string())
}

/// 导入资料文档为 external 文档（拷入内置根 + 建元数据 + 切块索引）
#[tauri::command(async)]
pub fn fs_import_external(
    state: State<'_, AppState>,
    source_path: String,
    folder_id: Option<i64>,
) -> Result<ExternalImportOutcome, String> {
    DocImportService::import_external(
        &state.db,
        &state.data_dir,
        std::path::Path::new(&source_path),
        folder_id,
    )
    .map_err(|e| e.to_string())
}

/// 全量重建所有内部笔记的 chunk / FTS 索引；返回成功处理的文档数
#[tauri::command(async)]
pub fn fs_rebuild_internal_chunks(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    DocIndexService::rebuild_all_internal(&state.db, |current, total| {
        let _ = app.emit(
            "fs:progress",
            serde_json::json!({
                "root": null,
                "current": current,
                "total": total,
                "file": "internal-notes",
            }),
        );
    })
    .map_err(|e| e.to_string())
}
