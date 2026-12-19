//! App Control Surface Commands：薄 IPC 包装，业务逻辑在 `services::agent::control`。

use serde_json::Value;
use tauri::State;

use crate::services::agent::control::{self, ControlCtx};
use crate::state::AppState;

/// 列出控制面白名单命令
#[tauri::command]
pub fn agent_control_list_commands() -> Result<Vec<Value>, String> {
    Ok(control::list_commands())
}

/// 调用一条控制面命令（仅白名单内只读命令）
#[tauri::command]
pub fn agent_control_invoke(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    command: String,
    args: Option<Value>,
) -> Result<Value, String> {
    let args = args.unwrap_or_else(|| serde_json::json!({}));
    let version = app.package_info().version.to_string();
    let os = std::env::consts::OS;
    let ctx = ControlCtx {
        db: &state.db,
        app_version: &version,
        data_dir: &state.data_dir,
        os,
    };
    match control::invoke_command(&ctx, &command, &args) {
        Ok(result) => {
            log::info!("[control] {command} -> ok");
            Ok(result)
        }
        Err(e) => {
            log::info!("[control] {command} -> error: {e}");
            Err(e.to_string())
        }
    }
}
