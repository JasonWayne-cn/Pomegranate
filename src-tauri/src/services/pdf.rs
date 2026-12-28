#[cfg(desktop)]
use std::collections::HashMap;
use std::path::{Path, PathBuf};
#[cfg(desktop)]
use std::sync::{Mutex, OnceLock};

#[cfg(desktop)]
use pdfium_render::prelude::*;
use serde::Serialize;

use crate::database::Database;
use crate::error::AppError;
use crate::models::{Note, NoteInput};
#[cfg(desktop)]
use crate::services::pdf_layout::PdfLayoutService;
#[cfg(desktop)]
use crate::services::{asset_path, image::ImageService};

/// PDFium 全局实例（嵌入 pdfium.dll），用作 pdf-extract 的 fallback。
///
/// pdfium-render 的 `Pdfium` 不实现 Send（内部 `Box<dyn PdfiumLibraryBindings>`），
/// 但 Tauri Command 在 worker 线程执行，需要跨线程共享。因此用 newtype 包裹并手动声明
/// Send/Sync —— 安全性由外层 `Mutex` 保证（同一时刻只有一个线程持有 PDFium 引用）。
///
/// 仅桌面端：移动端 NDK 加载动态库受沙盒限制，不引入 PDFium。
#[cfg(desktop)]
struct PdfiumGuard(Pdfium);
// SAFETY: PDFium 底层 C API 非线程安全，但我们通过 Mutex 串行化所有访问
#[cfg(desktop)]
unsafe impl Send for PdfiumGuard {}
#[cfg(desktop)]
unsafe impl Sync for PdfiumGuard {}

#[cfg(desktop)]
static PDFIUM: OnceLock<Mutex<PdfiumGuard>> = OnceLock::new();

/// 在持有 PDFium 全局锁的前提下执行闭包。
///
/// 供 `pdf_layout` 等模块复用同一份 PDFium 实例，避免重复加载 dll，
/// 也保证底层 C API 的串行访问。
#[cfg(desktop)]
pub(crate) fn with_pdfium<T>(f: impl FnOnce(&Pdfium) -> Result<T, String>) -> Result<T, String> {
    let mutex = PDFIUM
        .get()
        .ok_or_else(|| "PDFium 未初始化（dll 加载失败）".to_string())?;
    let guard = mutex
        .lock()
        .map_err(|e| format!("PDFium 锁被毒化: {}", e))?;
    f(&guard.0)
}

/// 应用启动时调用：初始化 PDFium 全局实例（仅桌面端）。
///
/// Windows: 编译时嵌入 pdfium.dll 到 EXE，运行时提取到 %TEMP% 加载。
/// macOS/Linux: 暂不支持嵌入，需外部提供 pdfium 动态库。
#[cfg(desktop)]
pub fn init_pdfium() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        const EMBEDDED_DLL: &[u8] = include_bytes!("../../pdfium/embedded/pdfium.dll");
        // 每个进程使用独立文件名：已加载的 DLL 在 Windows 上会被锁定，
        // 固定文件名会让第二个实例 / 测试进程无法覆盖写入（os error 32）。
        let dll_path =
            std::env::temp_dir().join(format!("inb_pdfium_embedded_{}.dll", std::process::id()));
        // 每次启动覆盖写入（临时目录在重启后由 OS 清理）
        std::fs::write(&dll_path, EMBEDDED_DLL)
            .map_err(|e| format!("PDFium 写入临时目录失败: {}", e))?;

        let bindings = Pdfium::bind_to_library(&dll_path).map_err(|e| e.to_string())?;
        let pdfium = Pdfium::new(bindings);
        PDFIUM
            .set(Mutex::new(PdfiumGuard(pdfium)))
            .map_err(|_| "PDFium 已被初始化过".to_string())
    }
    #[cfg(not(target_os = "windows"))]
    {
        // 非 Windows：尝试从当前目录加载系统库
        let bindings = Pdfium::bind_to_system_library().map_err(|e| e.to_string())?;
        let pdfium = Pdfium::new(bindings);
        PDFIUM
            .set(Mutex::new(PdfiumGuard(pdfium)))
            .map_err(|_| "PDFium 已被初始化过".to_string())
    }
}

/// PDF 资产目录名（dev 模式加 dev- 前缀实现数据隔离）
const PDFS_DIR_PROD: &str = "pdfs";
const PDFS_DIR_DEV: &str = "dev-pdfs";

#[inline]
fn pdfs_dir_name() -> &'static str {
    if cfg!(debug_assertions) {
        PDFS_DIR_DEV
    } else {
        PDFS_DIR_PROD
    }
}

/// 单个 PDF 导入结果，供前端展示进度/错误清单
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfImportResult {
    pub source_path: String,
    /// 成功：对应的文档 id；失败：None
    pub note_id: Option<i64>,
    /// 成功：文档标题；失败：None
    pub title: Option<String>,
    /// 失败时的错误消息
    pub error: Option<String>,
    /// 成功保留的图片数量
    pub image_count: usize,
    /// 非致命警告（图片跳过、上限截断等）
    pub warnings: Vec<String>,
    /// `structured` = 走 PDFium 结构化抽取；`text` = 回退纯文本
    pub extraction: String,
}

/// 单个 PDF 导入的内部结果（比 [`PdfImportResult`] 多带 Note 本体）。
pub struct PdfImportOutcome {
    pub note: Note,
    pub image_count: usize,
    pub warnings: Vec<String>,
    pub extraction: String,
}

/// 扫描件 OCR 的单页结果：页码（1 起）+ 合并成段后的识别文本。
#[cfg(desktop)]
struct OcrPage {
    page: usize,
    text: String,
}

/// OCR 临时目录：离开作用域自动整目录清理（含出错提前返回的路径）。
#[cfg(desktop)]
struct OcrScratch {
    dir: PathBuf,
    pages: Vec<OcrPage>,
}

#[cfg(desktop)]
impl Drop for OcrScratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub struct PdfService;

impl PdfService {
    /// 获取 PDF 根目录: {app_data_dir}/{prefix}pdfs/
    /// 仅抽取 PDF 纯文本（不落盘、不创建文档）。供 AI 会话附件等场景复用，
    /// 内部走与 `import_one` 相同的「pdf-extract → pdfium 修复重试」通路。
    pub fn extract_text_only(source: &Path) -> Result<String, AppError> {
        if !source.exists() {
            return Err(AppError::NotFound(format!(
                "PDF 文件不存在: {}",
                source.display()
            )));
        }
        let raw = extract_text_with_repair(source)?;
        Ok(normalize_text(&raw))
    }

    pub fn pdfs_dir(app_data_dir: &Path) -> PathBuf {
        app_data_dir.join(pdfs_dir_name())
    }

    /// 确保 PDF 目录存在
    pub fn ensure_dir(app_data_dir: &Path) -> Result<PathBuf, AppError> {
        let dir = Self::pdfs_dir(app_data_dir);
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    /// 把一个 PDF 文件导入为文档：抽取文本 → 创建文档 → 保存图片/交错 HTML → 拷贝原文件。
    pub fn import_one(
        app_data_dir: &Path,
        db: &Database,
        source_path: &str,
        folder_id: Option<i64>,
        keep_images: bool,
        max_images: usize,
        copy_source: bool,
    ) -> Result<PdfImportOutcome, AppError> {
        let source = Path::new(source_path);
        if !source.exists() {
            return Err(AppError::NotFound(format!(
                "PDF 文件不存在: {}",
                source_path
            )));
        }

        #[cfg(desktop)]
        {
            Self::import_one_desktop(
                app_data_dir,
                db,
                source,
                folder_id,
                keep_images,
                max_images,
                copy_source,
            )
        }
        #[cfg(not(desktop))]
        {
            let _ = (keep_images, max_images, copy_source);
            Self::import_one_mobile(app_data_dir, db, source, folder_id)
        }
    }

    #[cfg(desktop)]
    fn import_one_desktop(
        app_data_dir: &Path,
        db: &Database,
        source: &Path,
        folder_id: Option<i64>,
        keep_images: bool,
        max_images: usize,
        copy_source: bool,
    ) -> Result<PdfImportOutcome, AppError> {
        // 1. 保留图片时先只抽文本，确认不是扫描件后再解码图片；
        //    不保留图片时走原有纯文本链，避免改变既有 PDF 文本兼容行为。
        let mut warnings = Vec::new();
        let text_layout = if keep_images {
            match PdfLayoutService::extract(source, 0) {
                Ok(layout) => {
                    if layout.page_count == 0 {
                        warnings.push("PDF 未解析出页面，已按纯文本继续".to_string());
                    }
                    Some(layout)
                }
                Err(e) => {
                    log::warn!("PDF 结构化抽取失败，回退纯文本: {e}");
                    warnings.push(format!("结构化抽取失败，已回退纯文本: {e}"));
                    None
                }
            }
        } else {
            None
        };

        let (text, extraction) = match &text_layout {
            Some(layout) if layout.text_chars > 0 => (
                normalize_text(&layout.plain_text()),
                "structured".to_string(),
            ),
            // 结构化抽取成功但没拿到文字：可能是扫描件，也可能是 PDFium 对该字体不支持。
            // 先再试一次纯文本链；失败则保留空文本，交给下面的扫描件判定给出友好提示。
            Some(_) => match extract_text_with_repair(source) {
                Ok(raw) => {
                    let text = normalize_text(&raw);
                    if text.trim().is_empty() {
                        (String::new(), "structured".to_string())
                    } else {
                        (text, "text".to_string())
                    }
                }
                Err(e) => {
                    log::warn!("PDF 结构化抽取无文字且纯文本回退失败: {e}");
                    (String::new(), "structured".to_string())
                }
            },
            None => (
                normalize_text(&extract_text_with_repair(source)?),
                "text".to_string(),
            ),
        };

        if is_likely_scanned_pdf(&text) {
            // 扫描件：本地 OCR 引擎可用时自动识别（文本 + 可选页面图片），
            // 不可用才报错，避免用户被迫离开应用转格式。
            return Self::import_scanned_with_ocr(
                app_data_dir,
                db,
                source,
                folder_id,
                copy_source,
                text.chars().count(),
            );
        }

        // 2. 创建文档（先写纯文本 HTML，拿到 note_id 后保存图片并更新为交错 HTML）
        let title = Self::note_title(source);
        let note = db.create_note(&NoteInput {
            title,
            content: text_to_simple_html(&text),
            folder_id,
        })?;
        crate::services::note::NoteService::after_note_write(db, note.id);

        let mut image_paths = HashMap::new();
        let mut image_count = 0usize;

        let structured_text_available = text_layout
            .as_ref()
            .map(|layout| layout.text_chars > 0)
            .unwrap_or(false);

        if keep_images && structured_text_available {
            // 文本已确认可用，再跑一次带图片的结构化抽取。
            match PdfLayoutService::extract(source, max_images) {
                Ok(layout) if layout.text_chars == 0 => {
                    warnings.push("图片抽取结果缺少文本，已保留纯文本正文".to_string());
                }
                Ok(layout) => {
                    warnings.extend(layout.warnings.iter().cloned());
                    image_count = Self::persist_layout_images(
                        app_data_dir,
                        db,
                        note.id,
                        &layout,
                        max_images,
                        &mut warnings,
                        &mut image_paths,
                    );

                    if !image_paths.is_empty() {
                        let html = PdfLayoutService::render_html(&layout, &image_paths);
                        if !html.is_empty() {
                            if let Err(e) = db.update_note_content(note.id, &html) {
                                warnings.push(format!("图片已保存，但文档正文更新失败: {e}"));
                            }
                            crate::services::note::NoteService::after_note_write(db, note.id);
                        }
                    }
                }
                Err(e) => {
                    log::warn!("PDF 图片抽取失败，仅保留文本: {e}");
                    warnings.push(format!("图片抽取失败，已仅保留文本: {e}"));
                }
            }
        } else if keep_images && !structured_text_available {
            log::info!("PDF 结构化文本不可用，跳过图片保留");
        }

        // 3. 按设置决定是否拷贝原 PDF 并关联到文档。
        //    默认不复制：只在文档里保留抽取出的正文，避免同一份文件在
        //    sources/pdfs 与挂载目录各占一份。
        if copy_source {
            Self::attach_pdf(app_data_dir, db, source, note.id)?;
        }

        let note = db
            .get_note(note.id)?
            .ok_or_else(|| AppError::NotFound("刚创建的文档查询失败".into()))?;

        Ok(PdfImportOutcome {
            note,
            image_count,
            warnings,
            extraction,
        })
    }

    #[cfg(not(desktop))]
    fn import_one_mobile(
        app_data_dir: &Path,
        db: &Database,
        source: &Path,
        folder_id: Option<i64>,
    ) -> Result<PdfImportOutcome, AppError> {
        let raw_text = extract_text_with_repair(source)?;
        let text = normalize_text(&raw_text);

        if is_likely_scanned_pdf(&text) {
            return Err(AppError::Custom(format!(
                "PDF 抽出文字过少（仅 {} 字），多半是扫描件 / 图片型 PDF（无文字层）。移动端暂不支持保留图片。",
                text.chars().count()
            )));
        }

        let note = db.create_note(&NoteInput {
            title: Self::note_title(source),
            content: text_to_simple_html(&text),
            folder_id,
        })?;

        Self::attach_pdf(app_data_dir, db, source, note.id)?;
        let note = db
            .get_note(note.id)?
            .ok_or_else(|| AppError::NotFound("刚创建的文档查询失败".into()))?;

        Ok(PdfImportOutcome {
            note,
            image_count: 0,
            warnings: Vec::new(),
            extraction: "text".to_string(),
        })
    }

    /// 手动导入扫描件时 OCR 的页数上限（防止几百页 PDF 长时间卡住导入）。
    #[cfg(desktop)]
    const MANUAL_OCR_MAX_PAGES: usize = 500;

    /// 扫描件导入：本地 OCR 引擎识别每一页，只写入合并后的 OCR 文本。
    ///
    /// 刻意不保留每页整图：扫描件的页面图信息量低且体积大，正文只留可检索文本；
    /// 需要对照原页时仍可通过关联的源 PDF 打开。
    #[cfg(desktop)]
    fn import_scanned_with_ocr(
        app_data_dir: &Path,
        db: &Database,
        source: &Path,
        folder_id: Option<i64>,
        copy_source: bool,
        text_chars: usize,
    ) -> Result<PdfImportOutcome, AppError> {
        if !crate::services::ocr::is_available() {
            return Err(AppError::Custom(format!(
                "PDF 抽出文字过少（仅 {text_chars} 字），判定为扫描件 / 图片型 PDF，但本地 OCR 引擎未安装。请到「设置 → 扩展 → 可选组件」安装 OCR 引擎后重试，或先用 Adobe Acrobat、ABBYY、mineru 等工具转成可搜索文本后再导入。"
            )));
        }

        let mut warnings = Vec::new();
        let scratch = Self::ocr_scanned_pdf(source, &mut warnings)?;
        let title = Self::note_title(source);
        let text_html = Self::ocr_pages_html(&scratch.pages);
        let note = db.create_note(&NoteInput {
            title,
            content: text_html,
            folder_id,
        })?;

        if copy_source {
            Self::attach_pdf(app_data_dir, db, source, note.id)?;
        }

        let note = db
            .get_note(note.id)?
            .ok_or_else(|| AppError::NotFound("刚创建的文档查询失败".into()))?;
        Ok(PdfImportOutcome {
            note,
            image_count: 0,
            warnings,
            extraction: "ocr".to_string(),
        })
    }

    /// 渲染每一页 → OCR；临时 PNG 由 `OcrScratch` 在离开作用域时整目录删除。
    #[cfg(desktop)]
    fn ocr_scanned_pdf(
        source: &Path,
        warnings: &mut Vec<String>,
    ) -> Result<OcrScratch, AppError> {
        let dir = std::env::temp_dir().join(format!(
            "kb_pdf_ocr_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let pngs = render_pdf_to_pngs(source, &dir, Self::MANUAL_OCR_MAX_PAGES)
            .map_err(AppError::Custom)?;
        if pngs.is_empty() {
            return Err(AppError::Custom("PDF 没有可渲染的页面".into()));
        }
        if pngs.len() >= Self::MANUAL_OCR_MAX_PAGES {
            warnings.push(format!(
                "PDF 页数达到上限，仅识别前 {} 页",
                Self::MANUAL_OCR_MAX_PAGES
            ));
        }

        let mut pages = Vec::new();
        let mut total_chars = 0usize;
        for (index, png) in pngs.iter().enumerate() {
            match crate::services::ocr::recognize_image(png) {
                Ok(text) => {
                    // 逐行识别结果先合并成自然段，避免正文里一行一个 <br/>。
                    let merged = merge_ocr_lines(&text);
                    total_chars += merged.chars().count();
                    pages.push(OcrPage {
                        page: index + 1,
                        text: merged,
                    });
                }
                Err(e) => {
                    warnings.push(format!("第 {} 页 OCR 失败: {e}", index + 1));
                    pages.push(OcrPage {
                        page: index + 1,
                        text: String::new(),
                    });
                }
            }
        }

        if total_chars < 20 {
            return Err(AppError::Custom(
                "OCR 未能识别出有效文字（扫描质量过低、页面空白或语言不受支持）。建议提高扫描分辨率，或改用 Adobe Acrobat / ABBYY / mineru 等工具预先转换。".into(),
            ));
        }
        Ok(OcrScratch { dir, pages })
    }

    /// 组装扫描件正文：多页之间用分页线隔开，页面正文为合并后的 OCR 段落。
    #[cfg(desktop)]
    fn ocr_pages_html(pages: &[OcrPage]) -> String {
        let mut out = String::new();
        let multi_page = pages.len() > 1;
        for page in pages {
            if multi_page {
                out.push_str(&format!("<hr data-pdf-page=\"{}\" />\n", page.page));
            }
            if !page.text.trim().is_empty() {
                out.push_str(&text_to_simple_html(&page.text));
                out.push('\n');
            }
        }
        out
    }

    fn note_title(source: &Path) -> String {
        source
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "未命名 PDF".to_string())
    }

    /// 保存结构化抽取得到的图片，返回成功落盘数量。
    #[cfg(desktop)]
    fn persist_layout_images(
        app_data_dir: &Path,
        db: &Database,
        note_id: i64,
        layout: &crate::services::pdf_layout::PdfLayout,
        max_images: usize,
        warnings: &mut Vec<String>,
        paths: &mut HashMap<usize, String>,
    ) -> usize {
        let limit = max_images.min(layout.images.len());
        for (index, image) in layout.images.iter().take(limit).enumerate() {
            let file_name = format!("pdf-p{:04}-{:03}.png", image.page, index);
            log::debug!(
                "[pdf-import] 保存 {} ({}x{}, bbox {:?})",
                file_name,
                image.width,
                image.height,
                image.bbox
            );
            match ImageService::save_bytes(app_data_dir, note_id, &file_name, &image.png_bytes) {
                Ok(abs_path) => match asset_path::abs_to_rel(Path::new(&abs_path), app_data_dir) {
                    Some(rel) => {
                        paths.insert(index, rel);
                    }
                    None => warnings.push(format!(
                        "第 {} 页图片路径无法转换到数据目录，已跳过",
                        image.page
                    )),
                },
                Err(e) => warnings.push(format!("第 {} 页图片保存失败: {e}", image.page)),
            }
        }
        paths.len()
    }

    /// 拷贝原 PDF 到 `pdfs/<note_id>/<原文件名>.pdf` 并写回 source_file_path。
    ///
    /// 拷贝失败不算导入失败：文档已经创建，只是不关联原文件。
    fn attach_pdf(
        app_data_dir: &Path,
        db: &Database,
        source: &Path,
        note_id: i64,
    ) -> Result<(), AppError> {
        let safe_name = sanitize_pdf_filename(source);
        let rel_path = format!("{}/{}/{}", pdfs_dir_name(), note_id, safe_name);
        let dst = app_data_dir.join(&rel_path);

        if let Some(parent) = dst.parent() {
            if let Err(e) = std::fs::create_dir_all(parent) {
                log::warn!("PDF 子目录创建失败（文档已建）: {}", e);
                return Ok(());
            }
        }
        if let Err(e) = std::fs::copy(source, &dst) {
            log::warn!("PDF 原文件拷贝失败（文档已建）: {}", e);
            return Ok(());
        }

        db.set_note_source_file(note_id, Some(&rel_path), Some("pdf"))?;
        Ok(())
    }

    /// 批量导入，收集每条结果（不中断整体流程）
    pub fn import_many(
        app_data_dir: &Path,
        db: &Database,
        source_paths: &[String],
        folder_id: Option<i64>,
        keep_images: bool,
        max_images: usize,
        copy_source: bool,
    ) -> Vec<PdfImportResult> {
        source_paths
            .iter()
            .map(|p| {
                match Self::import_one(
                    app_data_dir,
                    db,
                    p,
                    folder_id,
                    keep_images,
                    max_images,
                    copy_source,
                ) {
                    Ok(outcome) => PdfImportResult {
                        source_path: p.clone(),
                        note_id: Some(outcome.note.id),
                        title: Some(outcome.note.title),
                        error: None,
                        image_count: outcome.image_count,
                        warnings: outcome.warnings,
                        extraction: outcome.extraction,
                    },
                    Err(e) => PdfImportResult {
                        source_path: p.clone(),
                        note_id: None,
                        title: None,
                        error: Some(e.to_string()),
                        image_count: 0,
                        warnings: Vec::new(),
                        extraction: "text".to_string(),
                    },
                }
            })
            .collect()
    }

    /// 根据 note_id 解析出 PDF 绝对路径（不存在则返回 None）
    pub fn resolve_pdf_absolute_path(app_data_dir: &Path, pdf_path: &str) -> Option<PathBuf> {
        let abs = app_data_dir.join(pdf_path);
        if abs.exists() {
            Some(abs)
        } else {
            None
        }
    }

    /// 删除文档关联的所有 PDF 文件（永久删除文档时调用）。
    ///
    /// 新格式（方案 C）：删整个 `pdfs/<note_id>/` 子目录；
    /// 旧格式（`pdfs/<note_id>.pdf`）由 trash 服务的 source_file_path 单文件删除负责，
    /// 这里只关注新格式目录，互不冲突。
    pub fn delete_note_pdfs(app_data_dir: &Path, note_id: i64) -> Result<(), AppError> {
        let dir = Self::pdfs_dir(app_data_dir).join(note_id.to_string());
        if dir.is_dir() {
            std::fs::remove_dir_all(&dir)?;
            log::info!("已删除文档 {} 的 PDF 子目录: {:?}", note_id, dir);
        }
        Ok(())
    }
}

/// PDF 原文件名清洗：保留中文 / 字母 / 数字 / 常见标点，过滤跨平台不安全字符。
///
/// 处理：
///  - 跨平台文件系统不允许的字符 `/ \ : * ? " < > |` 替换为 `_`
///  - 控制字符（0x00-0x1F、0x7F）一律删除
///  - 前后空白 / 点号 trim（Windows 不允许文件名以点结尾）
///  - 去后缀后限长 200 字符（仍预留给重名后缀），保留 `.pdf` 扩展
///  - 兜底：清洗后为空时返回 `untitled.pdf`
fn sanitize_pdf_filename(source: &Path) -> String {
    let raw_stem = source.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let cleaned: String = raw_stem
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            // 控制字符直接删
            c if (c as u32) < 0x20 || c == '\u{007F}' => '\0',
            other => other,
        })
        .filter(|c| *c != '\0')
        .collect();
    let trimmed = cleaned.trim().trim_end_matches('.').trim();
    let limited: String = trimmed.chars().take(200).collect();
    // 全部都是下划线（说明原名几乎全是非法字符）也视作无效，避免出现 "____.pdf"
    let all_underscore = !limited.is_empty() && limited.chars().all(|c| c == '_');
    if limited.is_empty() || all_underscore {
        "untitled.pdf".to_string()
    } else {
        format!("{}.pdf", limited)
    }
}

/// 抽取 PDF 文本；若首轮失败且错误属于 xref 类损坏，尝试字节级修复后重跑一次。
/// pdf_extract 0.9 对不认识的字体编码（如 CNKI 常见的 `GBK-EUC-H`）会 `panic!`，
/// 所以这里用 `catch_unwind` 全程兜底，避免整个 Tauri 后端进程被一份坏 PDF 击穿。
///
/// 完整失败链：
/// 1. `pdf-extract` 直抽
/// 2. xref 错误 → 字节级修复后重抽
/// 3. 上面两步都失败 → PDFium fallback（唯一能解中文 CMap 的路径）
/// 4. PDFium 也抽不出 → 返回友好错误
fn extract_text_with_repair(source: &Path) -> Result<String, AppError> {
    let first_err = match safe_extract_text(source) {
        Ok(t) if !t.trim().is_empty() => return Ok(t),
        Ok(_) => "pdf-extract 返回空文本".to_string(),
        Err(e) => e,
    };

    // 若是 xref 类错误，先试字节级修复
    let second_err = if is_xref_error(&first_err) {
        log::warn!("PDF 首轮抽取失败（xref 错误），尝试修复重试: {}", first_err);
        match try_extract_after_repair(source) {
            Ok(t) if !t.trim().is_empty() => {
                log::info!("PDF xref 修复成功，已抽取文本");
                return Ok(t);
            }
            Ok(_) => "修复后 pdf-extract 返回空文本".to_string(),
            Err(e) => e,
        }
    } else {
        first_err.clone()
    };

    // 最后的手段：PDFium fallback（仅桌面端）
    #[cfg(desktop)]
    {
        match extract_with_pdfium(source) {
            Ok(t) if !t.trim().is_empty() => {
                log::info!(
                    "PDF 通过 PDFium fallback 抽取成功（pdf-extract 路径报错: {}）",
                    first_err
                );
                Ok(t)
            }
            Ok(_) => {
                log::warn!("PDFium 抽取返回空文本（可能是扫描件 / 无文本层）");
                Err(AppError::Custom(
                    "PDF 无文本层（可能是纯图片扫描件），请先 OCR 后再导入".into(),
                ))
            }
            Err(pdfium_err) => {
                log::warn!(
                    "PDF 全部路径失败: pdf-extract={}, repair={}, pdfium={}",
                    first_err,
                    second_err,
                    pdfium_err
                );
                // 友好提示基于 pdf-extract 的错误文本（用户通常装的是 pdf-extract 路径）
                Err(AppError::Custom(friendly_extract_error(&second_err)))
            }
        }
    }

    // 移动端无 PDFium fallback，pdf-extract 路径都失败时直接返回友好错误
    #[cfg(mobile)]
    {
        log::warn!(
            "PDF 抽取失败（移动端无 PDFium fallback）: pdf-extract={}, repair={}",
            first_err,
            second_err
        );
        Err(AppError::Custom(friendly_extract_error(&second_err)))
    }
}

/// 用 PDFium 抽取 PDF 文本（逐页拼接）。PDFium 未初始化时返回 Err。
/// 仅桌面端：移动端无 PDFium 绑定。
#[cfg(desktop)]
fn extract_with_pdfium(source: &Path) -> Result<String, String> {
    let mutex = PDFIUM
        .get()
        .ok_or_else(|| "PDFium 未初始化（dll 加载失败）".to_string())?;
    let guard = mutex
        .lock()
        .map_err(|e| format!("PDFium 锁被毒化: {}", e))?;
    let pdfium = &guard.0;

    let doc = pdfium
        .load_pdf_from_file(source, None)
        .map_err(|e| format!("PDFium 打开 PDF 失败: {}", e))?;

    let mut pages_text = Vec::new();
    for page in doc.pages().iter() {
        let page_text = page
            .text()
            .map_err(|e| format!("PDFium 读取页面文本失败: {}", e))?;
        pages_text.push(page_text.all());
    }
    Ok(pages_text.join("\n\n"))
}

/// 用 `catch_unwind` 包裹 pdf_extract::extract_text，把 panic 也转成普通错误返回
fn safe_extract_text(path: &Path) -> Result<String, String> {
    let path = path.to_path_buf();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        pdf_extract::extract_text(&path)
    }));
    match result {
        Ok(Ok(s)) => Ok(s),
        Ok(Err(e)) => Err(e.to_string()),
        Err(panic_payload) => {
            let msg = if let Some(s) = panic_payload.downcast_ref::<&'static str>() {
                (*s).to_string()
            } else if let Some(s) = panic_payload.downcast_ref::<String>() {
                s.clone()
            } else {
                "PDF 解析发生未知 panic".to_string()
            };
            Err(format!("pdf-extract panic: {}", msg))
        }
    }
}

/// 读入整份 PDF → 做字节级修复 → 写到临时文件 → 重新调用 pdf_extract
fn try_extract_after_repair(source: &Path) -> Result<String, String> {
    let raw = std::fs::read(source).map_err(|e| e.to_string())?;
    let repaired = repair_pdf_bytes(&raw);

    // 临时文件放在系统临时目录，名字加 PID + 源文件 stem 防冲突
    let stem = source.file_stem().and_then(|s| s.to_str()).unwrap_or("src");
    // 只保留 ASCII 字母数字，避免临时目录路径里混中文被某些环境拒绝
    let safe_stem: String = stem
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(32)
        .collect();
    let tmp_name = format!("kb_pdf_repair_{}_{}.pdf", std::process::id(), safe_stem);
    let tmp_path = std::env::temp_dir().join(tmp_name);

    std::fs::write(&tmp_path, &repaired).map_err(|e| e.to_string())?;
    let result = safe_extract_text(&tmp_path);
    // 清理临时文件（失败不阻断）
    let _ = std::fs::remove_file(&tmp_path);
    result
}

/// 判定 pdf_extract 的错误信息是否属于"可修复"的 xref/trailer 类
fn is_xref_error(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    lower.contains("cross reference")
        || lower.contains("xref")
        || lower.contains("invalid start value")
        || lower.contains("trailer")
}

/// 字节级修复 PDF 中常见的 CNKI（知网）/非标准工具写出的格式问题
///
/// 处理两类违规：
/// 1. xref 头同行：`xref N M\n` → `xref\nN M\n`（PDF 1.7 §7.5.4 要求 xref 单独一行）
/// 2. `%%EOF` 之后有额外字节（CNKI 的 `WebFastLoad<FileProperty>...`）→ 截断
pub(crate) fn repair_pdf_bytes(data: &[u8]) -> Vec<u8> {
    let mut out = data.to_vec();
    fix_xref_header_inline(&mut out);
    truncate_after_last_eof(&mut out);
    out
}

/// 把 `xref ` 后紧跟数字的位置的空格替换为换行符
/// 只处理 `xref` 关键字且前后无字母数字粘连（避免误伤出现在流数据里的字节串）
fn fix_xref_header_inline(data: &mut [u8]) {
    let pat = b"xref ";
    let mut i = 0;
    while i + pat.len() < data.len() {
        if &data[i..i + pat.len()] == pat {
            // 前一个字节必须是换行/回车/空白，才是真正的 xref 关键字
            let prev_ok = i == 0 || matches!(data[i - 1], b'\n' | b'\r' | b' ' | b'\t');
            let next_byte = data[i + pat.len()];
            if prev_ok && next_byte.is_ascii_digit() {
                // i+4 是 "xref " 里的空格，替换为 \n
                data[i + 4] = b'\n';
            }
            i += pat.len();
        } else {
            i += 1;
        }
    }
}

/// 保留最后一个 `%%EOF` 及其后的一个换行符，截掉后续所有字节
fn truncate_after_last_eof(data: &mut Vec<u8>) {
    let eof = b"%%EOF";
    let pos = match data.windows(eof.len()).rposition(|w| w == eof) {
        Some(p) => p,
        None => return,
    };
    let after = pos + eof.len();
    let mut keep = after;
    if keep < data.len() && data[keep] == b'\r' {
        keep += 1;
        if keep < data.len() && data[keep] == b'\n' {
            keep += 1;
        }
    } else if keep < data.len() && data[keep] == b'\n' {
        keep += 1;
    }
    if keep < data.len() {
        data.truncate(keep);
    }
}

/// 把 pdf_extract 原始错误文本转成面向用户的友好提示
///
/// 常见失败类型：
/// - 字体编码 panic（如 `unsupported encoding GBK-EUC-H`）：CNKI 知网/方正等用了非标准中文 CMap
/// - xref / trailer 相关：PDF 交叉引用表损坏
/// - Encrypt / encryption：加密或带权限限制
/// - 其他：走通用提示，保留原文便于排查
fn friendly_extract_error(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    // 字体编码优先判断（CNKI PDF 修完 xref 后最常撞到的就是这个）
    if lower.contains("unsupported encoding")
        || lower.contains("cmap")
        || lower.contains("gbk-euc")
        || lower.contains("gb-euc")
        || (lower.contains("panic") && lower.contains("encoding"))
    {
        format!(
            "PDF 使用了当前版本不支持的中文字体编码（常见于中国知网下载件）。解决方案：用 Chrome/Edge 打开该 PDF，按 Ctrl+P → 目标选「另存为 PDF」→ 保存新文件后再导入即可。原始错误: {}",
            raw
        )
    } else if lower.contains("cross reference")
        || lower.contains("xref")
        || lower.contains("invalid start value")
        || lower.contains("trailer")
    {
        format!(
            "PDF 交叉引用表损坏，无法解析。请用 Chrome/Edge 打开该 PDF，然后「打印 → 另存为 PDF」生成新文件后再导入。原始错误: {}",
            raw
        )
    } else if lower.contains("encrypt") {
        format!(
            "PDF 已加密或有权限限制，暂不支持导入。请先解除加密后再试。原始错误: {}",
            raw
        )
    } else {
        format!("PDF 文本抽取失败: {}", raw)
    }
}

/// T-B06: 启发式判定一份 PDF 是否多半是扫描件（无文字层）
///
/// 阈值 50 char 是经验值：
/// - 普通 PDF 即便只有 1 页，正文也常 100+ 字符
/// - 仅页码 / 页眉的"几乎空"PDF 一般不会被用户用来"导入文档"
/// - 扫描件 pdf-extract 几乎必然返回空字符串或纯空白
///
/// 仅看 trim 后的 char 数；不分中英文。
fn is_likely_scanned_pdf(text: &str) -> bool {
    text.trim().chars().count() < 50
}

/// OCR 逐行结果 → 自然段：同一段内的换行折叠（CJK 之间不加空格），空行保留为段落分隔。
#[cfg(desktop)]
fn merge_ocr_lines(text: &str) -> String {
    let mut paragraphs: Vec<String> = Vec::new();
    let mut current = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            if !current.is_empty() {
                paragraphs.push(std::mem::take(&mut current));
            }
            continue;
        }
        append_ocr_line(&mut current, line);
    }
    if !current.is_empty() {
        paragraphs.push(current);
    }
    paragraphs.join("\n\n")
}

#[cfg(desktop)]
fn append_ocr_line(acc: &mut String, line: &str) {
    if acc.is_empty() {
        acc.push_str(line);
        return;
    }
    let prev = acc.chars().last().unwrap_or(' ');
    let next = line.chars().next().unwrap_or(' ');
    // 英文断词：上一行以连字符结尾、下一行小写字母开头 → 直接拼接并去掉连字符
    if prev == '-' && next.is_ascii_lowercase() {
        acc.pop();
        acc.push_str(line);
        return;
    }
    let no_space = (is_cjk(prev) && is_cjk(next))
        || matches!(
            next,
            '，' | '。' | '；' | '：' | '、' | '！' | '？' | '）' | '】' | '》' | '」' | '』'
                | ',' | '.' | ';' | ':' | '!' | '?' | ')' | ']' | '}'
        )
        || matches!(prev, '(' | '[' | '{' | '（' | '【' | '《' | '「' | '『');
    if !no_space {
        acc.push(' ');
    }
    acc.push_str(line);
}

#[cfg(desktop)]
fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0x3000..=0x303F | 0xFF00..=0xFFEF
    )
}

/// 把抽出的纯文本转成简单 HTML（段落分隔），兼容 Tiptap StarterKit 解析
fn text_to_simple_html(text: &str) -> String {
    if text.trim().is_empty() {
        return String::new();
    }
    // 以空行切成段落；段落内保留换行
    let paragraphs: Vec<String> = text
        .split("\n\n")
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .map(|p| {
            let escaped = html_escape(p).replace('\n', "<br/>");
            format!("<p>{}</p>", escaped)
        })
        .collect();
    paragraphs.join("\n")
}

/// 规范化文本：清洗 pdf-extract 抽出的常见垃圾字符并修整结构
///
/// 处理顺序：
/// 1. 换行规范化（CRLF → LF）
/// 2. 逐行清洗：去零宽字符、行首 PUA/豆腐字符还原为 "• "、行内 PUA/替换字符删除
/// 3. 多余空行压成最多 2 个
pub(crate) fn normalize_text(raw: &str) -> String {
    let lf = raw.replace("\r\n", "\n").replace('\r', "\n");
    let cleaned: String = lf
        .split('\n')
        .map(clean_line)
        .collect::<Vec<_>>()
        .join("\n");
    collapse_blank_lines(&cleaned)
}

/// 单行清洗：处理零宽字符、行首项目符号字形、行内不可打印字符
fn clean_line(line: &str) -> String {
    // 1. 去零宽字符
    let no_zw: String = line.chars().filter(|c| !is_zero_width(*c)).collect();

    // 2. 行首处理：跳过前导空白，若开头是疑似项目符号字形（PUA / FFFD 等），还原成 "•"
    let leading_ws: String = no_zw.chars().take_while(|c| c.is_whitespace()).collect();
    let body = &no_zw[leading_ws.len()..];

    if let Some(first) = body.chars().next() {
        if is_likely_bullet_glyph(first) {
            // 吃掉连续多个 bullet 字形（PDF 有时一个 bullet 占多个字符）
            let bullet_end = body
                .char_indices()
                .find(|(_, c)| !is_likely_bullet_glyph(*c))
                .map(|(i, _)| i)
                .unwrap_or(body.len());
            let rest = &body[bullet_end..];
            return format!("{}• {}", leading_ws, strip_unprintable(rest).trim_start());
        }
    }

    // 3. 非项目符号行：仅做行内不可打印清洗
    format!("{}{}", leading_ws, strip_unprintable(body))
}

/// 删除行内的 PUA 区段字符与替换字符（这些是 pdf-extract 没解出的字形残留）
fn strip_unprintable(s: &str) -> String {
    s.chars()
        .filter(|&c| !is_pua(c) && c != '\u{FFFD}')
        .collect()
}

/// 0-宽字符（不可见但污染搜索/光标）
fn is_zero_width(c: char) -> bool {
    matches!(
        c,
        '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}' | '\u{2060}'
    )
}

/// Unicode Private Use Area（PDF 嵌入子集字体常用区段，无字形定义）
fn is_pua(c: char) -> bool {
    matches!(c as u32, 0xE000..=0xF8FF)
}

/// 判断是否疑似"被错抽的项目符号字形"
///
/// PDF 里项目符号 `•` 在很多字体（如 Wingdings、Symbol、自制嵌入字体）
/// 走的是 PUA 字形，pdf-extract 输出 \uF0B7 / \uFFFD / 各种 PUA 码点。
fn is_likely_bullet_glyph(c: char) -> bool {
    is_pua(c) || c == '\u{FFFD}'
}

/// 把连续 3+ 个换行压成 2 个，整体 trim
fn collapse_blank_lines(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut newline_run = 0usize;
    for ch in s.chars() {
        if ch == '\n' {
            newline_run += 1;
            if newline_run <= 2 {
                out.push('\n');
            }
        } else {
            newline_run = 0;
            out.push(ch);
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(desktop)]
    #[test]
    fn ocr_pages_html_keeps_text_without_page_images() {
        let pages = vec![
            OcrPage {
                page: 1,
                text: "第一页内容".into(),
            },
            OcrPage {
                page: 2,
                text: String::new(),
            },
        ];
        let html = PdfService::ocr_pages_html(&pages);
        assert!(html.contains("<hr data-pdf-page=\"1\" />"), "{html}");
        assert!(html.contains("<p>第一页内容</p>"), "{html}");
        assert!(!html.contains("<img"), "扫描件不应插入页面图片: {html}");
        assert!(html.contains("<hr data-pdf-page=\"2\" />"), "{html}");
    }

    #[cfg(desktop)]
    #[test]
    fn merge_ocr_lines_joins_wrapped_lines() {
        let text = "第一行内容\n第二行继续\n\nEnglish line one\nline two\nhyphen-\nated";
        assert_eq!(
            merge_ocr_lines(text),
            "第一行内容第二行继续\n\nEnglish line one line two hyphenated"
        );
    }

    #[test]
    fn pua_at_line_start_becomes_bullet() {
        let raw = "\u{E020} 将本软件作为独立产品销售\n普通段落";
        let out = normalize_text(raw);
        assert!(out.starts_with("• 将本软件作为独立产品销售"));
        assert!(out.contains("普通段落"));
    }

    #[test]
    fn fffd_at_line_start_becomes_bullet() {
        let raw = "\u{FFFD} 第一项\n\u{FFFD} 第二项";
        let out = normalize_text(raw);
        assert_eq!(out, "• 第一项\n• 第二项");
    }

    #[test]
    fn zero_width_chars_removed() {
        let raw = "正\u{200B}文\u{FEFF}内\u{200C}容";
        assert_eq!(normalize_text(raw), "正文内容");
    }

    #[test]
    fn inline_pua_stripped_normal_line_kept() {
        let raw = "正文里夹\u{E100}个 PUA";
        assert_eq!(normalize_text(raw), "正文里夹个 PUA");
    }

    #[test]
    fn excessive_blank_lines_collapsed() {
        let raw = "A\n\n\n\nB\n\n\n\n\nC";
        assert_eq!(normalize_text(raw), "A\n\nB\n\nC");
    }

    // ─── PDF 字节级修复测试 ──────────────────────────────

    #[test]
    fn is_xref_error_matches_real_lopdf_message() {
        let msg = "PDF error: failed parsing cross reference table: invalid start value";
        assert!(is_xref_error(msg));
    }

    #[test]
    fn is_xref_error_ignores_unrelated_errors() {
        assert!(!is_xref_error("Encrypted PDF is not supported"));
        assert!(!is_xref_error("Unknown font encoding"));
    }

    #[test]
    fn friendly_error_recognizes_gbk_encoding_panic() {
        let msg = "pdf-extract panic: unsupported encoding GBK-EUC-H";
        let out = friendly_extract_error(msg);
        assert!(out.contains("中文字体编码"));
        assert!(out.contains("Chrome") || out.contains("Edge"));
    }

    #[test]
    fn friendly_error_recognizes_xref_error() {
        let msg = "PDF error: failed parsing cross reference table: invalid start value";
        let out = friendly_extract_error(msg);
        assert!(out.contains("交叉引用表损坏"));
    }

    #[test]
    fn friendly_error_recognizes_encrypted_pdf() {
        let msg = "PDF error: document is encrypted";
        let out = friendly_extract_error(msg);
        assert!(out.contains("加密"));
    }

    #[test]
    fn fix_xref_header_converts_inline_to_canonical() {
        // CNKI 常见：xref 0 3\n...
        let mut data = b"header\nxref 0 3\n0000000000 65535 f\ntrailer".to_vec();
        fix_xref_header_inline(&mut data);
        assert_eq!(
            data,
            b"header\nxref\n0 3\n0000000000 65535 f\ntrailer".to_vec()
        );
    }

    #[test]
    fn fix_xref_header_leaves_canonical_form_untouched() {
        let original = b"header\nxref\n0 3\n0000000000 65535 f\ntrailer".to_vec();
        let mut data = original.clone();
        fix_xref_header_inline(&mut data);
        assert_eq!(data, original);
    }

    #[test]
    fn fix_xref_header_does_not_touch_xref_keyword_inside_word() {
        // "xxref 0 5" 不是关键字（前字节是 'x'），不应该被改
        let original = b"xxref 0 5\n".to_vec();
        let mut data = original.clone();
        fix_xref_header_inline(&mut data);
        assert_eq!(data, original);
    }

    #[test]
    fn truncate_after_last_eof_strips_trailing_garbage() {
        let mut data =
            b"%PDF-1.6\nsome content\n%%EOF\nWebFastLoad<FileProperty>trash</FileProperty>"
                .to_vec();
        truncate_after_last_eof(&mut data);
        assert_eq!(data, b"%PDF-1.6\nsome content\n%%EOF\n".to_vec());
    }

    #[test]
    fn truncate_after_last_eof_keeps_crlf() {
        let mut data = b"%PDF-1.6\n%%EOF\r\nGARBAGE".to_vec();
        truncate_after_last_eof(&mut data);
        assert_eq!(data, b"%PDF-1.6\n%%EOF\r\n".to_vec());
    }

    #[test]
    fn truncate_after_last_eof_noop_when_clean() {
        let original = b"%PDF-1.6\n%%EOF\n".to_vec();
        let mut data = original.clone();
        truncate_after_last_eof(&mut data);
        assert_eq!(data, original);
    }

    #[test]
    fn repair_pdf_bytes_fixes_cnki_style_document() {
        // 模拟 CNKI 输出：xref 和头同行 + %%EOF 后附加元数据
        let input = b"%PDF-1.6\n\
                      3 0 obj\nendobj\n\
                      xref 0 2\n0000000000 65535 f\n0000000015 00000 n\n\
                      trailer\n<<>>\nstartxref\n20\n%%EOF\n\
                      WebFastLoad<FileProperty>junk</FileProperty>"
            .to_vec();
        let out = repair_pdf_bytes(&input);
        // xref 必须被换行
        assert!(out.windows(5).any(|w| w == b"xref\n"));
        assert!(!out.windows(5).any(|w| w == b"xref "));
        // %%EOF 后不允许再出现 WebFastLoad
        let tail = String::from_utf8_lossy(&out);
        assert!(!tail.contains("WebFastLoad"));
        assert!(tail.ends_with("%%EOF\n"));
    }

    // ─── T-B06 扫描件检测 ─────────────────────────────

    #[test]
    fn scanned_pdf_empty_text_detected() {
        assert!(is_likely_scanned_pdf(""));
        assert!(is_likely_scanned_pdf("   \n  \t  "));
    }

    #[test]
    fn scanned_pdf_only_page_number_detected() {
        // 只有页码 / 页眉的极简 PDF 也算扫描件
        assert!(is_likely_scanned_pdf("1\n\n2\n\n3"));
        assert!(is_likely_scanned_pdf("Page 1 of 10"));
    }

    #[test]
    fn normal_pdf_not_detected_as_scanned() {
        // 一段正常正文（>= 50 字符）不应被误判为扫描件
        let normal_text = "这是一份正常的 PDF 文档，包含了足够多的中英文混合文字内容，
应该能够顺利被识别为有完整文字层的可导入 PDF 文件，不会被错误判定为扫描件。";
        assert!(!is_likely_scanned_pdf(normal_text));

        let english =
            "This is a normal PDF document with enough text content to pass the scanned-PDF detection threshold.";
        assert!(!is_likely_scanned_pdf(english));
    }

    // ─── sanitize_pdf_filename 测试（方案 C 路径生成依赖） ─────────────

    #[test]
    fn sanitize_keeps_chinese_and_normal_chars() {
        let p = Path::new("D:/dl/管理视角读故事-绩效考核.pdf");
        assert_eq!(sanitize_pdf_filename(p), "管理视角读故事-绩效考核.pdf");
    }

    #[test]
    fn sanitize_replaces_unsafe_chars() {
        // 不含路径分隔符的单段名，Windows 不允许的字符全部转 _
        // (`/` `\` 是 Path 分隔符不能放在文件名里测，已被 file_stem 切掉)
        let p = Path::new(r#"D:/dl/a:b*c?d"e<f>g|h.pdf"#);
        assert_eq!(sanitize_pdf_filename(p), "a_b_c_d_e_f_g_h.pdf");
    }

    #[test]
    fn sanitize_strips_control_chars() {
        // 模拟带换行 / 制表符的文件名（极罕见但理论可能）
        let p = Path::new("D:/dl/abc\u{0007}\tdef.pdf");
        assert_eq!(sanitize_pdf_filename(p), "abcdef.pdf");
    }

    #[test]
    fn sanitize_trims_trailing_dot_and_space() {
        let p = Path::new("D:/dl/  hello..  .pdf");
        // file_stem 切掉 .pdf 后是 "  hello..  "，trim 空白 + 去末尾点 → "hello"
        assert_eq!(sanitize_pdf_filename(p), "hello.pdf");
    }

    #[test]
    fn sanitize_falls_back_to_untitled_when_empty() {
        // 全是非法字符 → 清洗后空串 → 兜底
        let p = Path::new(r#"D:/dl/?/<>|".pdf"#);
        assert_eq!(sanitize_pdf_filename(p), "untitled.pdf");
    }

    #[test]
    fn sanitize_truncates_excessively_long_names() {
        // 200 个汉字 + .pdf 是合理上限
        let stem: String = "字".repeat(300);
        let raw = format!("D:/dl/{}.pdf", stem);
        let p = Path::new(&raw);
        let out = sanitize_pdf_filename(p);
        // 200 个汉字 + ".pdf"
        assert_eq!(out.chars().count(), 204);
        assert!(out.ends_with(".pdf"));
    }

    #[test]
    fn boundary_exactly_50_chars_not_scanned() {
        // 50 字符正好应当通过（阈值是 < 50）
        let text: String = "a".repeat(50);
        assert!(!is_likely_scanned_pdf(&text));
        let text: String = "a".repeat(49);
        assert!(is_likely_scanned_pdf(&text));
    }
}

pub(crate) fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// 把 PDF 每页渲染成 PNG 写到 `out_dir`，返回生成的 PNG 路径（按页序）。
/// 供 OCR 扫描件用（无文本层的 PDF 先转图再识别）。`max_pages` 限制页数防超大 PDF 卡死。
/// 仅桌面端：依赖 PDFium。
#[cfg(desktop)]
pub fn render_pdf_to_pngs(
    source: &Path,
    out_dir: &Path,
    max_pages: usize,
) -> Result<Vec<PathBuf>, String> {
    let mutex = PDFIUM
        .get()
        .ok_or_else(|| "PDFium 未初始化（dll 加载失败）".to_string())?;
    let guard = mutex.lock().map_err(|e| format!("PDFium 锁被毒化: {e}"))?;
    let pdfium = &guard.0;

    let doc = pdfium
        .load_pdf_from_file(source, None)
        .map_err(|e| format!("PDFium 打开 PDF 失败: {e}"))?;

    std::fs::create_dir_all(out_dir).map_err(|e| format!("创建 OCR 临时目录失败: {e}"))?;

    let config = PdfRenderConfig::new()
        .set_target_width(1600)
        .set_maximum_height(2400);

    let mut out = Vec::new();
    for (idx, page) in doc.pages().iter().enumerate() {
        if idx >= max_pages {
            log::warn!(
                "[ocr] PDF 页数超过上限 {}，仅识别前 {} 页",
                max_pages,
                max_pages
            );
            break;
        }
        let bitmap = page
            .render_with_config(&config)
            .map_err(|e| format!("渲染第 {} 页失败: {e}", idx + 1))?;
        let img = bitmap.as_image();
        let png_path = out_dir.join(format!("page_{:04}.png", idx));
        img.save(&png_path)
            .map_err(|e| format!("保存第 {} 页 PNG 失败: {e}", idx + 1))?;
        out.push(png_path);
    }
    Ok(out)
}
