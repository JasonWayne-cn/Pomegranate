//! 外部目录挂载服务
//!
//! 设计：外部文件是唯一数据源，`notes` 表保存影子行（内容镜像），
//! 这样全文搜索（FTS5 触发器）、标签（note_tags）、双链（note_links）
//! 都能直接复用现有 note.id，无需第二套索引。
//!
//! 监听策略沿用项目既有范式：轮询 + (size, mtime) 指纹，不引入 notify crate。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tauri::{Emitter, Runtime};
use walkdir::WalkDir;

use crate::database::Database;
use crate::error::AppError;
use crate::models::{
    ExternalEntry, ExternalMount, ExternalMountInput, ExternalMountUpdate, MountNoteStatus,
    MountOpenResult, MountSaveResult, MountScanProgress, MountScanResult, MountScopeMode,
    MountSubdir, MountSyncScope, MountedDuplicate, MountedSourceRef, SyncTypeSettings,
};

use super::doc_extract::DocExtractService;
use super::excel_import::ExcelImportService;
use super::hash::{sha256_file_hex, sha256_hex};
use super::import::{extract_inline_hashtags, read_file_mtime, read_text_auto_encoding};
use super::markdown::{parse_frontmatter, set_frontmatter_tags};
use super::pdf::PdfService;

/// 同一时刻只允许一个扫描任务，避免用户手动刷新与后台轮询并发写库
static SCAN_LOCK: Mutex<()> = Mutex::new(());

/// 可索引的扩展名
const TEXT_EXTS: &[&str] = &["md", "markdown", "txt", "text"];
const PDF_EXTS: &[&str] = &["pdf"];
const EPUB_EXTS: &[&str] = &["epub"];
const WORD_EXTS: &[&str] = &["docx", "docm", "doc"];
const SLIDE_EXTS: &[&str] = &["pptx", "pptm"];
const SHEET_EXTS: &[&str] = &["xlsx", "xls", "xlsm", "xlsb", "ods", "csv", "tsv"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MountFileKind {
    Text,
    Pdf,
    Epub,
    Word,
    Slide,
    Sheet,
}

impl MountFileKind {
    fn is_binary(self) -> bool {
        !matches!(self, Self::Text)
    }

    fn category(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Pdf => "pdf",
            Self::Epub => "epub",
            Self::Word => "word",
            Self::Slide => "slide",
            Self::Sheet => "sheet",
        }
    }
}

fn type_enabled(settings: &SyncTypeSettings, kind: MountFileKind) -> bool {
    settings.enabled_category(kind.category())
}

fn extensions_for_category(category: &str) -> &'static [&'static str] {
    match category {
        "text" => TEXT_EXTS,
        "pdf" => PDF_EXTS,
        "epub" => EPUB_EXTS,
        "word" => WORD_EXTS,
        "slide" => SLIDE_EXTS,
        "sheet" => SHEET_EXTS,
        _ => &[],
    }
}

fn classify_ext(ext: &str) -> Option<MountFileKind> {
    if TEXT_EXTS.contains(&ext) {
        Some(MountFileKind::Text)
    } else if PDF_EXTS.contains(&ext) {
        Some(MountFileKind::Pdf)
    } else if EPUB_EXTS.contains(&ext) {
        Some(MountFileKind::Epub)
    } else if WORD_EXTS.contains(&ext) {
        Some(MountFileKind::Word)
    } else if SLIDE_EXTS.contains(&ext) {
        Some(MountFileKind::Slide)
    } else if SHEET_EXTS.contains(&ext) {
        Some(MountFileKind::Sheet)
    } else {
        None
    }
}

fn source_type_for(ext: &str, kind: MountFileKind) -> String {
    match kind {
        MountFileKind::Text => {
            if ext == "txt" || ext == "text" {
                "txt".to_string()
            } else {
                "md".to_string()
            }
        }
        _ => ext.to_string(),
    }
}

/// 纯文本 → 简单 HTML（Tiptap 期望）
fn text_to_paragraph_html(text: &str) -> String {
    if text.trim().is_empty() {
        return String::new();
    }
    text.split("\n\n")
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .map(|p| {
            let escaped = p
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
                .replace('\'', "&#39;")
                .replace('\n', "<br/>");
            format!("<p>{}</p>", escaped)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 抽取二进制文档正文；失败时返回面向用户的错误
fn extract_binary_content(
    path: &Path,
    kind: MountFileKind,
    settings: &SyncTypeSettings,
) -> Result<String, AppError> {
    match kind {
        MountFileKind::Pdf => {
            let text = extract_pdf_index_text(path, settings.ocr)?;
            Ok(text_to_paragraph_html(&text))
        }
        MountFileKind::Epub => crate::services::epub::EpubService::extract_index_html(path),
        MountFileKind::Word => {
            let text = DocExtractService::extract_word_text(path)?;
            if text.trim().is_empty() {
                return Err(AppError::Custom("Word 文件没有可抽取的文本".into()));
            }
            Ok(text_to_paragraph_html(&text))
        }
        MountFileKind::Slide => {
            let text = DocExtractService::extract_presentation_text(path)?;
            if text.trim().is_empty() {
                return Err(AppError::Custom("PowerPoint 文件没有可抽取的文本".into()));
            }
            Ok(text_to_paragraph_html(&text))
        }
        MountFileKind::Sheet => {
            let (markdown, _truncated) =
                ExcelImportService::extract_markdown(&path.to_string_lossy())?;
            Ok(markdown)
        }
        MountFileKind::Text => Err(AppError::Custom("不是二进制文档".into())),
    }
}

/// PDF 索引文本：优先 PDFium 的阅读顺序；扫描件在开启 OCR 时用本地引擎兜底。
fn extract_pdf_index_text(path: &Path, ocr_enabled: bool) -> Result<String, AppError> {
    #[cfg(desktop)]
    {
        if let Ok(layout) = crate::services::pdf_layout::PdfLayoutService::extract(path, 0) {
            let text = layout.plain_text();
            if text.chars().count() >= 20 {
                return Ok(text);
            }
        }
    }

    let text = PdfService::extract_text_only(path)?;
    if text.chars().count() >= 20 || !ocr_enabled {
        return Ok(text);
    }

    #[cfg(desktop)]
    {
        if crate::services::ocr::is_available() {
            match ocr_pdf_text(path) {
                Ok(ocr) if !ocr.trim().is_empty() => return Ok(ocr),
                Ok(_) => {}
                Err(e) => log::warn!("[mount] OCR 失败 {}: {}", path.display(), e),
            }
        }
    }

    Ok(text)
}

/// 扫描件 PDF → 前 N 页渲染成 PNG → 逐页 OCR。索引场景限 10 页，避免慢到拖垮扫描轮询。
#[cfg(desktop)]
fn ocr_pdf_text(path: &Path) -> Result<String, String> {
    let tmp_root = std::env::temp_dir().join(format!(
        "kb_mount_ocr_{}_{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&tmp_root).map_err(|e| format!("创建 OCR 临时目录失败: {e}"))?;
    let pngs = crate::services::pdf::render_pdf_to_pngs(path, &tmp_root, 10)?;
    let mut parts = Vec::new();
    for png in &pngs {
        if let Ok(text) = crate::services::ocr::recognize_image(png) {
            if !text.trim().is_empty() {
                parts.push(text);
            }
        }
        let _ = std::fs::remove_file(png);
    }
    let _ = std::fs::remove_dir_all(&tmp_root);
    Ok(parts.join("\n\n"))
}

fn ext_lower(path: &Path) -> String {
    path.extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default()
}

/// Office 临时/锁文件不参与索引：
/// - `~$文档.docx`：Word / Excel / PowerPoint 打开文档时生成的锁文件
/// - `~*.tmp`：`~WRL0001.tmp` / `~WRD0000.tmp` 等复制临时文件
/// - `.~lock.文档.odt#`：LibreOffice 锁文件
fn should_skip_file(path: &Path) -> bool {
    let name = match path.file_name().and_then(|s| s.to_str()) {
        Some(name) => name.to_ascii_lowercase(),
        None => return false,
    };
    name.starts_with("~$")
        || name.starts_with(".~lock.")
        || (name.starts_with('~') && name.ends_with(".tmp"))
}

/// 相对路径版本，用于过滤库中已有的索引行
fn should_skip_rel(rel: &str) -> bool {
    should_skip_file(Path::new(rel))
}

/// 跳过点目录 / node_modules，避免把 .git / .obsidian / 依赖目录当文档
fn should_skip_dir(entry: &walkdir::DirEntry) -> bool {
    if entry.depth() == 0 || !entry.file_type().is_dir() {
        return false;
    }
    match entry.file_name().to_str() {
        Some(name) => name.starts_with('.') || name == "node_modules",
        None => false,
    }
}

/// 从 Markdown 正文提取第一个 `# 标题`
fn extract_title(content: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("# ") {
            let title = trimmed.trim_start_matches('#').trim().to_string();
            if !title.is_empty() {
                return Some(title);
            }
        }
        if trimmed.is_empty() || trimmed == "---" {
            continue;
        }
        if !trimmed.starts_with('#') && !trimmed.starts_with("---") {
            break;
        }
    }
    None
}

/// 相对路径统一使用 `/`
fn rel_path_of(file: &Path, root: &Path) -> String {
    file.strip_prefix(root)
        .ok()
        .map(|p| {
            p.components()
                .filter_map(|c| c.as_os_str().to_str())
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_default()
}

/// 相对路径的父目录（`a/b/c.md` → `a/b`）
fn parent_rel(rel: &str) -> String {
    rel.rsplit_once('/').map(|(p, _)| p.to_string()).unwrap_or_default()
}

/// 把 DB 里的相对路径（`/` 分隔）拼成平台原生路径。
fn join_rel(root: &Path, rel: &str) -> PathBuf {
    rel.split('/')
        .filter(|part| !part.is_empty())
        .fold(root.to_path_buf(), |p, part| p.join(part))
}

fn normalize_path_for_compare(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    s.trim_end_matches('/').to_lowercase()
}

fn paths_overlap(a: &Path, b: &Path) -> bool {
    let a = normalize_path_for_compare(a);
    let b = normalize_path_for_compare(b);
    a == b || a.starts_with(&format!("{}/", b)) || b.starts_with(&format!("{}/", a))
}

// ─── 子文件夹同步范围 ───────────────────────────

/// 归一化相对目录：统一 `/`、去掉空段与 `.`，拒绝 `..`。
fn normalize_scope_path(raw: &str) -> Option<String> {
    let replaced = raw.trim().replace('\\', "/");
    let mut parts = Vec::new();
    for part in replaced.split('/') {
        let part = part.trim();
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return None;
        }
        parts.push(part);
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

fn path_key(path: &str) -> String {
    if cfg!(windows) {
        path.to_lowercase()
    } else {
        path.to_string()
    }
}

/// `path` 是否等于 `prefix` 或位于其子树内。
fn path_is_same_or_child(path: &str, prefix: &str) -> bool {
    let path = path_key(path.trim_matches('/'));
    let prefix = path_key(prefix.trim_matches('/'));
    if prefix.is_empty() {
        return true;
    }
    path == prefix
        || path
            .strip_prefix(&prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn normalize_scope(mut scope: MountSyncScope) -> Result<MountSyncScope, AppError> {
    let mut cleaned: Vec<String> = Vec::new();
    for raw in &scope.paths {
        let Some(path) = normalize_scope_path(raw) else {
            continue;
        };
        if !cleaned
            .iter()
            .any(|existing| path_is_same_or_child(&path, existing))
        {
            cleaned.push(path);
        }
    }
    cleaned.sort();
    scope.paths = cleaned;

    if scope.mode == MountScopeMode::Include && scope.paths.is_empty() && !scope.root_files {
        return Err(AppError::InvalidInput(
            "白名单模式至少选择一个子文件夹，或开启「根目录直属文件」。如果不想同步任何内容，请移除该挂载。"
                .into(),
        ));
    }
    Ok(scope)
}

/// 目录是否允许继续向下遍历。
fn scope_dir_allowed(scope: &MountSyncScope, rel_dir: &str) -> bool {
    let rel = rel_dir.trim_matches('/');
    match scope.mode {
        MountScopeMode::All => true,
        MountScopeMode::Include => {
            // 根目录本身必须进入，否则无法发现被选中的子目录。
            if rel.is_empty() {
                return true;
            }
            scope
                .paths
                .iter()
                .any(|path| path_is_same_or_child(rel, path) || path_is_same_or_child(path, rel))
        }
        MountScopeMode::Exclude => !scope
            .paths
            .iter()
            .any(|path| path_is_same_or_child(rel, path)),
    }
}

/// 文件是否允许索引（按所在目录 + 根目录文件开关判定）。
fn scope_file_allowed(scope: &MountSyncScope, rel_file: &str) -> bool {
    let parent = parent_rel(rel_file.trim_matches('/'));
    if parent.is_empty() {
        return scope.root_files;
    }
    match scope.mode {
        MountScopeMode::All => true,
        MountScopeMode::Include => scope
            .paths
            .iter()
            .any(|path| path_is_same_or_child(&parent, path)),
        MountScopeMode::Exclude => !scope
            .paths
            .iter()
            .any(|path| path_is_same_or_child(&parent, path)),
    }
}

/// 旧挂载配置（同步范围 + 类型开关）对新内核扫描/监听的过滤适配（M3）。
///
/// 新内核 `file_watch` 扫挂载根时复用旧挂载的 `sync_scope` / `sync_types` 语义，
/// 保证切换到事件驱动后不会把范围外或暂停同步的文件索引进库。
pub struct MountPathFilter {
    pub root: PathBuf,
    pub scope: MountSyncScope,
    pub types: SyncTypeSettings,
}

impl MountPathFilter {
    /// root_id 对应一个非内置挂载根时返回过滤配置；内置托管根/未知根返回 None（不过滤）。
    pub fn for_root(db: &Database, root_id: Option<i64>) -> Option<Self> {
        let rid = root_id?;
        if db.is_builtin_root(rid).unwrap_or(false) {
            return None;
        }
        let mount = db.get_external_mount_by_id(rid).ok().flatten()?;
        Some(Self {
            root: PathBuf::from(mount.root_path),
            scope: mount.sync_scope,
            types: mount.sync_types,
        })
    }

    /// 路径是否应被新内核索引（类型开关 + 同步范围）
    pub fn allows_path(&self, path: &Path) -> bool {
        let rel = rel_path_of(path, &self.root);
        if rel.is_empty() {
            return false;
        }
        self.allows_rel(&rel)
    }

    /// 相对路径是否符合同步范围与类型开关（不看磁盘存在性，用于对账缺失判定）
    pub fn allows_rel(&self, rel: &str) -> bool {
        let ext = Path::new(rel)
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let Some(kind) = classify_ext(&ext) else {
            return false;
        };
        if !type_enabled(&self.types, kind) {
            return false;
        }
        scope_file_allowed(&self.scope, rel.trim_matches('/'))
    }
}

/// WalkDir 剪枝谓词：目录按同步范围剪枝；文件不在剪枝阶段过滤。
///
/// 文件必须留给后续 `scope_file_allowed` 判定。否则白名单（Include）模式下
/// 根目录直属文件的相对路径既不等于也不包含于任何选中子目录，
/// 会被当作"范围外目录"直接剪掉，导致新文件漏检、已有根目录文档被误标缺失。
fn walk_entry_allowed(scope: &MountSyncScope, root: &Path, entry: &walkdir::DirEntry) -> bool {
    if should_skip_dir(entry) {
        return false;
    }
    if !entry.file_type().is_dir() {
        return true;
    }
    scope_dir_allowed(scope, &rel_path_of(entry.path(), root))
}

/// 删除当前范围之外的影子文档（只删数据库行，不动磁盘文件）。
fn delete_out_of_scope_notes(
    db: &Database,
    mount_id: i64,
    scope: &MountSyncScope,
) -> Result<usize, AppError> {
    let rows = db.list_external_path_index(mount_id)?;
    let ids: Vec<i64> = rows
        .into_iter()
        .filter(|row| !scope_file_allowed(scope, &row.rel_path))
        .map(|row| row.id)
        .collect();
    db.delete_notes_by_ids(&ids)
}

/// 列出 `root` 下 `rel_path` 这一层的直接子文件夹（不下钻）。
///
/// 只返回普通目录；跳过点目录与 `node_modules`，不跟随符号链接。
fn list_subdirs_under(root: &Path, rel_path: Option<&str>) -> Result<Vec<MountSubdir>, AppError> {
    let rel = rel_path.map(str::trim).unwrap_or("");
    let rel_norm = if rel.is_empty() {
        String::new()
    } else {
        normalize_scope_path(rel)
            .ok_or_else(|| AppError::InvalidInput("子文件夹路径非法".into()))?
    };

    let dir = if rel_norm.is_empty() {
        root.to_path_buf()
    } else {
        let native = rel_norm.replace('/', &std::path::MAIN_SEPARATOR.to_string());
        let candidate = root.join(native);
        let canonical = std::fs::canonicalize(&candidate)?;
        if !canonical.starts_with(root) {
            return Err(AppError::InvalidInput(
                "不允许访问挂载目录之外的路径".into(),
            ));
        }
        canonical
    };
    if !dir.is_dir() {
        return Err(AppError::InvalidInput(format!(
            "不是文件夹: {}",
            dir.display()
        )));
    }

    let mut out = Vec::new();
    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if !file_type.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "node_modules" {
            continue;
        }
        let child_rel = if rel_norm.is_empty() {
            name.clone()
        } else {
            format!("{rel_norm}/{name}")
        };
        let has_children = std::fs::read_dir(entry.path())
            .map(|children| {
                children.filter_map(|child| child.ok()).any(|child| {
                    child
                        .file_type()
                        .map(|kind| kind.is_dir())
                        .unwrap_or(false)
                        && !child
                            .file_name()
                            .to_string_lossy()
                            .starts_with('.')
                        && child.file_name().to_string_lossy() != "node_modules"
                })
            })
            .unwrap_or(false);
        out.push(MountSubdir {
            name,
            rel_path: child_rel,
            has_children,
        });
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(out)
}

pub struct MountService;

impl MountService {
    /// 新增挂载点：校验目录、禁止嵌套/重复挂载
    pub fn add_mount(
        db: &Database,
        input: &ExternalMountInput,
    ) -> Result<ExternalMount, AppError> {
        let name = input.name.trim();
        if name.is_empty() {
            return Err(AppError::InvalidInput("挂载名称不能为空".into()));
        }
        if input.root_path.trim().is_empty() {
            return Err(AppError::InvalidInput("目录路径不能为空".into()));
        }

        let raw = Path::new(input.root_path.trim());
        if !raw.is_dir() {
            return Err(AppError::InvalidInput(format!(
                "目录不存在或不是文件夹: {}",
                raw.display()
            )));
        }
        let root = std::fs::canonicalize(raw)?;

        // 拒绝驱动器根目录 / 文件系统根
        if root.parent().is_none() || root.components().count() <= 1 {
            return Err(AppError::InvalidInput(
                "不能挂载磁盘根目录，请选择具体文件夹".into(),
            ));
        }

        for existing in db.list_external_mounts()? {
            if paths_overlap(&root, Path::new(&existing.root_path)) {
                return Err(AppError::InvalidInput(format!(
                    "与已挂载目录重叠: {}（{}）",
                    existing.root_path, existing.name
                )));
            }
        }

        let mut normalized = input.clone();
        normalized.name = name.to_string();
        normalized.root_path = root.to_string_lossy().to_string();
        normalized.scan_interval = normalized.scan_interval.clamp(2, 3600);
        normalized.sync_scope = normalize_scope(input.sync_scope.clone())?;
        db.create_external_mount(&normalized)
    }

    /// 更新挂载点设置（同步间隔、只读、自动索引、名称）
    pub fn update_mount(
        db: &Database,
        id: i64,
        input: &ExternalMountUpdate,
    ) -> Result<ExternalMount, AppError> {
        let mut normalized = input.clone();
        if let Some(name) = input.name.as_deref() {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                return Err(AppError::InvalidInput("挂载名称不能为空".into()));
            }
            normalized.name = Some(trimmed.to_string());
        }
        if let Some(sec) = input.scan_interval {
            normalized.scan_interval = Some(sec.clamp(2, 3600));
        }
        if let Some(scope) = input.sync_scope.as_ref() {
            normalized.sync_scope = Some(normalize_scope(scope.clone())?);
        }

        let old = db
            .get_external_mount_by_id(id)?
            .ok_or_else(|| AppError::NotFound(format!("挂载点 {} 不存在", id)))?;

        db.update_external_mount_settings(id, &normalized)?;

        // 范围变化：移出范围的影子文档立即从程序里删除（磁盘原文件不动）。
        if let Some(scope) = normalized.sync_scope.as_ref() {
            match delete_out_of_scope_notes(db, id, scope) {
                Ok(n) if n > 0 => log::info!(
                    "[mount] 同步范围更新：删除 {} 篇移出范围的影子文档",
                    n
                ),
                Ok(_) => {}
                Err(e) => log::warn!("[mount] 清理范围外影子文档失败: {}", e),
            }
        }

        // 类型开关变化：关闭时把已索引文档标记 paused；重新开启时清空状态等待重抽
        if let Some(new_types) = normalized.sync_types.as_ref() {
            for category in ["text", "pdf", "epub", "word", "slide", "sheet"] {
                let was = old.sync_types.enabled_category(category);
                let now = new_types.enabled_category(category);
                if was != now {
                    let exts = extensions_for_category(category);
                    db.set_external_notes_paused(id, exts, !now)?;
                }
            }
        }

        db.get_external_mount_by_id(id)?
            .ok_or_else(|| AppError::NotFound(format!("挂载点 {} 不存在", id)))
    }

    /// 删除挂载点：删除索引与影子文档（磁盘上的原始文件不受影响）。
    pub fn remove_mount(db: &Database, id: i64) -> Result<(), AppError> {
        db.delete_external_mount(id)
    }

    pub fn list_entries(db: &Database, mount_id: i64) -> Result<Vec<ExternalEntry>, AppError> {
        db.list_external_entries(mount_id)
    }

    /// 懒加载浏览挂载目录的直接子文件夹（不下钻）。
    pub fn list_subdirs(
        db: &Database,
        mount_id: i64,
        rel_path: Option<&str>,
    ) -> Result<Vec<MountSubdir>, AppError> {
        let mount = db
            .get_external_mount_by_id(mount_id)?
            .ok_or_else(|| AppError::NotFound(format!("挂载点 {} 不存在", mount_id)))?;
        let root = std::fs::canonicalize(&mount.root_path)?;
        list_subdirs_under(&root, rel_path)
    }

    /// 添加挂载点前预览子文件夹（此时尚无 mount id，用绝对路径）。
    pub fn list_subdirs_at(
        root_path: &str,
        rel_path: Option<&str>,
    ) -> Result<Vec<MountSubdir>, AppError> {
        let trimmed = root_path.trim();
        if trimmed.is_empty() {
            return Err(AppError::InvalidInput("目录路径不能为空".into()));
        }
        let raw = Path::new(trimmed);
        if !raw.is_dir() {
            return Err(AppError::InvalidInput(format!(
                "目录不存在或不是文件夹: {}",
                raw.display()
            )));
        }
        let root = std::fs::canonicalize(raw)?;
        list_subdirs_under(&root, rel_path)
    }

    /// 批量解析挂载影子文档的原文件路径（「导入为原生文档」用）。
    pub fn resolve_sources(
        db: &Database,
        note_ids: &[i64],
    ) -> Result<Vec<MountedSourceRef>, AppError> {
        db.resolve_mounted_sources(note_ids)
    }

    /// 导入前预检：找出待导入文件里已经在挂载目录中建过影子文档的项。
    ///
    /// 两条导入链路（用户导入 / 挂载扫描）互不共享唯一键，这里用
    /// 「挂载根 + 相对路径」还原原文件绝对路径，与用户选中的文件做规范化比对。
    /// 命中不代表错误——调用方应提示用户选择「打开原文件」或「仍然导入」。
    pub fn find_duplicates_for_paths(
        db: &Database,
        paths: &[String],
    ) -> Result<Vec<MountedDuplicate>, AppError> {
        let mounts = db.list_external_mounts()?;
        if mounts.is_empty() {
            return Ok(Vec::new());
        }

        let mut out = Vec::new();
        for input in paths {
            let input_path = PathBuf::from(input);
            let input_canon = std::fs::canonicalize(&input_path).unwrap_or(input_path);

            for mount in &mounts {
                let root = PathBuf::from(&mount.root_path);
                let root_canon = std::fs::canonicalize(&root).unwrap_or(root);
                let Ok(rel_path) = input_canon.strip_prefix(&root_canon) else {
                    continue;
                };
                let rel = rel_path
                    .components()
                    .filter_map(|c| c.as_os_str().to_str())
                    .collect::<Vec<_>>()
                    .join("/");
                if rel.is_empty() {
                    continue;
                }
                if let Some(hit) = db.find_mounted_entry_by_rel_path(mount.id, &rel, input)? {
                    out.push(hit);
                    // 嵌套挂载时同一文件可能同时命中父/子目录，取第一个即可
                    break;
                }
            }
        }
        Ok(out)
    }

    /// 清理磁盘上已经不存在的外部目录镜像（含其影子文档）。
    ///
    /// 用户在资源管理器里删除/移动外部目录后，后台扫描只会把文件标记为"缺失"，
    /// 镜像文件夹会一直留在文档树里（删除又会被"镜像文件夹不能删除"挡住）。
    /// 这里按磁盘存在性把整棵消失的镜像子树清掉，返回删除的文件夹数。
    /// 挂载根不可访问时不做任何清理——整个挂载点是否移除由用户决定。
    pub fn purge_vanished_external_dirs(
        db: &Database,
        mount: &ExternalMount,
    ) -> Result<usize, AppError> {
        let root = Path::new(&mount.root_path);
        if !root.is_dir() {
            return Ok(0);
        }
        let folders = db.list_external_mirror_folders(mount.id)?;
        if folders.is_empty() {
            return Ok(0);
        }
        let vanished: Vec<i64> = folders
            .into_iter()
            .filter(|(_, rel)| !join_rel(root, rel).is_dir())
            .map(|(id, _)| id)
            .collect();
        if vanished.is_empty() {
            return Ok(0);
        }
        let (notes, folders_deleted) = db.purge_external_folders(mount.id, &vanished)?;
        log::info!(
            "[mount] {}: 清理磁盘已删除的镜像目录 {} 个（影子文档 {} 篇，子文件夹 {} 个）",
            mount.name,
            vanished.len(),
            notes,
            folders_deleted
        );
        Ok(folders_deleted.max(vanished.len()))
    }

    /// M1 双写：把一轮扫描得到的磁盘文件同步进新索引内核
    /// （documents / note_chunks / chunk_fts），并标记已消失文档为 missing。
    ///
    /// 返回 `(indexed_attempts, failed, missing)`；索引失败的明细记日志不中断。
    pub fn sync_mount_documents_index(
        db: &Database,
        data_dir: &Path,
        mount: &ExternalMount,
        root: &Path,
        files: &[PathBuf],
    ) -> (usize, usize, usize) {
        let mut indexed = 0usize;
        let mut failed = 0usize;
        let mut seen: HashSet<String> = HashSet::with_capacity(files.len());
        for file in files {
            let rel = rel_path_of(file, root);
            if rel.is_empty() {
                continue;
            }
            seen.insert(rel.clone());
            let ext = ext_lower(file);
            let Some(kind) = classify_ext(&ext) else {
                continue;
            };
            if !type_enabled(&mount.sync_types, kind) {
                continue;
            }
            match super::doc_indexer::DocIndexService::index_file(
                db,
                data_dir,
                Some(mount.id),
                root,
                file,
                false,
            ) {
                Ok(_) => indexed += 1,
                Err(e) => {
                    failed += 1;
                    log::warn!("[mount] 双写索引失败 {}: {}", rel, e);
                }
            }
        }

        let mut missing = 0usize;
        if let Ok(docs) = db.list_documents_by_root(mount.id) {
            for d in docs {
                if d.status == "ok" && !seen.contains(&d.rel_path) {
                    if super::doc_indexer::DocIndexService::mark_missing(
                        db,
                        Some(mount.id),
                        &d.rel_path,
                    )
                    .is_ok()
                    {
                        missing += 1;
                    }
                }
            }
        }
        (indexed, failed, missing)
    }

    /// M1：按挂载同步范围与类型开关遍历根目录并增量索引（启动后台对账用）。
    pub fn reconcile_mount_index(
        db: &Database,
        data_dir: &Path,
        mount: &ExternalMount,
    ) -> Result<(usize, usize), AppError> {
        let root = PathBuf::from(&mount.root_path);
        if !root.is_dir() {
            return Err(AppError::Custom(format!(
                "目录不可访问: {}",
                mount.root_path
            )));
        }
        let files: Vec<PathBuf> = WalkDir::new(&root)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|e| walk_entry_allowed(&mount.sync_scope, &root, e))
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_type().is_file()
                    && !should_skip_file(e.path())
                    && classify_ext(&ext_lower(e.path())).is_some()
                    && scope_file_allowed(&mount.sync_scope, &rel_path_of(e.path(), &root))
            })
            .map(|e| e.path().to_path_buf())
            .collect();
        let (indexed, failed, _) = Self::sync_mount_documents_index(db, data_dir, mount, &root, &files);
        Ok((indexed, failed))
    }

    /// 扫描一个挂载点，增量更新影子文档
    pub fn scan_mount<R: Runtime, E: Emitter<R>>(
        db: &Database,
        data_dir: &Path,
        mount: &ExternalMount,
        emitter: &E,
        emit_progress: bool,
    ) -> Result<MountScanResult, AppError> {
        let _guard = SCAN_LOCK
            .lock()
            .map_err(|e| AppError::Custom(format!("扫描锁损坏: {}", e)))?;

        let mut result = MountScanResult {
            mount_id: mount.id,
            ..Default::default()
        };

        let root = PathBuf::from(&mount.root_path);
        if !root.is_dir() {
            result
                .errors
                .push(format!("目录不可访问: {}", mount.root_path));
            return Ok(result);
        }

        // 先清掉磁盘上已经不存在的镜像目录，避免它们以"空壳 + 缺失文档"
        // 的形式继续留在文档树里（手动扫描 / 轮询扫描都会走到这里）。
        match Self::purge_vanished_external_dirs(db, mount) {
            Ok(_) => {}
            Err(e) => result
                .errors
                .push(format!("清理已删除的外部目录失败: {}", e)),
        }

        let files: Vec<PathBuf> = WalkDir::new(&root)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|e| walk_entry_allowed(&mount.sync_scope, &root, e))
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_type().is_file()
                    && !should_skip_file(e.path())
                    && classify_ext(&ext_lower(e.path())).is_some()
                    && scope_file_allowed(
                        &mount.sync_scope,
                        &rel_path_of(e.path(), &root),
                    )
            })
            .map(|e| e.path().to_path_buf())
            .collect();

        let total = files.len();
        let mut seen_ids: Vec<i64> = Vec::with_capacity(total);

        // 本轮磁盘上仍然存在的相对路径（含被类型开关暂停的文件）。
        // 用于判断某条影子文档的旧路径是否已经消失，从而参与"移动匹配"。
        let disk_rels: HashSet<String> = files
            .iter()
            .filter_map(|f| {
                let rel = rel_path_of(f, &root);
                if rel.is_empty() {
                    None
                } else {
                    Some(rel)
                }
            })
            .collect();

        // 外部移动/归档识别：按 (mtime, size) 给"磁盘上已不存在的旧路径文档"建索引。
        // 同指纹只对应一条文档时才认定为移动，避免把同大小同时间的多份文件配错。
        // Office 临时/锁文件曾在旧版本被按扩展名误索引，这里清掉这些影子文档，
        // 否则它们会以"缺失"状态留在挂载文件树里。
        let (path_index, stale_temp_rows): (Vec<_>, Vec<_>) = db
            .list_external_path_index(mount.id)
            .unwrap_or_default()
            .into_iter()
            .partition(|row| !should_skip_rel(&row.rel_path));

        // 范围外文档：本轮不扫描，且要从程序里删除（磁盘原文件不动）。
        // 先算出来，避免它们进入"移动匹配"被误当成被移动的文档。
        let out_of_scope_ids: Vec<i64> = path_index
            .iter()
            .filter(|row| !scope_file_allowed(&mount.sync_scope, &row.rel_path))
            .map(|row| row.id)
            .collect();
        let path_index: Vec<_> = path_index
            .into_iter()
            .filter(|row| scope_file_allowed(&mount.sync_scope, &row.rel_path))
            .collect();

        for row in stale_temp_rows {
            match db.delete_note(row.id) {
                Ok(_) => log::info!("[mount] 清理临时文件索引: {}", row.rel_path),
                Err(e) => result
                    .errors
                    .push(format!("清理临时文件索引失败 {}: {}", row.rel_path, e)),
            }
        }
        let mut movable_by_fingerprint: HashMap<(i64, i64), Vec<_>> = HashMap::new();
        // 内容指纹相同的旧路径文档（用于 mtime 被外部复制/归档工具刷新的场景）
        let mut movable_by_hash: HashMap<String, Vec<_>> = HashMap::new();
        for row in path_index {
            if disk_rels.contains(&row.rel_path) {
                continue;
            }
            if let (Some(mtime), Some(size)) = (row.mtime, row.size) {
                movable_by_fingerprint
                    .entry((mtime, size))
                    .or_default()
                    .push(row.clone());
            }
            if let Some(hash) = row.source_hash.as_deref().filter(|h| !h.is_empty()) {
                movable_by_hash
                    .entry(hash.to_string())
                    .or_default()
                    .push(row);
            }
        }
        let mut relocated_ids: HashSet<i64> = HashSet::new();

        for (idx, file) in files.iter().enumerate() {
            let ext = ext_lower(file);
            let kind = match classify_ext(&ext) {
                Some(k) => k,
                None => continue,
            };
            // 类型被关闭：跳过索引；已索引的 paused 文档不会被 mark_missing 标记缺失
            if !type_enabled(&mount.sync_types, kind) {
                continue;
            }
            let rel = rel_path_of(file, &root);
            if rel.is_empty() {
                continue;
            }
            let file_name = file
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let stem = file
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "未命名".to_string());

            if emit_progress {
                let _ = emitter.emit(
                    "mount:scan-progress",
                    MountScanProgress {
                        mount_id: mount.id,
                        current: idx + 1,
                        total,
                        file_name: file_name.clone(),
                    },
                );
            }

            let meta = match std::fs::metadata(file) {
                Ok(m) => m,
                Err(e) => {
                    result.errors.push(format!("{}: 读取元数据失败 - {}", rel, e));
                    continue;
                }
            };
            let mtime = read_file_mtime(file).unwrap_or(0);
            let size = meta.len() as i64;

            let existing = match db.find_external_note(mount.id, &rel) {
                Ok(v) => v,
                Err(e) => {
                    result.errors.push(format!("{}: 去重查询失败 - {}", rel, e));
                    continue;
                }
            };

            // 外部归档/改名：新路径查不到影子文档时，用 (size, mtime) 匹配
            // 磁盘上已不存在的旧路径文档。命中即沿用原 note id，并把镜像文件夹
            // 挪到新位置；内容没变，不需要重新抽取。
            if existing.is_none() {
                if let Some(candidate) = movable_by_fingerprint
                    .get(&(mtime, size))
                    .and_then(|list| {
                        let mut iter = list
                            .iter()
                            .filter(|r| !relocated_ids.contains(&r.id))
                            .filter(|r| {
                                // 文件类型变了（如 pdf → docx）不算移动
                                r.source_type
                                    .as_deref()
                                    .and_then(|t| classify_ext(&t.to_ascii_lowercase()))
                                    .map(|k| k == kind)
                                    .unwrap_or(true)
                            });
                        let first = iter.next()?;
                        // 多份同指纹文件同时移动时无法判断对应关系 → 放弃匹配
                        if iter.next().is_some() {
                            None
                        } else {
                            Some(first.clone())
                        }
                    })
                {
                    let folder_id = db
                        .ensure_external_folder(
                            mount.id,
                            mount.root_folder_id,
                            &parent_rel(&rel),
                        )
                        .unwrap_or(mount.root_folder_id);
                    if db
                        .relocate_external_note(candidate.id, &rel, folder_id)
                        .is_ok()
                    {
                        relocated_ids.insert(candidate.id);
                        seen_ids.push(candidate.id);
                        result.updated += 1;
                        result.scanned += 1;
                        continue;
                    }
                }
            }

            // 源文件 size/mtime 未变 → 跳过抽取
            if let Some(row) = &existing {
                if row.source_hash.is_some()
                    && row.source_mtime == Some(mtime)
                    && row.source_size == Some(size)
                {
                    seen_ids.push(row.id);
                    result.unchanged += 1;
                    continue;
                }
                // 二进制文档：影子文档被用户编辑过 + 原文件变了 → 不覆盖，标记陈旧
                if kind.is_binary() && row.user_edited() {
                    let _ = db.mark_external_stale(
                        row.id,
                        Some("原文件已更新，但影子文档有本地编辑，未自动覆盖"),
                    );
                    seen_ids.push(row.id);
                    result.stale += 1;
                    result.scanned += 1;
                    continue;
                }
            }

            let folder_id = db
                .ensure_external_folder(mount.id, mount.root_folder_id, &parent_rel(&rel))
                .unwrap_or(mount.root_folder_id);
            let abs_path = file.to_string_lossy().to_string();

            // 抽取正文 + 原文件指纹
            let (_content, source_hash, title, fm_tags, body) = match kind {
                MountFileKind::Text => {
                    let content = match read_text_auto_encoding(file) {
                        Ok(c) => c,
                        Err(e) => {
                            result.errors.push(format!("{}: 读取失败 - {}", rel, e));
                            if let Some(row) = &existing {
                                seen_ids.push(row.id);
                            }
                            continue;
                        }
                    };
                    let source_hash = sha256_hex(&content);
                    let (fm, body) = parse_frontmatter(&content);
                    let title = fm
                        .as_ref()
                        .and_then(|f| f.title.clone())
                        .or_else(|| extract_title(&body))
                        .unwrap_or_else(|| stem.clone());
                    let tags = fm.as_ref().map(|f| f.tags.clone());
                    (content, source_hash, title, tags, body)
                }
                _ => {
                    let source_hash = match sha256_file_hex(file) {
                        Ok(h) => h,
                        Err(e) => {
                            result
                                .errors
                                .push(format!("{}: 计算文件指纹失败 - {}", rel, e));
                            if let Some(row) = &existing {
                                seen_ids.push(row.id);
                            }
                            continue;
                        }
                    };
                    match extract_binary_content(file, kind, &mount.sync_types) {
                        Ok(content) => (content, source_hash, stem.clone(), None, String::new()),
                        Err(e) => {
                            let err_msg = e.to_string();
                            result
                                .errors
                                .push(format!("{}: 抽取失败 - {}", rel, err_msg));
                            result.stale += 1;
                            if let Some(row) = &existing {
                                // 记录本轮指纹，避免每 10 秒重复解析坏文件；
                                // 用户可在编辑器里手动「重新抽取」。
                                let _ = db.set_external_source_fingerprint(
                                    row.id,
                                    &source_hash,
                                    mtime,
                                    size,
                                );
                                let _ = db.set_external_index_status(
                                    row.id,
                                    "failed",
                                    Some(&err_msg),
                                    true,
                                );
                                seen_ids.push(row.id);
                            } else {
                                // 建一条空占位，让文件在树里可见并显示错误
                                let empty = String::new();
                                let empty_hash = sha256_hex(&empty);
                                if let Ok((id, _)) = db.upsert_external_note(
                                    mount.id,
                                    &rel,
                                    folder_id,
                                    &stem,
                                    &empty,
                                    &source_hash,
                                    &empty_hash,
                                    &empty_hash,
                                    mtime,
                                    size,
                                    Some(&abs_path),
                                    Some(&ext),
                                    Some("failed"),
                                    Some(&err_msg),
                                    true,
                                ) {
                                    seen_ids.push(id);
                                    result.added += 1;
                                }
                            }
                            continue;
                        }
                    }
                }
            };

            // M3：不再写 notes.content 镜像；cached hash 对齐源指纹
            let indexed_hash = source_hash.clone();

            // 外部归档/改名后若 mtime 被工具刷新（(mtime, size) 指纹已变），
            // 但文件内容未变：再按内容指纹匹配旧路径的缺失影子文档，沿用原 note id。
            if existing.is_none() {
                if let Some(candidate) = movable_by_hash
                    .get(&source_hash)
                    .and_then(|list| {
                        let mut iter = list
                            .iter()
                            .filter(|r| !relocated_ids.contains(&r.id))
                            .filter(|r| {
                                r.source_type
                                    .as_deref()
                                    .and_then(|t| classify_ext(&t.to_ascii_lowercase()))
                                    .map(|k| k == kind)
                                    .unwrap_or(true)
                            });
                        let first = iter.next()?;
                        if iter.next().is_some() {
                            None
                        } else {
                            Some(first.clone())
                        }
                    })
                {
                    let folder_id = db
                        .ensure_external_folder(
                            mount.id,
                            mount.root_folder_id,
                            &parent_rel(&rel),
                        )
                        .unwrap_or(mount.root_folder_id);
                    if db
                        .relocate_external_note(candidate.id, &rel, folder_id)
                        .is_ok()
                    {
                        let _ = db.set_external_source_fingerprint(
                            candidate.id,
                            &source_hash,
                            mtime,
                            size,
                        );
                        relocated_ids.insert(candidate.id);
                        seen_ids.push(candidate.id);
                        result.updated += 1;
                        result.scanned += 1;
                        continue;
                    }
                }
            }

            let src_type = if kind.is_binary() {
                // 二进制文档始终保留类型，供 PDF/Word/Excel 预览；
                // 不会被现有写回逻辑处理（写回只认 "md"）
                Some(ext.as_str())
            } else if mount.read_only {
                None
            } else if ext == "txt" || ext == "text" {
                Some("txt")
            } else {
                Some("md")
            };

            match db.upsert_external_note(
                mount.id,
                &rel,
                folder_id,
                &title,
                // M3：正文唯一真相是磁盘文件，不再镜像进 notes.content
                "",
                &source_hash,
                &source_hash,
                &indexed_hash,
                mtime,
                size,
                Some(&abs_path),
                src_type,
                Some("ok"),
                None,
                kind.is_binary(),
            ) {
                Ok((note_id, was_new)) => {
                    seen_ids.push(note_id);
                    if was_new {
                        result.added += 1;
                    } else {
                        result.updated += 1;
                    }
                    result.scanned += 1;

                    let _ = db.set_writeback_mtime(note_id, mtime);
                    Self::refresh_tags_and_links(db, note_id, fm_tags, &body);
                }
                Err(e) => {
                    result.errors.push(format!("{}: 写入索引失败 - {}", rel, e));
                    if let Some(row) = &existing {
                        seen_ids.push(row.id);
                    }
                }
            }
        }

        if !out_of_scope_ids.is_empty() {
            match db.delete_notes_by_ids(&out_of_scope_ids) {
                Ok(n) => log::info!(
                    "[mount] {}: 删除 {} 篇移出同步范围的影子文档",
                    mount.name,
                    n
                ),
                Err(e) => result
                    .errors
                    .push(format!("清理范围外影子文档失败: {}", e)),
            }
        }

        match db.mark_external_missing_except(mount.id, &seen_ids) {
            Ok(n) => result.missing = n,
            Err(e) => result.errors.push(format!("标记缺失文件失败: {}", e)),
        }

        // 清理归档/移动后残留的重复缺失行（历史遗留、扫描间隙产生的新旧并存等）：
        // 仅当同挂载内已有活跃影子文档与其内容或文件名+标题一致时才删除，避免误删。
        match db.purge_replaced_missing_external_notes(mount.id) {
            Ok(n) => {
                if n > 0 {
                    result.missing = result.missing.saturating_sub(n);
                    log::info!("[mount] {}: 清理被替代的缺失影子文档 {} 篇", mount.name, n);
                }
            }
            Err(e) => result
                .errors
                .push(format!("清理重复缺失文档失败: {}", e)),
        }

        // 文件被移动/归档后，旧目录会变成空壳；清掉它们让文档目录树与磁盘一致。
        // 仍挂着缺失文档或暂停文档的文件夹不会被删除，内容可恢复。
        match db.prune_empty_external_folders(mount.id) {
            Ok(n) if n > 0 => {
                log::info!("[mount] {}: 清理空镜像文件夹 {} 个", mount.name, n);
            }
            Ok(_) => {}
            Err(e) => result.errors.push(format!("清理空镜像文件夹失败: {}", e)),
        }

        // M1 双写过渡：本轮磁盘文件同步进新索引内核（documents / chunks / FTS）
        let (idx_synced, idx_failed, idx_missing) =
            Self::sync_mount_documents_index(db, data_dir, mount, &root, &files);
        if idx_failed > 0 || idx_missing > 0 {
            log::info!(
                "[mount] {}: 双写索引 synced={} failed={} missing={}",
                mount.name,
                idx_synced,
                idx_failed,
                idx_missing
            );
        }
        // M3：新内核接管后清理本挂载的历史正文镜像
        let _ = db.clear_external_mirror_content(Some(mount.id));

        let _ = db.touch_external_mount_scan(mount.id);

        Ok(result)
    }

    /// 重建标签与双链（外部文件内容变更后调用）
    fn refresh_tags_and_links(
        db: &Database,
        note_id: i64,
        frontmatter_tags: Option<Vec<String>>,
        body: &str,
    ) {
        let mut tags = frontmatter_tags.unwrap_or_default();
        tags.extend(extract_inline_hashtags(body));
        let _ = db.sync_note_tags(note_id, &tags);
        let _ = db.rebuild_note_links_from_content(note_id, body);
    }

    /// 用当前磁盘文件重新抽取并更新影子缓存
    fn extract_and_update(
        db: &Database,
        meta: &crate::database::mounts::ExternalNoteMeta,
        path: &Path,
        mtime: i64,
        size: i64,
    ) -> Result<String, AppError> {
        let ext = meta
            .source_type
            .clone()
            .unwrap_or_else(|| ext_lower(path));
        let kind = classify_ext(&ext).ok_or_else(|| {
            AppError::Custom(format!("不支持的源文件类型: {}", ext))
        })?;

        let (content, source_hash, tags, body) = match kind {
            MountFileKind::Text => {
                let content = read_text_auto_encoding(path)?;
                let source_hash = sha256_hex(&content);
                let (fm, body) = parse_frontmatter(&content);
                (content, source_hash, fm.map(|f| f.tags), body)
            }
            _ => {
                let settings = db
                    .list_external_mounts()
                    .ok()
                    .and_then(|mounts| mounts.into_iter().find(|m| m.id == meta.mount_id))
                    .map(|m| m.sync_types)
                    .unwrap_or_default();
                let source_hash = sha256_file_hex(path)?;
                let content = extract_binary_content(path, kind, &settings)?;
                (content, source_hash, None, String::new())
            }
        };

        let content_hash = sha256_hex(&content);
        db.update_external_note_cache(
            meta.note_id,
            &content,
            &source_hash,
            &content_hash,
            &content_hash,
            mtime,
            size,
            Some("ok"),
            None,
        )?;
        Self::refresh_tags_and_links(db, meta.note_id, tags, &body);
        let _ = db.set_writeback_mtime(meta.note_id, mtime);
        Ok(content)
    }

    /// M2：进程级 data_dir（二进制转换产物目录），运行时由 lib.rs 注入；
    /// 未注入时（单测/文本类）退化为空路径（文本类不依赖）。
    fn doc_data_dir() -> PathBuf {
        crate::services::doc_text::DocTextService::global_data_dir()
            .map(|p| p.to_path_buf())
            .unwrap_or_default()
    }

    /// M2：由 documents 记录解析所属挂载根路径（相对路径/转换用）
    fn doc_root_path(db: &Database, rec: &crate::models::DocumentRecord) -> PathBuf {
        if let Some(rid) = rec.root_id {
            if let Ok(Some(mount)) = db.get_external_mount_by_id(rid) {
                return PathBuf::from(mount.root_path);
            }
        }
        Path::new(&rec.source_path)
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_default()
    }

    /// M2：`user_edited` 判定——缓存 hash（正文镜像 hash 或缓存的 content_hash）
    /// 与 `documents.source_hash` 不一致即视为缓存偏离磁盘源。
    fn document_user_edited(db: &Database, note_id: i64, source_hash: &str) -> bool {
        let content = db
            .get_note(note_id)
            .ok()
            .flatten()
            .map(|n| n.content)
            .unwrap_or_default();
        if !content.trim().is_empty() {
            return sha256_hex(&content) != source_hash;
        }
        let cached = db
            .get_note_cached_hash(note_id)
            .ok()
            .flatten()
            .unwrap_or_default();
        // 空正文的占位 hash（create_note 写入）不视为有效缓存
        if cached.is_empty() || cached == sha256_hex("") {
            return false;
        }
        cached != source_hash
    }

    /// M2：documents 模型下打开外部文档（正文经 DocTextService 读磁盘/转换产物）
    fn open_document_note(
        db: &Database,
        rec: &crate::models::DocumentRecord,
    ) -> Result<MountOpenResult, AppError> {
        let note_id = rec.note_id;
        let mount = rec
            .root_id
            .and_then(|rid| db.get_external_mount_by_id(rid).ok().flatten());
        let read_only = mount.as_ref().map(|m| m.read_only).unwrap_or(false);
        let path = Path::new(&rec.source_path);

        if !path.is_file() {
            let cached = db
                .get_note(note_id)?
                .map(|n| n.content)
                .unwrap_or_default();
            return Ok(MountOpenResult {
                note_id,
                content: cached,
                rel_path: rec.rel_path.clone(),
                read_only,
                missing: true,
                stale: rec.index_status == "failed",
                user_edited: Self::document_user_edited(db, note_id, &rec.source_hash),
                status: Some("missing".into()),
                error: rec.index_error.clone(),
                source_type: Some(rec.source_type.clone()),
            });
        }

        let source_mtime = read_file_mtime(path).unwrap_or(0);
        let source_size = std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0);
        if source_mtime != rec.mtime || source_size != rec.size {
            // 磁盘已变化：增量重建索引（同步 documents 指纹与转换产物）
            let root_path = Self::doc_root_path(db, rec);
            let data_dir = Self::doc_data_dir();
            let _ = super::doc_indexer::DocIndexService::index_file(
                db,
                &data_dir,
                rec.root_id,
                &root_path,
                path,
                false,
            );
        }

        let rec_now = db.get_document(note_id)?.unwrap_or_else(|| rec.clone());
        let content = match crate::services::doc_text::DocTextService::full_text_anywhere(db, note_id)
        {
            Ok(t) => t,
            Err(e) => {
                log::warn!("[mount] 读取外部文档正文失败 note={}: {}", note_id, e);
                db.get_note(note_id)?.map(|n| n.content).unwrap_or_default()
            }
        };
        let missing = rec_now.status == "missing";
        let failed = rec_now.index_status == "failed";
        let status = if missing {
            Some("missing".to_string())
        } else if failed {
            Some("failed".to_string())
        } else {
            Some("ok".to_string())
        };
        Ok(MountOpenResult {
            note_id,
            content,
            rel_path: rec_now.rel_path.clone(),
            read_only,
            missing,
            stale: missing || failed,
            user_edited: Self::document_user_edited(db, note_id, &rec_now.source_hash),
            status,
            error: rec_now.index_error.clone(),
            source_type: Some(rec_now.source_type.clone()),
        })
    }

    /// 打开外部文件：读磁盘最新内容并同步影子缓存。
    ///
    /// - 原文件未变：直接返回缓存
    /// - 原文件变了 + 影子文档未编辑：自动重新抽取
    /// - 原文件变了 + 影子文档已编辑：标记 stale，保留本地编辑
    pub fn open_note(db: &Database, note_id: i64) -> Result<MountOpenResult, AppError> {
        // M2：新模型 documents 优先，正文经 DocTextService 现读
        if let Some(rec) = db.get_document(note_id)? {
            return Self::open_document_note(db, &rec);
        }
        let meta = db
            .get_external_note_meta(note_id)?
            .ok_or_else(|| AppError::NotFound(format!("外部文档 {} 不存在", note_id)))?;
        let cached = db
            .get_note(note_id)?
            .ok_or_else(|| AppError::NotFound(format!("文档 {} 不存在", note_id)))?
            .content;
        let user_edited = match (&meta.content_hash, &meta.indexed_hash) {
            (Some(cur), Some(base)) => cur != base,
            _ => false,
        };
        let ext_for_kind = meta
            .source_type
            .clone()
            .unwrap_or_else(|| ext_lower(Path::new(&meta.abs_path)));
        let is_binary = classify_ext(&ext_for_kind)
            .map(|k| k.is_binary())
            .unwrap_or(false);

        let path = Path::new(&meta.abs_path);
        if !path.is_file() {
            return Ok(MountOpenResult {
                note_id,
                content: cached,
                rel_path: meta.rel_path,
                read_only: meta.read_only,
                missing: true,
                stale: meta.stale,
                user_edited,
                status: meta.status,
                error: meta.error,
                source_type: meta.source_type,
            });
        }

        let mtime = read_file_mtime(path).unwrap_or(0);
        let size = std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0);
        let source_changed = mtime != meta.mtime || size != meta.size;

        if !source_changed {
            return Ok(MountOpenResult {
                note_id,
                content: cached,
                rel_path: meta.rel_path,
                read_only: meta.read_only,
                missing: false,
                stale: meta.stale,
                user_edited,
                status: meta.status,
                error: meta.error,
                source_type: meta.source_type,
            });
        }

        // 文本文件的用户编辑会通过既有写回机制同步到磁盘；
        // 只有二进制文档（PDF/Word/Excel）的本地编辑不会被写回，才需要冲突保护。
        if is_binary && user_edited {
            let _ = db.mark_external_stale(
                note_id,
                Some("原文件已更新，但影子文档有本地编辑，未自动覆盖"),
            );
            return Ok(MountOpenResult {
                note_id,
                content: cached,
                rel_path: meta.rel_path,
                read_only: meta.read_only,
                missing: false,
                stale: true,
                user_edited: true,
                status: Some("stale".into()),
                error: Some("原文件已更新，但影子文档有本地编辑".into()),
                source_type: meta.source_type,
            });
        }

        match Self::extract_and_update(db, &meta, path, mtime, size) {
            Ok(content) => Ok(MountOpenResult {
                note_id,
                content,
                rel_path: meta.rel_path,
                read_only: meta.read_only,
                missing: false,
                stale: false,
                user_edited: false,
                status: Some("ok".into()),
                error: None,
                source_type: meta.source_type,
            }),
            Err(e) => {
                let err = e.to_string();
                let _ = db.set_external_index_status(note_id, "failed", Some(&err), true);
                Ok(MountOpenResult {
                    note_id,
                    content: cached,
                    rel_path: meta.rel_path,
                    read_only: meta.read_only,
                    missing: false,
                    stale: true,
                    user_edited: false,
                    status: Some("failed".into()),
                    error: Some(err),
                    source_type: meta.source_type,
                })
            }
        }
    }

    /// 查询影子文档是否落后于原文件
    pub fn note_status(db: &Database, note_id: i64) -> Result<MountNoteStatus, AppError> {
        // M2：documents 模型优先，stale 对比磁盘 mtime/size，user_edited 对比缓存 hash
        if let Some(rec) = db.get_document(note_id)? {
            let mount = rec
                .root_id
                .and_then(|rid| db.get_external_mount_by_id(rid).ok().flatten());
            let read_only = mount.as_ref().map(|m| m.read_only).unwrap_or(false);
            let path = Path::new(&rec.source_path);
            let exists = path.is_file();
            let source_mtime = if exists {
                read_file_mtime(path).unwrap_or(0)
            } else {
                0
            };
            let source_size = if exists {
                std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0)
            } else {
                0
            };
            let failed = rec.index_status == "failed";
            let stale = rec.status == "missing"
                || !exists
                || failed
                || source_mtime != rec.mtime
                || source_size != rec.size;
            let user_edited = Self::document_user_edited(db, note_id, &rec.source_hash);
            let ext = ext_lower(Path::new(&rec.source_path));
            let status = if !exists || rec.status == "missing" {
                "missing"
            } else if failed {
                "failed"
            } else {
                "ok"
            };
            return Ok(MountNoteStatus {
                note_id,
                external: true,
                read_only,
                stale,
                user_edited,
                status: Some(status.to_string()),
                error: rec.index_error.clone(),
                source_type: Some(rec.source_type.clone()),
                source_ext: if ext.is_empty() { None } else { Some(ext) },
                indexed_at: rec.indexed_at.clone(),
                source_mtime,
                indexed_mtime: Some(rec.mtime),
            });
        }
        let Some(meta) = db.get_external_note_meta(note_id)? else {
            return Ok(MountNoteStatus {
                note_id,
                external: false,
                read_only: false,
                stale: false,
                user_edited: false,
                status: None,
                error: None,
                source_type: None,
                source_ext: None,
                indexed_at: None,
                source_mtime: 0,
                indexed_mtime: None,
            });
        };

        let user_edited = match (&meta.content_hash, &meta.indexed_hash) {
            (Some(cur), Some(base)) => cur != base,
            _ => false,
        };
        let path = Path::new(&meta.abs_path);
        let source_mtime = if path.is_file() {
            read_file_mtime(path).unwrap_or(0)
        } else {
            0
        };
        let source_size = if path.is_file() {
            std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0)
        } else {
            0
        };
        let source_changed = meta.missing
            || source_mtime != meta.mtime
            || source_size != meta.size;

        let ext = ext_lower(Path::new(&meta.abs_path));
        Ok(MountNoteStatus {
            note_id,
            external: true,
            read_only: meta.read_only,
            stale: meta.stale || source_changed,
            user_edited,
            status: meta.status,
            error: meta.error,
            source_type: meta.source_type,
            source_ext: if ext.is_empty() { None } else { Some(ext) },
            indexed_at: meta.indexed_at,
            source_mtime,
            indexed_mtime: Some(meta.mtime),
        })
    }

    /// 强制重新抽取（会覆盖影子文档的本地编辑）
    pub fn reextract(db: &Database, note_id: i64) -> Result<MountOpenResult, AppError> {
        if let Some(rec) = db.get_document(note_id)? {
            let path = Path::new(&rec.source_path);
            if !path.is_file() {
                return Err(AppError::NotFound(format!(
                    "源文件不存在: {}",
                    rec.source_path
                )));
            }
            let root_path = Self::doc_root_path(db, &rec);
            let data_dir = Self::doc_data_dir();
            super::doc_indexer::DocIndexService::index_file(
                db,
                &data_dir,
                rec.root_id,
                &root_path,
                path,
                true,
            )?;
            let rec2 = db.get_document(note_id)?.unwrap_or(rec);
            let content =
                crate::services::doc_text::DocTextService::full_text_anywhere(db, note_id)
                    .unwrap_or_default();
            let mount = rec2
                .root_id
                .and_then(|rid| db.get_external_mount_by_id(rid).ok().flatten());
            return Ok(MountOpenResult {
                note_id,
                content,
                rel_path: rec2.rel_path.clone(),
                read_only: mount.as_ref().map(|m| m.read_only).unwrap_or(false),
                missing: false,
                stale: false,
                user_edited: false,
                status: Some("ok".into()),
                error: None,
                source_type: Some(rec2.source_type.clone()),
            });
        }
        let meta = db
            .get_external_note_meta(note_id)?
            .ok_or_else(|| AppError::NotFound(format!("外部文档 {} 不存在", note_id)))?;
        let path = Path::new(&meta.abs_path);
        if !path.is_file() {
            return Err(AppError::NotFound(format!(
                "源文件不存在: {}",
                meta.abs_path
            )));
        }
        let mtime = read_file_mtime(path).unwrap_or(0);
        let size = std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0);
        let content = Self::extract_and_update(db, &meta, path, mtime, size)?;
        Ok(MountOpenResult {
            note_id,
            content,
            rel_path: meta.rel_path,
            read_only: meta.read_only,
            missing: false,
            stale: false,
            user_edited: false,
            status: Some("ok".into()),
            error: None,
            source_type: meta.source_type,
        })
    }

    /// 原子写文件：同目录临时文件 + rename，避免写一半破坏原文件
    fn write_file_atomic(path: &Path, content: &str) -> Result<(), AppError> {
        let parent = path.parent().unwrap_or(Path::new("."));
        let file_name = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "doc".to_string());
        let tmp = parent.join(format!(".{}.tmp-{}", file_name, uuid::Uuid::new_v4()));
        std::fs::write(&tmp, content.as_bytes())?;
        if let Err(e) = std::fs::rename(&tmp, path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        Ok(())
    }

    /// M2：documents 模型下保存外部文档——写盘 + 更新 documents 指纹 + 重建 chunks，
    /// 不再把正文镜像进 `notes.content`；标签/双链仍按 frontmatter 刷新。
    fn save_document_note(
        db: &Database,
        rec: &crate::models::DocumentRecord,
        content: &str,
    ) -> Result<MountSaveResult, AppError> {
        if !super::doc_conversion::DocConversionService::is_text_type(&rec.source_type) {
            return Err(AppError::InvalidInput(
                "PDF / Word / Excel 影子文档不能写回原文件；编辑仅保存在数据库".into(),
            ));
        }
        let mount = rec
            .root_id
            .and_then(|rid| db.get_external_mount_by_id(rid).ok().flatten());
        if mount.as_ref().map(|m| m.read_only).unwrap_or(false) {
            return Err(AppError::InvalidInput(
                "该挂载点为只读，不能保存到原文件".into(),
            ));
        }
        if rec.status == "missing" {
            return Err(AppError::NotFound("源文件已缺失，无法保存".into()));
        }
        let path = Path::new(&rec.source_path);
        if !path.is_file() {
            return Err(AppError::NotFound(format!(
                "源文件不存在: {}",
                rec.source_path
            )));
        }

        // 写前冲突检测：磁盘内容 hash 与 documents.source_hash 不一致 → 外部已改
        let disk_hash = sha256_file_hex(path)
            .map_err(|e| AppError::Custom(format!("计算文件哈希失败: {}", e)))?;
        if !rec.source_hash.is_empty() && disk_hash != rec.source_hash {
            return Err(AppError::InvalidInput(
                "外部文件已被其他程序修改，请重新打开确认后再保存".into(),
            ));
        }

        Self::write_file_atomic(path, content)?;
        let mtime = read_file_mtime(path).unwrap_or(0);
        let size = std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0);
        let hash = sha256_hex(content);

        db.update_document_fingerprint(rec.note_id, &hash, mtime, size)?;
        db.mark_document_indexed(rec.note_id)?;
        db.sync_external_note_hash(rec.note_id, &hash)?;
        // 双写：同步 legacy ext_* 元数据（旧挂载 UI 读取）
        if let Some(rid) = rec.root_id {
            if !db.is_builtin_root(rid).unwrap_or(false) {
                let _ = db.sync_note_external_index_meta(
                    rec.note_id, &hash, mtime, size, "ok", None, false,
                );
            }
        }
        let _ = db.set_writeback_mtime(rec.note_id, mtime);

        let title = db
            .get_note(rec.note_id)?
            .map(|n| n.title)
            .unwrap_or_default();
        let chunks = super::chunker::Chunker::chunk(&rec.source_type, content);
        db.replace_note_chunks(rec.note_id, &title, &chunks)?;
        crate::services::index_queue::enqueue_note(rec.note_id);

        let (fm, body) = parse_frontmatter(content);
        Self::refresh_tags_and_links(db, rec.note_id, fm.as_ref().map(|f| f.tags.clone()), &body);

        Ok(MountSaveResult {
            note_id: rec.note_id,
            mtime,
            size,
            hash,
        })
    }

    /// 保存外部文件：只允许文本类（二进制文档不写回）
    pub fn save_note(
        db: &Database,
        note_id: i64,
        content: &str,
    ) -> Result<MountSaveResult, AppError> {
        if let Some(rec) = db.get_document(note_id)? {
            return Self::save_document_note(db, &rec, content);
        }
        let meta = db
            .get_external_note_meta(note_id)?
            .ok_or_else(|| AppError::NotFound(format!("外部文档 {} 不存在", note_id)))?;
        let ext = meta
            .source_type
            .clone()
            .unwrap_or_else(|| ext_lower(Path::new(&meta.abs_path)));
        let is_binary = classify_ext(&ext).map(|k| k.is_binary()).unwrap_or(false);
        if is_binary {
            return Err(AppError::InvalidInput(
                "PDF / Word / Excel 影子文档不能写回原文件；编辑仅保存在数据库".into(),
            ));
        }
        if meta.read_only {
            return Err(AppError::InvalidInput("该挂载点为只读，不能保存到原文件".into()));
        }
        if meta.missing {
            return Err(AppError::NotFound("源文件已缺失，无法保存".into()));
        }

        let path = Path::new(&meta.abs_path);
        if !path.is_file() {
            return Err(AppError::NotFound(format!("源文件不存在: {}", meta.abs_path)));
        }

        // mtime 冲突检测（秒级；与现有写回语义一致）
        let disk_mtime = read_file_mtime(path).unwrap_or(0);
        if meta.mtime > 0 && disk_mtime != meta.mtime {
            return Err(AppError::InvalidInput(
                "外部文件已被其他程序修改，请重新打开确认后再保存".into(),
            ));
        }

        std::fs::write(path, content)?;
        let mtime = read_file_mtime(path).unwrap_or(0);
        let size = std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0);
        let hash = sha256_hex(content);
        db.update_external_note_cache(
            note_id,
            content,
            &hash,
            &hash,
            &hash,
            mtime,
            size,
            Some("ok"),
            None,
        )?;
        let _ = db.set_writeback_mtime(note_id, mtime);

        let (fm, body) = parse_frontmatter(content);
        Self::refresh_tags_and_links(db, note_id, fm.as_ref().map(|f| f.tags.clone()), &body);

        Ok(MountSaveResult {
            note_id,
            mtime,
            size,
            hash,
        })
    }

    /// 把标签写回挂载 Markdown 源文件的 frontmatter。
    ///
    /// - 内部文档（非挂载）直接返回 `Ok`，调用方继续写 DB 即可。
    /// - 只有 `.md` / `.markdown` 支持写回；PDF / Word / Excel 的标签来自源文件解析，返回错误。
    /// - 只读挂载点 / 源文件缺失 / 外部已修改（mtime 冲突）均返回错误，避免覆盖用户文件。
    ///
    /// 写回成功后同步更新影子缓存（content / 指纹 / mtime），
    /// 这样紧接着的挂载扫描会因 size+mtime 未变而跳过，不会把刚写的标签判成外部更新。
    pub fn write_tags_to_markdown(
        db: &Database,
        note_id: i64,
        tag_names: &[String],
    ) -> Result<(), AppError> {
        let Some(meta) = db.get_external_note_meta(note_id)? else {
            return Ok(());
        };
        let ext = meta
            .source_type
            .clone()
            .map(|s| s.to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| ext_lower(Path::new(&meta.abs_path)));

        if ext != "md" && ext != "markdown" {
            return Err(AppError::InvalidInput(
                "只有挂载的 Markdown 文件支持标签写回；PDF / Word / Excel 等文档的标签来自源文件解析".into(),
            ));
        }
        if meta.read_only {
            return Err(AppError::InvalidInput(
                "该挂载点为只读，不能写回标签".into(),
            ));
        }
        if meta.missing {
            return Err(AppError::NotFound("源文件已缺失，无法写回标签".into()));
        }

        let path = Path::new(&meta.abs_path);
        if !path.is_file() {
            return Err(AppError::NotFound(format!(
                "源文件不存在: {}",
                meta.abs_path
            )));
        }

        let disk_mtime = read_file_mtime(path).unwrap_or(0);
        if meta.mtime > 0 && disk_mtime != meta.mtime {
            return Err(AppError::InvalidInput(
                "外部文件已被其他程序修改，请重新打开确认后再修改标签".into(),
            ));
        }

        let content = read_text_auto_encoding(path)?;
        let updated = set_frontmatter_tags(&content, tag_names);
        if updated == content {
            return Ok(());
        }

        std::fs::write(path, &updated)?;
        let mtime = read_file_mtime(path).unwrap_or(0);
        let size = std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0);
        let hash = sha256_hex(&updated);
        if db.get_document(note_id)?.is_some() {
            // M2：documents 模型不写正文镜像，只更新指纹并重建 chunks
            db.update_document_fingerprint(note_id, &hash, mtime, size)?;
            db.mark_document_indexed(note_id)?;
            db.sync_external_note_hash(note_id, &hash)?;
            let title = db
                .get_note(note_id)?
                .map(|n| n.title)
                .unwrap_or_default();
            let chunks = super::chunker::Chunker::chunk("md", &updated);
            let _ = db.replace_note_chunks(note_id, &title, &chunks);
            crate::services::index_queue::enqueue_note(note_id);
        } else {
            db.update_external_note_cache(
                note_id,
                &updated,
                &hash,
                &hash,
                &hash,
                mtime,
                size,
                Some("ok"),
                None,
            )?;
        }
        let _ = db.set_writeback_mtime(note_id, mtime);
        Ok(())
    }

    /// Office 工作台保存原文件后按绝对路径立即刷新索引。
    ///
    /// 背景扫描是轮询制（默认 10 分钟），保存后立刻搜索会暂时命中旧正文。
    /// 这里按「挂载根 + 相对路径」定位影子文档并强制重抽；路径不在任何挂载内时返回 `Ok(None)`。
    pub fn refresh_path(db: &Database, path: &str) -> Result<Option<i64>, AppError> {
        let target = std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
        // M2：documents 模型优先按绝对路径命中并强制重建
        let target_str = target.to_string_lossy().to_string();
        for candidate in [path, target_str.as_str()] {
            if let Some(rec) = db.find_document_by_path(candidate)? {
                Self::reextract(db, rec.note_id)?;
                return Ok(Some(rec.note_id));
            }
        }
        for mount in db.list_external_mounts()? {
            let root = std::fs::canonicalize(&mount.root_path)
                .unwrap_or_else(|_| PathBuf::from(&mount.root_path));
            let Ok(rel) = target.strip_prefix(&root) else {
                continue;
            };
            let rel = rel
                .components()
                .filter_map(|c| c.as_os_str().to_str())
                .collect::<Vec<_>>()
                .join("/");
            if rel.is_empty() {
                continue;
            }
            if let Some(row) = db.find_external_note(mount.id, &rel)? {
                Self::reextract(db, row.id)?;
                return Ok(Some(row.id));
            }
        }
        Ok(None)
    }

    /// 打开文档前刷新外部内容（供 NoteService::get 调用）。
    ///
    /// documents 外部文档返回最新正文，避免调用方二次读盘/二次转换；
    /// 内部笔记/旧链路返回 None（旧链路刷新结果已写回 notes.content）。
    pub fn refresh_if_external(db: &Database, note_id: i64) -> Option<String> {
        match Self::open_note(db, note_id) {
            Ok(res) if db.get_document(note_id).ok().flatten().is_some() => Some(res.content),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_supports_all_office_formats() {
        assert_eq!(classify_ext("docx"), Some(MountFileKind::Word));
        assert_eq!(classify_ext("docm"), Some(MountFileKind::Word));
        assert_eq!(classify_ext("pptx"), Some(MountFileKind::Slide));
        assert_eq!(classify_ext("pptm"), Some(MountFileKind::Slide));
        assert_eq!(classify_ext("xlsm"), Some(MountFileKind::Sheet));
        assert_eq!(classify_ext("pdf"), Some(MountFileKind::Pdf));
        assert_eq!(classify_ext("unknown"), None);
    }

    #[test]
    fn slide_toggle_only_affects_presentations() {
        let mut settings = SyncTypeSettings::default();
        assert!(type_enabled(&settings, MountFileKind::Slide));
        settings.slide = false;
        assert!(!type_enabled(&settings, MountFileKind::Slide));
        assert!(type_enabled(&settings, MountFileKind::Word));
    }

    #[test]
    fn office_temp_files_are_skipped() {
        for name in [
            "~$手册模板0515.docx",
            "~$预算.xlsx",
            "~$提案.pptx",
            "~WRL0001.tmp",
            ".~lock.报告.odt#",
            "子目录/~$临时.docx",
        ] {
            assert!(should_skip_rel(name), "{name} 应跳过");
        }
        for name in [
            "手册模板0515.docx",
            "预算.xlsx",
            "~报告.md",
            "普通.tmp",
            "README.txt",
        ] {
            assert!(!should_skip_rel(name), "{name} 不应跳过");
        }
    }

    #[test]
    fn binary_documents_are_index_only() {
        for ext in ["pdf", "docx", "docm", "pptx", "pptm", "xlsx", "csv"] {
            let kind = classify_ext(ext).expect(ext);
            assert!(kind.is_binary(), "{ext} 应标记为二进制文档");
        }
        assert!(!MountFileKind::Text.is_binary());
    }

    fn scope(mode: MountScopeMode, paths: &[&str], root_files: bool) -> MountSyncScope {
        MountSyncScope {
            mode,
            paths: paths.iter().map(|p| p.to_string()).collect(),
            root_files,
        }
    }

    #[test]
    fn normalize_scope_drops_descendants_and_invalid_paths() {
        let normalized = normalize_scope(scope(
            MountScopeMode::Exclude,
            &["工作", "工作/私密", "../escape", "工作"],
            true,
        ))
        .unwrap();
        assert_eq!(normalized.paths, vec!["工作".to_string()]);
    }

    #[test]
    fn include_scope_dir_and_file_matching() {
        let scope = scope(MountScopeMode::Include, &["工作/项目A"], false);
        assert!(scope_dir_allowed(&scope, ""));
        assert!(scope_dir_allowed(&scope, "工作")); // 祖先结构必须可达
        assert!(scope_dir_allowed(&scope, "工作/项目A"));
        assert!(!scope_dir_allowed(&scope, "工作/私密"));

        assert!(scope_file_allowed(&scope, "工作/项目A/a.md"));
        assert!(!scope_file_allowed(&scope, "root.md")); // 根目录文件关闭
        assert!(!scope_file_allowed(&scope, "工作/私密/a.md"));
    }

    #[test]
    fn exclude_scope_dir_and_file_matching() {
        let scope = scope(MountScopeMode::Exclude, &["工作/私密"], true);
        assert!(scope_dir_allowed(&scope, "工作"));
        assert!(!scope_dir_allowed(&scope, "工作/私密"));
        assert!(scope_file_allowed(&scope, "工作/公开/a.md"));
        assert!(!scope_file_allowed(&scope, "工作/私密/a.md"));
        assert!(scope_file_allowed(&scope, "root.md"));
    }

    #[test]
    fn include_scope_requires_something_to_sync() {
        assert!(normalize_scope(scope(MountScopeMode::Include, &[], false)).is_err());
        assert!(normalize_scope(scope(MountScopeMode::Include, &[], true)).is_ok());
    }

    /// 回归测试：磁盘上删掉外部子目录后，镜像文件夹和影子文档要能被清掉，
    /// 否则文档树会留下无法删除的"影子文件夹"。
    #[test]
    fn purge_vanished_external_dirs_removes_mirror_and_shadow() {
        let root = std::env::temp_dir().join(format!(
            "kb_mount_purge_test_{}",
            uuid::Uuid::new_v4()
        ));
        let sub = root.join("txt");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("a.md"), "# A").unwrap();

        let db = Database::init(":memory:").unwrap();
        let mount = db
            .create_external_mount(&ExternalMountInput {
                name: "测试挂载".into(),
                root_path: root.to_string_lossy().to_string(),
                read_only: false,
                index_enabled: true,
                daily_mode: false,
                scan_interval: 10,
                sync_types: SyncTypeSettings::default(),
                sync_scope: MountSyncScope::default(),
            })
            .unwrap();
        let folder = db
            .ensure_external_folder(mount.id, mount.root_folder_id, "txt")
            .unwrap();
        db.upsert_external_note(
            mount.id,
            "txt/a.md",
            folder,
            "A",
            "# A",
            "hash",
            "hash",
            "hash",
            1,
            3,
            Some(&sub.join("a.md").to_string_lossy()),
            Some("md"),
            Some("ok"),
            None,
            false,
        )
        .unwrap();

        // 磁盘目录删除后，轻量巡检应把镜像子树 + 影子文档一起清掉
        std::fs::remove_dir_all(&sub).unwrap();
        let removed = MountService::purge_vanished_external_dirs(&db, &mount).unwrap();
        let _ = std::fs::remove_dir_all(&root);

        assert!(removed > 0, "应清理消失的镜像目录");
        assert!(db.list_external_mirror_folders(mount.id).unwrap().is_empty());
        assert!(db.list_external_entries(mount.id).unwrap().is_empty());
    }

    /// M1 双写：挂载根下文件同步进新索引内核（documents / chunks / FTS），
    /// 磁盘消失的文档标记 missing。
    #[test]
    fn sync_mount_documents_index_indexes_and_marks_missing() {
        let db = Database::init(":memory:").unwrap();
        let root = std::env::temp_dir().join(format!(
            "kb_mount_sync_index_test_{}",
            uuid::Uuid::new_v4()
        ));
        let app_data = std::env::temp_dir().join(format!(
            "kb_mount_sync_app_{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::create_dir_all(&app_data).unwrap();
        let a = root.join("a.md");
        let b = root.join("sub/b.txt");
        std::fs::write(&a, "# A\nalpha token\n").unwrap();
        std::fs::write(&b, "beta token").unwrap();

        let mount = db
            .create_external_mount(&ExternalMountInput {
                name: "双写".into(),
                root_path: root.to_string_lossy().to_string(),
                read_only: false,
                index_enabled: true,
                daily_mode: false,
                scan_interval: 10,
                sync_types: SyncTypeSettings::default(),
                sync_scope: MountSyncScope::default(),
            })
            .unwrap();

        let files = vec![a.clone(), b.clone()];
        let (indexed, failed, missing) =
            MountService::sync_mount_documents_index(&db, &app_data, &mount, &root, &files);
        assert_eq!(indexed, 2, "两篇都应有 documents 行");
        assert_eq!(failed, 0);
        assert_eq!(missing, 0);
        let doc_a = db
            .find_document_by_root_rel(Some(mount.id), "a.md")
            .unwrap()
            .unwrap();
        assert!(db.count_note_chunks(doc_a.note_id).unwrap() >= 1);
        assert!(!db.search_chunk_ids("alpha", 10).unwrap().is_empty());

        // 文件从磁盘消失（不再出现在 files 列表）→ 标记 missing
        let (_, _, missing2) =
            MountService::sync_mount_documents_index(&db, &app_data, &mount, &root, &files[..1]);
        assert_eq!(missing2, 1);
        let doc_b = db
            .find_document_by_root_rel(Some(mount.id), "sub/b.txt")
            .unwrap()
            .unwrap();
        assert_eq!(doc_b.status, "missing");

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    /// M1：按挂载范围与类型开关遍历磁盘并增量索引
    #[test]
    fn reconcile_mount_index_respects_scope_and_types() {
        let db = Database::init(":memory:").unwrap();
        let root = std::env::temp_dir().join(format!(
            "kb_mount_reconcile_test_{}",
            uuid::Uuid::new_v4()
        ));
        let app_data = std::env::temp_dir().join(format!(
            "kb_mount_reconcile_app_{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(root.join("keep")).unwrap();
        std::fs::create_dir_all(root.join("skip")).unwrap();
        std::fs::create_dir_all(&app_data).unwrap();
        std::fs::write(root.join("keep/a.md"), "alpha").unwrap();
        std::fs::write(root.join("skip/b.md"), "beta").unwrap();
        std::fs::write(root.join("note.xyz"), "unsupported").unwrap();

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

        let (indexed, failed) =
            MountService::reconcile_mount_index(&db, &app_data, &mount).unwrap();
        assert_eq!(indexed, 1);
        assert_eq!(failed, 0);
        let docs = db.list_documents_by_root(mount.id).unwrap();
        assert_eq!(docs.len(), 1);
        assert_eq!(docs[0].rel_path, "keep/a.md");

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    fn setup_document_mount(
        db: &Database,
        root: &Path,
        app_data: &Path,
        file_name: &str,
        content: &str,
    ) -> (ExternalMount, i64) {
        std::fs::create_dir_all(root).unwrap();
        std::fs::create_dir_all(app_data).unwrap();
        std::fs::write(root.join(file_name), content).unwrap();
        let mount = db
            .create_external_mount(&ExternalMountInput {
                name: "文档挂载".into(),
                root_path: root.to_string_lossy().to_string(),
                read_only: false,
                index_enabled: true,
                daily_mode: false,
                scan_interval: 10,
                sync_types: SyncTypeSettings::default(),
                sync_scope: MountSyncScope::default(),
            })
            .unwrap();
        MountService::reconcile_mount_index(db, app_data, &mount).unwrap();
        let rec = db
            .find_document_by_root_rel(Some(mount.id), file_name)
            .unwrap()
            .unwrap();
        (mount, rec.note_id)
    }

    /// M2：保存外部文档写盘 + 更新 documents 指纹 + 重建 chunks，不写 notes.content 镜像
    #[test]
    fn document_save_updates_fingerprint_chunks_without_content_mirror() {
        let db = Database::init(":memory:").unwrap();
        let root = std::env::temp_dir().join(format!(
            "kb_mount_doc_save_{}",
            uuid::Uuid::new_v4()
        ));
        let app_data = std::env::temp_dir().join(format!(
            "kb_mount_doc_save_app_{}",
            uuid::Uuid::new_v4()
        ));
        let (mount, note_id) =
            setup_document_mount(&db, &root, &app_data, "a.md", "# 旧\noldtoken 内容\n");

        let new_content = "# 新\nnewtoken 内容\n";
        let res = MountService::save_note(&db, note_id, new_content).unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("a.md")).unwrap(),
            new_content,
            "应写盘"
        );
        let expected_hash = sha256_hex(new_content);
        assert_eq!(res.hash, expected_hash);

        // 旧挂载 UI 兼容元数据同步
        let legacy = db.find_external_note(mount.id, "a.md").unwrap().unwrap();
        assert_eq!(legacy.source_hash.as_deref(), Some(expected_hash.as_str()));
        assert_eq!(legacy.source_size, Some(res.size as i64));
        let entries = db.list_external_entries(mount.id).unwrap();
        let entry = entries.iter().find(|e| e.note_id == note_id).unwrap();
        assert!(!entry.user_edited, "保存后旧挂载 UI 不应显示 user_edited");

        let rec = db.get_document(note_id).unwrap().unwrap();
        assert_eq!(rec.source_hash, expected_hash, "documents 指纹应更新");
        assert_eq!(rec.size, res.size as i64);
        assert_eq!(rec.status, "ok");
        assert_eq!(rec.index_status, "ok");

        assert!(!db.search_chunk_ids("newtoken", 10).unwrap().is_empty());
        assert!(
            db.search_chunk_ids("oldtoken", 10).unwrap().is_empty(),
            "chunk_fts 应重建"
        );

        let note = db.get_note(note_id).unwrap().unwrap();
        assert_eq!(note.content, "", "不再写 notes.content 镜像");
        let cached: String = {
            let conn = db.conn_lock().unwrap();
            conn.query_row(
                "SELECT COALESCE(content_hash, '') FROM notes WHERE id = ?1",
                [note_id],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(cached, expected_hash, "cached hash 应与 documents.source_hash 同步");

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    /// M2：读路径经 DocTextService 读磁盘；磁盘变更后 note_status 判 stale，open_note 刷新后恢复
    #[test]
    fn open_note_reads_disk_content_and_refreshes_changed_source() {
        let db = Database::init(":memory:").unwrap();
        let root = std::env::temp_dir().join(format!(
            "kb_mount_doc_open_{}",
            uuid::Uuid::new_v4()
        ));
        let app_data = std::env::temp_dir().join(format!(
            "kb_mount_doc_open_app_{}",
            uuid::Uuid::new_v4()
        ));
        let (_mount, note_id) =
            setup_document_mount(&db, &root, &app_data, "open.md", "# 旧\noldtoken\n");

        // 外部程序修改磁盘文件
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(root.join("open.md"), "# 新\nnewtoken 外部修改\n").unwrap();

        let st = MountService::note_status(&db, note_id).unwrap();
        assert!(st.external);
        assert!(st.stale, "磁盘 mtime/size 变化应判 stale");

        let opened = MountService::open_note(&db, note_id).unwrap();
        assert!(
            opened.content.contains("newtoken"),
            "open_note 应读取磁盘最新内容: {}",
            opened.content
        );
        assert!(!opened.stale && opened.status.as_deref() == Some("ok"));
        assert!(!opened.missing);

        // open_note 触发增量重建后索引同步
        let st2 = MountService::note_status(&db, note_id).unwrap();
        assert!(!st2.stale, "刷新后应恢复同步");
        assert!(!db.search_chunk_ids("newtoken", 10).unwrap().is_empty());

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    /// 清理正文镜像不得覆盖用户未写回的编辑（content_hash 偏离抽取基线）
    #[test]
    fn clear_external_mirror_skips_user_edited_notes() {
        let db = Database::init(":memory:").unwrap();
        let root = std::env::temp_dir().join(format!(
            "kb_mount_clear_skip_{}",
            uuid::Uuid::new_v4()
        ));
        let app_data = std::env::temp_dir().join(format!(
            "kb_mount_clear_skip_app_{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&app_data).unwrap();
        let file = root.join("edited.md");
        std::fs::write(&file, "# 磁盘\ndisk body\n").unwrap();
        let disk_hash = sha256_hex("# 磁盘\ndisk body\n");

        let mount = db
            .create_external_mount(&ExternalMountInput {
                name: "编辑过".into(),
                root_path: root.to_string_lossy().to_string(),
                read_only: false,
                index_enabled: true,
                daily_mode: false,
                scan_interval: 10,
                sync_types: SyncTypeSettings::default(),
                sync_scope: MountSyncScope::default(),
            })
            .unwrap();
        // 用户在数据库里改了影子正文（冲突时“仅停留在数据库里”的编辑）
        let edited_content = "用户本地编辑的内容";
        let edited_hash = sha256_hex(edited_content);
        let (shadow_id, _) = db
            .upsert_external_note(
                mount.id,
                "edited.md",
                mount.root_folder_id,
                "edited",
                edited_content,
                &disk_hash,
                &edited_hash,
                &disk_hash, // 抽取基线仍是磁盘原内容
                1,
                edited_content.len() as i64,
                Some(&file.to_string_lossy()),
                Some("md"),
                Some("ok"),
                None,
                false,
            )
            .unwrap();
        MountService::reconcile_mount_index(&db, &app_data, &mount).unwrap();
        assert!(db.get_document(shadow_id).unwrap().is_some());

        let cleared = db.clear_external_mirror_content(Some(mount.id)).unwrap();
        assert_eq!(cleared, 0, "用户编辑过的镜像不应被清理");
        assert_eq!(
            db.get_note(shadow_id).unwrap().unwrap().content,
            edited_content
        );

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    /// M3：清理历史影子文档正文镜像，cached hash 对齐源指纹
    #[test]
    fn clears_external_mirror_content_and_aligns_cached_hash() {
        let db = Database::init(":memory:").unwrap();
        let root = std::env::temp_dir().join(format!(
            "kb_mount_clear_mirror_{}",
            uuid::Uuid::new_v4()
        ));
        let app_data = std::env::temp_dir().join(format!(
            "kb_mount_clear_mirror_app_{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&app_data).unwrap();
        let file = root.join("a.md");
        let body = "# A\nalpha 正文\n";
        std::fs::write(&file, body).unwrap();
        let hash = sha256_hex(body);

        let mount = db
            .create_external_mount(&ExternalMountInput {
                name: "清理".into(),
                root_path: root.to_string_lossy().to_string(),
                read_only: false,
                index_enabled: true,
                daily_mode: false,
                scan_interval: 10,
                sync_types: SyncTypeSettings::default(),
                sync_scope: MountSyncScope::default(),
            })
            .unwrap();
        let (shadow_id, _) = db
            .upsert_external_note(
                mount.id,
                "a.md",
                mount.root_folder_id,
                "A",
                body,
                &hash,
                &hash,
                &hash,
                1,
                body.len() as i64,
                Some(&file.to_string_lossy()),
                Some("md"),
                Some("ok"),
                None,
                false,
            )
            .unwrap();
        // M1 接管建 documents 行
        MountService::reconcile_mount_index(&db, &app_data, &mount).unwrap();
        assert!(
            !db.get_note(shadow_id).unwrap().unwrap().content.is_empty(),
            "接管阶段应保留镜像（双写过渡）"
        );

        let cleared = db.clear_external_mirror_content(Some(mount.id)).unwrap();
        assert_eq!(cleared, 1);
        assert_eq!(db.get_note(shadow_id).unwrap().unwrap().content, "");
        let cached = db.get_note_cached_hash(shadow_id).unwrap().unwrap();
        let rec = db.get_document(shadow_id).unwrap().unwrap();
        assert_eq!(cached, rec.source_hash, "cached hash 应对齐源指纹");
        assert_eq!(db.clear_external_mirror_content(Some(mount.id)).unwrap(), 0);

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    /// 回归测试：白名单模式下根目录直属文件曾被 `filter_entry` 误剪。
    #[test]
    fn include_scope_walk_keeps_root_files_when_enabled() {
        let root = std::env::temp_dir().join(format!(
            "kb_mount_walk_test_{}",
            uuid::Uuid::new_v4()
        ));
        let selected = root.join("工程制图教改");
        let other = root.join("其他目录");
        std::fs::create_dir_all(&selected).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(root.join("Pomegranate Readme.md"), "# hi").unwrap();
        std::fs::write(selected.join("a.md"), "a").unwrap();
        std::fs::write(other.join("c.md"), "c").unwrap();

        let scope = scope(MountScopeMode::Include, &["工程制图教改"], true);
        let files: Vec<String> = walkdir::WalkDir::new(&root)
            .into_iter()
            .filter_entry(|e| walk_entry_allowed(&scope, &root, e))
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_type().is_file()
                    && scope_file_allowed(&scope, &rel_path_of(e.path(), &root))
            })
            .map(|e| rel_path_of(e.path(), &root))
            .collect();
        let _ = std::fs::remove_dir_all(&root);

        assert!(
            files.contains(&"Pomegranate Readme.md".to_string()),
            "根目录文件不应被剪枝: {files:?}"
        );
        assert!(files.contains(&"工程制图教改/a.md".to_string()));
        assert!(
            !files.contains(&"其他目录/c.md".to_string()),
            "未选中子目录的文件仍应排除: {files:?}"
        );
    }
}
