//! T-013 自定义数据目录 — Tauri Commands
//!
//! 暴露给前端：
//! - `get_data_dir_info` 读当前/默认/指针/来源（设置页 UI 显示用）
//! - `set_pending_data_dir` 写指针文件（重启生效）
//! - `clear_pending_data_dir` 清指针文件（恢复默认；重启生效）
//!
//! 所有 Command 都通过 `crate::framework_app_data_dir` 获取 framework 根目录，
//! 保证 dev 模式走 `-dev` 隔离目录、不污染 prod 的指针/迁移 marker。

use crate::services::data_dir::{
    needs_first_run_hint, DataDirInspect, DataDirResolver, DbFileInspect, DbFileSource,
    MigrationMarker, ResolvedDataDir, ResolvedDbFile, KEY_FIRST_RUN_HINT_DISMISSED,
};
use crate::services::db_recovery::{self, DbRecoveryNotice};
use crate::state::AppState;

#[tauri::command]
pub fn get_data_dir_info(app: tauri::AppHandle) -> Result<ResolvedDataDir, String> {
    let app_data_dir = crate::framework_app_data_dir(&app).map_err(|e| e.to_string())?;
    DataDirResolver::resolve(&app_data_dir).map_err(|e| e.to_string())
}

/// 当前数据库文件信息（可选自定义 app.db 文件；附件目录仍跟随数据目录）
#[tauri::command]
pub fn get_db_file_info(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<ResolvedDbFile, String> {
    let app_data_dir = crate::framework_app_data_dir(&app).map_err(|e| e.to_string())?;
    let default_file = state.data_dir.join(crate::db_file_name());
    let mut resolved = DataDirResolver::resolve_db_file(
        &default_file,
        &app_data_dir,
        state.instance_id.is_none(),
    )
    .map_err(|e| e.to_string())?;
    // 当前生效的以进程实际打开的文件为准（可能与本轮刚写入、尚未重启生效的指针不同）
    if let Some(current) = state.db.file_path() {
        resolved.source = if resolved.pending_file.as_deref() == Some(current.as_str()) {
            DbFileSource::Pointer
        } else {
            DbFileSource::Default
        };
        resolved.current_file = current;
    }
    Ok(resolved)
}

/// 只读探查候选数据库文件（是否存在 / 是否 SQLite / 大小 / 修改时间）
#[tauri::command]
pub fn inspect_db_file(path: String) -> Result<DbFileInspect, String> {
    Ok(DataDirResolver::inspect_db_file(&path))
}

/// 选择自定义数据库文件（写指针文件，重启生效）
#[tauri::command]
pub fn set_pending_db_file(app: tauri::AppHandle, new_path: String) -> Result<(), String> {
    let app_data_dir = crate::framework_app_data_dir(&app).map_err(|e| e.to_string())?;
    DataDirResolver::set_pending_db_file(&app_data_dir, &new_path).map_err(|e| e.to_string())
}

/// 清除自定义数据库文件指针 → 重启后恢复默认数据库文件
#[tauri::command]
pub fn clear_pending_db_file(app: tauri::AppHandle) -> Result<(), String> {
    let app_data_dir = crate::framework_app_data_dir(&app).map_err(|e| e.to_string())?;
    DataDirResolver::clear_pending_db_file(&app_data_dir).map_err(|e| e.to_string())
}

/// 切换前只读探查目标目录：有没有库、笔记数、库大小与修改时间。
#[tauri::command]
pub fn inspect_data_dir(path: String) -> Result<DataDirInspect, String> {
    Ok(DataDirResolver::inspect(std::path::Path::new(path.trim())))
}

#[tauri::command]
pub fn set_pending_data_dir(app: tauri::AppHandle, new_path: String) -> Result<(), String> {
    let app_data_dir = crate::framework_app_data_dir(&app).map_err(|e| e.to_string())?;
    DataDirResolver::set_pending(&app_data_dir, &new_path).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn clear_pending_data_dir(app: tauri::AppHandle) -> Result<(), String> {
    let app_data_dir = crate::framework_app_data_dir(&app).map_err(|e| e.to_string())?;
    DataDirResolver::clear_pending(&app_data_dir).map_err(|e| e.to_string())
}

/// T-013 完整版：写指针 + 写迁移 marker，让重启时自动迁移
///
/// `from_dir` 是当前使用的数据目录（即 AppState.data_dir），由前端从 get_data_dir_info 得到。
/// **不在 from_dir 默认实例情况下使用 AppState.data_dir 作为 from**：因为多开实例的
/// data_dir 是 instance-N 子目录，迁移整库还是要从父目录复制。所以前端传 framework
/// 默认 app_data_dir 还是用户当前自定义路径作为 from——保持简单，由前端控制。
#[tauri::command]
pub fn set_pending_data_dir_with_migration(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    new_path: String,
    replace_existing: Option<bool>,
) -> Result<(), String> {
    let app_data_dir = crate::framework_app_data_dir(&app).map_err(|e| e.to_string())?;
    // from = 当前实际数据根（多开实例情况下也是当前实例所在）
    let from_dir = state.data_dir.clone();
    DataDirResolver::set_pending_with_migration(
        &app_data_dir,
        &from_dir,
        &new_path,
        replace_existing.unwrap_or(false),
    )
    .map_err(|e| e.to_string())
}

/// 取消未执行的迁移（用户在重启前后悔了；删指针 + 删 marker）
#[tauri::command]
pub fn cancel_pending_migration(app: tauri::AppHandle) -> Result<(), String> {
    let app_data_dir = crate::framework_app_data_dir(&app).map_err(|e| e.to_string())?;
    DataDirResolver::cancel_migration(&app_data_dir).map_err(|e| e.to_string())
}

/// 读迁移 marker（splash 窗口启动时查初始状态用）
#[tauri::command]
pub fn get_migration_marker(app: tauri::AppHandle) -> Result<Option<MigrationMarker>, String> {
    let app_data_dir = crate::framework_app_data_dir(&app).map_err(|e| e.to_string())?;
    DataDirResolver::read_migration_marker(&app_data_dir).map_err(|e| e.to_string())
}

/// 启动期数据库恢复提示（用了哪份备份 / 是否空库启动）
#[tauri::command]
pub fn get_db_recovery_notice(
    state: tauri::State<'_, AppState>,
) -> Result<Option<DbRecoveryNotice>, String> {
    let path = state
        .db
        .file_path()
        .ok_or_else(|| "当前是内存数据库，没有恢复提示".to_string())?;
    Ok(db_recovery::read_recovery_notice(std::path::Path::new(&path)))
}

/// 用户确认恢复提示后清除
#[tauri::command]
pub fn clear_db_recovery_notice(state: tauri::State<'_, AppState>) -> Result<(), String> {
    if let Some(path) = state.db.file_path() {
        db_recovery::clear_recovery_notice(std::path::Path::new(&path));
    }
    Ok(())
}

/// 重试上次失败的迁移（marker 状态 crashed → pending，指针重新指向目标目录）
///
/// 真正的迁移仍在下次启动的早期执行 —— 运行中的进程正握着 db 连接，
/// 当场搬文件必然写坏数据。这里只重置状态，前端负责提示用户重启。
#[tauri::command]
pub fn retry_pending_migration(app: tauri::AppHandle) -> Result<(), String> {
    let app_data_dir = crate::framework_app_data_dir(&app).map_err(|e| e.to_string())?;
    DataDirResolver::retry_migration(&app_data_dir).map_err(|e| e.to_string())
}

/// 要不要问用户「之前有数据吗」（默认目录上的空库，只问一次）
#[tauri::command]
pub fn get_first_run_data_hint(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<bool, String> {
    // 移动端没有数据目录的概念，问了也没处选
    if cfg!(mobile) {
        return Ok(false);
    }
    // 刚恢复成空库时已经有恢复提示说明情况了，看过再问
    if let Some(path) = state.db.file_path() {
        if db_recovery::read_recovery_notice(std::path::Path::new(&path)).is_some() {
            return Ok(false);
        }
    }
    let app_data_dir = crate::framework_app_data_dir(&app).map_err(|e| e.to_string())?;
    let resolved = DataDirResolver::resolve(&app_data_dir).map_err(|e| e.to_string())?;
    let notes = state.db.count_all_notes().map_err(|e| e.to_string())?;
    let tasks = state.db.count_all_tasks().map_err(|e| e.to_string())?;
    let dismissed = state
        .db
        .get_config(KEY_FIRST_RUN_HINT_DISMISSED)
        .map_err(|e| e.to_string())?
        .is_some();
    Ok(needs_first_run_hint(&resolved, notes, tasks, dismissed))
}

/// 用户确认看过「之前有数据吗」提示后记一笔
#[tauri::command]
pub fn dismiss_first_run_data_hint(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state
        .db
        .set_config(KEY_FIRST_RUN_HINT_DISMISSED, "1")
        .map_err(|e| e.to_string())
}
