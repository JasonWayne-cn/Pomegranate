//! 外部目录挂载服务
//!
//! 设计：外部文件是唯一数据源，`notes` 表保存影子行（内容镜像），
//! 这样全文搜索（FTS5 触发器）、标签（note_tags）、双链（note_links）
//! 都能直接复用现有 note.id，无需第二套索引。
//!
//! 监听策略沿用项目既有范式：轮询 + (size, mtime) 指纹，不引入 notify crate。

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tauri::{Emitter, Manager, Runtime};
use walkdir::WalkDir;

use crate::database::Database;
use crate::error::AppError;
use crate::models::{
    ExternalEntry, ExternalMount, ExternalMountInput, ExternalMountUpdate, MountNoteStatus,
    MountOpenResult, MountSaveResult, MountScanProgress, MountScanResult, MountScopeMode,
    MountSubdir, MountSyncScope, MountedDuplicate, MountedSourceRef, Note, SyncTypeSettings,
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

/// 外部文本文件标题：frontmatter `title` 优先，其次文件名（不含扩展名）。
/// 不再读取正文首个 H1。
fn external_text_title(fm_title: Option<&str>, stem: &str) -> String {
    fm_title
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| stem.to_string())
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

    /// 在外部挂载的镜像文件夹里新建一篇文档：磁盘生成 `.md` 文件 + 建影子行。
    ///
    /// - 文件名由标题清洗得到（非法字符替换、Windows 保留名转义、重名追加 ` (2)`）；
    /// - 初始内容为 `# {title}\n\n`，扫描器按「frontmatter 无 title 时取文件名」确定标题，
    ///   编辑器保存时既有 `write_back_source_md` 会同步更新该 H1 与正文；
    /// - 改标题**不会**自动重命名磁盘文件（v1 约定，文件身份由路径决定）。
    pub fn create_note_in_folder(
        db: &Database,
        folder_id: i64,
        title: Option<&str>,
    ) -> Result<Note, AppError> {
        let info = db
            .get_folder_mount_info(folder_id)?
            .ok_or_else(|| {
                AppError::InvalidInput("只能在外部同步目录的文件夹中新建外部文档".into())
            })?;
        let mount = db
            .get_external_mount_by_id(info.mount_id)?
            .ok_or_else(|| AppError::NotFound(format!("挂载点 {} 不存在", info.mount_id)))?;
        if mount.read_only {
            return Err(AppError::InvalidInput(
                "该挂载点为只读，不能新建文档".into(),
            ));
        }
        if !mount.sync_types.enabled_category("text") {
            return Err(AppError::InvalidInput(
                "该外部目录未开启文本文件同步，无法新建 Markdown 文档".into(),
            ));
        }

        // 目标目录：挂载根 + 镜像文件夹的相对路径，规范化后必须仍在挂载根内
        let root = PathBuf::from(&mount.root_path);
        let root_canon = std::fs::canonicalize(&root)
            .map_err(|_| AppError::Custom(format!("外部目录不可访问：{}", mount.root_path)))?;
        let rel_dir = info
            .ext_rel_path
            .unwrap_or_default()
            .trim_matches('/')
            .to_string();
        let target_dir_raw = if rel_dir.is_empty() {
            root_canon.clone()
        } else {
            root_canon.join(native_rel_path(&rel_dir))
        };
        let target_dir = std::fs::canonicalize(&target_dir_raw).map_err(|_| {
            AppError::NotFound(format!(
                "外部文件夹在磁盘上不存在：{}",
                target_dir_raw.display()
            ))
        })?;
        if !target_dir.starts_with(&root_canon) {
            return Err(AppError::InvalidInput(
                "外部文件夹路径越界，拒绝创建文档".into(),
            ));
        }
        if !target_dir.is_dir() {
            return Err(AppError::InvalidInput("目标路径不是文件夹".into()));
        }

        let title_trimmed = title.map(str::trim).unwrap_or("");
        let title = if title_trimmed.is_empty() {
            "未命名文档"
        } else {
            title_trimmed
        };
        let stem = sanitize_md_file_stem(title);

        // 唯一文件名：磁盘同名文件 / DB 已有影子记录（含缺失但尚未清理的）都跳过
        let mut created: Option<(PathBuf, String, std::fs::File)> = None;
        for i in 0..1000u32 {
            let candidate_stem = if i == 0 {
                stem.clone()
            } else {
                format!("{stem} ({})", i + 1)
            };
            let file_name = format!("{candidate_stem}.md");
            let rel_file = if rel_dir.is_empty() {
                file_name.clone()
            } else {
                format!("{rel_dir}/{file_name}")
            };
            if db.find_external_note(mount.id, &rel_file)?.is_some() {
                continue;
            }
            let path = target_dir.join(&file_name);
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(file) => {
                    created = Some((path, rel_file, file));
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(AppError::Io(e)),
            }
        }
        let (abs_path, rel_file, mut file) =
            created.ok_or_else(|| AppError::Custom("同名文件过多，无法创建新文档".into()))?;

        if !scope_file_allowed(&mount.sync_scope, &rel_file) {
            drop(file);
            let _ = std::fs::remove_file(&abs_path);
            return Err(AppError::InvalidInput(
                "当前文件夹不在该外部目录的同步范围内，不能在此新建文档".into(),
            ));
        }

        let content = format!("# {title}\n\n");
        if let Err(e) = file.write_all(content.as_bytes()) {
            drop(file);
            let _ = std::fs::remove_file(&abs_path);
            return Err(AppError::Io(e));
        }
        drop(file);

        let abs_str = abs_path.to_string_lossy().to_string();
        let mtime = read_file_mtime(&abs_path).unwrap_or(0);
        let size = std::fs::metadata(&abs_path)
            .map(|m| m.len() as i64)
            .unwrap_or(0);
        let hash = sha256_hex(&content);
        let upsert = db.upsert_external_note(
            mount.id,
            &rel_file,
            Some(folder_id),
            title,
            &content,
            &hash,
            &hash,
            &hash,
            mtime,
            size,
            Some(&abs_str),
            Some("md"),
            Some("ok"),
            None,
            false,
        );
        let (note_id, _) = match upsert {
            Ok(v) => v,
            Err(e) => {
                // DB 写失败时把刚写出的文件清掉，避免留下"孤儿磁盘文件"
                let _ = std::fs::remove_file(&abs_path);
                return Err(e);
            }
        };
        let _ = db.set_writeback_mtime(note_id, mtime);
        crate::services::index_queue::enqueue_note(note_id);
        log::info!(
            "[mount] 新建外部文档 #{} → {}（{} 字节）",
            note_id,
            abs_str,
            size
        );
        db.get_note(note_id)?
            .ok_or_else(|| AppError::NotFound(format!("文档 {} 不存在", note_id)))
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

    /// 扫描一个挂载点，增量更新影子文档
    pub fn scan_mount<R: Runtime, E: Emitter<R>>(
        db: &Database,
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
            let (content, source_hash, title, fm_tags, body) = match kind {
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
                    let title = external_text_title(
                        fm.as_ref().and_then(|f| f.title.as_deref()),
                        &stem,
                    );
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

            let content_hash = sha256_hex(&content);
            let indexed_hash = content_hash.clone();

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
                &content,
                &source_hash,
                &content_hash,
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

    /// 打开外部文件：读磁盘最新内容并同步影子缓存。
    ///
    /// - 原文件未变：直接返回缓存
    /// - 原文件变了 + 影子文档未编辑：自动重新抽取
    /// - 原文件变了 + 影子文档已编辑：标记 stale，保留本地编辑
    pub fn open_note(db: &Database, note_id: i64) -> Result<MountOpenResult, AppError> {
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

    /// 保存外部文件：只允许文本类（二进制文档不写回）
    pub fn save_note(
        db: &Database,
        note_id: i64,
        content: &str,
    ) -> Result<MountSaveResult, AppError> {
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
        let _ = db.set_writeback_mtime(note_id, mtime);
        Ok(())
    }

    /// Office 工作台保存原文件后按绝对路径立即刷新索引。
    ///
    /// 背景扫描是轮询制（默认 10 分钟），保存后立刻搜索会暂时命中旧正文。
    /// 这里按「挂载根 + 相对路径」定位影子文档并强制重抽；路径不在任何挂载内时返回 `Ok(None)`。
    pub fn refresh_path(db: &Database, path: &str) -> Result<Option<i64>, AppError> {
        let target = std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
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
    pub fn refresh_if_external(db: &Database, note_id: i64) {
        let _ = Self::open_note(db, note_id);
    }
}

/// DB 里的相对路径统一用 `/`；拼成磁盘路径前换成平台分隔符（与 database::mounts 保持一致）。
fn native_rel_path(rel: &str) -> String {
    if cfg!(windows) {
        rel.replace('/', "\\")
    } else {
        rel.to_string()
    }
}

/// 把文档标题清洗成可用的 `.md` 文件主干（不含扩展名）。
///
/// - Windows 非法字符 `<>:"/\|?*` 与控制字符 → `_`
/// - 去掉首尾空白与结尾的点（Windows 不允许文件名以点/空格结尾）
/// - 限制 80 字符；空标题回落「未命名文档」
/// - Windows 保留设备名（CON/PRN/AUX/NUL/COM1-9/LPT1-9）前加 `_`
fn sanitize_md_file_stem(raw: &str) -> String {
    let mut s: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    s = s.trim().trim_end_matches(['.', ' ']).trim().to_string();
    if s.chars().count() > 80 {
        s = s.chars().take(80).collect();
        s = s.trim_end_matches(['.', ' ']).to_string();
    }
    if s.is_empty() {
        s = "未命名文档".to_string();
    }
    let upper = s.to_ascii_uppercase();
    let head = upper.split('.').next().unwrap_or(upper.as_str());
    let reserved = matches!(head, "CON" | "PRN" | "AUX" | "NUL")
        || ((head.starts_with("COM") || head.starts_with("LPT"))
            && head.len() == 4
            && matches!(head.as_bytes()[3], b'1'..=b'9'));
    if reserved {
        s = format!("_{s}");
    }
    s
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

    #[test]
    fn external_text_title_prefers_frontmatter_then_file_stem() {
        assert_eq!(external_text_title(Some("自定义标题"), "文件名"), "自定义标题");
        assert_eq!(external_text_title(Some("  "), "文件名"), "文件名");
        assert_eq!(external_text_title(None, "文件名"), "文件名");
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

    #[test]
    fn sanitize_md_file_stem_replaces_illegal_chars_and_reserved_names() {
        assert_eq!(sanitize_md_file_stem("测试/文档:1"), "测试_文档_1");
        assert_eq!(sanitize_md_file_stem("a<>\"\\|?*b"), "a_______b");
        assert_eq!(sanitize_md_file_stem("  标题.. "), "标题");
        assert_eq!(sanitize_md_file_stem("   "), "未命名文档");
        assert_eq!(sanitize_md_file_stem("CON"), "_CON");
        assert_eq!(sanitize_md_file_stem("com1.txt"), "_com1.txt");
        assert_eq!(sanitize_md_file_stem("COM0"), "COM0");
        assert!(sanitize_md_file_stem(&"长".repeat(200)).chars().count() <= 80);
    }

    fn temp_mount_input(root: &Path, read_only: bool) -> ExternalMountInput {
        ExternalMountInput {
            name: "测试挂载".into(),
            root_path: root.to_string_lossy().to_string(),
            read_only,
            index_enabled: true,
            daily_mode: false,
            scan_interval: 10,
            sync_types: SyncTypeSettings::default(),
            sync_scope: MountSyncScope::default(),
        }
    }

    #[test]
    fn create_note_in_folder_writes_disk_file_and_shadow_note() {
        let root = std::env::temp_dir().join(format!(
            "kb_mount_create_note_{}",
            uuid::Uuid::new_v4()
        ));
        let sub = root.join("项目");
        std::fs::create_dir_all(&sub).unwrap();
        let db = Database::init(":memory:").unwrap();
        let mount = db
            .create_external_mount(&temp_mount_input(&root, false))
            .unwrap();
        let folder = db
            .ensure_external_folder(mount.id, mount.root_folder_id, "项目")
            .unwrap()
            .expect("镜像子文件夹");

        let note = MountService::create_note_in_folder(&db, folder, Some("测试/文档:1")).unwrap();
        assert_eq!(note.title, "测试/文档:1");
        assert_eq!(note.folder_id, Some(folder));
        let abs = PathBuf::from(note.source_file_path.clone().unwrap());
        assert_eq!(
            abs.file_name().unwrap().to_string_lossy(),
            "测试_文档_1.md"
        );
        assert_eq!(std::fs::read_to_string(&abs).unwrap(), "# 测试/文档:1\n\n");
        let meta = db.get_external_note_meta(note.id).unwrap().unwrap();
        assert_eq!(meta.rel_path, "项目/测试_文档_1.md");
        assert_eq!(meta.mount_id, mount.id);
        assert!(!meta.missing);

        // 同名再建 → 自动追加 (2)，不覆盖第一份
        let note2 =
            MountService::create_note_in_folder(&db, folder, Some("测试/文档:1")).unwrap();
        assert_eq!(
            PathBuf::from(note2.source_file_path.unwrap())
                .file_name()
                .unwrap()
                .to_string_lossy(),
            "测试_文档_1 (2).md"
        );

        // 空标题回落到默认名
        let note3 = MountService::create_note_in_folder(&db, folder, None).unwrap();
        assert_eq!(note3.title, "未命名文档");
        assert!(std::fs::read_to_string(sub.join("未命名文档.md"))
            .unwrap()
            .starts_with("# 未命名文档"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn create_note_in_folder_rejects_read_only_and_out_of_scope() {
        let root = std::env::temp_dir().join(format!(
            "kb_mount_create_note_reject_{}",
            uuid::Uuid::new_v4()
        ));
        let sub = root.join("项目");
        std::fs::create_dir_all(&sub).unwrap();

        // 只读挂载
        let db = Database::init(":memory:").unwrap();
        let ro_mount = db
            .create_external_mount(&temp_mount_input(&root, true))
            .unwrap();
        let ro_folder = db
            .ensure_external_folder(ro_mount.id, ro_mount.root_folder_id, "项目")
            .unwrap()
            .unwrap();
        let err = MountService::create_note_in_folder(&db, ro_folder, None).unwrap_err();
        assert!(err.to_string().contains("只读"), "错误信息应提示只读: {err}");
        assert!(std::fs::read_dir(&sub).unwrap().next().is_none(), "只读挂载不应在磁盘留下文件");

        // 白名单范围外
        let db2 = Database::init(":memory:").unwrap();
        let mut input = temp_mount_input(&root, false);
        input.sync_scope = scope(MountScopeMode::Include, &["其他"], true);
        let scoped = db2.create_external_mount(&input).unwrap();
        let scoped_folder = db2
            .ensure_external_folder(scoped.id, scoped.root_folder_id, "项目")
            .unwrap()
            .unwrap();
        let err = MountService::create_note_in_folder(&db2, scoped_folder, None).unwrap_err();
        assert!(err.to_string().contains("同步范围"), "错误信息应提示同步范围: {err}");
        assert!(std::fs::read_dir(&sub).unwrap().next().is_none(), "范围外不应在磁盘留下文件");

        let _ = std::fs::remove_dir_all(&root);
    }
}

/// 后台轮询：逐个挂载点做增量扫描
pub async fn run_mount_watch_loop(app: tauri::AppHandle) {
    log::info!("[mount-watch] 外部目录监听已启动");
    let mut last_scan = std::collections::HashMap::<i64, std::time::Instant>::new();

    loop {
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;

        let Some(state) = app.try_state::<crate::state::AppState>() else {
            continue;
        };
        let mounts = match state.db.list_external_mounts() {
            Ok(m) => m,
            Err(e) => {
                log::warn!("[mount-watch] 读取挂载点失败: {}", e);
                continue;
            }
        };

        for mount in mounts {
            if !mount.index_enabled || !mount.available {
                continue;
            }

            // 轻量目录巡检：只 stat 镜像目录是否还在磁盘上，与扫描间隔无关。
            // 用户在资源管理器删掉目录后，文档树能在 5 秒内同步消失，
            // 不用等下一轮完整扫描（默认 10 分钟）。
            match MountService::purge_vanished_external_dirs(&state.db, &mount) {
                Ok(n) if n > 0 => {
                    let _ = app.emit("external:changed", mount.id);
                    let _ = app.emit("db:external-changed", ());
                }
                Ok(_) => {}
                Err(e) => log::warn!("[mount-watch] 清理已删除目录失败 {}: {}", mount.name, e),
            }

            let interval = std::time::Duration::from_secs(mount.scan_interval.clamp(2, 3600) as u64);
            let due = last_scan
                .get(&mount.id)
                .map(|t| t.elapsed() >= interval)
                .unwrap_or(true);
            if !due {
                continue;
            }
            last_scan.insert(mount.id, std::time::Instant::now());

            match MountService::scan_mount(&state.db, &mount, &app, false) {
                Ok(r) => {
                    // 单文件失败只会进 result.errors，不打印的话日志里完全看不到原因
                    for err in &r.errors {
                        log::warn!("[mount-watch] {}: {}", mount.name, err);
                    }
                    if r.added + r.updated + r.missing > 0 {
                        log::info!(
                            "[mount-watch] {}: +{} ~{} -{}",
                            mount.name,
                            r.added,
                            r.updated,
                            r.missing
                        );
                        let _ = app.emit("external:changed", r.mount_id);
                        let _ = app.emit("db:external-changed", ());
                    }
                }
                Err(e) => log::warn!("[mount-watch] 扫描 {} 失败: {}", mount.name, e),
            }
        }
    }
}
