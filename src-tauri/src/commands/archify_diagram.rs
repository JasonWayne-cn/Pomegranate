//! 独立保存的 Archify 框图 IPC 入口（表 `note_archify_diagrams`）。

use std::collections::HashMap;

use tauri::State;

use crate::models::ArchifyDiagram;
use crate::services::archify_diagram;
use crate::state::AppState;

/// 列出某篇文档保存的框图（含草稿）
#[tauri::command]
pub fn list_archify_diagrams(
    state: State<'_, AppState>,
    note_id: i64,
) -> Result<Vec<ArchifyDiagram>, String> {
    archify_diagram::list(state.db.as_ref(), note_id).map_err(|e| e.to_string())
}

/// 读取某篇文档当前未确认的生成草稿
#[tauri::command]
pub fn get_archify_diagram_draft(
    state: State<'_, AppState>,
    note_id: i64,
) -> Result<Option<ArchifyDiagram>, String> {
    archify_diagram::get_draft(state.db.as_ref(), note_id).map_err(|e| e.to_string())
}

/// AI 生成后自动落草（覆盖同文档旧草稿，不写入原文档正文）
#[tauri::command]
pub fn save_archify_diagram_draft(
    state: State<'_, AppState>,
    note_id: i64,
    title: String,
    diagram_type: String,
    ir_json: String,
) -> Result<ArchifyDiagram, String> {
    archify_diagram::save_draft(
        state.db.as_ref(),
        note_id,
        &title,
        &diagram_type,
        &ir_json,
    )
    .map_err(|e| e.to_string())
}

/// 直接保存一张框图（status='saved'，不写入原文档正文）
#[tauri::command]
pub fn save_archify_diagram(
    state: State<'_, AppState>,
    note_id: i64,
    title: String,
    diagram_type: String,
    ir_json: String,
) -> Result<ArchifyDiagram, String> {
    archify_diagram::save(
        state.db.as_ref(),
        note_id,
        &title,
        &diagram_type,
        &ir_json,
    )
    .map_err(|e| e.to_string())
}

/// 草稿转正为已保存框图
#[tauri::command]
pub fn promote_archify_diagram(
    state: State<'_, AppState>,
    id: i64,
) -> Result<ArchifyDiagram, String> {
    archify_diagram::promote(state.db.as_ref(), id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn rename_archify_diagram(
    state: State<'_, AppState>,
    id: i64,
    title: String,
) -> Result<ArchifyDiagram, String> {
    archify_diagram::rename(state.db.as_ref(), id, &title).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_archify_diagram(
    state: State<'_, AppState>,
    id: i64,
) -> Result<bool, String> {
    archify_diagram::delete(state.db.as_ref(), id).map_err(|e| e.to_string())
}

/// 批量统计文档已保存框图数量（文档列表判断是否有框图用）
#[tauri::command]
pub fn count_saved_archify_diagrams(
    state: State<'_, AppState>,
    note_ids: Vec<i64>,
) -> Result<HashMap<i64, u32>, String> {
    state
        .db
        .count_saved_archify_diagrams(&note_ids)
        .map_err(|e| e.to_string())
}
