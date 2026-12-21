use tauri::State;

use crate::models::{GraphData, NoteLink, NoteLinkSummary, WikiLinkSuggestItem};
use crate::services::links::LinkService;
use crate::state::AppState;

/// 同步文档的出链
#[tauri::command]
pub fn sync_note_links(
    state: State<'_, AppState>,
    source_id: i64,
    target_ids: Vec<i64>,
) -> Result<(), String> {
    LinkService::sync_links(&state.db, source_id, target_ids).map_err(|e| e.to_string())
}

/// 获取反向链接
#[tauri::command]
pub fn get_backlinks(state: State<'_, AppState>, note_id: i64) -> Result<Vec<NoteLink>, String> {
    LinkService::get_backlinks(&state.db, note_id).map_err(|e| e.to_string())
}

/// 批量取一组文档的入链数，返回 [[文档id, 入链数], ...]（没有入链的不返回）
#[tauri::command(async)]
pub fn get_backlink_counts(
    state: State<'_, AppState>,
    note_ids: Vec<i64>,
) -> Result<Vec<(i64, i64)>, String> {
    LinkService::get_backlink_counts(&state.db, note_ids).map_err(|e| e.to_string())
}

/// 当前文档的链接全貌：出链（我引用了谁）+ 入链（谁引用了我）+ 断链
#[tauri::command(async)]
pub fn get_note_link_summary(
    state: State<'_, AppState>,
    note_id: i64,
) -> Result<NoteLinkSummary, String> {
    LinkService::get_link_summary(&state.db, note_id).map_err(|e| e.to_string())
}

/// 从正文重新解析 `[[wiki]]` 并同步出链（日记页保存后调用）
#[tauri::command]
pub fn rebuild_note_links(
    state: State<'_, AppState>,
    note_id: i64,
    content: String,
) -> Result<(), String> {
    LinkService::rebuild_links(&state.db, note_id, &content).map_err(|e| e.to_string())
}

/// 搜索文档标题（用于 [[ 自动补全）
#[tauri::command]
pub fn search_link_targets(
    state: State<'_, AppState>,
    keyword: String,
    limit: Option<usize>,
) -> Result<Vec<WikiLinkSuggestItem>, String> {
    LinkService::search_link_targets(&state.db, &keyword, limit.unwrap_or(10))
        .map_err(|e| e.to_string())
}

/// 按"规范化精确匹配"查找文档 ID（用于 wiki 链接保存时解析 `[[标题]]`）
#[tauri::command]
pub fn find_note_id_by_title_loose(
    state: State<'_, AppState>,
    title: String,
) -> Result<Option<i64>, String> {
    LinkService::find_note_id_by_title_loose(&state.db, &title).map_err(|e| e.to_string())
}

/// 获取知识图谱数据
///
/// `folder_id` 为空 = 全库；否则只返回该文件夹及其子文件夹内的文档，
/// 范围外但与范围内文档有链接的文档以 `is_boundary=true` 保留。
#[tauri::command]
pub fn get_graph_data(
    state: State<'_, AppState>,
    folder_id: Option<i64>,
) -> Result<GraphData, String> {
    LinkService::get_graph_data(&state.db, folder_id).map_err(|e| e.to_string())
}
