//! 可选组件管理 Commands（桌面端）。
//!
//! 组件清单与下载全部在 `services::component::ComponentService`。

#![cfg(desktop)]

use tauri::{Manager, State};

use crate::models::ComponentInfo;
use crate::services::component::ComponentService;
use crate::state::AppState;

/// 列出组件本地状态（不联网）。
#[tauri::command(async)]
pub fn component_list(state: State<'_, AppState>) -> Result<Vec<ComponentInfo>, String> {
    ComponentService::list(&state.db, &state.data_dir).map_err(|e| e.to_string())
}

/// 拉取远程清单并检查更新（Gitee 主、GitHub 备）。
#[tauri::command]
pub async fn component_check_updates(
    state: State<'_, AppState>,
) -> Result<Vec<ComponentInfo>, String> {
    ComponentService::check_updates(&state.db, &state.data_dir)
        .await
        .map_err(|e| e.to_string())
}

/// 下载并安装 / 更新指定组件。
#[tauri::command]
pub async fn component_install(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<Vec<ComponentInfo>, String> {
    let resource_dir = app.path().resource_dir().ok();
    ComponentService::install(
        &state.db,
        &state.data_dir,
        &state.plugin_tokens,
        &id,
        resource_dir,
    )
    .await
    .map_err(|e| e.to_string())
}

/// 卸载指定组件。
#[tauri::command(async)]
pub fn component_uninstall(
    state: State<'_, AppState>,
    id: String,
) -> Result<Vec<ComponentInfo>, String> {
    ComponentService::uninstall(&state.db, &state.data_dir, &state.plugin_tokens, &id)
        .map_err(|e| e.to_string())
}

/// 已安装 3D 查看器组件的目录（未安装返回 null）。
#[tauri::command(async)]
pub fn component_viewer3d_dir(state: State<'_, AppState>) -> Option<String> {
    ComponentService::active_viewer3d_dir(&state.data_dir)
        .map(|p| p.to_string_lossy().into_owned())
}

/// 已安装白板中文字体组件的目录（未安装返回 null）。
#[tauri::command(async)]
pub fn component_whiteboard_fonts_dir(state: State<'_, AppState>) -> Option<String> {
    ComponentService::active_whiteboard_fonts_dir(&state.data_dir)
        .map(|p| p.to_string_lossy().into_owned())
}
