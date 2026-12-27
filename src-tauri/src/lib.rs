mod commands;
#[cfg(desktop)]
mod crash_handler;
mod crypto;
mod database;
mod error;
mod models;
mod services;
mod state;
#[cfg(desktop)]
mod tray;
// 主窗口位置记忆：按显示器组合分别记住（替代 tauri-plugin-window-state 的单条记录）
#[cfg(desktop)]
mod window_memory;

use std::fs::File;
use std::path::{Path, PathBuf};

use state::AppState;
use tauri::{Emitter, Manager, WindowEvent};

/// 应用 identifier，必须与 tauri.conf.json 中的 identifier 一致
/// 用于在 Tauri Builder 启动前估算 app_data_dir（提前判断锁、投递 md 等）
const IDENTIFIER: &str = "edu.bit.inb";
/// .md 文件投递文件名（默认实例的轮询 watcher 监听此文件）
const DELIVER_FILE: &str = "deliver-md.txt";
/// 「允许多开实例」flag 文件名。
/// 存在 = 允许多开；缺失 = 不允许（默认）。
/// 故意用文件存在与否而不是文件内容：避免在 Tauri Builder 启动前还得读 SQLite / JSON
/// 这种重设施。`Path::exists()` 本身就是原子查询。
const MULTI_INSTANCE_FLAG: &str = "multi_instance.enabled";

// ───────── 多开实例支持 ─────────

/// 从命令行参数中提取 .md / .markdown / .txt 文件路径（仅桌面端：移动端无 CLI 参数）
#[cfg(desktop)]
fn extract_md_paths_from_args<I: IntoIterator<Item = String>>(args: I) -> Vec<String> {
    args.into_iter()
        .filter(|a| !a.starts_with('-'))
        .filter(|a| {
            let lo = a.to_lowercase();
            lo.ends_with(".md") || lo.ends_with(".markdown") || lo.ends_with(".txt")
        })
        .collect()
}

/// 在 Tauri 主进程内启动一份 in-memory MCP server (kb-core)，返回 client 端。
///
/// 架构：
/// ```text
///   主应用 setup
///       ├── tokio::io::duplex(64KB) → (server_io, client_io)
///       ├── tokio::spawn KbServer::serve(server_io)   [后台 task 永驻]
///       └── ().serve(client_io).await               [拿 client]
///                  ↓
///            存到 AppState.mcp_internal
/// ```
///
/// 主应用和 sidecar 各自独立打开 SQLite Connection，WAL + busy_timeout 保证并发安全。
/// `writable=true`：自家应用本身就有完整写权限，写工具默认开启。
fn setup_internal_mcp(
    db_path: &Path,
) -> Result<
    (
        std::sync::Arc<state::InternalMcpClient>,
        std::sync::Arc<kb_core::KbDb>,
    ),
    Box<dyn std::error::Error + Send + Sync>,
> {
    use rmcp::ServiceExt;

    let db_path = db_path.to_path_buf();

    // setup 闭包不在 tokio runtime 上下文里，用 tauri::async_runtime::block_on 同步等待
    tauri::async_runtime::block_on(async move {
        let (server_io, client_io) = tokio::io::duplex(64 * 1024);

        let kb_db = kb_core::KbDb::open(&db_path, /* writable */ true)
            .map_err(|e| Box::<dyn std::error::Error + Send + Sync>::from(e.to_string()))?;
        let keep = kb_db.read_tool_whitelist();
        let kb_db = std::sync::Arc::new(kb_db);
        let kb_server =
            kb_core::KbServer::new_shared(kb_db.clone(), /* writable */ true, keep);

        // 后台 task：跑 server，永远不退出（除非 client 断开）
        tauri::async_runtime::spawn(async move {
            match kb_server.serve(server_io).await {
                Ok(running) => {
                    if let Err(e) = running.waiting().await {
                        log::warn!("[mcp-internal] server waiting error: {e}");
                    }
                }
                Err(e) => log::error!("[mcp-internal] server start failed: {e}"),
            }
        });

        // client 端用 () handler（不响应 server-initiated 请求）
        let client = ()
            .serve(client_io)
            .await
            .map_err(|e| Box::<dyn std::error::Error + Send + Sync>::from(e.to_string()))?;

        Ok((std::sync::Arc::new(client), kb_db))
    })
}

/// 解析命令行 `--instance N` 或 `--instance=N`（仅桌面端：移动端无 CLI 参数）
#[cfg(desktop)]
fn parse_instance_arg() -> Option<u32> {
    let args: Vec<String> = std::env::args().collect();
    for i in 0..args.len() {
        if args[i] == "--instance" {
            if let Some(val) = args.get(i + 1) {
                return val.parse().ok();
            }
        }
        if let Some(stripped) = args[i].strip_prefix("--instance=") {
            return stripped.parse().ok();
        }
    }
    None
}

/// 当前进程使用的 app_data 子目录名。
///
/// - prod: `edu.bit.inb`（与 Tauri 默认一致）
/// - dev:  `edu.bit.inb-dev`（整目录隔离，方便用户备份/清理 dev 数据；
///         比"同目录加 dev- 文件前缀"更直观）
///
/// 注意：Tauri 内置的 `app.path().app_data_dir()` 永远返回 prod 名（因为它读
/// `tauri.conf.json` 的 identifier）。setup 中需要在这个返回值上手动改写到
/// `app_data_dir_name()`，所有依赖 framework_app_data_dir 的下游都跟着走。
fn app_data_dir_name() -> String {
    if cfg!(debug_assertions) {
        format!("{}-dev", IDENTIFIER)
    } else {
        IDENTIFIER.to_string()
    }
}

/// 取当前进程实际使用的 framework_app_data_dir（dev 已隔离到 `-dev` 目录）。
///
/// Tauri 内置 `app.path().app_data_dir()` 永远返回 prod 名（基于 tauri.conf.json
/// 的 identifier），所有运行期 Command 拿 framework_app_data_dir 都要经过本函数，
/// 否则 dev 单实例锁 / multi_instance flag / 指针文件 等会落到 prod 目录里。
pub(crate) fn db_file_name() -> String {
    let prefix = if cfg!(debug_assertions) { "dev-" } else { "" };
    format!("{prefix}app.db")
}

pub(crate) fn framework_app_data_dir(handle: &tauri::AppHandle) -> Result<PathBuf, tauri::Error> {
    let from_tauri = handle.path().app_data_dir()?;
    // 桌面端：dev 模式重写到 -dev 兄弟目录（应用对 OS 的 app_data_dir 父目录有写权限）
    // 移动端：Android 沙盒只允许应用写自己的 files/，不能在 parent 下建兄弟目录
    //         直接返回 tauri 给的（dev/prod 用同一个目录，反正每次卸载重装都重置）
    #[cfg(desktop)]
    if cfg!(debug_assertions) {
        return Ok(from_tauri
            .parent()
            .map(|parent| parent.join(app_data_dir_name()))
            .unwrap_or(from_tauri));
    }
    Ok(from_tauri)
}

/// 在 Tauri Builder 启动前估算 app data 目录（用于早期投递判断）
/// 必须与 setup 里的 framework_app_data_dir 保持一致：dev 走 `-dev` 隔离目录
/// 仅桌面端：移动端没有"启动前 estimate"概念
#[cfg(desktop)]
fn early_app_data_dir() -> PathBuf {
    let name = app_data_dir_name();
    #[cfg(windows)]
    {
        if let Ok(p) = std::env::var("APPDATA") {
            return PathBuf::from(p).join(&name);
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join("Library/Application Support")
                .join(&name);
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(p) = std::env::var("XDG_DATA_HOME") {
            return PathBuf::from(p).join(&name);
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(".local/share").join(&name);
        }
    }
    std::env::temp_dir().join(name)
}

/// 尝试以独占方式打开锁文件
/// Windows: FILE_FLAG_DELETE_ON_CLOSE + share_mode(0)，进程退出时锁文件自动删除
/// Unix (macOS / Linux / *BSD): flock LOCK_EX | LOCK_NB —— 内核在 fd 关闭时自动释放，
///   进程崩溃 / 被 kill 也会释放，避免锁文件残留导致下次启动误判"已运行"
///
/// ⚠️ flock 在 NFS / SMB 等网络文件系统上语义不可靠（老内核根本不跨节点）。
///    本应用 data_dir 默认 `~/.local/share`，本地 ext4/btrfs 没问题；
///    如果用户把 data_dir 改到网络挂载，单实例语义可能退化。
#[cfg(desktop)]
fn try_exclusive_lock(path: &Path) -> Result<File, ()> {
    use std::fs::OpenOptions;

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .custom_flags(0x04000000) // FILE_FLAG_DELETE_ON_CLOSE
            .share_mode(0) // 独占，第二个进程打开会失败
            .open(path)
            .map_err(|_| ())
    }

    // Unix 一律走 flock：文件存在与否不重要（create:true 兜底），关键是 advisory lock。
    // 历史教训：Linux 之前用 create_new(true)，进程退出后锁文件不会消失，导致用户每次
    // 启动都被误判成"默认实例已运行"，要么走 ping_default_to_focus 直接退出（看不到窗口），
    // 要么不停往后分配 instance-N（zombie 实例堆积）。
    #[cfg(unix)]
    {
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)
            .map_err(|_| ())?;
        use std::os::fd::AsRawFd;
        let ret = unsafe {
            extern "C" {
                fn flock(fd: i32, operation: i32) -> i32;
            }
            flock(file.as_raw_fd(), 2 /* LOCK_EX */ | 4 /* LOCK_NB */)
        };
        if ret == 0 {
            Ok(file)
        } else {
            Err(())
        }
    }

    #[cfg(not(any(windows, unix)))]
    {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|_| ())
    }
}

/// 自动分配实例锁
/// - 显式 ID：直接锁该 ID
/// - 自动模式：先试默认锁；占用则在 2..=99 中找空位
/// 仅桌面端：移动端单实例
#[cfg(desktop)]
fn acquire_instance_lock(
    data_dir: &Path,
    explicit_id: Option<u32>,
    prefix: &str,
) -> (Option<u32>, Option<File>) {
    if let Some(id) = explicit_id {
        let lock = data_dir.join(format!("{}instance-{}.lock", prefix, id));
        let file = try_exclusive_lock(&lock).ok();
        return (Some(id), file);
    }
    let default_lock = data_dir.join(format!("{}default.lock", prefix));
    if let Ok(f) = try_exclusive_lock(&default_lock) {
        return (None, Some(f));
    }
    for id in 2..=99u32 {
        let lock = data_dir.join(format!("{}instance-{}.lock", prefix, id));
        if let Ok(f) = try_exclusive_lock(&lock) {
            return (Some(id), Some(f));
        }
    }
    (Some(100), None)
}

/// 探测默认实例锁是否被占（不持有结果）
/// 试拿一次锁，立即 drop（在 Windows 上由于 FILE_FLAG_DELETE_ON_CLOSE，
/// 若拿到了锁文件会被自动删除，但此时本来就没有占用者，无副作用）
#[cfg(desktop)]
fn is_default_lock_busy(lock_path: &Path) -> bool {
    try_exclusive_lock(lock_path).is_err()
}

/// 把 .md 路径写入投递文件，给已运行的默认实例读取（仅桌面端）
#[cfg(desktop)]
fn deliver_md_to_default(app_data_dir: &Path, md_paths: &[String]) -> std::io::Result<()> {
    use std::io::Write;
    let path = app_data_dir.join(DELIVER_FILE);
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?;
    for p in md_paths {
        writeln!(f, "{}", p)?;
    }
    Ok(())
}

/// 仅写一个空行到投递文件，触发已运行实例的 watcher 唤起主窗。
/// 用于"不允许多开"模式下，第二个进程退出前把焦点让给已运行的实例。
/// 仅桌面端
#[cfg(desktop)]
fn ping_default_to_focus(app_data_dir: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let path = app_data_dir.join(DELIVER_FILE);
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?;
    writeln!(f)?; // 空行 → mtime 变化 → watcher 唤起窗口
    Ok(())
}

/// 检查是否允许多开实例（flag 文件存在即允许）。
/// 注意：必须在 Tauri Builder 启动前能跑，所以走 `early_app_data_dir` 估算路径，
/// 不依赖 AppHandle / State。
pub(crate) fn is_multi_instance_enabled(framework_app_data_dir: &Path) -> bool {
    framework_app_data_dir.join(MULTI_INSTANCE_FLAG).exists()
}

/// 写/删 flag 文件，下一次启动生效。
pub(crate) fn set_multi_instance_enabled(
    framework_app_data_dir: &Path,
    enabled: bool,
) -> std::io::Result<()> {
    let path = framework_app_data_dir.join(MULTI_INSTANCE_FLAG);
    if enabled {
        std::fs::create_dir_all(framework_app_data_dir)?;
        std::fs::write(&path, b"")?;
    } else if path.exists() {
        std::fs::remove_file(&path)?;
    }
    Ok(())
}

/// 默认实例的投递监听线程：轮询 deliver 文件 mtime。
/// 检测到 mtime 变化即唤起主窗（前置 + 取消最小化），如果文件里有 .md 路径
/// 则同时 emit `open-md-file` 事件。
///
/// 「不允许多开」时，第二个进程会用 `ping_default_to_focus` 写空行触发这个唤起 ——
/// 所以即使没有 .md 内容也要把窗口前置。
/// 仅桌面端：移动端单实例 + 无 unminimize/show/set_focus 等 WebviewWindow 方法
#[cfg(desktop)]
fn start_md_deliver_watcher(handle: tauri::AppHandle, app_data_dir: PathBuf) {
    tauri::async_runtime::spawn(async move {
        let path = app_data_dir.join(DELIVER_FILE);
        // 启动时清空文件，避免上次残留被误处理；
        // baseline mtime 取清空后的值，防止首轮把"自己刚清空"误认成"有人投递"造成自唤起。
        let _ = std::fs::write(&path, "");
        let mut last_mtime = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(800)).await;
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            let Ok(mtime) = meta.modified() else { continue };
            if mtime <= last_mtime {
                continue;
            }
            last_mtime = mtime;
            let content = std::fs::read_to_string(&path).unwrap_or_default();
            // 处理 .md 路径（如有）——空行只用于"唤起窗口"，会被 trim 跳过
            for line in content.lines() {
                let p = line.trim();
                if p.is_empty() {
                    continue;
                }
                log::info!("[deliver] 收到 md: {}", p);
                let _ = handle.emit("open-md-file", p.to_string());
            }
            // 清空文件准备下一轮投递
            let _ = std::fs::write(&path, "");
            last_mtime = std::fs::metadata(&path)
                .and_then(|m| m.modified())
                .unwrap_or(last_mtime);
            // mtime 变化即视为"有人想唤起这个窗口"——把主窗前置。
            // 走 window_memory::show_main：顺手把窗口纠回上次所在的显示器。
            #[cfg(desktop)]
            crate::window_memory::show_main(&handle, "投递 md");
        }
    });
}

/// T-013 完整版：检测到迁移 marker 时，开 splash 窗口跑迁移
///
/// 流程：
/// 1. 创建 `migration-splash` 独立窗口，URL = `index.html#/migration-splash`（同一个 React 包，HashRouter 路由）
/// 2. 主窗口此时还是 visible:false，splash 是用户唯一可见的窗口
/// 3. setup 阻塞跑 `run_migration`，进度通过 `data_dir:migrate_progress` emit 到 splash
/// 4. 迁移完毕 → close splash → setup 继续往下走 → 末尾 show 主窗
/// 仅桌面端：移动端无多窗口 + 无 WebviewWindowBuilder.title() 方法
#[cfg(desktop)]
fn run_data_dir_migration_with_splash(
    app: &tauri::App,
    framework_app_data_dir: &std::path::Path,
    marker: &services::data_dir::MigrationMarker,
) -> Result<(), crate::error::AppError> {
    use tauri::{Emitter, WebviewUrl, WebviewWindowBuilder};

    log::info!(
        "[migration] 检测到 marker: {} → {} (status={:?})",
        marker.from,
        marker.to,
        marker.status
    );

    // 创建 splash 窗口
    let splash = WebviewWindowBuilder::new(
        app,
        "migration-splash",
        WebviewUrl::App("index.html#/migration-splash".into()),
    )
    .title("正在迁移数据…")
    .inner_size(560.0, 360.0)
    .resizable(false)
    .center()
    .decorations(false)
    .always_on_top(true)
    .visible(true)
    .build()
    .map_err(|e| crate::error::AppError::Custom(format!("splash 窗口创建失败: {}", e)))?;

    // 让 splash 内 JS 有机会订阅事件（首屏 React 渲染 + listen 调用大约 100ms）
    std::thread::sleep(std::time::Duration::from_millis(300));

    let app_handle = app.handle().clone();
    let emit_progress = move |p: &services::data_dir::MigrationProgress| {
        let _ = app_handle.emit_to("migration-splash", "data_dir:migrate_progress", p);
    };

    let result = services::data_dir::DataDirResolver::run_migration(
        framework_app_data_dir,
        marker,
        &emit_progress,
    );

    match &result {
        Ok(_) => log::info!("[migration] 迁移完成"),
        Err(e) => log::error!("[migration] 迁移失败: {}", e),
    }

    // 让用户看到"完成"或"失败"画面 1 秒再关
    std::thread::sleep(std::time::Duration::from_millis(800));
    let _ = splash.close();

    result
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // 进程最早期安装 panic hook：无控制台的 release 构建也必须能留下崩溃日志 + 原生提示，
    // 否则任何 panic 都表现为"窗口闪一下消失"，线上完全无法定位。
    #[cfg(desktop)]
    crash_handler::install(early_app_data_dir().join("crash"));

    // 桌面端早期路径：多开实例锁 + .md 投递（移动端无此概念，整段跳过）
    #[cfg(desktop)]
    let lock_prefix = if cfg!(debug_assertions) { "dev-" } else { "" };
    #[cfg(desktop)]
    let explicit_id = parse_instance_arg();

    // 早期路径：默认实例已运行时的处理。
    // - 有 .md 投递 → 转给已有实例打开 + 退出（双击 .md 的直觉行为，不开新窗）
    // - 不允许多开（默认）→ 让已有实例把窗口前置 + 退出
    // - 允许多开（flag 文件存在）→ 继续启动，下面 acquire_instance_lock 会自动分配 instance-2/3...
    #[cfg(desktop)]
    if explicit_id.is_none() {
        let app_data_dir = early_app_data_dir();
        let _ = std::fs::create_dir_all(&app_data_dir);
        let default_lock = app_data_dir.join(format!("{}default.lock", lock_prefix));
        if is_default_lock_busy(&default_lock) {
            let md_paths = extract_md_paths_from_args(std::env::args().skip(1));
            if !md_paths.is_empty() {
                let _ = deliver_md_to_default(&app_data_dir, &md_paths);
                return;
            }
            if !is_multi_instance_enabled(&app_data_dir) {
                // 默认行为：唤起已有窗口然后退出，避免用户误开第二个实例造成 SQLite 并发冲突
                let _ = ping_default_to_focus(&app_data_dir);
                return;
            }
            // 用户显式开了"允许多开"，继续走自动分配
        }
    }

    let log_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(std::env::temp_dir);
    let _ = std::fs::create_dir_all(&log_dir);
    let log_target = match tauri_plugin_log::fern::log_file(log_dir.join("log.txt")) {
        Ok(file) => tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Dispatch(
            tauri_plugin_log::fern::Dispatch::new().chain(file),
        )),
        Err(_) => tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Stdout),
    };

    // ─── 跨平台共享插件 ────────────────────────
    #[allow(unused_mut)]
    let mut builder = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_store::Builder::default().build())
        .plugin(
            tauri_plugin_log::Builder::default()
                .level(log::LevelFilter::Info)
                .clear_targets()
                .target(log_target)
                .build(),
        )
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init());

    // Win7 兼容：通知插件依赖 tauri-winrt-notification → WinRT API，
    // 在 win7-compat 模式跳过注册（通知功能降级，应用不崩溃）
    #[cfg(not(feature = "win7-compat"))]
    {
        builder = builder.plugin(tauri_plugin_notification::init());
    }

    // ─── 桌面专属插件（移动端不可用：autostart / updater / global-shortcut）────
    #[cfg(desktop)]
    {
        builder = builder
            // 开机启动：传 `--start-minimized` 给系统注册项，启动时由下方 setup 判断是否隐藏窗口
            .plugin(tauri_plugin_autostart::init(
                tauri_plugin_autostart::MacosLauncher::LaunchAgent,
                Some(vec!["--start-minimized"]),
            ))
            .plugin(tauri_plugin_updater::Builder::new().build())
            .plugin(tauri_plugin_global_shortcut::Builder::new().build());
        // 窗口位置记忆不再用 tauri-plugin-window-state：它只有一条记录，多显示器切换时
        // 会把「合盖只剩副屏」的位置盖掉「双屏在主屏」的选择。改由 window_memory 按
        // 显示器组合分别记；旧插件的 `.window-state.json` 只在新记录为空时读一次打底。
    }

    let result = builder
        // ─── 应用初始化 ─────────────────────────────
        .setup(move |app| {
            // ⚠️ 第一步：立即显示主窗口，不依赖任何后续初始化成败。
            // 历史教训：tauri.conf.json 的 visible:false 启动隐藏窗口，靠 setup 末尾的
            // window.show() 显示。但 setup 闭包前面有 ~10 个 ? 错误传播点（fs/db/tray/...），
            // 任意一个失败都会让 setup 提前 Err return，window.show() 永远不调 → mac 白屏。
            // 改为 setup 第一行就 show，setup 中段失败也只是功能退化，不会黑屏。
            // 唯一例外：autostart --start-minimized 模式下面会重新 hide。
            // 仅桌面端：移动端 WebviewWindow 不提供 show/hide（系统管理可见性）
            #[cfg(desktop)]
            if let Some(window) = app.get_webview_window("main") {
                // 位置记忆：按显示器组合分别记（见 window_memory）。必须在首次 show 之前
                // 摆好位置，否则用户会看到窗口先居中再跳走。
                // 旧插件 `.window-state.json` 只在这里读一次给新记录打底，之后不再写它。
                let legacy = app
                    .path()
                    .app_config_dir()
                    .ok()
                    .and_then(|dir| std::fs::read_to_string(dir.join(".window-state.json")).ok());
                crate::window_memory::init(
                    app.handle(),
                    true,
                    crate::window_memory::Options { legacy, ..Default::default() },
                );
                let _ = window.show();
            }

            // framework 默认 app_data_dir：单实例锁 + 指针文件 + 迁移 marker 永远在这里。
            // dev 模式重定向到 `-dev` 隔离目录（见 `framework_app_data_dir` helper 注释）。
            let framework_app_data_dir = framework_app_data_dir(&app.handle())?;
            std::fs::create_dir_all(&framework_app_data_dir)?;

            // T-013 完整版：检测迁移 marker → 弹 splash 窗口跑迁移 → close splash
            // 必须放在 db init 之前（迁移会动 db 文件）
            // 仅桌面端：移动端无多窗口（splash），按 T-M013 重做迁移流程
            #[cfg(desktop)]
            if let Ok(Some(marker)) =
                services::data_dir::DataDirResolver::read_migration_marker(&framework_app_data_dir)
            {
                run_data_dir_migration_with_splash(app, &framework_app_data_dir, &marker)
                    .map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?;
            }

            // T-013: 解析最终数据根目录（env > 指针文件 > 默认）
            // 注意 dev 模式旧数据迁移、单实例锁仍在 framework_app_data_dir 上做
            let resolved_data_dir =
                services::data_dir::DataDirResolver::resolve(&framework_app_data_dir)
                    .map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?;
            log::info!(
                "[data_dir] 当前数据根: {} (source={:?})",
                resolved_data_dir.current_dir,
                resolved_data_dir.source
            );
            let data_dir_root = std::path::PathBuf::from(&resolved_data_dir.current_dir);
            std::fs::create_dir_all(&data_dir_root)?;

            // 多开实例 + 单实例锁：仅桌面端有此概念
            // 桌面端：拿锁、解析 instance_id、计算实例数据目录
            // 移动端：单实例（instance_id = None, lock_file = None, instance_dir = data_dir_root）
            #[cfg(desktop)]
            let (instance_id, lock_file, instance_dir) = {
                // dev 模式旧数据迁移：仅默认实例需要（多开实例自带独立子目录）
                if cfg!(debug_assertions) && explicit_id.is_none() {
                    migrate_to_dev_prefix(&data_dir_root);
                }
                // 拿锁（这次真持有，存活到进程结束）
                // ⚠️ 锁文件刻意放 framework_app_data_dir（不是 data_dir_root）：
                //    用户改数据目录不应该突破单例约束
                let (instance_id, lock_file) =
                    acquire_instance_lock(&framework_app_data_dir, explicit_id, lock_prefix);
                match instance_id {
                    None => log::info!("默认实例模式"),
                    Some(n) => log::info!("多开实例模式: instance-{}", n),
                }
                // 实例数据目录：默认实例 = data_dir_root（兼容老用户）
                //               多开实例 = data_dir_root/{prefix}instance-N
                let instance_dir = match instance_id {
                    None => data_dir_root.clone(),
                    Some(n) => data_dir_root.join(format!("{}instance-{}", lock_prefix, n)),
                };
                (instance_id, lock_file, instance_dir)
            };
            #[cfg(mobile)]
            let (instance_id, lock_file, instance_dir): (
                Option<u32>,
                Option<std::fs::File>,
                std::path::PathBuf,
            ) = (None, None, data_dir_root.clone());

            std::fs::create_dir_all(&instance_dir)?;

            let prefix = if cfg!(debug_assertions) { "dev-" } else { "" };
            let default_db_path = instance_dir.join(format!("{}app.db", prefix));
            // 自定义数据库文件（可选）：<framework>/db_file.txt 指向有效 SQLite 文件时优先；
            // 仅默认实例生效（多开实例各用各自目录的默认库，避免共享同一库文件）。
            let resolved_db = services::data_dir::DataDirResolver::resolve_db_file(
                &default_db_path,
                &framework_app_data_dir,
                instance_id.is_none(),
            )
            .map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?;
            if let Some(missing) = &resolved_db.missing_file {
                log::warn!(
                    "[db_file] 自定义数据库文件不可用（{}），本次启动使用默认数据库文件 {}",
                    missing,
                    default_db_path.display()
                );
            }
            if resolved_db.source == services::data_dir::DbFileSource::Pointer {
                log::info!(
                    "[db_file] 使用自定义数据库文件: {}",
                    resolved_db.current_file
                );
            }
            let db_path = std::path::PathBuf::from(&resolved_db.current_file);
            if let Some(parent) = db_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let db_path_str = db_path.to_string_lossy().to_string();

            let db = match database::Database::init(&db_path_str) {
                Ok(db) => db,
                Err(e) => {
                    if services::db_recovery::should_attempt_recovery(&e) {
                        log::warn!("数据库打开失败且判定为损坏，进入恢复流程: {}", e);
                        services::db_recovery::recover_or_fresh(&db_path, &e)
                            .map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?
                    } else {
                        // 升级失败 / IO 错误 / 版本过高：绝不动用户的库
                        return Err(Box::new(e) as Box<dyn std::error::Error>);
                    }
                }
            };
            log::info!("数据库初始化完成: {}", db_path_str);

            // 资产目录均基于 instance_dir（service 内部仍叫 app_data_dir，语义是"实例数据根"）
            let images_dir = services::image::ImageService::ensure_dir(&instance_dir)
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?;
            log::info!("图片存储目录: {}", images_dir.display());

            let attachments_dir =
                services::attachment::AttachmentService::ensure_dir(&instance_dir)
                    .map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?;
            log::info!("附件存储目录: {}", attachments_dir.display());

            let pdfs_dir = services::pdf::PdfService::ensure_dir(&instance_dir)
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?;
            log::info!("PDF 存储目录: {}", pdfs_dir.display());

            // 绑定 PDFium（仅桌面端）。
            // Windows: 编译时嵌入 EXE，无需外部 DLL。
            // macOS/Linux: 从资源目录加载动态库。
            // 失败仅 log warn —— pdf-extract 主路径仍可工作，
            // 只是失去 PDFium fallback 这条中文 CMap 兜底。
            #[cfg(desktop)]
            {
                #[cfg(target_os = "windows")]
                {
                    match services::pdf::init_pdfium() {
                        Ok(()) => log::info!("PDFium 初始化成功（嵌入 EXE，无需外部 DLL）"),
                        Err(e) => log::warn!(
                            "PDFium 初始化失败（fallback 不可用，仅 pdf-extract 路径可用）: {}",
                            e
                        ),
                    }
                }
                #[cfg(not(target_os = "windows"))]
                {
                    match services::pdf::init_pdfium() {
                        Ok(()) => log::info!("PDFium 绑定成功"),
                        Err(e) => log::warn!(
                            "PDFium 绑定失败（fallback 不可用）: {}",
                            e
                        ),
                    }
                }
            }

            // #9 本地 OCR 引擎路径解析（RapidOCR-json sidecar，桌面端，跨平台）。
            // OCR 引擎作为可选组件按需下载安装，不再随安装包内置；启动时只从组件目录解析。
            #[cfg(desktop)]
            {
                let ocr_exe =
                    services::component::ComponentService::active_ocr_exe(&instance_dir);
                match &ocr_exe {
                    Some(p) => log::info!("[ocr] 本地 OCR 引擎就绪: {}", p.display()),
                    None => log::info!("[ocr] 本地 OCR 引擎未安装（可选组件，可在设置中按需安装）"),
                }
                services::ocr::set_engine_path(ocr_exe);
            }

            let sources_dir = services::source_file::SourceFileService::ensure_dir(&instance_dir)
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?;
            log::info!("源文件存储目录: {}", sources_dir.display());

            // 把当前实例数据目录加进 asset protocol scope（递归）。
            // 静态 tauri.conf.json 里的 `$APPDATA/**` 只覆盖 OS 默认 app_data_dir，
            // 用户改自定义数据目录 / KB_DATA_DIR / 多开 instance-N 后 kb_assets/pdfs/sources
            // 都会落到这条静态 scope 之外，导致 `convertFileSrc()` 出来的 asset URL 被 WebView 拒绝
            // → 图片/视频/PDF/附件全部加载失败。
            // 失败仅 log warn：素材渲染降级，不阻断启动。
            if let Err(e) = app
                .asset_protocol_scope()
                .allow_directory(&instance_dir, true)
            {
                log::warn!(
                    "[asset_scope] 注册数据目录到 asset 协议失败（图片/PDF 可能无法显示）: {} ({})",
                    instance_dir.display(),
                    e
                );
            } else {
                log::info!(
                    "[asset_scope] 已允许 asset 协议读取: {}",
                    instance_dir.display()
                );
            }

            // ─── 启动 in-memory MCP server（kb-core）─────────────
            // tokio::io::duplex 当 transport，KbServer 跑在后台 task，
            // client 端存到 AppState 供 commands::mcp::* 用。
            // 失败不阻断启动 —— 用 Option 包装，commands 拿不到时报"未就绪"
            let (mcp_internal, mcp_internal_db) = setup_internal_mcp(&db_path).map_or_else(
                |e| {
                    log::warn!(
                        "[mcp-internal] 初始化失败，自家 AI 对话页将无法用 MCP 内置工具: {e}"
                    );
                    (None, None)
                },
                |(c, db)| {
                    log::info!("[mcp-internal] in-memory MCP server 就绪（kb-core 12 工具）");
                    (Some(c), Some(db))
                },
            );

            // 注册全局状态
            let state = AppState::new(
                db,
                instance_dir.clone(),
                instance_id,
                mcp_internal,
                mcp_internal_db,
                lock_file,
            );

            // 若由"双击 md 文件"启动，暂存路径到 state，
            // 等前端 mount 完成后通过 take_pending_open_md_path 取走并打开
            // 仅桌面端：移动端无双击文件启动概念
            #[cfg(desktop)]
            if let Some(md_path) = extract_md_paths_from_args(std::env::args().skip(1))
                .into_iter()
                .next()
            {
                log::info!("[launch] 启动参数带入 md: {}", md_path);
                if let Ok(mut guard) = state.pending_open_md_path.lock() {
                    *guard = Some(md_path);
                }
            }

            // 启动文档向量增量索引队列（后台防抖，不阻塞 IPC）
            services::index_queue::init(state.db.clone());

            // SAG 统一文本读取：注入 data_dir（AI / 上下文等外围业务读取外部文档用）
            services::doc_text::DocTextService::init_data_dir(&state.data_dir);

            app.manage(state);

            // 桌面端更新状态：检查 / 下载 / 验签 / 安装全在 Rust，前端只订阅事件显示
            #[cfg(desktop)]
            app.manage(services::updater_download::UpdaterState::default());

            // 修复旧版本同步留下的"同一天两篇日记"（以后由每次 pull 收尾时合并）
            match services::daily_import::DailyImportService::merge_duplicate_dailies(
                &app.state::<AppState>().db,
            ) {
                Ok(n) if n > 0 => log::info!("[startup] 合并同日日记，{} 篇移入回收站", n),
                Ok(_) => {}
                Err(e) => log::warn!("[startup] 合并同日日记失败: {}", e),
            }

            // 外部目录挂载：给已存在的挂载点补放 asset 协议范围
            #[cfg(desktop)]
            commands::mount::allow_mount_asset_scopes(app.handle());

            // Windows：无边框窗口按 Alt 会触发系统菜单模态循环（白屏卡死），
            // 给主窗口挂消息过滤器吞掉 SC_KEYMENU。详见 services::win_msg_guard。
            #[cfg(all(desktop, windows))]
            if let Some(window) = app.get_webview_window("main") {
                services::win_msg_guard::install(&window);
            }

            // 恢复上次贴在桌面的待办便签（不抢焦点）。
            // 开了「应用启动锁」就不自动恢复：便签不走锁屏门禁，启动即恢复等于没解锁就把待办
            // 摆在桌面上。这种情况用户进应用后从托盘 / 待办页手动打开。
            #[cfg(desktop)]
            {
                let state = app.state::<AppState>();
                let locked = services::app_lock::is_set(&state.db).unwrap_or(true);
                if locked {
                    log::info!("[task-widget] 已开启应用启动锁，跳过自动恢复桌面便签");
                } else {
                    services::task_widget::open_all(app.handle(), &state.data_dir, false);
                }
            }

            // 窗口标题区分实例（DEV/PROD × 默认/实例N 四态）
            // 仅桌面端：移动端无窗口标题概念（标题栏由系统/状态栏管理）
            #[cfg(desktop)]
            if let Some(window) = app.get_webview_window("main") {
                let title = match (cfg!(debug_assertions), instance_id) {
                    (true, None) => Some("Pomegranate [DEV]".to_string()),
                    (true, Some(n)) => Some(format!("Pomegranate [DEV 实例 {}]", n)),
                    (false, None) => None,
                    (false, Some(n)) => Some(format!("Pomegranate [实例 {}]", n)),
                };
                if let Some(t) = title {
                    let _ = window.set_title(&t);
                }
            }

            // 默认实例：启动 .md 投递监听，接管其他实例转来的双击打开请求
            // ⚠️ 投递文件刻意走 framework_app_data_dir（不是 data_dir_root）：
            //    其他进程不知道当前用户配的自定义路径，必须用 OS 给的固定位置约定
            // 仅桌面端：移动端没有"多实例"概念也没有"双击 .md 启动"路径
            #[cfg(desktop)]
            if instance_id.is_none() {
                start_md_deliver_watcher(app.handle().clone(), framework_app_data_dir.clone());

                // 随安装包分发的内置插件（如 AI 助研）：仅默认实例自动安装。
                // 放后台线程执行；失败只记日志，不阻断启动。
                // 用户主动卸载后会被 dismissed 标记拦住。
                match app.path().resource_dir() {
                    Ok(resource_dir) => {
                        let plugins_resource_dir = resource_dir.clone();
                        let db = app.state::<AppState>().db.clone();
                        let data_dir = instance_dir.clone();
                        let handle = app.handle().clone();
                        std::thread::Builder::new()
                            .name("bundled-plugins-install".into())
                            .spawn(move || {
                                match services::plugins::PluginService::install_bundled(
                                    &db,
                                    &data_dir,
                                    &plugins_resource_dir,
                                ) {
                                    Ok(installed) if !installed.is_empty() => {
                                        for info in &installed {
                                            log::info!(
                                                "[plugins] 已自动安装内置插件 {} v{}",
                                                info.id,
                                                info.version
                                            );
                                        }
                                        let _ = handle.emit("plugin:auto-installed", &installed);
                                    }
                                    Ok(_) => {}
                                    Err(e) => {
                                        log::warn!("[plugins] 内置插件自动安装失败: {e}")
                                    }
                                }
                            })
                            .map(|_| ())
                            .unwrap_or_else(|e| {
                                log::warn!("[plugins] 无法启动内置插件安装线程: {e}")
                            });
                    }
                    Err(e) => log::warn!("[plugins] 无法解析资源目录，跳过内置插件安装: {e}"),
                }

                // 全局快捷键：仅默认实例注册，避免多开实例互抢系统级热键。
                // 单条注册失败只 log warn，不阻断启动；用户可在设置页改键/禁用
                services::shortcut::ShortcutService::register_all(
                    app.handle(),
                    &app.state::<AppState>().db,
                );
            }

            // 系统托盘（仅桌面端；移动端无托盘概念）
            // 用 if let Err 兜底而非 ?：tray 是辅助功能，失败不该让整个应用启动崩。
            // 历史教训：tray::setup_tray 在 mac 上失败（如 default_window_icon 返回 None）
            // 会让 setup 闭包提前 Err return，主窗永远 visible:false 导致白屏。
            #[cfg(desktop)]
            {
                if let Err(e) = tray::setup_tray(app, instance_id) {
                    log::error!("[tray] 初始化失败（不影响主窗运行）: {}", e);
                } else {
                    log::info!("系统托盘初始化完成");
                }
            }

            // 开机启动时若带 --start-minimized 参数 且 用户在设置里开启了"启动最小化到托盘"，
            // 则隐藏主窗口到托盘
            // 仅桌面端：移动端无 --start-minimized + 无托盘 + 无 window.hide
            #[cfg(desktop)]
            if std::env::args().any(|a| a == "--start-minimized") {
                let start_minimized = app
                    .state::<AppState>()
                    .db
                    .get_config("start_minimized")
                    .ok()
                    .flatten()
                    .as_deref()
                    == Some("1");
                if start_minimized {
                    if let Some(window) = app.get_webview_window("main") {
                        let _ = window.hide();
                        log::info!("[autostart] 启动最小化已启用，主窗口已隐藏到托盘");
                    }
                }
            }

            // Automations 调度器：每 30s 检查到期定时 Agent 任务
            {
                let app_handle_auto = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    services::agent::automations::run_scheduler(app_handle_auto).await;
                });
            }

            // 自动同步调度器：仅默认实例启动，避免多实例并发推送 WebDAV 互相覆盖
            // 仅桌面端：移动端按 T-M014 改"手动同步按钮"，且 sync_v1_scheduler 依赖 rust-s3
            #[cfg(desktop)]
            if instance_id.is_none() {
                let app_handle_sched = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    services::sync_scheduler::run_scheduler(app_handle_sched).await;
                });
                // V1 多端同步调度器：每分钟扫到期 backend 跑双向（pull → push）
                let app_handle_v1 = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    services::sync_v1_scheduler::run_v1_scheduler(app_handle_v1).await;
                });
            }

            // 局域网同步：上次开着的话启动时自动拉起（同 MCP HTTP）。
            // 只在桌面端：手机当主机是临时的，只在「当主机」页面开着时提供服务，
            // 冷启动不该自己开监听端口
            #[cfg(desktop)]
            if instance_id.is_none() {
                let app_handle_lan = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let Some(state) = app_handle_lan.try_state::<AppState>() else {
                        return;
                    };
                    let enabled = state
                        .db
                        .get_config(crate::services::lan_sync::KEY_ENABLED)
                        .ok()
                        .flatten()
                        .as_deref()
                        == Some("1");
                    if !enabled {
                        return;
                    }
                    let merge =
                        crate::services::lan_sync::merge_trigger(app_handle_lan.clone());
                    if let Err(e) = state
                        .lan_sync
                        .start(&state.db, &state.data_dir, Some(merge))
                        .await
                    {
                        log::warn!("[lan-sync] 自动启动失败: {e}");
                    }
                });
            }

            // 回收站自动清理：删除满 N 天（默认 30，回收站页可改）后永久删除
            let app_handle_purge = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                services::trash::run_auto_purge_loop(app_handle_purge).await;
            });

            // 待办定时提醒：每个实例独立（操作各自实例 db）
            let app_handle_reminder = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                services::task_reminder::run_reminder_loop(app_handle_reminder).await;
            });

            // 定时推送调度器（KB 2.0）：每个实例独立
            let app_handle_push = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                services::push::scheduler::run_push_loop(app_handle_push).await;
            });

            // 文件夹自动导入（KB 2.0）：默认关闭，循环内读配置
            // 本工程中已被「外部挂载」替代，暂不启动调度
            // #[cfg(desktop)]
            // {
            //     let app_handle_watch = app.handle().clone();
            //     tauri::async_runtime::spawn(async move {
            //         services::folder_watch::run_folder_watch_loop(app_handle_watch).await;
            //     });
            // }

            // 外部目录挂载：多目录增量轮询
            #[cfg(desktop)]
            {
                let app_handle_mount = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    services::mount::run_mount_watch_loop(app_handle_mount).await;
                });
            }

            // SAG 双轨索引：启动后后台补齐内部笔记 chunk（首次升级 / 历史数据）
            {
                let app_handle_chunks = app.handle().clone();
                tauri::async_runtime::spawn_blocking(move || {
                    if let Some(state) =
                        app_handle_chunks.try_state::<crate::state::AppState>()
                    {
                        if matches!(
                            state.db.has_internal_notes_without_chunks(),
                            Ok(true)
                        ) {
                            log::info!("[indexer] 检测到内部笔记缺少 chunk，开始后台重建");
                            let emit_app = app_handle_chunks.clone();
                            match crate::services::doc_indexer::DocIndexService::rebuild_internal_missing(
                                &state.db,
                                |current, total| {
                                    // 节流：每 50 篇或最后一篇上报一次进度
                                    if current == total || current % 50 == 0 {
                                        let _ = emit_app.emit(
                                            "fs:progress",
                                            serde_json::json!({
                                                "root": null,
                                                "current": current,
                                                "total": total,
                                                "file": "internal-notes",
                                            }),
                                        );
                                    }
                                },
                            ) {
                                Ok(n) => {
                                    log::info!("[indexer] 内部笔记 chunk 后台重建完成: {}", n)
                                }
                                Err(e) => {
                                    log::warn!("[indexer] 内部笔记 chunk 后台重建失败: {}", e)
                                }
                            }
                        }
                    }
                });
            }

            // SAG 双轨索引 M1：启动后台对账外部挂载根（documents / chunks / FTS 补齐）
            {
                let app_handle_mount_index = app.handle().clone();
                tauri::async_runtime::spawn_blocking(move || {
                    let Some(state) =
                        app_handle_mount_index.try_state::<crate::state::AppState>()
                    else {
                        return;
                    };
                    let Ok(mounts) = state.db.list_external_mounts() else {
                        return;
                    };
                    for mount in mounts {
                        if !mount.index_enabled || !mount.available {
                            continue;
                        }
                        match crate::services::mount::MountService::reconcile_mount_index(
                            &state.db,
                            &state.data_dir,
                            &mount,
                        ) {
                            Ok((indexed, failed)) => log::info!(
                                "[indexer] 挂载根 {} 启动对账完成: indexed={} failed={}",
                                mount.name,
                                indexed,
                                failed
                            ),
                            Err(e) => log::warn!(
                                "[indexer] 挂载根 {} 启动对账失败: {}",
                                mount.name,
                                e
                            ),
                        }
                    }
                });
            }

            // setup 末尾再 show + set_focus 抢焦点：
            // - 主窗已在 setup 第一步 show 过，这里 show 是幂等的
            // - 真正作用是 set_focus：迁移 splash 关闭后 / 多窗口创建后把焦点拉回主窗
            // - autostart --start-minimized 模式下用户已选择隐藏到托盘，跳过此步
            // 仅桌面端：移动端 WebviewWindow 不提供 show/set_focus 方法
            #[cfg(desktop)]
            {
                let did_start_minimized = std::env::args().any(|a| a == "--start-minimized")
                    && app
                        .state::<AppState>()
                        .db
                        .get_config("start_minimized")
                        .ok()
                        .flatten()
                        .as_deref()
                        == Some("1");
                if !did_start_minimized {
                    if let Some(window) = app.get_webview_window("main") {
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
                    // 首次显示后补记一次所在屏：这个显示器组合没有历史记录时，这就是第一条
                    crate::window_memory::capture_now(app.handle(), "启动显示后");
                }
            }

            Ok(())
        })
        // ─── Command 注册 ───────────────────────────
        .invoke_handler(tauri::generate_handler![
            // MCP 内置 server（kb-core 12 工具）
            commands::mcp::mcp_internal_list_tools,
            commands::mcp::mcp_internal_call_tool,
            commands::mcp::mcp_runtime_info,
            commands::mcp::mcp_get_ai_writable,
            commands::mcp::mcp_set_ai_writable,
            commands::mcp::mcp_get_claude_md_template,
            commands::mcp::mcp_list_servers,
            commands::mcp::mcp_create_server,
            commands::mcp::mcp_update_server,
            commands::mcp::mcp_delete_server,
            commands::mcp::mcp_set_server_enabled,
            // 外部 MCP server 子进程仅桌面端
            #[cfg(desktop)]
            commands::mcp::mcp_external_list_tools,
            #[cfg(desktop)]
            commands::mcp::mcp_external_call_tool,
            commands::mcp::mcp_install_to_client,
            commands::mcp::mcp_uninstall_from_client,
            commands::mcp::mcp_check_install_status,
            commands::mcp::mcp_claude_code_cli_info,
            commands::mcp::mcp_get_setup_doc,
            // MCP 工具目录 / 工具白名单 / 插件模板 scaffold 与一键安装
            commands::mcp::mcp_list_all_tools,
            commands::mcp::mcp_get_tool_whitelist,
            commands::mcp::mcp_set_tool_whitelist,
            commands::mcp::plugin_install_from_manifest,
            commands::mcp::plugin_install_from_file,
            commands::mcp::plugin_scaffold,
            // MCP HTTP 服务（桌面端）
            #[cfg(desktop)]
            commands::mcp::get_mcp_http_config,
            #[cfg(desktop)]
            commands::mcp::get_mcp_http_status,
            #[cfg(desktop)]
            commands::mcp::regenerate_mcp_http_token,
            #[cfg(desktop)]
            commands::mcp::start_mcp_http,
            #[cfg(desktop)]
            commands::mcp::stop_mcp_http,
            // 系统模块
            commands::system::greet,
            commands::system::get_system_info,
            commands::system::get_dashboard_stats,
            commands::system::get_writing_trend,
            commands::system::list_notes_written_on,
            commands::system::get_multi_instance_enabled,
            commands::system::set_multi_instance_enabled,
            commands::system::write_text_file,
            commands::system::read_text_file,
            commands::system::write_binary_file,
            commands::system::path_exists,
            commands::system::resolve_asset_absolute_path,
            commands::system::resolve_content_asset_rel,
            commands::system::copy_theme_bg,
            commands::system::clear_theme_bg,
            commands::system::get_git_info,
            // 诊断（日志目录 / 诊断包 / 数据库文本体检）
            commands::diagnostics::export_diagnostics,
            commands::diagnostics::get_diagnostics_summary,
            commands::diagnostics::get_log_dir,
            commands::diagnostics::check_db_text_health,
            // 配置模块
            commands::config::get_all_config,
            commands::config::get_config,
            commands::config::get_configs,
            commands::config::set_config,
            commands::config::set_configs,
            commands::config::delete_config,
            // 互联网渠道（Agent-Reach 零依赖原生版）
            commands::web_reach::web_reach_list_channels,
            commands::web_reach::web_reach_probe,
            // 问题反馈（Gitee OpenAPI 代理）
            commands::feedback::feedback_get_channels,
            commands::feedback::feedback_get_dingtalk_config,
            commands::feedback::feedback_save_dingtalk,
            commands::feedback::feedback_clear_dingtalk,
            commands::feedback::feedback_submit_dingtalk,
            // Claude Code Agent Runner
            commands::claude_agent::claude_agent_check_cli,
            commands::claude_agent::start_claude_agent_session,
            commands::claude_agent::stop_claude_agent_session,
            commands::claude_agent::list_claude_agent_sessions,
            commands::claude_agent::get_claude_agent_session,
            commands::claude_agent::list_claude_agent_events,
            // 安装包类型自动识别（插件 / 扩展包）
            commands::package::detect_package_kind,
            // 插件系统 MVP（元数据管理 + 权限授权 + 设置存储；暂不执行第三方 JS）
            commands::plugins::list_plugins,
            commands::plugins::scan_plugins,
            commands::plugins::install_plugin_from_dir,
            commands::plugins::inspect_plugin_zip,
            commands::plugins::install_plugin_from_zip,
            commands::plugins::enable_plugin,
            commands::plugins::disable_plugin,
            commands::plugins::uninstall_plugin,
            commands::plugins::list_plugin_versions,
            commands::plugins::rollback_plugin,
            commands::plugins::restore_quarantined_plugin,
            commands::plugins::list_plugin_quarantine,
            commands::plugins::get_plugin_activation_state,
            commands::plugins::get_plugin_manifest,
            commands::plugins::grant_plugin_permissions,
            commands::plugins::revoke_plugin_permissions,
            commands::plugins::get_plugin_settings,
            commands::plugins::set_plugin_settings,
            commands::plugins::read_plugin_asset,
            // 插件运行时（AppAPI 1.0.0 — 令牌生命周期）
            commands::plugin_runtime::plugin_acquire_token,
            commands::plugin_runtime::plugin_revoke_token,
            // 插件 proxy（AppAPI 1.0.0 — 受控 IPC）
            commands::plugin_proxy::plugin_proxy_notes_list,
            commands::plugin_proxy::plugin_proxy_notes_get,
            commands::plugin_proxy::plugin_proxy_notes_search,
            commands::plugin_proxy::plugin_proxy_notes_create,
            commands::plugin_proxy::plugin_proxy_notes_update,
            commands::plugin_proxy::plugin_proxy_notes_delete,
            commands::plugin_proxy::plugin_proxy_settings_get,
            commands::plugin_proxy::plugin_proxy_settings_set,
            commands::plugin_proxy::plugin_proxy_settings_get_all,
            // 插件审计日志（T25）
            commands::plugin_proxy::plugin_audit_log_list,
            // 插件 proxy — AI
            commands::plugin_proxy::plugin_proxy_ai_chat,
            commands::plugin_proxy::plugin_proxy_ai_chat_sync,
            commands::plugin_proxy::plugin_proxy_ai_models,
            commands::plugin_proxy::plugin_proxy_ai_cancel,
            // 插件 proxy — 受控网络（network:request）
            commands::plugin_proxy::plugin_proxy_http_request,
            // 插件 proxy — 待办（阶段 2）
            commands::plugin_proxy::plugin_proxy_tasks_list,
            commands::plugin_proxy::plugin_proxy_tasks_get,
            commands::plugin_proxy::plugin_proxy_tasks_create,
            commands::plugin_proxy::plugin_proxy_tasks_update,
            commands::plugin_proxy::plugin_proxy_tasks_complete,
            commands::plugin_proxy::plugin_proxy_tasks_delete,
            // 功能扩展包（Engine Pack）
            commands::extension::extension_list,
            commands::extension::extension_inspect_zip,
            commands::extension::extension_install_zip,
            commands::extension::extension_enable,
            commands::extension::extension_disable,
            commands::extension::extension_uninstall,
            commands::extension::extension_verify,
            commands::extension::extension_read_text_asset,
            commands::extension::extension_ppt_catalog,
            commands::extension::extension_ppt_layout_preview,
            commands::extension::extension_list_versions,
            commands::extension::extension_rollback,
            // 用户 PPT 模板导入
            commands::ppt_template::ppt_template_inspect,
            commands::ppt_template::ppt_template_install,
            commands::ppt_template::ppt_template_list,
            commands::ppt_template::ppt_template_catalog,
            commands::ppt_template::ppt_template_preview,
            commands::ppt_template::ppt_template_rename,
            commands::ppt_template::ppt_template_set_enabled,
            commands::ppt_template::ppt_template_delete,
            commands::ppt_template::ppt_template_verify,
            commands::ppt_template::ppt_template_export,
            commands::ppt_template::ppt_template_reconcile,
            commands::ppt_template::ppt_template_create_from_pptx,
            commands::ppt_template::ppt_template_cancel_create,
            // PPTX 引擎 Spike（WebView 内 GenOffice 引擎）
            commands::pptx_spike::pptx_spike_read,
            commands::pptx_spike::pptx_spike_write,
            commands::pptx_spike::pptx_spike_display_name,
            commands::pptx_spike::office_file_size,
            commands::pptx_spike::office_file_stat,
            commands::pptx_spike::office_find_renamed,
            commands::pptx_spike::office_xlsx_preview,
            commands::pptx_spike::office_pdf_preview,
            commands::pptx_spike::office_pdf_page_count,
            commands::pptx_spike::office_pdf_render_pages,
            commands::pptx_spike::office_xlsx_set_cell,
            commands::pptx_spike::office_export_write,
            commands::edit_log::edit_log_record,
            commands::edit_log::edit_log_list,
            commands::edit_log::edit_log_clear,
            // PPT 扩展作业
            commands::ppt_extension::ppt_extension_status,
            commands::ppt_extension::ppt_extension_suggest_meta,
            commands::ppt_extension::ppt_extension_extract_local_file,
            commands::ppt_extension::ppt_extension_create_job,
            commands::ppt_extension::ppt_extension_start_job,
            commands::ppt_extension::ppt_extension_render_draft,
            commands::ppt_extension::ppt_extension_render_ai_draft,
            commands::ppt_extension::ppt_extension_regenerate_ai_page,
            commands::ppt_extension::ppt_extension_job_options,
            commands::ppt_extension::ppt_extension_source_file,
            commands::ppt_extension::ppt_extension_job_warnings,
            commands::ppt_extension::ppt_extension_image_preview,
            commands::ppt_extension::ppt_extension_import_images,
            commands::ppt_extension::ppt_extension_extract_docx_images,
            commands::ppt_extension::ppt_extension_list_images,
            commands::ppt_extension::ppt_extension_remove_image,
            commands::ppt_extension::ppt_extension_assign_image,
            commands::ppt_extension::ppt_extension_set_slide_images,
            commands::ppt_extension::ppt_extension_update_image_caption,
            commands::ppt_extension::ppt_extension_analyze_images,
            commands::ppt_extension::ppt_extension_generate_image,
            commands::ppt_extension::ppt_extension_search_images,
            commands::ppt_extension::ppt_extension_import_search_image,
            commands::ppt_extension::ppt_extension_auto_assign_images,
            commands::ppt_extension::ppt_extension_clear_draft,
            commands::ppt_extension::ppt_extension_page_selection,
            commands::ppt_extension::ppt_extension_page_candidates,
            commands::ppt_extension::ppt_extension_select_page_candidate,
            commands::ppt_extension::ppt_extension_preview_candidates,
            commands::ppt_extension::ppt_extension_select_preview_candidate,
            commands::ppt_extension::ppt_extension_rerender_draft,
            commands::ppt_extension::ppt_extension_export_draft,
            commands::ppt_extension::ppt_extension_draft_status,
            commands::ppt_extension::ppt_extension_list_draft_pages,
            commands::ppt_extension::ppt_extension_read_draft_page,
            commands::ppt_extension::ppt_extension_cancel_job,
            commands::ppt_extension::ppt_extension_pause_job,
            commands::ppt_extension::ppt_extension_resume_job,
            commands::ppt_extension::ppt_extension_job_paused,
            commands::ppt_extension::ppt_extension_recover_job,
            commands::ppt_extension::ppt_extension_get_job,
            commands::ppt_extension::ppt_extension_list_jobs,
            commands::ppt_extension::ppt_extension_cleanup_jobs,
            commands::ppt_extension::ppt_extension_cancel_planning,
            commands::ppt_extension::ppt_extension_pause_planning,
            commands::ppt_extension::ppt_extension_resume_planning,
            commands::ppt_extension::ppt_extension_planning_paused,
            commands::ppt_extension::ppt_extension_job_sources,
            commands::ppt_extension::ppt_extension_remove_job_source,
            commands::ppt_extension::ppt_extension_read_step_logs,
            commands::ppt_extension::ppt_extension_read_understanding,
            commands::ppt_extension::ppt_extension_understanding_file,
            commands::ppt_extension::ppt_extension_manual_source_file,
            commands::ppt_extension::ppt_extension_source_item_file,
            commands::ppt_extension::ppt_extension_delete_manual_source,
            commands::ppt_extension::ppt_extension_build_understanding,
            commands::ppt_extension::ppt_extension_append_job_sources,
            commands::ppt_extension::ppt_extension_patch_plan_slide,
            commands::ppt_extension::ppt_extension_get_plan,
            commands::ppt_extension::ppt_extension_update_plan,
            commands::ppt_extension::ppt_extension_validate_plan,
            commands::ppt_extension::ppt_extension_regenerate_plan,
            commands::ppt_extension::ppt_extension_update_job_options,
            commands::ppt_extension::ppt_extension_retry_job,
            commands::ppt_extension::ppt_extension_delete_job,
            commands::ppt_extension::ppt_extension_export_diagnostics,
            commands::ppt_web::ppt_web_prepare,
            commands::ppt_web::ppt_web_meta,
            commands::ppt_web::ppt_web_read_asset,
            commands::ppt_web::ppt_web_synthesize_audio,
            commands::ppt_web::ppt_web_cancel_audio,
            commands::ppt_web::ppt_web_pause_audio,
            commands::ppt_web::ppt_web_resume_audio,
            commands::ppt_web::ppt_web_tts_voices,
            commands::ppt_web::ppt_web_set_tts_config,
            commands::ppt_web::ppt_web_export_video,
            commands::ppt_web::ppt_web_cancel_video,
            // 助研模块
            commands::research::research_list_projects,
            commands::research::research_create_project,
            commands::research::research_update_project,
            commands::research::research_delete_project,
            commands::research::research_list_literature,
            commands::research::research_create_literature,
            commands::research::research_update_literature,
            commands::research::research_delete_literature,
            commands::research::research_list_outputs,
            commands::research::research_create_output,
            commands::research::research_update_output,
            commands::research::research_delete_output,
            commands::research::research_export_output_to_note,
            commands::research::research_ai_generate,
            // 助研：学术文献检索与题录导入
            commands::research_search::research_reference_sources,
            commands::research_search::research_search_reference,
            commands::research_search::research_build_scholar_url,
            commands::research_search::research_add_literature_from_reference,
            commands::research_search::research_import_citation_text,
            commands::research_search::research_import_citation_file,
            // 文档模块
            commands::notes::create_note,
            commands::notes::update_note,
            commands::notes::delete_note,
            commands::notes::get_note,
            commands::notes::list_notes,
            commands::notes::toggle_pin,
            commands::notes::move_note_to_folder,
            commands::notes::reorder_notes,
            commands::notes::move_notes_batch,
            commands::notes::trash_notes_batch,
            commands::notes::add_tags_to_notes_batch,
            commands::notes::set_note_hidden,
            commands::notes::list_hidden_notes,
            commands::notes::list_hidden_folder_ids,
            commands::notes::list_hidden_folder_counts,
            // AI 引用配图 / 拖拽排序完整 id 列表 / 临时编辑文档
            commands::notes::get_notes_images,
            // 卡片视图 / 移动端预览按需取正文；列表存在性（LLM / 框图）轻量查询
            commands::notes::get_notes_contents,
            commands::notes::get_notes_previews,
            commands::notes::get_notes_presence,
            commands::notes::list_note_ids_for_reorder,
            // 隐藏文档 PIN（UX 门禁，非真加密）
            commands::hidden_pin::is_hidden_pin_set,
            commands::hidden_pin::set_hidden_pin,
            commands::hidden_pin::verify_hidden_pin,
            commands::hidden_pin::clear_hidden_pin,
            commands::hidden_pin::get_hidden_pin_hint,
            // T-014 网页剪藏
            commands::notes::clip_url_to_note,
            commands::notes::clip_url_to_html,
            // 多窗口 pop-out（文档对照 / 双显示器分屏）
            #[cfg(desktop)]
            commands::notes::open_note_in_new_window,
            #[cfg(desktop)]
            commands::notes::open_mindmap_in_new_window,
            // T-007 文档加密 / Vault
            commands::vault::vault_status,
            commands::vault::vault_setup,
            commands::vault::vault_unlock,
            commands::vault::vault_lock,
            commands::vault::encrypt_note,
            commands::vault::decrypt_note,
            commands::vault::disable_note_encrypt,
            commands::vault::encrypt_folder,
            commands::vault::decrypt_folder,
            // T-013 自定义数据目录
            commands::data_dir::get_data_dir_info,
            commands::data_dir::get_db_file_info,
            commands::data_dir::inspect_db_file,
            commands::data_dir::set_pending_db_file,
            commands::data_dir::clear_pending_db_file,
            commands::data_dir::inspect_data_dir,
            commands::data_dir::set_pending_data_dir,
            commands::data_dir::clear_pending_data_dir,
            commands::data_dir::set_pending_data_dir_with_migration,
            commands::data_dir::cancel_pending_migration,
            commands::data_dir::get_migration_marker,
            commands::data_dir::get_db_recovery_notice,
            commands::data_dir::clear_db_recovery_notice,
            commands::data_dir::get_first_run_data_hint,
            commands::data_dir::dismiss_first_run_data_hint,
            commands::data_dir::retry_pending_migration,
            // T-024 同步 V1（多端真同步 + 多 backend）
            commands::sync_v1::sync_v1_list_backends,
            commands::sync_v1::sync_v1_get_scope,
            commands::sync_v1::sync_v1_set_scope,
            commands::sync_v1::sync_v1_get_backend,
            commands::sync_v1::sync_v1_create_backend,
            commands::sync_v1::sync_v1_update_backend,
            commands::sync_v1::sync_v1_delete_backend,
            commands::sync_v1::sync_v1_test_connection,
            commands::sync_v1::sync_v1_remote_data_hint,
            commands::sync_v1::sync_v1_read_remote_manifest,
            commands::sync_v1::sync_v1_push,
            commands::sync_v1::sync_v1_pull,
            commands::sync_v1::sync_v1_trigger_background_sync,
            commands::sync_v1::sync_v1_get_local_manifest,
            commands::sync_v1::sync_v1_rebuild_attachment_index,
            commands::sync_v1::sync_v1_gc_attachments,
            commands::sync_v1::sync_v1_list_conflicts,
            commands::sync_v1::sync_v1_resolve_conflict,
            // 局域网同步（主机端）
            commands::lan_sync::lan_sync_status,
            commands::lan_sync::lan_sync_enable,
            commands::lan_sync::lan_sync_disable,
            commands::lan_sync::lan_sync_pairing_payload,
            commands::lan_sync::lan_sync_reset_pairing,
            commands::lan_sync::lan_sync_set_interface,
            // 文件夹模块
            commands::folders::create_folder,
            commands::folders::rename_folder,
            commands::folders::delete_folder,
            commands::folders::list_folders,
            commands::folders::move_folder,
            commands::folders::reorder_folders,
            commands::folders::ensure_folder_path,
            commands::folders::folder_subtree_stats,
            commands::folders::delete_folder_cascade,
            commands::folders::list_empty_folders,
            commands::folders::cleanup_empty_folders,
            commands::folders::sort_child_folders,
            commands::folders::set_folder_color,
            // 搜索模块
            commands::search::search_notes,
            // 回收站模块
            commands::trash::soft_delete_note,
            commands::trash::restore_note,
            commands::trash::permanent_delete_note,
            commands::trash::list_trash,
            commands::trash::empty_trash,
            commands::trash::restore_notes_batch,
            commands::trash::permanent_delete_notes_batch,
            commands::trash::get_trash_auto_purge,
            commands::trash::set_trash_auto_purge,
            // 每日笔记模块
            commands::daily::list_all_dailies,
            commands::daily::get_daily,
            commands::daily::get_or_create_daily,
            commands::daily::list_daily_dates,
            commands::daily::get_daily_neighbors,
            commands::daily::append_quick_capture,
            commands::daily::scan_daily_convert,
            commands::daily::apply_daily_convert,
            // 标签模块
            commands::tags::create_tag,
            commands::tags::set_tag_parent,
            commands::tags::reorder_tags,
            commands::tags::list_tags,
            commands::tags::rename_tag,
            commands::tags::set_tag_color,
            commands::tags::delete_tag,
            commands::tags::add_tag_to_note,
            commands::tags::remove_tag_from_note,
            commands::tags::get_note_tags,
            commands::tags::list_notes_by_tag,
            // 链接模块
            commands::links::sync_note_links,
            commands::links::get_backlinks,
            commands::links::search_link_targets,
            commands::links::find_note_id_by_title_loose,
            commands::links::get_graph_data,
            commands::links::get_backlink_counts,
            commands::links::get_note_link_summary,
            commands::links::rebuild_note_links,
            // LLM 文档图谱（P1）
            commands::llm_graph::extract_note_llm_graph,
            commands::llm_graph::extract_folder_llm_graph,
            commands::llm_graph::get_llm_graph_data,
            commands::llm_graph::get_llm_entity_notes,
            commands::llm_graph::get_llm_extraction_status,
            commands::llm_graph::get_llm_extraction_statuses,
            commands::llm_graph::get_llm_graph_extract_config,
            commands::llm_graph::set_llm_graph_extract_config,
            commands::llm_graph::get_llm_graph_scope_status,
            commands::llm_graph::delete_note_llm_graph,
            // Archify 文档适用性分析
            commands::archify_analysis::analyze_notes_archify,
            commands::archify_analysis::get_archify_analysis_statuses,
            commands::archify_analysis::generate_archify_diagram,
            // Archify 独立保存的框图（不写入原文档正文）
            commands::archify_diagram::list_archify_diagrams,
            commands::archify_diagram::get_archify_diagram_draft,
            commands::archify_diagram::save_archify_diagram_draft,
            commands::archify_diagram::save_archify_diagram,
            commands::archify_diagram::promote_archify_diagram,
            commands::archify_diagram::rename_archify_diagram,
            commands::archify_diagram::delete_archify_diagram,
            commands::archify_diagram::count_saved_archify_diagrams,
            // AI Provider 注册表
            commands::ai_provider::list_ai_providers,
            commands::ai_provider::get_active_provider,
            commands::ai_provider::get_provider_capabilities,
            commands::ai_provider::get_ai_metrics,
            commands::ai_provider::switch_ai_provider,
            commands::ai_provider::init_default_provider,
            // AI 模块
            commands::ai::list_ai_models,
            commands::ai::create_ai_model,
            commands::ai::update_ai_model,
            commands::ai::delete_ai_model,
            commands::ai::set_default_ai_model,
            commands::ai::test_ai_model,
            commands::ai::test_saved_ai_model,
            commands::ai::get_ai_model_api_key,
            commands::ai::list_ai_provider_presets,
            commands::ai::verify_ai_model_endpoint,
            commands::ai::parse_ai_profile_text,
            commands::ai::ai_model_to_ai_profile,
            commands::ai::fix_legacy_ai_model,
            commands::ai::list_ai_conversations,
            commands::ai::create_ai_conversation,
            commands::ai::delete_ai_conversation,
            commands::ai::delete_ai_conversations_before,
            commands::ai::rename_ai_conversation,
            commands::ai::pin_ai_conversation,
            commands::ai::clone_ai_conversation,
            commands::ai::fork_ai_conversation,
            commands::ai::update_ai_conversation_model,
            commands::ai::update_ai_conversation_agent_settings,
            commands::ai::set_ai_conversation_plan_mode,
            commands::ai::respond_ai_approval,
            commands::ai::steer_ai_message,
            commands::ai::compact_ai_conversation,
            // Automations（定时 Agent 任务）
            commands::automations::list_ai_automations,
            commands::automations::create_ai_automation,
            commands::automations::update_ai_automation,
            commands::automations::delete_ai_automation,
            commands::automations::set_ai_automation_enabled,
            commands::automations::run_ai_automation_now,
            // App Control Surface（只读白名单）
            commands::control::agent_control_list_commands,
            commands::control::agent_control_invoke,
            commands::ai::list_ai_messages,
            commands::ai::send_ai_message,
            commands::ai::cancel_ai_generation,
            commands::ai::ai_write_assist,
            commands::ai::ai_suggest_prompt,
            commands::ai::cancel_ai_write_assist,
            commands::ai::ai_plan_today,
            commands::ai::ai_extract_task_from_text,
            commands::ai::ai_recognize_task,
            commands::ai::ai_resolve_import,
            commands::ai::ai_plan_from_goal,
            // Excel 解析仅桌面端（calamine 移动端编译失败，T-M013 后再决策）
            #[cfg(desktop)]
            commands::ai::ai_plan_from_excel,
            #[cfg(desktop)]
            commands::ai::ai_parse_excel,
            commands::ai::ai_parse_attachment,
            commands::ai::undo_task_batch,
            commands::ai::ai_draft_note,
            commands::ai::set_ai_conversation_attached_notes,
            commands::ai::set_ai_conversation_scope_folder,
            commands::ai::set_ai_conversation_preset,
            commands::ai::delete_ai_messages_from,
            commands::ai::archive_ai_conversation_to_note,
            commands::ai::get_ai_conversation_markdown,
            commands::ai::get_or_create_companion_conversation,
            // 向量 RAG：embedding 配置
            commands::embedding::get_embedding_config,
            commands::embedding::test_embedding,
            commands::embedding::save_embedding_config,
            commands::embedding::reindex_notes,
            // 提示词库模块
            commands::prompt::list_prompts,
            commands::prompt::get_prompt,
            commands::prompt::create_prompt,
            commands::prompt::update_prompt,
            commands::prompt::delete_prompt,
            commands::prompt::set_prompt_enabled,
            commands::prompt::list_prompt_groups,
            commands::prompt::create_prompt_group,
            commands::prompt::update_prompt_group,
            commands::prompt::delete_prompt_group,
            commands::prompt::reorder_prompt_groups,
            commands::prompt::reorder_prompts,
            // 导入模块
            commands::import::scan_markdown_folder,
            commands::import::import_selected_files,
            commands::import::open_markdown_file,
            commands::import::read_markdown_file_preview,
            commands::import::take_pending_open_md_path,
            // 外部目录挂载模块
            commands::mount::mount_add,
            commands::mount::mount_update,
            commands::mount::mount_list,
            commands::mount::mount_list_subdirs,
            commands::mount::mount_list_subdirs_at,
            commands::mount::mount_remove,
            commands::mount::mount_scan,
            commands::mount::mount_find_duplicates,
            commands::mount::mount_resolve_sources,
            commands::mount::mount_list_entries,
            commands::mount::mount_open_file,
            commands::mount::mount_save_file,
            commands::mount::mount_note_status,
            commands::mount::mount_reextract,
            commands::mount::mount_refresh_path,
            // SAG 双轨文档索引内核
            commands::fs::fs_watch_start,
            commands::fs::fs_watch_stop,
            commands::fs::fs_scan_root,
            commands::fs::fs_get_document,
            commands::fs::fs_list_documents,
            commands::fs::fs_search_chunks,
            commands::fs::fs_import_external,
            commands::fs::fs_rebuild_internal_chunks,
            // 可选组件（OCR / PPT 扩展 / 3D 查看器 / 白板字体 / 助研插件）
            #[cfg(desktop)]
            commands::component::component_list,
            #[cfg(desktop)]
            commands::component::component_check_updates,
            #[cfg(desktop)]
            commands::component::component_install,
            #[cfg(desktop)]
            commands::component::component_uninstall,
            #[cfg(desktop)]
            commands::component::component_viewer3d_dir,
            #[cfg(desktop)]
            commands::component::component_whiteboard_fonts_dir,
            // 导出模块
            commands::export::export_notes,
            commands::export::export_notes_zip,
            commands::export::export_single_note,
            commands::export::export_folder_merged,
            // T-020 导出 Word / HTML
            // Word 导出仅桌面端（docx_rs 移动端编译失败）
            #[cfg(desktop)]
            commands::export::export_single_note_to_word,
            commands::export::export_single_note_to_html,
            commands::export::export_single_note_to_epub,
            // R-005 / R-005b 打印：HTML 字符串 → 前端 hidden iframe → 系统打印对话框
            commands::export::render_note_html_for_pdf,
            commands::export::inline_note_html_assets,
            commands::export::resolve_asset_data_urls,
            commands::export::export_png_to_file,
            // R-005b 专用打印窗口（隔离 window.print 的渲染进程阻塞）
            commands::print::open_print_window,
            commands::print::print_page_html,
            commands::print::print_page_done,
            // 文档批量操作
            commands::notes::trash_all_notes,
            // 图片模块
            commands::image::save_note_image,
            commands::image::save_note_image_from_path,
            commands::image::download_image_to_assets,
            commands::image::delete_note_images,
            commands::image::get_images_dir,
            commands::image::get_image_blob,
            commands::image::copy_image_to_clipboard,
            // 孤儿素材统一清理（替代旧的 scan_orphan_images / clean_orphan_images）
            commands::orphan::scan_orphan_assets,
            commands::orphan::clean_orphan_assets,
            // 视频模块
            commands::videos::save_video,
            commands::videos::save_video_from_path,
            commands::videos::delete_note_videos,
            commands::videos::get_videos_dir,
            commands::videos::probe_video,
            commands::videos::transcode_video,
            // 附件模块（PDF/Office/ZIP/音视频等通用文件）
            commands::attachment::save_note_attachment,
            commands::attachment::save_note_attachment_from_path,
            commands::attachment::delete_note_attachments,
            commands::attachment::get_attachments_dir,
            commands::attachment::preview_text_attachment,
            #[cfg(desktop)]
            commands::attachment::preview_excel_attachment,
            // 模板模块
            commands::template::list_templates,
            commands::template::get_template,
            commands::template::create_template,
            commands::template::update_template,
            commands::template::delete_template,
            commands::template::create_note_from_template,
            commands::template::render_template_content,
            // PDF 模块
            commands::pdf::import_pdfs,
            commands::pdf::get_pdf_absolute_path,
            // EPUB 模块
            commands::epub::import_epubs,
            // 通用源文件 / Word 模块
            commands::source_file::get_converter_status,
            commands::source_file::diagnose_doc_converter,
            commands::source_file::convert_doc_to_docx_base64,
            commands::source_file::attach_source_file,
            commands::source_file::get_source_file_absolute_path,
            commands::source_file::read_file_as_base64,
            // 外部 .md 写回（保存即同步原文件）
            commands::source_writeback::write_back_source_md,
            commands::source_writeback::clear_source_md_link,
            // 同步模块（V1/V2：本地 ZIP + WebDAV 全量快照）
            commands::sync::sync_export_to_file,
            commands::sync::sync_import_from_file,
            commands::sync::sync_webdav_test,
            commands::sync::sync_webdav_push,
            commands::sync::sync_webdav_pull,
            commands::sync::sync_webdav_preview,
            commands::sync::sync_webdav_list_snapshots,
            commands::sync::sync_save_webdav_password,
            commands::sync::sync_has_webdav_password,
            commands::sync::sync_get_webdav_password,
            commands::sync::sync_delete_webdav_password,
            commands::sync::sync_list_history,
            commands::sync::sync_scheduler_reload,
            // T-S050 备份密码（端到端加密快照）
            commands::sync::sync_save_backup_password,
            commands::sync::sync_has_backup_password,
            commands::sync::sync_get_backup_password,
            commands::sync::sync_delete_backup_password,
            // 闪卡 + FSRS 复习
            commands::cards::create_card,
            commands::cards::list_cards,
            commands::cards::get_card,
            commands::cards::list_due_cards,
            commands::cards::update_card_content,
            commands::cards::delete_card,
            commands::cards::review_card,
            commands::cards::get_card_stats,
            commands::cards::list_card_review_logs,
            // 待办模块
            commands::tasks::list_tasks,
            commands::tasks::get_task,
            commands::tasks::list_subtasks,
            commands::tasks::create_task,
            commands::tasks::update_task,
            commands::tasks::toggle_task_status,
            commands::tasks::delete_task,
            commands::tasks::delete_tasks_batch,
            commands::tasks::restore_deleted_tasks,
            commands::tasks::abandon_task,
            commands::tasks::restore_abandoned_task,
            commands::tasks::set_task_kanban_stage,
            commands::tasks::complete_tasks_batch,
            commands::tasks::add_task_link,
            commands::tasks::remove_task_link,
            commands::tasks::get_task_stats,
            commands::tasks::snooze_task_reminder,
            commands::tasks::complete_task_occurrence,
            commands::tasks::search_tasks,
            // 笔记任务：汇总笔记里的 - [ ]，勾选写回
            commands::note_tasks::list_note_tasks,
            commands::note_tasks::list_note_tasks_for_note,
            commands::note_tasks::list_daily_note_tasks,
            commands::note_tasks::list_daily_note_tasks_range,
            commands::note_tasks::toggle_note_task,
            commands::note_tasks::append_note_task,
            // 待办桌面便签（仅桌面端）
            #[cfg(desktop)]
            commands::task_widget::task_widget_list,
            #[cfg(desktop)]
            commands::task_widget::task_widget_get,
            #[cfg(desktop)]
            commands::task_widget::task_widget_create,
            #[cfg(desktop)]
            commands::task_widget::task_widget_update,
            #[cfg(desktop)]
            commands::task_widget::task_widget_save_bounds,
            #[cfg(desktop)]
            commands::task_widget::task_widget_close,
            #[cfg(desktop)]
            commands::task_widget::task_widget_toggle_all,
            #[cfg(desktop)]
            commands::task_widget::task_widget_open_main,
            #[cfg(desktop)]
            commands::task_widget::task_widget_set_dock_busy,
            #[cfg(desktop)]
            commands::task_widget::task_widget_auto_size,
            #[cfg(desktop)]
            commands::task_widget::task_widget_full_height,
            // 全局快捷键（仅桌面端；移动端无此概念）
            #[cfg(desktop)]
            commands::shortcut::list_shortcut_bindings,
            #[cfg(desktop)]
            commands::shortcut::set_shortcut_binding,
            #[cfg(desktop)]
            commands::shortcut::reset_shortcut_binding,
            #[cfg(desktop)]
            commands::shortcut::disable_shortcut_binding,
            // 语音识别（ASR）
            commands::asr::asr_get_config,
            commands::asr::asr_save_config,
            commands::asr::asr_test_connection,
            commands::asr::asr_transcribe_audio,
            commands::asr::asr_correct_text,
            commands::asr::asr_list_vocabulary,
            commands::asr::asr_add_vocabulary,
            commands::asr::asr_remove_vocabulary,
            commands::asr::asr_local_model_status,
            commands::asr::asr_local_model_download,
            commands::asr::asr_local_model_remove,
            // 任务执行会话
            commands::session::parse_plan_file,
            commands::session::create_task_session,
            commands::session::get_task_session,
            commands::session::list_task_sessions,
            commands::session::start_session_phase,
            commands::session::confirm_session_phase,
            commands::session::skip_session_phase,
            commands::session::retry_session_phase,
            commands::session::pause_task_session,
            commands::session::resume_task_session,
            commands::session::delete_task_session,
            commands::session::add_execution_log,
            commands::session::get_execution_logs,
            commands::session::export_execution_logs,
            commands::session::save_temp_plan,
            // 项目文件夹会话
            commands::session::open_project_session,
            commands::session::list_open_project_sessions,
            commands::session::list_recent_project_sessions,
            commands::session::set_active_project_session,
            commands::session::close_project_session,
            commands::session::get_project_session_context,
            commands::session::append_project_session_message,
            commands::session::list_project_session_messages,
            // ─── KB 2.0 合并：系统字体 / OCR / 提醒音 / 应用锁 / Excel 导入 ───
            commands::font::list_system_fonts,
            commands::font::office_font_metrics,
            commands::ocr::ocr_available,
            commands::ocr::ocr_image,
            commands::ocr::ocr_pdf,
            commands::reminder_sound::import_reminder_sound,
            commands::reminder_sound::list_reminder_sounds,
            commands::reminder_sound::resolve_reminder_sound,
            commands::reminder_sound::delete_reminder_sound,
            commands::app_lock::app_lock_status,
            commands::app_lock::app_lock_set_password,
            commands::app_lock::app_lock_verify,
            commands::app_lock::app_lock_disable,
            commands::app_lock::app_lock_get_hint,
            commands::app_lock::app_lock_set_auto_minutes,
            commands::excel_import::import_excel_files,
            // 主窗口尺寸（仅桌面端）
            #[cfg(desktop)]
            commands::window::reset_window_size,
            // 桌面端更新（Rust 单路下载 / 续传 / 验签）
            #[cfg(desktop)]
            commands::updater::updater_check,
            #[cfg(desktop)]
            commands::updater::updater_state,
            #[cfg(desktop)]
            commands::updater::updater_start,
            #[cfg(desktop)]
            commands::updater::updater_pause,
            #[cfg(desktop)]
            commands::updater::updater_cancel,
            #[cfg(desktop)]
            commands::updater::updater_install,
            // 移动端检查更新
            #[cfg(mobile)]
            commands::mobile_update::check_mobile_update,
            #[cfg(mobile)]
            commands::mobile_update::download_mobile_update,
            #[cfg(mobile)]
            commands::mobile_update::install_mobile_update,
            #[cfg(mobile)]
            commands::mobile_update::can_install_mobile_update,
            #[cfg(mobile)]
            commands::mobile_update::open_install_permission_settings,
            // ─── KB 2.0 合并：项目 / 任务附件 ───
            commands::projects::list_projects,
            commands::projects::get_project,
            commands::projects::create_project,
            commands::projects::update_project,
            commands::projects::delete_project,
            commands::task_attachment::list_task_attachments,
            commands::task_attachment::add_task_attachment,
            commands::task_attachment::add_task_attachment_from_path,
            commands::task_attachment::add_task_attachment_from_url,
            commands::task_attachment::load_paste_image,
            commands::task_attachment::delete_task_attachment,
            commands::task_attachment::reorder_task_attachments,
            // ─── KB 2.0 合并：数据集 / 数据视图 ───
            commands::dataset::import_attachment_datasets,
            commands::dataset::list_attachment_datasets,
            commands::dataset::get_dataset_schema,
            commands::dataset::preview_dataset_rows,
            commands::dataview::dataview_recent_notes,
            commands::dataview::dataview_notes_by_tag,
            commands::dataview::dataview_notes_by_folder,
            commands::dataview::dataview_pending_tasks,
            commands::dataview::dataview_tasks_by_project,
            // ─── KB 2.0 合并：白板 ───
            commands::whiteboard::create_whiteboard,
            commands::whiteboard::get_whiteboard_scene,
            commands::whiteboard::save_embedded_whiteboard,
            commands::whiteboard::load_embedded_whiteboard,
            commands::whiteboard::save_whiteboard_scene,
            commands::whiteboard::list_whiteboard_snapshots,
            commands::whiteboard::get_whiteboard_snapshot_scene,
            commands::whiteboard::create_whiteboard_snapshot,
            commands::whiteboard::restore_whiteboard_snapshot,
            commands::whiteboard::get_whiteboard_library,
            commands::whiteboard::save_whiteboard_library,
            commands::whiteboard::get_note_excerpts,
            commands::whiteboard::list_embedded_whiteboard_snapshots,
            commands::whiteboard::get_embedded_whiteboard_snapshot_scene,
            commands::whiteboard::restore_embedded_whiteboard_snapshot,
            // ─── KB 2.0 合并：文档快照 ───
            commands::snapshot::list_note_snapshots,
            commands::snapshot::get_note_snapshot,
            commands::snapshot::create_note_snapshot,
            commands::snapshot::restore_note_snapshot,
            commands::snapshot::get_snapshot_usage,
            commands::snapshot::clear_note_snapshots,
            commands::snapshot::clear_snapshots_older_than,
            commands::snapshot::clear_all_snapshots,
            // ─── KB 2.0 合并：定时推送 ───
            commands::push::list_push_jobs,
            commands::push::get_push_job,
            commands::push::create_push_job,
            commands::push::update_push_job,
            commands::push::delete_push_job,
            commands::push::set_push_job_enabled,
            commands::push::run_push_job_now,
            commands::push::get_push_popup_data,
            commands::push::list_push_run_logs,
        ])
        // ─── 窗口事件处理 ─────────────────────────
        .on_window_event(|window, event| {
            // 位置记忆只处理主窗口；子窗口（popout / push-popup / emergency-* 等）
            // 的几何各自由 builder 决定，不纳入本模块。
            #[cfg(desktop)]
            if window.label() == "main" {
                crate::window_memory::on_window_event(window.app_handle(), event);
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                // 关闭决策只对主窗口生效（要读 app_config 里的 window.close_action）。
                // 子窗口（emergency-*、migration-splash 等）的 close 应该自然完成，
                // 否则 emit 出的 app:close-requested 会被主窗 CloseRequestedListener 接到
                // 误弹"关闭/最小化"询问框。
                if window.label() != "main" {
                    return;
                }
                api.prevent_close();
                let _ = window.emit("app:close-requested", ());
            }
        })
        .run(tauri::generate_context!());

    if let Err(e) = result {
        #[cfg(desktop)]
        crash_handler::report_fatal(
            early_app_data_dir().join("crash"),
            &format!("应用启动 / 运行失败: {e}"),
        );
        #[cfg(not(desktop))]
        eprintln!("应用启动 / 运行失败: {e}");
        std::process::exit(1);
    }
}

/// dev 模式首次启动时，把旧的无前缀数据自动迁移到 dev- 前缀
/// （只在 cfg!(debug_assertions) 下调用；迁移失败仅记日志，不阻断启动）
#[cfg(debug_assertions)]
fn migrate_to_dev_prefix(data_dir: &std::path::Path) {
    let pairs: &[(&str, &str)] = &[
        ("app.db", "dev-app.db"),
        ("app.db-shm", "dev-app.db-shm"),
        ("app.db-wal", "dev-app.db-wal"),
        ("kb_assets", "dev-kb_assets"),
        ("settings.json", "dev-settings.json"),
    ];
    for (old, new) in pairs {
        let old_p = data_dir.join(old);
        let new_p = data_dir.join(new);
        if old_p.exists() && !new_p.exists() {
            match std::fs::rename(&old_p, &new_p) {
                Ok(_) => log::info!("[dev 迁移] {} → {}", old_p.display(), new_p.display()),
                Err(e) => log::warn!(
                    "[dev 迁移失败] {} → {}: {}",
                    old_p.display(),
                    new_p.display(),
                    e
                ),
            }
        }
    }
}

#[cfg(not(debug_assertions))]
#[allow(dead_code)]
fn migrate_to_dev_prefix(_data_dir: &std::path::Path) {}

// 全局快捷键的注册 / 派发 / 缓存逻辑全部在 services::shortcut 中
