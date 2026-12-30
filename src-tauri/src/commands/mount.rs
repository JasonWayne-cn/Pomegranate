//! 外部目录挂载 Commands（IPC 入口）
//!
//! 文件读写、索引、标签/双链重建全部在 `services::mount::MountService`。

use tauri::{AppHandle, Emitter, Manager, State};

use crate::models::{
    ExternalEntry, ExternalMount, ExternalMountInput, ExternalMountUpdate, MountNoteStatus,
    MountOpenResult, MountSaveResult, MountScanResult, MountSubdir, MountedDuplicate,
    MountedSourceRef, Note,
};
use crate::services::mount::MountService;
use crate::state::AppState;

/// 新增挂载点；成功后动态放行该目录的 asset 协议范围（外部图片可直接显示）
#[tauri::command]
pub fn mount_add(
    app: AppHandle,
    state: State<'_, AppState>,
    input: ExternalMountInput,
) -> Result<ExternalMount, String> {
    let mount = MountService::add_mount(&state.db, &input).map_err(|e| e.to_string())?;
    allow_asset_scope(&app, &mount.root_path);
    // 新建挂载点会立刻创建镜像根文件夹 → 通知文档目录树/列表刷新
    let _ = app.emit("db:external-changed", ());
    // M3：新挂载默认走 notify 监听（失败降级轮询）
    if mount.index_enabled && mount.available {
        if let Err(e) = crate::services::file_watch::start_watch(
            app.clone(),
            state.db.clone(),
            state.data_dir.clone(),
            mount.id,
            std::path::PathBuf::from(&mount.root_path),
        ) {
            log::warn!("[mount] 启动监听失败 {}: {}", mount.name, e);
        }
    }
    Ok(mount)
}

/// 更新挂载点设置（同步间隔 / 只读 / 自动索引 / 名称）
#[tauri::command]
pub fn mount_update(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
    input: ExternalMountUpdate,
) -> Result<ExternalMount, String> {
    let mount = MountService::update_mount(&state.db, id, &input).map_err(|e| e.to_string())?;
    // 改名会同步更新镜像根文件夹名 → 广播给文档目录树/列表重拉，
    // 否则要等下一轮后台扫描（或重启）才看到新名字
    let _ = app.emit("db:external-changed", ());
    // M3：监听配置变化后重启监听（范围/类型开关即时生效），并补一次增量对账
    if mount.index_enabled && mount.available {
        let root_path = std::path::PathBuf::from(&mount.root_path);
        let _ = crate::services::file_watch::start_watch(
            app.clone(),
            state.db.clone(),
            state.data_dir.clone(),
            mount.id,
            root_path.clone(),
        );
        let app_scan = app.clone();
        let db = state.db.clone();
        let data_dir = state.data_dir.clone();
        let id = mount.id;
        tauri::async_runtime::spawn_blocking(move || {
            if let Err(e) = crate::services::file_watch::scan_and_emit(
                &app_scan, &db, &data_dir, id, &root_path, false,
            ) {
                log::warn!("[mount] 更新后对账失败 {}: {}", id, e);
            }
        });
    } else {
        crate::services::file_watch::stop_watch(mount.id);
    }
    Ok(mount)
}

/// 列出全部挂载点
#[tauri::command(async)]
pub fn mount_list(state: State<'_, AppState>) -> Result<Vec<ExternalMount>, String> {
    state.db.list_external_mounts().map_err(|e| e.to_string())
}

/// 在外部挂载的镜像文件夹里新建文档：磁盘落 `.md` 文件 + 建影子文档记录
#[tauri::command]
pub fn mount_create_note(
    app: AppHandle,
    state: State<'_, AppState>,
    folder_id: i64,
    title: Option<String>,
) -> Result<Note, String> {
    let note = MountService::create_note_in_folder(&state.db, folder_id, title.as_deref())
        .map_err(|e| e.to_string())?;
    let _ = app.emit("db:external-changed", ());
    Ok(note)
}

/// 懒加载浏览挂载目录的直接子文件夹（设置页选同步范围用）
#[tauri::command(async)]
pub fn mount_list_subdirs(
    state: State<'_, AppState>,
    mount_id: i64,
    rel_path: Option<String>,
) -> Result<Vec<MountSubdir>, String> {
    MountService::list_subdirs(&state.db, mount_id, rel_path.as_deref())
        .map_err(|e| e.to_string())
}

/// 添加挂载点前按绝对路径浏览子文件夹（新增弹窗里选同步范围用，尚无 mount id）。
#[tauri::command(async)]
pub fn mount_list_subdirs_at(
    root_path: String,
    rel_path: Option<String>,
) -> Result<Vec<MountSubdir>, String> {
    MountService::list_subdirs_at(&root_path, rel_path.as_deref()).map_err(|e| e.to_string())
}

/// 删除挂载点：删除索引与影子文档（磁盘上的原始文件不受影响）
#[tauri::command]
pub fn mount_remove(app: AppHandle, state: State<'_, AppState>, id: i64) -> Result<(), String> {
    crate::services::file_watch::stop_watch(id);
    MountService::remove_mount(&state.db, id).map_err(|e| e.to_string())?;
    // 镜像文件夹被级联删除 → 通知文档目录树/列表刷新
    let _ = app.emit("db:external-changed", ());
    Ok(())
}

/// 扫描一个挂载点，过程中推送 `mount:scan-progress`
///
/// `force = true` 时忽略增量缓存强制重建（文档树同步按钮用），仍遵守同步范围/类型设置。
#[tauri::command(async)]
pub fn mount_scan(
    app: AppHandle,
    state: State<'_, AppState>,
    mount_id: i64,
    force: Option<bool>,
) -> Result<MountScanResult, String> {
    let mounts = state
        .db
        .list_external_mounts()
        .map_err(|e| e.to_string())?;
    let mount = mounts
        .into_iter()
        .find(|m| m.id == mount_id)
        .ok_or_else(|| format!("挂载点 {} 不存在", mount_id))?;

    let result = MountService::scan_mount(
        &state.db,
        &state.data_dir,
        &mount,
        &app,
        true,
        force.unwrap_or(false),
    )
    .map_err(|e| e.to_string())?;

    // 手动扫描同样广播：文档目录树/列表依赖 db:external-changed 刷新，
    // 否则外部归档后要等下一轮后台扫描页面才会应用新目录结构。
    let _ = app.emit("external:changed", mount_id);
    let _ = app.emit("db:external-changed", ());
    Ok(result)
}

/// 导入前重复预检：返回待导入文件中已在挂载目录建过影子文档的项。
///
/// 两条导入链路互不共享唯一键，这里按「挂载根 + 相对路径」还原绝对路径比对。
/// 只在导入入口调用，不修改任何数据。
#[tauri::command(async)]
pub fn mount_find_duplicates(
    state: State<'_, AppState>,
    paths: Vec<String>,
) -> Result<Vec<MountedDuplicate>, String> {
    MountService::find_duplicates_for_paths(&state.db, &paths).map_err(|e| e.to_string())
}

/// 批量解析挂载影子文档的原文件路径。
///
/// 供列表批量操作「导入为原生文档」使用：返回命中的挂载行及其绝对路径，
/// 前端按 PDF / Word 分流调用现有导入链路。
#[tauri::command(async)]
pub fn mount_resolve_sources(
    state: State<'_, AppState>,
    note_ids: Vec<i64>,
) -> Result<Vec<MountedSourceRef>, String> {
    MountService::resolve_sources(&state.db, &note_ids).map_err(|e| e.to_string())
}

/// 列出挂载内的文件条目（前端构建树）
#[tauri::command(async)]
pub fn mount_list_entries(
    state: State<'_, AppState>,
    mount_id: i64,
) -> Result<Vec<ExternalEntry>, String> {
    MountService::list_entries(&state.db, mount_id).map_err(|e| e.to_string())
}

/// 打开外部文件：读取磁盘最新内容并同步影子缓存
#[tauri::command(async)]
pub fn mount_open_file(
    state: State<'_, AppState>,
    note_id: i64,
) -> Result<MountOpenResult, String> {
    MountService::open_note(&state.db, note_id).map_err(|e| e.to_string())
}

/// 查询影子文档是否落后于原文件
#[tauri::command(async)]
pub fn mount_note_status(
    state: State<'_, AppState>,
    note_id: i64,
) -> Result<MountNoteStatus, String> {
    MountService::note_status(&state.db, note_id).map_err(|e| e.to_string())
}

/// 强制重新抽取（会覆盖影子文档的本地编辑）
#[tauri::command(async)]
pub fn mount_reextract(
    state: State<'_, AppState>,
    note_id: i64,
) -> Result<MountOpenResult, String> {
    MountService::reextract(&state.db, note_id).map_err(|e| e.to_string())
}

/// Office 工作台保存原文件后，按绝对路径立即刷新该文件的索引。
/// 路径不在任何挂载内时返回 `null`（不报错）。
#[tauri::command(async)]
pub fn mount_refresh_path(
    state: State<'_, AppState>,
    path: String,
) -> Result<Option<i64>, String> {
    MountService::refresh_path(&state.db, &path).map_err(|e| e.to_string())
}

/// 保存外部文件：写回磁盘并更新索引
#[tauri::command]
pub fn mount_save_file(
    state: State<'_, AppState>,
    note_id: i64,
    content: String,
) -> Result<MountSaveResult, String> {
    MountService::save_note(&state.db, note_id, &content).map_err(|e| e.to_string())
}

/// 启动时给已存在的挂载点补放 asset 协议范围
pub fn allow_mount_asset_scopes(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let Ok(mounts) = state.db.list_external_mounts() else {
        return;
    };
    for mount in mounts {
        allow_asset_scope(app, &mount.root_path);
    }
}

fn allow_asset_scope(app: &AppHandle, path: &str) {
    if let Err(e) = app.asset_protocol_scope().allow_directory(path, true) {
        log::warn!("[mount] 放行 asset 协议范围失败 {}: {}", path, e);
    }
}
