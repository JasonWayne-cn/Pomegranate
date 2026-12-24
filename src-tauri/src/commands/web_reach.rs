//! 互联网渠道（Agent-Reach 零依赖原生版）的 Tauri Command 入口。

use serde_json::Value;
use tauri::State;

use crate::services::web_reach;
use crate::state::AppState;

/// 列出渠道、动作、参数与可用状态（不发起网络请求）。
#[tauri::command]
pub fn web_reach_list_channels(state: State<'_, AppState>) -> Result<Value, String> {
    Ok(web_reach::list_channels(&state.db))
}

/// 按内置 live_test 参数实测某个渠道（或单个动作）；显式用户触发，绕过冷却。
#[tauri::command]
pub async fn web_reach_probe(
    state: State<'_, AppState>,
    channel: String,
    action: Option<String>,
) -> Result<Value, String> {
    let db = state.db.clone();
    web_reach::probe(&db, &channel, action.as_deref())
        .await
        .map_err(String::from)
}
