use crate::models::{Note, PageResult, Tag};
use crate::services::tag::TagService;
use crate::state::AppState;

/// 创建标签
#[tauri::command]
pub fn create_tag(
    state: tauri::State<'_, AppState>,
    name: String,
    color: Option<String>,
    parent_id: Option<i64>,
) -> Result<Tag, String> {
    TagService::create(&state.db, &name, color.as_deref(), parent_id)
        .map_err(|e| e.to_string())
}

/// 移动标签到新父级（parentId 传 null 提升为顶层）
#[tauri::command]
pub fn set_tag_parent(
    state: tauri::State<'_, AppState>,
    id: i64,
    parent_id: Option<i64>,
) -> Result<(), String> {
    TagService::set_parent(&state.db, id, parent_id).map_err(|e| e.to_string())
}

/// 批量重排同级标签顺序
#[tauri::command]
pub fn reorder_tags(
    state: tauri::State<'_, AppState>,
    ordered_ids: Vec<i64>,
) -> Result<(), String> {
    TagService::reorder(&state.db, &ordered_ids).map_err(|e| e.to_string())
}

/// 获取标签；`kind` 为 "tag" / "project" 时只返回该类型，不传返回全部
#[tauri::command]
pub fn list_tags(
    state: tauri::State<'_, AppState>,
    kind: Option<String>,
) -> Result<Vec<Tag>, String> {
    TagService::list(&state.db, kind.as_deref()).map_err(|e| e.to_string())
}

/// 重命名标签
#[tauri::command]
pub fn rename_tag(state: tauri::State<'_, AppState>, id: i64, name: String) -> Result<(), String> {
    TagService::rename(&state.db, id, &name).map_err(|e| e.to_string())
}

/// 修改标签颜色（color 传 null 表示清除自定义颜色）
#[tauri::command]
pub fn set_tag_color(
    state: tauri::State<'_, AppState>,
    id: i64,
    color: Option<String>,
) -> Result<(), String> {
    TagService::set_color(&state.db, id, color.as_deref()).map_err(|e| e.to_string())
}

/// 删除标签
#[tauri::command]
pub fn delete_tag(state: tauri::State<'_, AppState>, id: i64) -> Result<(), String> {
    TagService::delete(&state.db, id).map_err(|e| e.to_string())
}

/// 给文档添加标签
#[tauri::command]
pub fn add_tag_to_note(
    state: tauri::State<'_, AppState>,
    note_id: i64,
    tag_id: i64,
) -> Result<(), String> {
    TagService::add_to_note(&state.db, note_id, tag_id).map_err(|e| e.to_string())
}

/// 移除文档的标签
#[tauri::command]
pub fn remove_tag_from_note(
    state: tauri::State<'_, AppState>,
    note_id: i64,
    tag_id: i64,
) -> Result<(), String> {
    TagService::remove_from_note(&state.db, note_id, tag_id).map_err(|e| e.to_string())
}

/// 获取文档的所有标签
#[tauri::command]
pub fn get_note_tags(state: tauri::State<'_, AppState>, note_id: i64) -> Result<Vec<Tag>, String> {
    TagService::get_note_tags(&state.db, note_id).map_err(|e| e.to_string())
}

/// 获取标签下的文档列表（分页）
#[tauri::command]
pub fn list_notes_by_tag(
    state: tauri::State<'_, AppState>,
    tag_id: i64,
    page: Option<usize>,
    page_size: Option<usize>,
) -> Result<PageResult<Note>, String> {
    TagService::list_notes_by_tag(&state.db, tag_id, page, page_size).map_err(|e| e.to_string())
}
