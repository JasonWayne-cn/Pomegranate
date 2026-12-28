//! 外部文档根目录监听（SAG 双轨索引内核）
//!
//! - 用 `notify` 递归监听，事件经 debounce（默认 300ms / 最长 2s）合并去重后
//!   转成路径级 reconcile：存在则增量索引，不存在则标记缺失；
//! - 监听失败（如网络盘/映射盘不支持）降级为轮询并标记根状态 `partial`；
//! - 启动/手动全量扫描 `scan_root` 作为事件遗漏的兜底；
//! - 忽略规则：`ignore` crate（`.gitignore` 语义）+ `.vaultignore` + 隐藏目录 +
//!   常见构建目录（node_modules / target / …）。
//!
//! 核心扫描逻辑与 Tauri 解耦（`scan_root` / `collect_indexable_files` 可单测），
//! 仅在 watcher 封装与事件上报处依赖 `AppHandle`。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::database::Database;
use crate::error::AppError;
use crate::services::doc_indexer::{self, DocIndexService};
use crate::services::mount::MountPathFilter;
use crate::state::AppState;

/// 事件去抖窗口
pub const DEBOUNCE_MS: u64 = 300;
/// 持续事件流的最长延迟（防止一直写文件时永不刷新）
pub const MAX_DELAY_MS: u64 = 2000;
/// 监听失败降级轮询的间隔
pub const POLL_INTERVAL_SECS: u64 = 10;

/// 跳过的目录名（隐藏目录另由 ignore/隐藏规则处理）
const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    ".git",
    ".obsidian",
    ".trash",
    ".converted",
];

/// 一次全量扫描的统计
#[derive(Debug, Default, Clone, Serialize)]
pub struct ScanReport {
    pub files: usize,
    pub indexed: usize,
    pub updated: usize,
    pub skipped: usize,
    pub touched: usize,
    pub missing: usize,
    pub failed: usize,
}

/// 根目录级忽略规则（`.gitignore` + `.vaultignore` + 隐藏/构建目录）
pub struct RootIgnore {
    root: PathBuf,
    matcher: Option<Gitignore>,
}

impl RootIgnore {
    pub fn new(root: &Path) -> Self {
        let mut builder = GitignoreBuilder::new(root);
        let _ = builder.add(root.join(".gitignore"));
        let _ = builder.add(root.join(".vaultignore"));
        let matcher = builder.build().ok();
        Self {
            root: root.to_path_buf(),
            matcher,
        }
    }

    /// 路径是否应忽略（在根之外、隐藏组件、构建目录或命中 ignore 规则）
    pub fn is_ignored(&self, path: &Path) -> bool {
        let rel = match path.strip_prefix(&self.root) {
            Ok(r) => r,
            Err(_) => return true,
        };
        if rel.as_os_str().is_empty() {
            return false;
        }
        for comp in rel.components() {
            let s = comp.as_os_str().to_string_lossy();
            if s.starts_with('.') || SKIP_DIRS.contains(&s.as_ref()) {
                return true;
            }
        }
        if let Some(gi) = &self.matcher {
            let is_dir = path.is_dir();
            if gi.matched_path_or_any_parents(rel, is_dir).is_ignore() {
                return true;
            }
        }
        false
    }
}

/// 收集根下所有可索引文件（遵守忽略规则），按路径排序
pub fn collect_indexable_files(root: &Path) -> Vec<PathBuf> {
    let mut builder = ignore::WalkBuilder::new(root);
    builder
        .hidden(true)
        .git_ignore(true)
        .git_global(false)
        .git_exclude(true)
        .parents(false)
        .require_git(false)
        .add_custom_ignore_filename(".vaultignore")
        .filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                if let Some(name) = entry.file_name().to_str() {
                    if SKIP_DIRS.contains(&name) || name.starts_with('.') {
                        return false;
                    }
                }
            }
            true
        });

    let mut files = Vec::new();
    for result in builder.build() {
        let Ok(entry) = result else { continue };
        if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        if doc_indexer::is_indexable_path(entry.path()) {
            files.push(entry.path().to_path_buf());
        }
    }
    files.sort();
    files
}

/// 全量/增量扫描一个根目录：索引磁盘文件并对账标记缺失文档。
///
/// `force = true` 时强制重建所有文件的 chunk/FTS。
pub fn scan_root(
    db: &Database,
    app_data_dir: &Path,
    root_id: Option<i64>,
    root_path: &Path,
    force: bool,
    mut on_progress: impl FnMut(usize, usize, &Path),
) -> Result<ScanReport, AppError> {
    if !root_path.is_dir() {
        return Err(AppError::Custom(format!(
            "目录不可访问: {}",
            root_path.display()
        )));
    }

    // M3：挂载根复用旧挂载同步范围/类型开关过滤
    let filter = MountPathFilter::for_root(db, root_id);
    let files: Vec<PathBuf> = collect_indexable_files(root_path)
        .into_iter()
        .filter(|p| filter.as_ref().map(|f| f.allows_path(p)).unwrap_or(true))
        .collect();
    let total = files.len();
    let mut report = ScanReport {
        files: total,
        ..Default::default()
    };
    let mut seen: HashSet<String> = HashSet::with_capacity(total);

    for (i, file) in files.iter().enumerate() {
        on_progress(i + 1, total, file);
        seen.insert(doc_indexer::relative_path(root_path, file));
        match DocIndexService::index_file(db, app_data_dir, root_id, root_path, file, force) {
            Ok(out) => match out.action {
                "indexed" => report.indexed += 1,
                "updated" => report.updated += 1,
                "touched" => report.touched += 1,
                _ => report.skipped += 1,
            },
            Err(e) => {
                report.failed += 1;
                log::warn!("[file-watch] 索引失败 {}: {}", file.display(), e);
            }
        }
    }

    // 对账：库里有、磁盘上已消失的文档 → 标记 missing
    // 被类型开关/同步范围过滤掉的文档按「暂停」语义保留，不标缺失。
    let docs = db.list_all_documents()?;
    for rec in docs {
        if rec.root_id != root_id {
            continue;
        }
        if rec.status == "ok" && !seen.contains(&rec.rel_path) {
            if let Some(f) = &filter {
                if !f.allows_rel(&rec.rel_path) {
                    continue;
                }
            }
            if DocIndexService::mark_missing(db, root_id, &rec.rel_path).is_ok() {
                report.missing += 1;
            }
        }
    }

    Ok(report)
}

/// 扫描并向前端上报进度/结果事件
pub fn scan_and_emit(
    app: &AppHandle,
    db: &Database,
    data_dir: &Path,
    root_id: i64,
    root_path: &Path,
    force: bool,
) -> Result<ScanReport, AppError> {
    let report = scan_root(
        db,
        data_dir,
        Some(root_id),
        root_path,
        force,
        |current, total, file| {
            let _ = app.emit(
                "fs:progress",
                serde_json::json!({
                    "root": root_id,
                    "current": current,
                    "total": total,
                    "file": file.to_string_lossy(),
                }),
            );
        },
    )?;
    let _ = app.emit(
        "fs:indexed",
        serde_json::json!({
            "root": root_id,
            "added": report.indexed,
            "updated": report.updated,
            "removed": report.missing,
            "failed": report.failed,
        }),
    );
    if report.indexed + report.updated + report.touched + report.missing + report.failed > 0 {
        emit_mount_compat(app, db, root_id);
    }
    Ok(report)
}

/// 旧挂载 UI 仍监听 `external:changed` / `db:external-changed`：
/// 非内置挂载根有变化时同步广播，保证事件驱动后 UI 仍 <1s 刷新。
fn emit_mount_compat(app: &AppHandle, db: &Database, root_id: i64) {
    if db.is_builtin_root(root_id).unwrap_or(false) {
        return;
    }
    if db.get_external_mount_by_id(root_id).ok().flatten().is_some() {
        let _ = app.emit("external:changed", root_id);
        let _ = app.emit("db:external-changed", ());
    }
}

// ─── Watcher 封装 ───────────────────────────────

struct WatchController {
    stop: Arc<AtomicBool>,
    _watcher: Option<RecommendedWatcher>,
    join: tauri::async_runtime::JoinHandle<()>,
}

impl WatchController {
    fn shutdown(self) {
        self.stop.store(true, Ordering::Relaxed);
        self.join.abort();
        drop(self._watcher);
    }
}

fn registry() -> &'static Mutex<HashMap<i64, WatchController>> {
    static REGISTRY: OnceLock<Mutex<HashMap<i64, WatchController>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn push_unique(p: PathBuf, pending: &mut Vec<PathBuf>, seen: &mut HashSet<PathBuf>) {
    if seen.insert(p.clone()) {
        pending.push(p);
    }
}

/// 单条路径事件的处理动作
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PathEventAction {
    Ignore,
    IndexFile,
    ScanRoot,
}

/// 根据路径元数据与挂载过滤决定事件处理动作。
///
/// 同步范围/类型过滤只作用于文件；目录没有扩展名，不能被过滤掉，
/// 否则目录删除/重命名事件会被丢弃，子文档不会标缺失。
fn path_event_action(
    meta: &std::fs::Metadata,
    path: &Path,
    filter: Option<&MountPathFilter>,
) -> PathEventAction {
    if meta.is_file() {
        if !doc_indexer::is_indexable_path(path) {
            return PathEventAction::Ignore;
        }
        if filter.map(|f| !f.allows_path(path)).unwrap_or(false) {
            return PathEventAction::Ignore;
        }
        PathEventAction::IndexFile
    } else if meta.is_dir() {
        PathEventAction::ScanRoot
    } else {
        PathEventAction::Ignore
    }
}

/// 处理单条路径事件：存在则增量索引/扫描目录，不存在则标记缺失
#[allow(clippy::too_many_arguments)]
fn reconcile_path(
    app: &AppHandle,
    db: &Database,
    data_dir: &Path,
    root_id: i64,
    root_path: &Path,
    ignore: &RootIgnore,
    filter: Option<&MountPathFilter>,
    path: &Path,
) {
    // 挂载可能已被移除（停止监听前在途事件）→ 不再创建孤儿文档
    if !db.external_mount_exists(root_id).unwrap_or(true) {
        return;
    }
    let rel = doc_indexer::relative_path(root_path, path);
    if rel.is_empty() || ignore.is_ignored(path) {
        return;
    }

    let meta = std::fs::metadata(path);
    if let Ok(m) = &meta {
        if path_event_action(m, path, filter) == PathEventAction::Ignore {
            return;
        }
    }

    match meta {
        Ok(m) if m.is_file() => {
            match DocIndexService::index_file(
                db,
                data_dir,
                Some(root_id),
                root_path,
                path,
                false,
            ) {
                Ok(out) if out.action != "skipped" => {
                    let _ = app.emit(
                        "fs:changed",
                        serde_json::json!({
                            "root": root_id,
                            "path": rel,
                            "kind": out.action,
                        }),
                    );
                    emit_mount_compat(app, db, root_id);
                }
                Ok(_) => {}
                Err(e) => {
                    let _ = app.emit(
                        "fs:error",
                        serde_json::json!({
                            "root": root_id,
                            "path": rel,
                            "error": e.to_string(),
                        }),
                    );
                    emit_mount_compat(app, db, root_id);
                }
            }
        }
        Ok(_) => {
            if let Err(e) = scan_and_emit(app, db, data_dir, root_id, root_path, false) {
                let _ = app.emit(
                    "fs:error",
                    serde_json::json!({"root": root_id, "error": e.to_string()}),
                );
            }
        }
        Err(_) => {
            // 文件或目录已不存在：目录被删/改名时同时清理旧挂载镜像目录与影子文档
            if let Ok(Some(mount)) = db.get_external_mount_by_id(root_id) {
                let _ = crate::services::mount::MountService::purge_vanished_external_dirs(
                    db, &mount,
                );
            }
            if let Ok(Some(_)) = DocIndexService::mark_missing(db, Some(root_id), &rel) {
                let _ = app.emit(
                    "fs:changed",
                    serde_json::json!({"root": root_id, "path": rel, "kind": "removed"}),
                );
                emit_mount_compat(app, db, root_id);
            } else if let Ok(docs) = db.list_documents_by_root(root_id) {
                let prefix = format!("{}/", rel);
                let mut any = false;
                for d in docs {
                    if d.rel_path.starts_with(&prefix) {
                        let _ = DocIndexService::mark_missing(db, Some(root_id), &d.rel_path);
                        any = true;
                        let _ = app.emit(
                            "fs:changed",
                            serde_json::json!({"root": root_id, "path": d.rel_path, "kind": "removed"}),
                        );
                    }
                }
                if any {
                    emit_mount_compat(app, db, root_id);
                }
            }
        }
    }
}

async fn run_event_worker(
    app: AppHandle,
    db: Arc<Database>,
    data_dir: PathBuf,
    root_id: i64,
    root_path: PathBuf,
    mut rx: tokio::sync::mpsc::UnboundedReceiver<PathBuf>,
) {
    let debounce = Duration::from_millis(DEBOUNCE_MS);
    let max_delay = Duration::from_millis(MAX_DELAY_MS);

    loop {
        let Some(first) = rx.recv().await else { break };

        let mut pending: Vec<PathBuf> = Vec::new();
        let mut seen: HashSet<PathBuf> = HashSet::new();
        push_unique(first, &mut pending, &mut seen);

        let start = tokio::time::Instant::now();
        let mut deadline = start + debounce;
        loop {
            tokio::select! {
                maybe = rx.recv() => {
                    match maybe {
                        Some(p) => {
                            push_unique(p, &mut pending, &mut seen);
                            let now = tokio::time::Instant::now();
                            deadline = (now + debounce).min(start + max_delay);
                        }
                        None => break,
                    }
                }
                _ = tokio::time::sleep_until(deadline) => break,
            }
        }

        let ignore = RootIgnore::new(&root_path);
        let filter = MountPathFilter::for_root(db.as_ref(), Some(root_id));
        for path in pending {
            reconcile_path(
                &app,
                db.as_ref(),
                &data_dir,
                root_id,
                &root_path,
                &ignore,
                filter.as_ref(),
                &path,
            );
        }
    }
}

async fn run_poll_worker(
    app: AppHandle,
    db: Arc<Database>,
    data_dir: PathBuf,
    root_id: i64,
    root_path: PathBuf,
    stop: Arc<AtomicBool>,
) {
    loop {
        tokio::time::sleep(Duration::from_secs(POLL_INTERVAL_SECS)).await;
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if let Err(e) = scan_and_emit(&app, db.as_ref(), &data_dir, root_id, &root_path, false) {
            let _ = app.emit(
                "fs:error",
                serde_json::json!({"root": root_id, "error": e.to_string()}),
            );
        }
    }
}

/// 串行化监听启动/停止，避免并发 start_watch 互相覆盖 registry 泄漏旧 controller
fn watch_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

/// 停止某个根的监听（若未启动则无操作）
pub fn stop_watch(root_id: i64) {
    let _guard = watch_lock().lock();
    stop_watch_inner(root_id);
}

fn stop_watch_inner(root_id: i64) {
    let controller = registry().lock().ok().and_then(|mut m| m.remove(&root_id));
    if let Some(c) = controller {
        c.shutdown();
    }
}

/// 启动某个根目录的监听。监听失败时降级为轮询并标记根状态 `partial`。
pub fn start_watch(
    app: AppHandle,
    db: Arc<Database>,
    data_dir: PathBuf,
    root_id: i64,
    root_path: PathBuf,
) -> Result<(), AppError> {
    let _guard = watch_lock().lock();
    stop_watch_inner(root_id);

    if !root_path.is_dir() {
        let _ = db.set_external_mount_status(root_id, "error");
        return Err(AppError::Custom(format!(
            "目录不可访问: {}",
            root_path.display()
        )));
    }

    std::fs::create_dir_all(&data_dir).ok();

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<PathBuf>();
    let watcher_result = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        match res {
            Ok(ev) => {
                if matches!(ev.kind, EventKind::Access(_)) {
                    return;
                }
                for p in ev.paths {
                    let _ = tx.send(p);
                }
            }
            Err(e) => log::warn!("[file-watch] 监听事件错误: {}", e),
        }
    });

    let (watcher, stop, join) = match watcher_result {
        Ok(mut w) => match w.watch(&root_path, RecursiveMode::Recursive) {
            Ok(()) => {
                let db_w = db.clone();
                let data_w = data_dir.clone();
                let root_w = root_path.clone();
                let app_w = app.clone();
                let join = tauri::async_runtime::spawn(run_event_worker(
                    app_w, db_w, data_w, root_id, root_w, rx,
                ));
                let _ = db.set_external_mount_status(root_id, "active");
                log::info!("[file-watch] 已启动监听: {} (root={})", root_path.display(), root_id);
                (Some(w), Arc::new(AtomicBool::new(false)), join)
            }
            Err(e) => {
                log::warn!(
                    "[file-watch] 监听失败，降级轮询: {} - {}",
                    root_path.display(),
                    e
                );
                let _ = db.set_external_mount_status(root_id, "partial");
                let stop = Arc::new(AtomicBool::new(false));
                let join = tauri::async_runtime::spawn(run_poll_worker(
                    app.clone(),
                    db.clone(),
                    data_dir.clone(),
                    root_id,
                    root_path.clone(),
                    stop.clone(),
                ));
                (None, stop, join)
            }
        },
        Err(e) => {
            log::warn!(
                "[file-watch] 创建 watcher 失败，降级轮询: {} - {}",
                root_path.display(),
                e
            );
            let _ = db.set_external_mount_status(root_id, "partial");
            let stop = Arc::new(AtomicBool::new(false));
            let join = tauri::async_runtime::spawn(run_poll_worker(
                app.clone(),
                db.clone(),
                data_dir.clone(),
                root_id,
                root_path.clone(),
                stop.clone(),
            ));
            (None, stop, join)
        }
    };

    if let Ok(mut map) = registry().lock() {
        map.insert(
            root_id,
            WatchController {
                stop,
                _watcher: watcher,
                join,
            },
        );
    }
    Ok(())
}

/// M3：启动时为所有外部挂载根启动监听（notify + 轮询降级），并做一次全量对账。
///
/// 内置托管根（导入资料）不参与监听/轮询，仅由导入流程托管。
pub async fn start_mount_watches(app: AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let Ok(mounts) = state.db.list_external_mounts() else {
        return;
    };
    let db = state.db.clone();
    let data_dir = state.data_dir.clone();
    for mount in mounts {
        if db.is_builtin_root(mount.id).unwrap_or(false) {
            continue;
        }
        if !mount.index_enabled || !mount.available {
            continue;
        }
        let root_path = PathBuf::from(&mount.root_path);
        if let Err(e) = start_watch(
            app.clone(),
            db.clone(),
            data_dir.clone(),
            mount.id,
            root_path.clone(),
        ) {
            log::warn!("[file-watch] 启动挂载监听失败 {}: {}", mount.name, e);
        }
        let app_scan = app.clone();
        let db_scan = db.clone();
        let data_scan = data_dir.clone();
        let id = mount.id;
        let root_scan = root_path;
        tauri::async_runtime::spawn_blocking(move || {
            match scan_and_emit(&app_scan, &db_scan, &data_scan, id, &root_scan, false) {
                Ok(r) => log::info!(
                    "[file-watch] 挂载根 {} 启动对账: files={} indexed={} updated={} skipped={} missing={} failed={}",
                    id,
                    r.files,
                    r.indexed,
                    r.updated,
                    r.skipped,
                    r.missing,
                    r.failed
                ),
                Err(e) => log::warn!("[file-watch] 挂载根 {} 启动对账失败: {}", id, e),
            }
            // M3：新内核接管后清理历史正文镜像（去第二真相）
            match db_scan.clear_external_mirror_content(Some(id)) {
                Ok(n) if n > 0 => {
                    log::info!("[file-watch] 清理挂载根 {} 正文镜像 {} 篇", id, n);
                }
                Ok(_) => {}
                Err(e) => log::warn!("[file-watch] 清理挂载根 {} 正文镜像失败: {}", id, e),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "pomegranate-file-watch-{}-{}-{}",
            tag,
            std::process::id(),
            n
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn collect_respects_ignore_rules_and_hidden() {
        let root = temp_dir("collect");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::create_dir_all(root.join("node_modules")).unwrap();
        std::fs::create_dir_all(root.join(".hidden")).unwrap();

        std::fs::write(root.join("a.md"), "a").unwrap();
        std::fs::write(root.join("b.txt"), "b").unwrap();
        std::fs::write(root.join("c.pdf"), "c").unwrap(); // 支持类型（不实际抽取）
        std::fs::write(root.join("d.xyz"), "x").unwrap(); // 不支持类型
        std::fs::write(root.join("sub/e.md"), "e").unwrap();
        std::fs::write(root.join("node_modules/f.md"), "f").unwrap();
        std::fs::write(root.join(".hidden/g.md"), "g").unwrap();
        std::fs::write(root.join("ignored.md"), "i").unwrap();
        std::fs::write(root.join(".gitignore"), "ignored.md\n").unwrap();
        std::fs::write(root.join("vault_ignored.md"), "v").unwrap();
        std::fs::write(root.join(".vaultignore"), "vault_ignored.md\n").unwrap();

        let files = collect_indexable_files(&root);
        let names: Vec<String> = files
            .iter()
            .map(|p| doc_indexer::relative_path(&root, p))
            .collect();
        assert!(names.contains(&"a.md".to_string()));
        assert!(names.contains(&"b.txt".to_string()));
        assert!(names.contains(&"sub/e.md".to_string()));
        assert!(!names.contains(&"d.xyz".to_string()));
        assert!(!names.iter().any(|n| n.starts_with("node_modules")));
        assert!(!names.iter().any(|n| n.starts_with(".hidden")));
        assert!(!names.contains(&"ignored.md".to_string()));
        assert!(!names.contains(&"vault_ignored.md".to_string()));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn root_ignore_checks_events() {
        let root = temp_dir("ignore");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join(".gitignore"), "secret.md\n").unwrap();

        let ignore = RootIgnore::new(&root);
        assert!(ignore.is_ignored(&root.join("secret.md")));
        assert!(ignore.is_ignored(&root.join(".git/config")));
        assert!(ignore.is_ignored(&root.join("node_modules/a.md")));
        assert!(!ignore.is_ignored(&root.join("normal.md")));
        assert!(ignore.is_ignored(&root.join("../outside.md")));

        let _ = std::fs::remove_dir_all(&root);
    }

    /// M3：挂载根扫描遵守同步范围 / 类型开关
    #[test]
    fn scan_root_respects_mount_scope_and_types() {
        use crate::models::{
            ExternalMountInput, MountScopeMode, MountSyncScope, SyncTypeSettings,
        };

        let db = Database::init(":memory:").unwrap();
        let root = temp_dir("mount-scope");
        let app_data = temp_dir("app");
        std::fs::create_dir_all(root.join("keep")).unwrap();
        std::fs::create_dir_all(root.join("skip")).unwrap();
        std::fs::write(root.join("keep/a.md"), "# A\nalpha").unwrap();
        std::fs::write(root.join("skip/b.md"), "# B\nbeta").unwrap();

        let mut scope = MountSyncScope::default();
        scope.mode = MountScopeMode::Include;
        scope.paths = vec!["keep".into()];
        let mount = db
            .create_external_mount(&ExternalMountInput {
                name: "范围".into(),
                root_path: root.to_string_lossy().to_string(),
                read_only: false,
                index_enabled: true,
                daily_mode: false,
                scan_interval: 10,
                sync_types: SyncTypeSettings::default(),
                sync_scope: scope,
            })
            .unwrap();

        let report = scan_root(
            &db,
            &app_data,
            Some(mount.id),
            &root,
            false,
            |_, _, _| {},
        )
        .unwrap();
        assert_eq!(report.files, 1, "范围外文件不应进入扫描列表");
        assert_eq!(report.indexed, 1);
        assert!(db
            .find_document_by_root_rel(Some(mount.id), "keep/a.md")
            .unwrap()
            .is_some());
        assert!(db
            .find_document_by_root_rel(Some(mount.id), "skip/b.md")
            .unwrap()
            .is_none());

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    /// 关闭同步的类型不应被扫描对账误标为 missing（旧挂载语义为 paused）
    #[test]
    fn scan_root_does_not_mark_disabled_types_missing() {
        use crate::models::{
            ExternalMountInput, MountSyncScope, SyncTypeSettings,
        };

        let db = Database::init(":memory:").unwrap();
        let root = temp_dir("mount-disabled");
        let app_data = temp_dir("app");
        std::fs::write(root.join("a.md"), "# A\nalpha").unwrap();

        let mut types = SyncTypeSettings::default();
        types.text = false;
        let mount = db
            .create_external_mount(&ExternalMountInput {
                name: "禁用文本".into(),
                root_path: root.to_string_lossy().to_string(),
                read_only: false,
                index_enabled: true,
                daily_mode: false,
                scan_interval: 10,
                sync_types: types,
                sync_scope: MountSyncScope::default(),
            })
            .unwrap();
        // 假设此前已建过该文档（例如关闭类型前索引过）
        let file = root.join("a.md");
        let out = DocIndexService::index_file(
            &db,
            &app_data,
            Some(mount.id),
            &root,
            &file,
            false,
        )
        .unwrap();

        let report = scan_root(
            &db,
            &app_data,
            Some(mount.id),
            &root,
            false,
            |_, _, _| {},
        )
        .unwrap();
        assert_eq!(report.files, 0, "禁用类型不应进入索引列表");
        assert_eq!(report.missing, 0, "禁用类型不应被标为缺失");
        let rec = db.get_document(out.note_id).unwrap().unwrap();
        assert_eq!(rec.status, "ok");

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    /// 目录事件不能被挂载同步范围/类型过滤掉（目录无扩展名）
    #[test]
    fn directory_events_are_not_dropped_by_mount_filter() {
        use crate::models::{MountSyncScope, SyncTypeSettings};

        let root = temp_dir("dir-event");
        let sub = root.join("sub");
        std::fs::create_dir_all(&sub).unwrap();

        let filter = MountPathFilter {
            root: root.clone(),
            scope: MountSyncScope::default(),
            types: SyncTypeSettings::default(),
        };
        let meta = std::fs::metadata(&sub).unwrap();
        assert_eq!(
            path_event_action(&meta, &sub, Some(&filter)),
            PathEventAction::ScanRoot,
            "目录事件应进入扫描，而非被过滤丢弃"
        );
        // 已存在文件按过滤判定
        let kept = root.join("a.md");
        let skipped = root.join("b.pdf");
        std::fs::write(&kept, "a").unwrap();
        std::fs::write(&skipped, "b").unwrap();
        let mut types = SyncTypeSettings::default();
        types.pdf = false;
        let mut filter2 = MountPathFilter {
            root: root.clone(),
            scope: MountSyncScope::default(),
            types,
        };
        filter2.scope = MountSyncScope::default();
        assert_eq!(
            path_event_action(&std::fs::metadata(&kept).unwrap(), &kept, Some(&filter2)),
            PathEventAction::IndexFile
        );
        assert_eq!(
            path_event_action(&std::fs::metadata(&skipped).unwrap(), &skipped, Some(&filter2)),
            PathEventAction::Ignore
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_root_indexes_and_marks_missing() {
        let db = Database::init(":memory:").unwrap();
        let root = temp_dir("scan");
        let app_data = temp_dir("app");
        std::fs::write(root.join("a.md"), "# A\nalpha\n").unwrap();
        std::fs::write(root.join("b.txt"), "beta text").unwrap();
        std::fs::write(root.join("c.xyz"), "skip").unwrap();

        let mut progress = Vec::new();
        let report = scan_root(&db, &app_data, None, &root, false, |cur, total, _| {
            progress.push((cur, total));
        })
        .unwrap();
        assert_eq!(report.files, 2);
        assert_eq!(report.indexed, 2);
        assert_eq!(report.failed, 0);
        assert_eq!(progress.last().copied(), Some((2, 2)));

        // 再扫一次全部 skipped
        let report2 = scan_root(&db, &app_data, None, &root, false, |_, _, _| {}).unwrap();
        assert_eq!(report2.skipped, 2);
        assert_eq!(report2.indexed, 0);

        // 删除一个文件后对账 → missing
        std::fs::remove_file(root.join("b.txt")).unwrap();
        let report3 = scan_root(&db, &app_data, None, &root, false, |_, _, _| {}).unwrap();
        assert_eq!(report3.missing, 1);
        let docs = db.list_all_documents().unwrap();
        let b = docs.iter().find(|d| d.rel_path == "b.txt").unwrap();
        assert_eq!(b.status, "missing");

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&app_data);
    }
}
