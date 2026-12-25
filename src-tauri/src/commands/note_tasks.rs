//! 「笔记任务」Command：汇总所有笔记里的 `- [ ]` / `- [x]`，在待办里勾选后写回笔记。
//! 逻辑在 services::note_tasks。

use tauri::Emitter;

use crate::services::note_tasks::{self, NoteTask, NoteTaskToggleResult};
use crate::state::AppState;

/// 只汇总指定日期区间内的日记任务（月历可见范围，避免扫全部历史日记）
#[tauri::command(async)]
pub fn list_daily_note_tasks_range(
    state: tauri::State<'_, AppState>,
    include_done: bool,
    start_date: String,
    end_date: String,
) -> Result<Vec<NoteTask>, String> {
    note_tasks::list_daily_range(&state.db, &start_date, &end_date, include_done)
        .map_err(|e| e.to_string())
}

/// 汇总笔记里的任务；`include_done = false` 只要未完成的
#[tauri::command(async)]
pub fn list_note_tasks(
    state: tauri::State<'_, AppState>,
    include_done: bool,
) -> Result<Vec<NoteTask>, String> {
    note_tasks::list(&state.db, include_done).map_err(|e| e.to_string())
}

/// 只汇总一篇笔记里的任务（主键查询，不扫全库）
#[tauri::command(async)]
pub fn list_note_tasks_for_note(
    state: tauri::State<'_, AppState>,
    note_id: i64,
    include_done: bool,
) -> Result<Vec<NoteTask>, String> {
    note_tasks::list_for_note(&state.db, note_id, include_done).map_err(|e| e.to_string())
}

/// 只汇总日记里的任务；`date` 传 yyyy-mm-dd 时只看当天（走 idx_notes_daily）
#[tauri::command(async)]
pub fn list_daily_note_tasks(
    state: tauri::State<'_, AppState>,
    include_done: bool,
    date: Option<String>,
) -> Result<Vec<NoteTask>, String> {
    note_tasks::list_daily(&state.db, date.as_deref(), include_done).map_err(|e| e.to_string())
}

/// 勾选 / 取消勾选一条笔记任务。`line` + `text` 双重定位，笔记被改过时报错让前端刷新。
///
/// 成功后广播 `note:updated`，sourceLabel 固定 `note-tasks`：
/// 主窗口编辑器正开着这篇笔记时会按「别处改了」重新加载（用当前窗口 label 的话会被当成自己保存而忽略）。
#[tauri::command(async)]
pub fn toggle_note_task(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    note_id: i64,
    line: usize,
    text: String,
    checked: bool,
) -> Result<NoteTaskToggleResult, String> {
    let r = note_tasks::toggle(&state.db, note_id, line, &text, checked).map_err(|e| e.to_string())?;
    let _ = app.emit(
        "note:updated",
        serde_json::json!({ "id": note_id, "sourceLabel": "note-tasks" }),
    );
    Ok(r)
}

/// 往笔记末尾追加一行内容（弹窗输入区用）：`as_task=true` 追加 `- [ ] text`，否则普通文本。
/// 成功后与勾选一样广播 `note:updated`，让日记编辑器同步。
#[tauri::command(async)]
pub fn append_note_task(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    note_id: i64,
    text: String,
    as_task: bool,
) -> Result<NoteTaskToggleResult, String> {
    let r =
        note_tasks::append_task(&state.db, note_id, &text, as_task).map_err(|e| e.to_string())?;
    let _ = app.emit(
        "note:updated",
        serde_json::json!({ "id": note_id, "sourceLabel": "note-tasks" }),
    );
    Ok(r)
}
