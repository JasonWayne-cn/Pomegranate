use tauri::State;

use crate::database::text_health::TextHealthReport;
use crate::services::diagnostics::DiagnosticsService;
use crate::state::AppState;

/// 导出诊断包（应用日志 + 崩溃日志 + 系统信息）到桌面，返回 zip 绝对路径。
///
/// 用于闪退 / 异常时让用户一键打包日志发给开发者。
#[tauri::command]
pub fn export_diagnostics(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    DiagnosticsService::export(&app, &state.data_dir, state.instance_id).map_err(Into::into)
}

/// 生成反馈用的诊断摘要（版本 / 系统 / 最近日志尾部），供钉钉消息内嵌。
///
/// 文本不落盘，直接作为反馈正文的一部分发送；限制 1500 字符避免消息超长。
#[tauri::command]
pub fn get_diagnostics_summary(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    DiagnosticsService::summary(&app, state.instance_id, 1500).map_err(Into::into)
}

/// 返回实际写入日志的目录（可执行文件同目录）。
///
/// 前端「打开日志目录」必须用它，而不是 `appLogDir()`
/// —— 后者指向 `%LOCALAPPDATA%\<bundle-id>\logs`，该目录并不存在。
#[tauri::command]
pub fn get_log_dir() -> Result<String, String> {
    Ok(crate::services::diagnostics::log_dir()
        .to_string_lossy()
        .into_owned())
}

/// 数据库 TEXT 列 UTF-8 体检 / 修复。
///
/// `repair = false` 时只读扫描；`true` 时把坏 cell 的 lossy 修正写回。
/// 全库扫描可能耗时，放到阻塞线程池，避免卡住 IPC。
#[tauri::command]
pub async fn check_db_text_health(
    state: State<'_, AppState>,
    repair: Option<bool>,
) -> Result<TextHealthReport, String> {
    let db = state.db.clone();
    let repair = repair.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || db.check_text_health(repair))
        .await
        .map_err(|e| format!("体检任务执行失败: {}", e))?
        .map_err(Into::into)
}
