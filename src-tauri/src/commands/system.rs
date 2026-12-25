use tauri::State;

use crate::models::{DailyWritingStat, DashboardStats, GitInfo, SystemInfo};
use crate::services::asset_path;
use crate::services::image::ImageService;
use crate::state::AppState;

/// 把文档里的相对资产路径（kb-asset:// 后那段）还原成绝对路径。
///
/// 用途：附件链接需要走 OS opener 打开（必须传绝对路径）；其它素材渲染走 asset 协议
/// 不需要这个 Command，前端 `convertFileSrc` 自己拼即可。
///
/// 安全：拒绝含 `..` 或绝对前缀的输入，强制限定在 data_dir 之内。
#[tauri::command]
pub fn resolve_asset_absolute_path(
    state: State<'_, AppState>,
    rel: String,
) -> Result<String, String> {
    let abs = asset_path::rel_to_abs(&rel, &state.data_dir)?;
    Ok(abs.to_string_lossy().into_owned())
}

/// 获取系统信息
///
/// data_dir / images_dir 都从 state 取，保证多开实例下返回的是当前实例自己的目录
/// （而不是被所有实例共享的 app_data_dir 根）。
#[tauri::command]
pub fn get_system_info(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<SystemInfo, String> {
    let data_dir = state.data_dir.to_string_lossy().into_owned();
    let images_dir = ImageService::images_dir(&state.data_dir)
        .to_string_lossy()
        .into_owned();

    Ok(SystemInfo {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        app_version: app.package_info().version.to_string(),
        data_dir,
        images_dir,
        instance_id: state.instance_id,
        is_dev: cfg!(debug_assertions),
    })
}

/// 获取首页统计数据
#[tauri::command(async)]
pub fn get_dashboard_stats(state: State<'_, AppState>) -> Result<DashboardStats, String> {
    state.db.get_dashboard_stats().map_err(|e| e.to_string())
}

/// 获取写作趋势（最近 N 天）
#[tauri::command(async)]
pub fn get_writing_trend(
    state: State<'_, AppState>,
    days: Option<i32>,
) -> Result<Vec<DailyWritingStat>, String> {
    state
        .db
        .get_writing_trend(days.unwrap_or(30))
        .map_err(|e| e.to_string())
}

/// 某天编辑过的笔记（首页热力图点格子）
#[tauri::command(async)]
pub fn list_notes_written_on(
    state: State<'_, AppState>,
    date: String,
) -> Result<crate::models::NotesOnDay, String> {
    state
        .db
        .list_notes_written_on(&date)
        .map_err(|e| e.to_string())
}

/// 简单的 greet 命令（保留为示例）
#[tauri::command]
pub fn greet(name: &str) -> Result<String, String> {
    if name.is_empty() {
        return Err("名称不能为空".into());
    }
    Ok(format!("Hello, {}! 来自 Rust 的问候!", name))
}

/// 查询是否允许多开实例。
/// flag 文件位于 framework_app_data_dir 根（与单实例锁同目录），
/// 在 Tauri Builder 启动前由 lib.rs 读取以决定是否拒绝第二个进程。
/// dev 模式下走 `-dev` 隔离目录，避免污染 prod 设置。
#[tauri::command]
pub fn get_multi_instance_enabled(app: tauri::AppHandle) -> Result<bool, String> {
    let dir = crate::framework_app_data_dir(&app).map_err(|e| e.to_string())?;
    Ok(crate::is_multi_instance_enabled(&dir))
}

/// 切换"允许多开实例"开关。下次启动生效（当前进程的实例锁不会变）。
#[tauri::command]
pub fn set_multi_instance_enabled(app: tauri::AppHandle, enabled: bool) -> Result<(), String> {
    let dir = crate::framework_app_data_dir(&app).map_err(|e| e.to_string())?;
    crate::set_multi_instance_enabled(&dir, enabled).map_err(|e| e.to_string())
}

/// 把任意文本写入指定路径（UTF-8）。前端"导出 SVG"等小工具用。
///
/// Tauri 2 的 WebView 默认拦截 `<a download>` 触发的下载，所以只读视图里的
/// "导出"按钮无法走纯前端方案，必须经 Rust 写盘。前端先调 `tauri-plugin-dialog`
/// 的 `save()` 获取目标路径，再把内容传到这里。
///
/// 安全：路径由用户在原生 Save 对话框中选定，不接受相对路径或拼接；调用方传啥写啥。
#[tauri::command]
pub fn write_text_file(path: String, content: String) -> Result<(), String> {
    std::fs::write(&path, content).map_err(|e| format!("写入文件失败 {}: {}", path, e))
}

/// 获取当前工作目录的 Git 仓库状态快照。
///
/// 通过 shell out `git` CLI 实现，不引入额外 crate。
/// 非 git 仓库时返回 Default（branch: None, is_clean: true）。
#[tauri::command]
pub fn get_git_info() -> Result<GitInfo, String> {
    fn run_git(args: &[&str]) -> Option<String> {
        let mut cmd = std::process::Command::new("git");
        cmd.args(args);
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::null());
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let output = cmd.output().ok()?;
        if output.status.success() {
            Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
        } else {
            None
        }
    }

    // 1) 当前分支
    let branch = run_git(&["branch", "--show-current"]);

    // 无分支 = 非 git 仓库（或 detached HEAD）
    let branch = branch.filter(|b| !b.is_empty());

    // 2) git status --porcelain 解析文件状态
    let mut changed = 0i32;
    let mut staged = 0i32;
    let mut untracked = 0i32;
    if let Some(porcelain) = run_git(&["status", "--porcelain"]) {
        for line in porcelain.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let bytes = line.as_bytes();
            if bytes.len() < 2 {
                continue;
            }
            let x = bytes[0]; // 暂存区状态
            let y = bytes[1]; // 工作区状态
            // 未跟踪
            if x == b'?' && y == b'?' {
                untracked += 1;
                continue;
            }
            // 暂存区有变更
            if x != b' ' {
                staged += 1;
            }
            // 工作区有变更
            if y != b' ' {
                changed += 1;
            }
        }
    }

    // 3) 领先/落后远程提交数
    let (ahead, behind) = if let Some(counts) =
        run_git(&["rev-list", "--count", "--left-right", "@{upstream}...HEAD"])
    {
        let parts: Vec<&str> = counts.split_whitespace().collect();
        let a = parts.first().and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
        let b = parts.get(1).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
        (a, b)
    } else {
        (0, 0)
    };

    let is_clean = changed == 0 && staged == 0 && untracked == 0;

    Ok(GitInfo {
        branch,
        is_clean,
        changed,
        staged,
        untracked,
        ahead,
        behind,
    })
}

/// 把文档 content 里任意历史形态的素材 URL 解析成"本机可用的相对路径"。
/// 返回 `Ok(None)` 表示不是本机能渲染的本地资产（外链 / data: / 本机缺文件）。
/// async + spawn_blocking，避免文件 stat 压在主线程冻结窗口。
#[tauri::command]
pub async fn resolve_content_asset_rel(
    app: tauri::AppHandle,
    url: String,
) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Manager;
        let state = app.state::<AppState>();
        let Some(abs) = asset_path::resolve_content_url(&url, &state.data_dir) else {
            return Ok(None);
        };
        let Some(rel) = asset_path::abs_to_rel(&abs, &state.data_dir) else {
            return Ok(None);
        };
        // 只在本机确实有这份文件时才认；否则返回 None 让前端保持原样
        match asset_path::rel_to_abs(&rel, &state.data_dir) {
            Ok(p) if p.exists() => Ok(Some(rel)),
            _ => Ok(None),
        }
    })
    .await
    .map_err(|e| format!("解析资产路径任务异常终止: {}", e))?
}

/// 读取用户选中的文本文件（UTF-8）。上限 32MB，非 UTF-8 直接报错。
#[tauri::command]
pub fn read_text_file(path: String) -> Result<String, String> {
    const MAX_BYTES: u64 = 32 * 1024 * 1024;

    let meta = std::fs::metadata(&path).map_err(|e| format!("读取文件失败 {}: {}", path, e))?;
    if meta.len() > MAX_BYTES {
        return Err(format!(
            "文件 {} MB 过大（上限 {} MB）",
            meta.len() / 1024 / 1024,
            MAX_BYTES / 1024 / 1024
        ));
    }
    std::fs::read_to_string(&path).map_err(|e| format!("读取文件失败 {}: {}", path, e))
}

/// 把 base64 编码的二进制数据写入指定路径（导出 PNG / PDF 等走原生 Save 对话框用）
#[tauri::command]
pub fn write_binary_file(path: String, base64_data: String) -> Result<(), String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&base64_data)
        .map_err(|e| format!("base64 解码失败: {}", e))?;
    std::fs::write(&path, bytes).map_err(|e| format!("写入文件失败 {}: {}", path, e))
}

/// 将用户选择的图片复制为主题背景图，落到 framework_app_data_dir 根的 `theme-bg.<ext>`。
/// 返回新文件绝对路径，前端用 convertFileSrc 转 asset URL 注入背景。
#[tauri::command]
pub fn copy_theme_bg(app: tauri::AppHandle, src_path: String) -> Result<String, String> {
    let src = std::path::PathBuf::from(&src_path);
    if !src.exists() {
        return Err(format!("源文件不存在: {}", src_path));
    }
    let ext = src
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "png".to_string());
    let allowed = ["png", "jpg", "jpeg", "webp", "gif", "bmp"];
    if !allowed.contains(&ext.as_str()) {
        return Err(format!("不支持的图片格式: .{}", ext));
    }
    let app_data = crate::framework_app_data_dir(&app)
        .map_err(|e| format!("无法获取 app_data_dir: {}", e))?;
    std::fs::create_dir_all(&app_data).map_err(|e| format!("创建 app_data_dir 失败: {}", e))?;
    // 清理旧的 theme-bg.* 避免不同扩展名残留
    if let Ok(entries) = std::fs::read_dir(&app_data) {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                if name.starts_with("theme-bg.") {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
    }
    let dst = app_data.join(format!("theme-bg.{}", ext));
    std::fs::copy(&src, &dst).map_err(|e| format!("复制图片失败: {}", e))?;
    Ok(dst.to_string_lossy().into_owned())
}

/// 删除当前主题背景图（静默处理不存在）
#[tauri::command]
pub fn clear_theme_bg(app: tauri::AppHandle) -> Result<(), String> {
    let app_data = crate::framework_app_data_dir(&app)
        .map_err(|e| format!("无法获取 app_data_dir: {}", e))?;
    if let Ok(entries) = std::fs::read_dir(&app_data) {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                if name.starts_with("theme-bg.") {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
    }
    Ok(())
}

/// 检查路径是否仍然存在（前端启动时校验 store 里的自定义背景图是否还能用）
#[tauri::command]
pub fn path_exists(path: String) -> bool {
    std::path::Path::new(&path).exists()
}
