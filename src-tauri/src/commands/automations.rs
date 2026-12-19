//! Automations（定时 Agent 任务）Commands。

use tauri::State;

use crate::database::automations::AiAutomation;
use crate::services::agent::automations as svc;
use crate::state::AppState;

#[tauri::command]
pub fn list_ai_automations(state: State<'_, AppState>) -> Result<Vec<AiAutomation>, String> {
    state.db.list_ai_automations().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn create_ai_automation(
    state: State<'_, AppState>,
    name: String,
    prompt: String,
    schedule: String,
    conversation_id: Option<i64>,
    model_id: Option<i64>,
    enabled: Option<bool>,
) -> Result<AiAutomation, String> {
    svc::create_automation(
        &state.db,
        &name,
        &prompt,
        &schedule,
        conversation_id,
        model_id,
        enabled.unwrap_or(true),
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn update_ai_automation(
    state: State<'_, AppState>,
    id: i64,
    name: Option<String>,
    prompt: Option<String>,
    schedule: Option<String>,
    enabled: Option<bool>,
    conversation_id: Option<i64>,
    model_id: Option<i64>,
) -> Result<AiAutomation, String> {
    // 注意：None 表示“不修改”；传入 Some 才覆盖（conversation/model 均允许置空时用 -1 表示清空）
    let conv = conversation_id.map(|v| if v < 0 { None } else { Some(v) });
    let model = model_id.map(|v| if v < 0 { None } else { Some(v) });
    svc::update_automation(
        &state.db,
        id,
        name.as_deref(),
        prompt.as_deref(),
        schedule.as_deref(),
        enabled,
        conv,
        model,
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_ai_automation(state: State<'_, AppState>, id: i64) -> Result<bool, String> {
    state.db.delete_ai_automation(id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_ai_automation_enabled(
    state: State<'_, AppState>,
    id: i64,
    enabled: bool,
) -> Result<AiAutomation, String> {
    svc::update_automation(&state.db, id, None, None, None, Some(enabled), None, None)
        .map_err(|e| e.to_string())
}

/// 立即执行一次（不改变调度时间，仅记录 last_run_at）
#[tauri::command]
pub async fn run_ai_automation_now(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    id: i64,
) -> Result<i64, String> {
    let auto = state
        .db
        .get_ai_automation(id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("自动化任务 {id} 不存在"))?;
    let now = chrono::Local::now()
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    let _ = state.db.mark_ai_automation_run(id, &now, auto.next_run_at.as_deref());
    svc::execute_automation(&app, &auto)
        .await
        .map_err(|e| e.to_string())
}
