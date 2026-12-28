//! EPUB 导入：解包 zip 容器，按 OPF spine 顺序把 XHTML 转成 Tiptap 可读的 HTML。
//!
//! 与 PDF/Word 导入的差异：
//! - EPUB 正文本来就是结构化 XHTML：标题、段落、列表、表格可以直接保留；
//! - 公式是 MathML（EPUB3），这里转成 `$...$` / `$$...$$` LaTeX，交给编辑器 KaTeX 渲染；
//! - 图片从 zip 内抽出，经 `ImageService` 落盘后改写为 `kb-asset://` URL。
//!
//! 不支持 DRM 加密的 EPUB（文件头会被识别为不可读 zip）。
//! 挂载索引场景复用同一套渲染器，但只保留正文、不落图片。

use std::collections::HashMap;
use std::path::Path;

use quick_xml::events::Event;
use quick_xml::Reader;
use serde::Serialize;

use crate::database::Database;
use crate::error::AppError;
use crate::models::{Note, NoteInput};
use crate::services::doc_extract::{open_zip, read_zip_bytes, read_zip_part};
use crate::services::image::ImageService;
use crate::services::{asset_path, pdf::html_escape};

const EPUB_DIR_PROD: &str = "epubs";
const EPUB_DIR_DEV: &str = "dev-epubs";

#[inline]
fn epubs_dir_name() -> &'static str {
    if cfg!(debug_assertions) {
        EPUB_DIR_DEV
    } else {
        EPUB_DIR_PROD
    }
}

/// 单个 EPUB 导入结果，字段与 PDF 导入结果保持同构，方便前端复用提示 UI。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EpubImportResult {
    pub source_path: String,
    pub note_id: Option<i64>,
    pub title: Option<String>,
    pub error: Option<String>,
    pub image_count: usize,
    pub warnings: Vec<String>,
    /// 成功解析的 spine 章节数
    pub chapter_count: usize,
}

pub struct EpubImportOutcome {
    pub note: Note,
    pub image_count: usize,
    pub warnings: Vec<String>,
    pub chapter_count: usize,
}

/// 解析出的 EPUB 元数据与阅读顺序。
struct EpubBook {
    title: Option<String>,
    chapters: Vec<(String, String)>,
}

/// 待落盘的图片引用（渲染阶段先占位，创建文档后再保存）。
struct ImageRef {
    marker: String,
    entry: String,
    alt: String,
}

struct RenderOutput {
    html: String,
    images: Vec<ImageRef>,
    warnings: Vec<String>,
}

pub struct EpubService;

impl EpubService {
    /// 只抽取正文 HTML（不落图片），供外部目录挂载索引复用。
    pub fn extract_index_html(path: &Path) -> Result<String, AppError> {
        let book = Self::read_book(path)?;
        let rendered = render_book(&book, false);
        if html_text_len(&rendered.html) < 20 {
            return Err(AppError::Custom(
                "EPUB 没有可抽取的正文（可能只有图片或加密内容）".into(),
            ));
        }
        Ok(rendered.html)
    }

    /// 把一个 EPUB 导入为文档。
    pub fn import_one(
        app_data_dir: &Path,
        db: &Database,
        source_path: &str,
        folder_id: Option<i64>,
        copy_source: bool,
    ) -> Result<EpubImportOutcome, AppError> {
        let source = Path::new(source_path);
        if !source.exists() {
            return Err(AppError::NotFound(format!(
                "EPUB 文件不存在: {source_path}"
            )));
        }
        let book = Self::read_book(source)?;
        let rendered = render_book(&book, true);
        if html_text_len(&rendered.html) < 20 {
            return Err(AppError::Custom(
                "EPUB 没有可导入的正文（可能只有图片或加密内容）".into(),
            ));
        }

        let title = book
            .title
            .clone()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| Self::note_title(source));

        let note = db.create_note(&NoteInput {
            title,
            content: String::new(),
            folder_id,
        })?;

        let mut warnings = rendered.warnings;
        let mut image_count = 0usize;
        let html = Self::persist_images(
            app_data_dir,
            source,
            note.id,
            rendered.html,
            rendered.images,
            &mut image_count,
            &mut warnings,
        );

        if let Err(e) = db.update_note_content(note.id, &html) {
            warnings.push(format!("正文保存失败: {e}"));
        }
        crate::services::note::NoteService::after_note_write(db, note.id);

        if copy_source {
            if let Err(e) = Self::attach_source(app_data_dir, db, source, note.id) {
                warnings.push(format!("原 EPUB 关联失败（文档已导入）: {e}"));
            }
        }

        let note = db
            .get_note(note.id)?
            .ok_or_else(|| AppError::NotFound("刚创建的文档查询失败".into()))?;

        Ok(EpubImportOutcome {
            note,
            image_count,
            warnings,
            chapter_count: book.chapters.len(),
        })
    }

    pub fn import_many(
        app_data_dir: &Path,
        db: &Database,
        source_paths: &[String],
        folder_id: Option<i64>,
        copy_source: bool,
    ) -> Vec<EpubImportResult> {
        source_paths
            .iter()
            .map(|p| match Self::import_one(app_data_dir, db, p, folder_id, copy_source) {
                Ok(outcome) => EpubImportResult {
                    source_path: p.clone(),
                    note_id: Some(outcome.note.id),
                    title: Some(outcome.note.title),
                    error: None,
                    image_count: outcome.image_count,
                    warnings: outcome.warnings,
                    chapter_count: outcome.chapter_count,
                },
                Err(e) => EpubImportResult {
                    source_path: p.clone(),
                    note_id: None,
                    title: None,
                    error: Some(e.to_string()),
                    image_count: 0,
                    warnings: Vec::new(),
                    chapter_count: 0,
                },
            })
            .collect()
    }

    fn note_title(source: &Path) -> String {
        source
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "未命名 EPUB".to_string())
    }

    /// 把渲染阶段的图片占位符替换为真实 kb-asset URL。
    fn persist_images(
        app_data_dir: &Path,
        source: &Path,
        note_id: i64,
        mut html: String,
        images: Vec<ImageRef>,
        image_count: &mut usize,
        warnings: &mut Vec<String>,
    ) -> String {
        if images.is_empty() {
            return html;
        }
        let mut zip = match open_zip(source) {
            Ok(zip) => zip,
            Err(e) => {
                warnings.push(format!("图片抽取失败（文件无法重新打开）: {e}"));
                for img in &images {
                    html = html.replace(&img.marker, "");
                }
                return html;
            }
        };
        let mut saved: HashMap<String, Option<String>> = HashMap::new();
        for (index, img) in images.iter().enumerate() {
            let url = saved
                .entry(img.entry.clone())
                .or_insert_with(|| {
                    Self::save_zip_image(
                        &mut zip,
                        app_data_dir,
                        note_id,
                        index,
                        &img.entry,
                        warnings,
                    )
                })
                .clone();
            match url {
                Some(url) => {
                    *image_count += 1;
                    let tag = format!(
                        "<img src=\"kb-asset://{}\" alt=\"{}\" />",
                        html_escape(&url),
                        html_escape(&img.alt)
                    );
                    html = html.replace(&img.marker, &tag);
                }
                None => {
                    html = html.replace(&img.marker, "");
                }
            }
        }
        html
    }

    fn save_zip_image(
        zip: &mut zip::ZipArchive<std::fs::File>,
        app_data_dir: &Path,
        note_id: i64,
        index: usize,
        entry: &str,
        warnings: &mut Vec<String>,
    ) -> Option<String> {
        let bytes = match read_zip_bytes(zip, entry) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                warnings.push(format!("图片缺失: {entry}"));
                return None;
            }
            Err(e) => {
                warnings.push(format!("图片读取失败 {entry}: {e}"));
                return None;
            }
        };
        if bytes.len() < 512 {
            return None;
        }
        // 位图做尺寸过滤，SVG 等无法解码的格式直接保留。
        if let Ok(image) = image::load_from_memory(&bytes) {
            if image.width() < 48 || image.height() < 48 {
                return None;
            }
        }
        let base = entry.rsplit('/').next().unwrap_or("image");
        let file_name = format!("epub-{:03}-{}", index, sanitize_file_name(base));
        match ImageService::save_bytes(app_data_dir, note_id, &file_name, &bytes) {
            Ok(abs_path) => asset_path::abs_to_rel(Path::new(&abs_path), app_data_dir),
            Err(e) => {
                warnings.push(format!("图片保存失败 {entry}: {e}"));
                None
            }
        }
    }

    /// 拷贝原 EPUB 到 `epubs/<note_id>/<原文件名>.epub` 并写回 source_file。
    fn attach_source(
        app_data_dir: &Path,
        db: &Database,
        source: &Path,
        note_id: i64,
    ) -> Result<(), AppError> {
        let safe_name = sanitize_file_name(
            source
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "book.epub".to_string())
                .as_str(),
        );
        let rel_path = format!("{}/{}/{}", epubs_dir_name(), note_id, safe_name);
        let dst = app_data_dir.join(&rel_path);
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(source, &dst)?;
        db.set_note_source_file(note_id, Some(&rel_path), Some("epub"))?;
        Ok(())
    }

    /// 解包并解析 container.xml → OPF → spine 章节正文。
    fn read_book(path: &Path) -> Result<EpubBook, AppError> {
        let mut zip = open_zip(path).map_err(|e| {
            AppError::Custom(format!(
                "无法打开 EPUB（不是合法 zip 或受 DRM 保护）: {e}"
            ))
        })?;

        let container = read_zip_part(&mut zip, "META-INF/container.xml")?
            .ok_or_else(|| AppError::Custom("EPUB 缺少 META-INF/container.xml".into()))?;
        let opf_path = parse_container(&container)
            .ok_or_else(|| AppError::Custom("EPUB container.xml 中没有 rootfile".into()))?;
        let opf_xml = read_zip_part(&mut zip, &opf_path)?
            .ok_or_else(|| AppError::Custom(format!("EPUB 缺少 OPF: {opf_path}")))?;
        let opf = parse_opf(&opf_xml)?;
        if opf.spine.is_empty() {
            return Err(AppError::Custom("EPUB spine 为空，没有可导入章节".into()));
        }

        let opf_dir = zip_dir(&opf_path);
        let mut chapters = Vec::new();
        for href in &opf.spine {
            let entry = resolve_href(&opf_dir, href);
            match read_chapter(&mut zip, &entry)? {
                Some(text) => chapters.push((entry, text)),
                None => log::warn!("[epub] spine 章节缺失: {entry}"),
            }
        }
        if chapters.is_empty() {
            return Err(AppError::Custom("EPUB 的章节文件全部缺失".into()));
        }

        Ok(EpubBook {
            title: opf.title,
            chapters,
        })
    }
}

fn read_chapter(
    zip: &mut zip::ZipArchive<std::fs::File>,
    entry: &str,
) -> Result<Option<String>, AppError> {
    // 优先按 UTF-8 读取；声明了其他编码的旧书按字节宽松解码，避免整本失败。
    match read_zip_part(zip, entry)? {
        Some(text) => Ok(Some(strip_bom(&text).to_string())),
        None => Ok(None),
    }
}

fn strip_bom(s: &str) -> &str {
    s.strip_prefix('\u{feff}').unwrap_or(s)
}

// ─── OPF / container 解析 ────────────────────────────────────────────

struct Opf {
    title: Option<String>,
    spine: Vec<String>,
}

fn parse_container(xml: &str) -> Option<String> {
    let root = parse_tree(xml).ok()?;
    find_first(&root, "rootfile")
        .and_then(|el| el.attr("full-path"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn parse_opf(xml: &str) -> Result<Opf, AppError> {
    let root = parse_tree(xml)?;
    let metadata = find_first(&root, "metadata");
    let title = metadata
        .and_then(|m| find_first(m, "title"))
        .map(text_of)
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());

    let manifest = find_first(&root, "manifest");
    let mut hrefs: HashMap<String, String> = HashMap::new();
    if let Some(manifest) = manifest {
        for item in find_all(manifest, "item") {
            let Some(id) = item.attr("id") else { continue };
            let Some(href) = item.attr("href") else { continue };
            let media = item.attr("media-type").unwrap_or_default();
            if media.contains("xhtml") || media.contains("html") || media.is_empty() {
                hrefs.insert(id.to_string(), href.to_string());
            }
        }
    }

    let mut spine = Vec::new();
    if let Some(spine_el) = find_first(&root, "spine") {
        for itemref in find_all(spine_el, "itemref") {
            if itemref.attr("linear").map(|v| v.eq_ignore_ascii_case("no")) == Some(true) {
                continue;
            }
            if let Some(idref) = itemref.attr("idref") {
                if let Some(href) = hrefs.get(idref) {
                    spine.push(href.clone());
                }
            }
        }
    }

    Ok(Opf { title, spine })
}

// ─── 极简 XML 树 ────────────────────────────────────────────────────

#[derive(Debug, Default)]
struct El {
    tag: String,
    attrs: Vec<(String, String)>,
    children: Vec<Node>,
}

#[derive(Debug)]
enum Node {
    Element(El),
    Text(String),
}

impl El {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

fn parse_tree(xml: &str) -> Result<El, AppError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut root = El {
        tag: "root".into(),
        ..Default::default()
    };
    let mut stack: Vec<El> = Vec::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => stack.push(el_from_start(&e)),
            Ok(Event::Empty(e)) => {
                let node = Node::Element(el_from_start(&e));
                match stack.last_mut() {
                    Some(parent) => parent.children.push(node),
                    None => root.children.push(node),
                }
            }
            Ok(Event::Text(e)) => {
                let raw = String::from_utf8_lossy(e.as_ref());
                let text = decode_entities(&raw);
                let node = Node::Text(text);
                match stack.last_mut() {
                    Some(parent) => parent.children.push(node),
                    None => root.children.push(node),
                }
            }
            Ok(Event::CData(e)) => {
                let text = String::from_utf8_lossy(e.as_ref()).into_owned();
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(Node::Text(text));
                }
            }
            Ok(Event::End(_)) => {
                if let Some(node) = stack.pop() {
                    match stack.last_mut() {
                        Some(parent) => parent.children.push(Node::Element(node)),
                        None => root.children.push(Node::Element(node)),
                    }
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => {
                return Err(AppError::Custom(format!(
                    "EPUB XHTML 解析失败（偏移 {}）: {e}",
                    reader.buffer_position()
                )))
            }
        }
    }

    Ok(root)
}

fn el_from_start(e: &quick_xml::events::BytesStart<'_>) -> El {
    let tag = String::from_utf8_lossy(e.local_name().as_ref())
        .to_ascii_lowercase();
    let mut attrs = Vec::new();
    for attr in e.attributes().flatten() {
        let key = String::from_utf8_lossy(attr.key.local_name().as_ref()).to_ascii_lowercase();
        let value = decode_entities(&String::from_utf8_lossy(attr.value.as_ref()));
        attrs.push((key, value));
    }
    El {
        tag,
        attrs,
        children: Vec::new(),
    }
}

fn find_first<'a>(el: &'a El, tag: &str) -> Option<&'a El> {
    if el.tag == tag {
        return Some(el);
    }
    for child in &el.children {
        if let Node::Element(child) = child {
            if let Some(found) = find_first(child, tag) {
                return Some(found);
            }
        }
    }
    None
}

fn find_all<'a>(el: &'a El, tag: &'a str) -> Vec<&'a El> {
    let mut out = Vec::new();
    collect_all(el, tag, &mut out);
    out
}

fn collect_all<'a>(el: &'a El, tag: &str, out: &mut Vec<&'a El>) {
    for child in &el.children {
        if let Node::Element(child) = child {
            if child.tag == tag {
                out.push(child);
            }
            collect_all(child, tag, out);
        }
    }
}

fn text_of(el: &El) -> String {
    let mut out = String::new();
    collect_text(el, &mut out);
    out
}

fn collect_text(el: &El, out: &mut String) {
    for child in &el.children {
        match child {
            Node::Text(t) => out.push_str(t),
            Node::Element(e) => collect_text(e, out),
        }
    }
}

// ─── 正文渲染（XHTML → Tiptap HTML） ───────────────────────────────

fn render_book(book: &EpubBook, collect_images: bool) -> RenderOutput {
    let mut html = String::new();
    let mut images = Vec::new();
    let mut warnings = Vec::new();
    for (entry, xhtml) in &book.chapters {
        match parse_tree(xhtml) {
            Ok(root) => {
                let body = find_first(&root, "body").unwrap_or(&root);
                let mut ctx = RenderCtx {
                    chapter_entry: entry,
                    collect_images,
                    images: &mut images,
                };
                let rendered = render_block_children(body, &mut ctx);
                if !rendered.trim().is_empty() {
                    html.push_str(rendered.trim());
                    html.push('\n');
                }
            }
            Err(e) => warnings.push(format!("章节 {entry} 解析失败: {e}")),
        }
    }
    RenderOutput {
        html: html.trim().to_string(),
        images,
        warnings,
    }
}

struct RenderCtx<'a> {
    chapter_entry: &'a str,
    collect_images: bool,
    images: &'a mut Vec<ImageRef>,
}

fn render_block_children(el: &El, ctx: &mut RenderCtx<'_>) -> String {
    let mut out = String::new();
    let mut inline = String::new();
    for child in &el.children {
        match child {
            Node::Text(t) => inline.push_str(&html_escape(&normalize_ws(t))),
            Node::Element(e) if is_block(e) => {
                flush_inline(&mut inline, &mut out);
                out.push_str(&render_block(e, ctx));
            }
            Node::Element(e) => inline.push_str(&render_inline(e, ctx)),
        }
    }
    flush_inline(&mut inline, &mut out);
    out
}

fn flush_inline(buffer: &mut String, out: &mut String) {
    let trimmed = buffer.trim();
    if !trimmed.is_empty() {
        out.push_str("<p>");
        out.push_str(trimmed);
        out.push_str("</p>\n");
    }
    buffer.clear();
}

fn is_block(el: &El) -> bool {
    match el.tag.as_str() {
        "address" | "article" | "aside" | "blockquote" | "details" | "div" | "dl"
        | "figcaption" | "figure" | "footer" | "form" | "h1" | "h2" | "h3" | "h4"
        | "h5" | "h6" | "header" | "hr" | "li" | "main" | "nav" | "ol" | "p" | "pre"
        | "section" | "table" | "ul" | "caption" | "tbody" | "thead" | "tfoot" | "tr"
        | "td" | "th" | "colgroup" => true,
        "math" => el.attr("display") == Some("block"),
        _ => false,
    }
}

fn render_block(el: &El, ctx: &mut RenderCtx<'_>) -> String {
    match el.tag.as_str() {
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            let inner = render_inline_children(el, ctx);
            if inner.trim().is_empty() {
                String::new()
            } else {
                format!("<{0}>{1}</{0}>\n", el.tag, inner.trim())
            }
        }
        "p" => {
            let inner = render_inline_children(el, ctx);
            if inner.trim().is_empty() {
                String::new()
            } else {
                format!("<p>{}</p>\n", inner.trim())
            }
        }
        "blockquote" => {
            let inner = render_block_children(el, ctx);
            if inner.trim().is_empty() {
                String::new()
            } else {
                format!("<blockquote>\n{}</blockquote>\n", inner)
            }
        }
        "ul" | "ol" => {
            let inner = render_list(el, ctx);
            if inner.trim().is_empty() {
                String::new()
            } else {
                format!("<{0}>\n{1}</{0}>\n", el.tag, inner)
            }
        }
        "li" => render_list_item(el, ctx),
        "table" => render_table(el, ctx),
        "pre" => {
            let text = text_of(el);
            if text.trim().is_empty() {
                String::new()
            } else {
                format!("<pre><code>{}</code></pre>\n", html_escape(text.trim_matches('\n')))
            }
        }
        "figcaption" | "caption" => {
            let inner = render_inline_children(el, ctx);
            if inner.trim().is_empty() {
                String::new()
            } else {
                format!("<p><em>{}</em></p>\n", inner.trim())
            }
        }
        "hr" => "<hr/>\n".to_string(),
        "dl" => {
            // 定义列表降级成「术语加粗 + 释义段落」，保持阅读语义。
            let mut out = String::new();
            for child in &el.children {
                if let Node::Element(e) = child {
                    match e.tag.as_str() {
                        "dt" => {
                            let inner = render_inline_children(e, ctx);
                            if !inner.trim().is_empty() {
                                out.push_str(&format!("<p><strong>{}</strong></p>\n", inner.trim()));
                            }
                        }
                        "dd" => {
                            let inner = render_inline_children(e, ctx);
                            if !inner.trim().is_empty() {
                                out.push_str(&format!("<p>{}</p>\n", inner.trim()));
                            }
                        }
                        _ => out.push_str(&render_block(e, ctx)),
                    }
                }
            }
            out
        }
        "math" => {
            let latex = math_to_latex(el);
            if latex.trim().is_empty() {
                String::new()
            } else {
                format!("<p>$${}$$</p>\n", html_escape(latex.trim()))
            }
        }
        // div/section/figure 等纯容器：透明展开
        _ => render_block_children(el, ctx),
    }
}

fn render_inline_children(el: &El, ctx: &mut RenderCtx<'_>) -> String {
    let mut out = String::new();
    for child in &el.children {
        match child {
            Node::Text(t) => out.push_str(&html_escape(&normalize_ws(t))),
            Node::Element(e) if is_block(e) => {
                // 块级元素出现在行内上下文（例如 p 里套 div）：降级为行内渲染。
                out.push_str(&render_inline(e, ctx));
            }
            Node::Element(e) => out.push_str(&render_inline(e, ctx)),
        }
    }
    out
}

fn render_inline(el: &El, ctx: &mut RenderCtx<'_>) -> String {
    match el.tag.as_str() {
        "strong" | "b" => format!("<strong>{}</strong>", render_inline_children(el, ctx)),
        "em" | "i" | "cite" | "dfn" => {
            format!("<em>{}</em>", render_inline_children(el, ctx))
        }
        "u" | "ins" => format!("<u>{}</u>", render_inline_children(el, ctx)),
        "s" | "strike" | "del" => format!("<s>{}</s>", render_inline_children(el, ctx)),
        "sub" => format!("<sub>{}</sub>", render_inline_children(el, ctx)),
        "sup" => format!("<sup>{}</sup>", render_inline_children(el, ctx)),
        "code" | "kbd" | "samp" | "tt" => {
            format!("<code>{}</code>", render_inline_children(el, ctx))
        }
        "br" => "<br/>".to_string(),
        "img" => render_image(el, ctx),
        "a" | "link" => {
            let inner = render_inline_children(el, ctx);
            let href = el.attr("href").unwrap_or("");
            if href.starts_with("http://") || href.starts_with("https://") || href.starts_with("mailto:")
            {
                format!("<a href=\"{}\">{}</a>", html_escape(href), inner)
            } else {
                // 内部锚点 / 跨章节链接在单篇笔记里没有意义，只保留文字。
                inner
            }
        }
        "math" => {
            let latex = math_to_latex(el);
            if latex.trim().is_empty() {
                String::new()
            } else if el.attr("display") == Some("block") {
                format!("$${}$$", html_escape(latex.trim()))
            } else {
                format!("${}$", html_escape(latex.trim()))
            }
        }
        // span / font / small / mark / abbr 等：透明保留内容
        _ => render_inline_children(el, ctx),
    }
}

fn render_image(el: &El, ctx: &mut RenderCtx<'_>) -> String {
    if !ctx.collect_images {
        return String::new();
    }
    let Some(src) = el.attr("src") else {
        return String::new();
    };
    let src = src.trim();
    if src.is_empty() || src.starts_with("data:") || src.starts_with("http://") || src.starts_with("https://")
    {
        return String::new();
    }
    let entry = resolve_href(&zip_dir(ctx.chapter_entry), &src);
    let alt = el.attr("alt").unwrap_or("").trim().to_string();
    let marker = format!("<!--EPUB-IMG-{}-->", ctx.images.len());
    ctx.images.push(ImageRef {
        marker: marker.clone(),
        entry,
        alt,
    });
    marker
}

fn render_list(el: &El, ctx: &mut RenderCtx<'_>) -> String {
    let mut out = String::new();
    for child in &el.children {
        if let Node::Element(e) = child {
            if e.tag == "li" {
                out.push_str(&render_list_item(e, ctx));
            } else if is_block(e) {
                out.push_str(&render_block(e, ctx));
            }
        }
    }
    out
}

fn render_list_item(el: &El, ctx: &mut RenderCtx<'_>) -> String {
    // Tiptap listItem 的内容模型是「paragraph block*」，行内内容必须包一层 <p>。
    let mut inline = String::new();
    let mut nested = String::new();
    for child in &el.children {
        match child {
            Node::Text(t) => inline.push_str(&html_escape(&normalize_ws(t))),
            Node::Element(e) if is_block(e) => {
                if e.tag == "ul" || e.tag == "ol" {
                    nested.push_str(&render_block(e, ctx));
                } else {
                    nested.push_str(&render_inline(e, ctx));
                }
            }
            Node::Element(e) => inline.push_str(&render_inline(e, ctx)),
        }
    }
    let mut out = String::from("<li>");
    let trimmed = inline.trim();
    if trimmed.is_empty() {
        out.push_str("<p></p>");
    } else {
        out.push_str("<p>");
        out.push_str(trimmed);
        out.push_str("</p>");
    }
    out.push_str(&nested);
    out.push_str("</li>\n");
    out
}

fn render_table(el: &El, ctx: &mut RenderCtx<'_>) -> String {
    let mut out = String::new();
    // caption 放在表格前，避免 Tiptap 表格节点吞掉 caption。
    if let Some(caption) = el
        .children
        .iter()
        .find_map(|c| match c {
            Node::Element(e) if e.tag == "caption" => Some(e),
            _ => None,
        })
    {
        let inner = render_inline_children(caption, ctx);
        if !inner.trim().is_empty() {
            out.push_str(&format!("<p><strong>{}</strong></p>\n", inner.trim()));
        }
    }

    let mut rows = Vec::new();
    collect_rows(el, &mut rows);
    if rows.is_empty() {
        return String::new();
    }
    out.push_str("<table><tbody>\n");
    for row in &rows {
        out.push_str("<tr>");
        for cell in &row.cells {
            let tag = if cell.is_header { "th" } else { "td" };
            let inner = render_cell_content(cell.el, ctx);
            out.push_str(&format!("<{0}>{1}</{0}>", tag, inner));
        }
        out.push_str("</tr>\n");
    }
    out.push_str("</tbody></table>\n");
    out
}

struct TableCell<'a> {
    el: &'a El,
    is_header: bool,
}

fn collect_rows<'a>(el: &'a El, rows: &mut Vec<Row<'a>>) {
    for child in &el.children {
        if let Node::Element(e) = child {
            match e.tag.as_str() {
                "tr" => rows.push(Row {
                    cells: e
                        .children
                        .iter()
                        .filter_map(|c| match c {
                            Node::Element(cell) if cell.tag == "td" || cell.tag == "th" => {
                                Some(TableCell {
                                    el: cell,
                                    is_header: cell.tag == "th",
                                })
                            }
                            _ => None,
                        })
                        .collect(),
                }),
                "thead" | "tbody" | "tfoot" => collect_rows(e, rows),
                _ => {}
            }
        }
    }
}

struct Row<'a> {
    cells: Vec<TableCell<'a>>,
}

fn render_cell_content(el: &El, ctx: &mut RenderCtx<'_>) -> String {
    let inner = render_block_children(el, ctx);
    if inner.trim().is_empty() {
        let inline = render_inline_children(el, ctx);
        if inline.trim().is_empty() {
            "<p></p>".to_string()
        } else {
            format!("<p>{}</p>", inline.trim())
        }
    } else {
        inner.trim().to_string()
    }
}

// ─── MathML → LaTeX ─────────────────────────────────────────────────

fn math_to_latex(math: &El) -> String {
    let mut out = String::new();
    for child in &math.children {
        render_math(child, &mut out);
    }
    cleanup_latex(&out)
}

fn render_math(node: &Node, out: &mut String) {
    let Node::Element(el) = node else {
        if let Node::Text(t) = node {
            out.push_str(&latex_symbols(&normalize_ws(t)));
        }
        return;
    };
    match el.tag.as_str() {
        "mi" => out.push_str(&latex_ident(&text_of(el))),
        "mn" => out.push_str(text_of(el).trim()),
        "mo" => out.push_str(&latex_operator(&text_of(el))),
        "mtext" | "ms" => {
            out.push_str("\\text{");
            out.push_str(&latex_text_escape(&text_of(el)));
            out.push('}');
        }
        "mspace" => out.push_str("\\,"),
        "msup" => {
            if let (Some(base), Some(exp)) = (math_child(el, 0), math_child(el, 1)) {
                out.push_str(&group_math(&math_to_latex_node(base)));
                out.push_str("^{");
                out.push_str(&math_to_latex_node(exp));
                out.push('}');
            }
        }
        "msub" => {
            if let (Some(base), Some(sub)) = (math_child(el, 0), math_child(el, 1)) {
                out.push_str(&group_math(&math_to_latex_node(base)));
                out.push_str("_{");
                out.push_str(&math_to_latex_node(sub));
                out.push('}');
            }
        }
        "msubsup" => {
            if let (Some(base), Some(sub), Some(sup)) =
                (math_child(el, 0), math_child(el, 1), math_child(el, 2))
            {
                out.push_str(&group_math(&math_to_latex_node(base)));
                out.push_str("_{");
                out.push_str(&math_to_latex_node(sub));
                out.push_str("}^{");
                out.push_str(&math_to_latex_node(sup));
                out.push('}');
            }
        }
        "mfrac" => {
            if let (Some(num), Some(den)) = (math_child(el, 0), math_child(el, 1)) {
                out.push_str("\\frac{");
                out.push_str(&math_to_latex_node(num));
                out.push_str("}{");
                out.push_str(&math_to_latex_node(den));
                out.push('}');
            }
        }
        "msqrt" => {
            out.push_str("\\sqrt{");
            out.push_str(&math_to_latex_node(el));
            out.push('}');
        }
        "mroot" => {
            if let (Some(base), Some(index)) = (math_child(el, 0), math_child(el, 1)) {
                out.push_str("\\sqrt[");
                out.push_str(&math_to_latex_node(index));
                out.push_str("]{");
                out.push_str(&math_to_latex_node(base));
                out.push('}');
            }
        }
        "mover" => {
            if let (Some(base), Some(over)) = (math_child(el, 0), math_child(el, 1)) {
                let base_tex = math_to_latex_node(base);
                let over_tex = math_to_latex_node(over);
                match over_tex.trim() {
                    "\u{00AF}" | "\u{203E}" | "\u{02C9}" => {
                        out.push_str(&format!("\\bar{{{}}}", base_tex))
                    }
                    "\u{005E}" => out.push_str(&format!("\\hat{{{}}}", base_tex)),
                    "\u{2192}" => out.push_str(&format!("\\vec{{{}}}", base_tex)),
                    "." | "\u{02D9}" => out.push_str(&format!("\\dot{{{}}}", base_tex)),
                    "\u{00A8}" => out.push_str(&format!("\\ddot{{{}}}", base_tex)),
                    "'" | "\u{2032}" => {
                        out.push_str(&group_math(&base_tex));
                        out.push_str("^{\\prime}");
                    }
                    other => out.push_str(&format!(
                        "\\overset{{{}}}{{{}}}",
                        other,
                        base_tex
                    )),
                }
            }
        }
        "munder" => {
            if let (Some(base), Some(under)) = (math_child(el, 0), math_child(el, 1)) {
                let base_tex = math_to_latex_node(base);
                let under_tex = math_to_latex_node(under);
                if let Some(cmd) = big_operator(&base_tex) {
                    out.push_str(cmd);
                    out.push_str("_{");
                    out.push_str(&under_tex);
                    out.push('}');
                } else if base_tex.trim() == "lim" {
                    out.push_str("\\lim_{");
                    out.push_str(&under_tex);
                    out.push('}');
                } else {
                    out.push_str(&format!("\\underset{{{}}}{{{}}}", under_tex, base_tex));
                }
            }
        }
        "munderover" => {
            if let (Some(base), Some(under), Some(over)) =
                (math_child(el, 0), math_child(el, 1), math_child(el, 2))
            {
                let base_tex = math_to_latex_node(base);
                let under_tex = math_to_latex_node(under);
                let over_tex = math_to_latex_node(over);
                if let Some(cmd) = big_operator(&base_tex) {
                    out.push_str(cmd);
                    out.push_str("_{");
                    out.push_str(&under_tex);
                    out.push_str("}^{");
                    out.push_str(&over_tex);
                    out.push('}');
                } else if base_tex.trim() == "lim" {
                    out.push_str("\\lim_{");
                    out.push_str(&under_tex);
                    out.push('}');
                } else {
                    out.push_str(&format!(
                        "\\underset{{{}}}{{\\overset{{{}}}{{{}}}}}",
                        under_tex, over_tex, base_tex
                    ));
                }
            }
        }
        "mfenced" => {
            let open = el.attr("open").unwrap_or("(");
            let close = el.attr("close").unwrap_or(")");
            out.push_str(open);
            let sep = el.attr("separators").unwrap_or(",");
            let mut first = true;
            for child in &el.children {
                if let Node::Element(e) = child {
                    if !first {
                        out.push_str(sep);
                    }
                    first = false;
                    out.push_str(&math_to_latex_node(e));
                }
            }
            out.push_str(close);
        }
        "mtable" => {
            let mut rows: Vec<String> = Vec::new();
            for child in &el.children {
                if let Node::Element(e) = child {
                    if e.tag == "mtr" {
                        let cells: Vec<String> = e
                            .children
                            .iter()
                            .filter_map(|c| match c {
                                Node::Element(cell) if cell.tag == "mtd" => {
                                    Some(math_to_latex_node(cell))
                                }
                                _ => None,
                            })
                            .collect();
                        rows.push(cells.join(" & "));
                    }
                }
            }
            out.push_str("\\begin{matrix}");
            out.push_str(&rows.join(" \\\\ "));
            out.push_str("\\end{matrix}");
        }
        "semantics" => {
            if let Some(first) = el
                .children
                .iter()
                .find(|c| matches!(c, Node::Element(_)))
            {
                render_math(first, out);
            }
        }
        "annotation" | "annotation-xml" => {}
        // mrow / mstyle / mpadded / menclose / merror / mphantom / mtd / math 等：透明
        _ => {
            for child in &el.children {
                render_math(child, out);
            }
        }
    }
}

fn math_to_latex_node(el: &El) -> String {
    let mut out = String::new();
    for child in &el.children {
        render_math(child, &mut out);
    }
    cleanup_latex(&out)
}

fn math_child(el: &El, index: usize) -> Option<&El> {
    el.children
        .iter()
        .filter_map(|c| match c {
            Node::Element(e) => Some(e),
            _ => None,
        })
        .nth(index)
}

fn big_operator(tex: &str) -> Option<&'static str> {
    match tex.trim() {
        "\\sum" | "\u{2211}" => Some("\\sum"),
        "\\prod" | "\u{220F}" => Some("\\prod"),
        "\\int" | "\u{222B}" => Some("\\int"),
        "\\iint" | "\u{222C}" => Some("\\iint"),
        "\\oint" | "\u{222E}" => Some("\\oint"),
        "\\bigcup" | "\u{22C3}" => Some("\\bigcup"),
        "\\bigcap" | "\u{22C2}" => Some("\\bigcap"),
        _ => None,
    }
}

fn group_math(tex: &str) -> String {
    let t = tex.trim();
    if t.is_empty() {
        return "{}".into();
    }
    let single_char = t.chars().count() == 1;
    let single_command =
        t.starts_with('\\') && !t.contains(' ') && !t.contains('{') && !t.contains('}');
    if single_char || single_command {
        t.to_string()
    } else {
        format!("{{{}}}", t)
    }
}

fn latex_ident(text: &str) -> String {
    let t = text.trim();
    if t.is_empty() {
        return String::new();
    }
    if t.chars().all(|c| c.is_ascii_alphabetic()) && t.chars().count() > 1 {
        // 多字母标识符（diag / sin 等）按函数名直立排版
        return format!("\\mathrm{{{}}}", latex_text_escape(t));
    }
    latex_symbols(t)
}

fn latex_operator(text: &str) -> String {
    let t = text.trim();
    if t.is_empty() {
        return String::new();
    }
    latex_symbols(t)
}

fn latex_symbols(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        match ch {
            '\u{2211}' => out.push_str("\\sum "),
            '\u{220F}' => out.push_str("\\prod "),
            '\u{222B}' => out.push_str("\\int "),
            '\u{222E}' => out.push_str("\\oint "),
            '\u{221E}' => out.push_str("\\infty "),
            '\u{2202}' => out.push_str("\\partial "),
            '\u{2207}' => out.push_str("\\nabla "),
            '\u{00D7}' => out.push_str("\\times "),
            '\u{00F7}' => out.push_str("\\div "),
            '\u{22C5}' | '\u{00B7}' | '\u{2219}' | '\u{2022}' => out.push_str("\\cdot "),
            '\u{2264}' => out.push_str("\\leq "),
            '\u{2265}' => out.push_str("\\geq "),
            '\u{2260}' => out.push_str("\\neq "),
            '\u{00B1}' => out.push_str("\\pm "),
            '\u{2213}' => out.push_str("\\mp "),
            '\u{2248}' => out.push_str("\\approx "),
            '\u{223C}' => out.push_str("\\sim "),
            '\u{2192}' => out.push_str("\\to "),
            '\u{2190}' => out.push_str("\\leftarrow "),
            '\u{21D2}' => out.push_str("\\Rightarrow "),
            '\u{2208}' => out.push_str("\\in "),
            '\u{221A}' => out.push_str("\\sqrt "),
            '\u{221D}' => out.push_str("\\propto "),
            '\u{2032}' => out.push_str("\\prime "),
            '\u{2033}' => out.push_str("\\prime\\prime "),
            '\u{03B1}' => out.push_str("\\alpha "),
            '\u{03B2}' => out.push_str("\\beta "),
            '\u{03B3}' => out.push_str("\\gamma "),
            '\u{03B4}' => out.push_str("\\delta "),
            '\u{0394}' => out.push_str("\\Delta "),
            '\u{03B5}' => out.push_str("\\epsilon "),
            '\u{03B6}' => out.push_str("\\zeta "),
            '\u{03B7}' => out.push_str("\\eta "),
            '\u{03B8}' => out.push_str("\\theta "),
            '\u{0398}' => out.push_str("\\Theta "),
            '\u{03BA}' => out.push_str("\\kappa "),
            '\u{03BB}' => out.push_str("\\lambda "),
            '\u{039B}' => out.push_str("\\Lambda "),
            '\u{03BC}' => out.push_str("\\mu "),
            '\u{03BD}' => out.push_str("\\nu "),
            '\u{03BE}' => out.push_str("\\xi "),
            '\u{03C0}' => out.push_str("\\pi "),
            '\u{03A0}' => out.push_str("\\Pi "),
            '\u{03C1}' => out.push_str("\\rho "),
            '\u{03C3}' => out.push_str("\\sigma "),
            '\u{03A3}' => out.push_str("\\Sigma "),
            '\u{03C4}' => out.push_str("\\tau "),
            '\u{03C6}' | '\u{03D5}' => out.push_str("\\phi "),
            '\u{03C9}' => out.push_str("\\omega "),
            '\u{03A9}' => out.push_str("\\Omega "),
            '\u{2212}' => out.push('-'),
            '\u{2061}' => {}
            '\u{00A0}' => out.push(' '),
            c => out.push_str(&latex_text_escape(&c.to_string())),
        }
    }
    out
}

fn latex_text_escape(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\textbackslash{}"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '$' => out.push_str("\\$"),
            '%' => out.push_str("\\%"),
            '&' => out.push_str("\\&"),
            '#' => out.push_str("\\#"),
            '_' => out.push_str("\\_"),
            '^' => out.push_str("\\^{}"),
            '~' => out.push_str("\\~{}"),
            c => out.push(c),
        }
    }
    out
}

fn cleanup_latex(tex: &str) -> String {
    let mut out = String::with_capacity(tex.len());
    let mut prev_space = false;
    for ch in tex.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out.trim().to_string()
}

// ─── 文本 / 路径工具 ────────────────────────────────────────────────

fn normalize_ws(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() || ch == '\u{00A0}' {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out
}

fn decode_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(idx) = rest.find('&') {
        out.push_str(&rest[..idx]);
        let after = &rest[idx + 1..];
        if let Some(semi) = after.find(';') {
            let entity = &after[..semi];
            if let Some(ch) = decode_entity(entity) {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn decode_entity(entity: &str) -> Option<char> {
    if let Some(hex) = entity
        .strip_prefix("#x")
        .or_else(|| entity.strip_prefix("#X"))
    {
        return u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
    }
    if let Some(dec) = entity.strip_prefix('#') {
        return dec.parse::<u32>().ok().and_then(char::from_u32);
    }
    Some(match entity {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{00A0}',
        "ndash" => '\u{2013}',
        "mdash" => '\u{2014}',
        "hellip" => '\u{2026}',
        "times" => '\u{00D7}',
        "divide" => '\u{00F7}',
        "minus" => '\u{2212}',
        "deg" => '\u{00B0}',
        "plusmn" => '\u{00B1}',
        "le" => '\u{2264}',
        "ge" => '\u{2265}',
        "ne" => '\u{2260}',
        "rarr" => '\u{2192}',
        "larr" => '\u{2190}',
        "mu" => '\u{03BC}',
        "alpha" => '\u{03B1}',
        "beta" => '\u{03B2}',
        "gamma" => '\u{03B3}',
        "theta" => '\u{03B8}',
        "lambda" => '\u{03BB}',
        "pi" => '\u{03C0}',
        "rho" => '\u{03C1}',
        "sigma" => '\u{03C3}',
        "tau" => '\u{03C4}',
        "phi" => '\u{03C6}',
        "omega" => '\u{03C9}',
        "Omega" => '\u{03A9}',
        "Delta" => '\u{0394}',
        "Sigma" => '\u{03A3}',
        "sum" => '\u{2211}',
        "int" => '\u{222B}',
        "infin" => '\u{221E}',
        _ => return None,
    })
}

fn decode_percent(input: &str) -> String {
    if !input.contains('%') {
        return input.to_string();
    }
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = &input[i + 1..i + 3];
            if let Ok(value) = u8::from_str_radix(hex, 16) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 去掉 fragment / query 后按 zip 内的 POSIX 路径解析相对引用。
fn resolve_href(base_dir: &str, href: &str) -> String {
    let href = href.split(['#', '?']).next().unwrap_or("").trim();
    let href = decode_percent(href.trim_start_matches('/'));
    if href.is_empty() {
        return base_dir.trim_end_matches('/').to_string();
    }
    let joined = if base_dir.is_empty() {
        href.to_string()
    } else {
        format!("{}/{}", base_dir.trim_end_matches('/'), href)
    };
    normalize_zip_path(&joined)
}

fn normalize_zip_path(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn zip_dir(entry: &str) -> String {
    match entry.rsplit_once('/') {
        Some((dir, _)) => dir.to_string(),
        None => String::new(),
    }
}

fn sanitize_file_name(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
            out.push('_');
        } else {
            out.push(ch);
        }
    }
    let trimmed = out.trim().trim_matches('.').to_string();
    if trimmed.is_empty() {
        "book.epub".to_string()
    } else {
        trimmed
    }
}

/// 粗略统计 HTML 中可见文字长度（用于判断是否空书）。
fn html_text_len(html: &str) -> usize {
    let mut count = 0usize;
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag && !c.is_whitespace() => count += 1,
            _ => {}
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_named_and_numeric_entities() {
        assert_eq!(
            decode_entities("a&amp;b&#160;c&#x3B8;d&unknown;e"),
            "a&b\u{a0}cθd&unknown;e"
        );
    }

    #[test]
    fn resolves_relative_zip_paths() {
        assert_eq!(
            resolve_href("EPUB/xhtml", "../graphic/a%20b.jpg"),
            "EPUB/graphic/a b.jpg"
        );
        assert_eq!(resolve_href("EPUB/xhtml", "sub/c.xhtml#p1"), "EPUB/xhtml/sub/c.xhtml");
        assert_eq!(resolve_href("", "/OEBPS/text/a.xhtml"), "OEBPS/text/a.xhtml");
    }

    #[test]
    fn mathml_fraction_and_sum() {
        let xml = r#"<math display="block"><mrow>
            <mover accent="false"><mi>x</mi><mo>&#x00AF;</mo></mover>
            <mo>=</mo>
            <mfrac><mn>1</mn><mi>N</mi></mfrac>
            <munderover><mo>&#x2211;</mo><mrow><mi>i</mi><mo>=</mo><mn>1</mn></mrow><mi>N</mi></munderover>
            <msub><mi>x</mi><mi>i</mi></msub>
        </mrow></math>"#;
        let root = parse_tree(xml).unwrap();
        let math = find_first(&root, "math").unwrap();
        let latex = math_to_latex(math);
        assert!(latex.contains("\\bar{x}"), "{latex}");
        assert!(latex.contains("\\frac{1}{N}"), "{latex}");
        assert!(latex.contains("\\sum_{i=1}^{N}"), "{latex}");
        assert!(latex.contains("x_{i}"), "{latex}");
    }

    #[test]
    fn mathml_integral_and_prime() {
        let xml = r#"<math><mrow>
            <mi>X</mi><mo>(</mo><mi>f</mi><mo>)</mo><mo>=</mo>
            <msubsup><mo>&#x222B;</mo><mrow><mo>-</mo><mi>&#x221E;</mi></mrow><mrow><mo>&#x221E;</mo></mrow></msubsup>
            <mi>x</mi><mo>(</mo><mi>t</mi><mo>)</mo>
            <msup><mi>e</mi><mrow><mo>-</mo><mi>j</mi><mn>2</mn><mi>&#x03C0;</mi><mi>f</mi><mi>t</mi></mrow></msup>
            <mo>&#x2032;</mo>
        </mrow></math>"#;
        let root = parse_tree(xml).unwrap();
        let latex = math_to_latex(find_first(&root, "math").unwrap());
        assert!(latex.contains("\\int"), "{latex}");
        assert!(latex.contains("\\infty"), "{latex}");
        assert!(latex.contains("\\pi"), "{latex}");
        assert!(latex.contains("\\prime"), "{latex}");
    }

    #[test]
    fn renders_headings_paragraphs_and_table() {
        let xml = r#"<html><body>
            <h2>Section</h2>
            <p>Hello <strong>world</strong>.</p>
            <table><thead><tr><th>A</th><th>B</th></tr></thead>
            <tbody><tr><td>1</td><td>2</td></tr></tbody></table>
        </body></html>"#;
        let root = parse_tree(xml).unwrap();
        let body = find_first(&root, "body").unwrap();
        let mut images = Vec::new();
        let mut ctx = RenderCtx {
            chapter_entry: "EPUB/xhtml/c1.xhtml",
            collect_images: false,
            images: &mut images,
        };
        let html = render_block_children(body, &mut ctx);
        assert!(html.contains("<h2>Section</h2>"), "{html}");
        assert!(html.contains("<p>Hello <strong>world</strong>.</p>"), "{html}");
        assert!(html.contains("<th><p>A</p></th>"), "{html}");
        assert!(html.contains("<td><p>1</p></td>"), "{html}");
    }

    /// 用真实 EPUB 做手工冒烟：`KB_EPUB_SMOKE=<path> cargo test --lib services::epub -- --ignored`
    #[test]
    #[ignore]
    fn smoke_real_epub() {
        let Ok(path) = std::env::var("KB_EPUB_SMOKE") else {
            return;
        };
        let html = EpubService::extract_index_html(Path::new(&path)).unwrap();
        println!("html chars: {}", html.chars().count());
        println!("math blocks: {}", html.matches("$$").count() / 2);
        println!("tables: {}", html.matches("<table>").count());
        println!("images dropped in index mode: {}", html.matches("<img").count());
        assert!(html.contains("<h1>") || html.contains("<h2>"));
    }

    #[test]
    fn loose_image_in_container_is_kept() {
        let xml = r#"<html><body><div><img src="../images/a.png" alt="x"/></div></body></html>"#;
        let root = parse_tree(xml).unwrap();
        let body = find_first(&root, "body").unwrap();
        let mut images = Vec::new();
        let mut ctx = RenderCtx {
            chapter_entry: "EPUB/text/c.xhtml",
            collect_images: true,
            images: &mut images,
        };
        let html = render_block_children(body, &mut ctx);
        assert!(html.contains("<!--EPUB-IMG-0-->"), "{html}");
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].entry, "EPUB/images/a.png");
    }

    #[test]
    fn imports_synthetic_epub_end_to_end() {
        use std::io::{Cursor, Write};
        use zip::write::SimpleFileOptions;

        let dir = std::env::temp_dir().join(format!("kb_epub_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let epub_path = dir.join("sample.epub");

        // 生成一张有内容的 PNG，避免被小图过滤掉
        let img = image::RgbImage::from_fn(128, 128, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8])
        });
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();

        let container = r#"<?xml version="1.0"?>
            <container xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
              <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
            </container>"#;
        let opf = r#"<?xml version="1.0"?>
            <package xmlns="http://www.idpf.org/2007/opf" version="3.0">
              <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
                <dc:title>Synthetic Book</dc:title>
              </metadata>
              <manifest>
                <item id="c1" href="text/c1.xhtml" media-type="application/xhtml+xml"/>
                <item id="img" href="images/pic.png" media-type="image/png"/>
              </manifest>
              <spine><itemref idref="c1"/></spine>
            </package>"#;
        let chapter = r#"<?xml version="1.0" encoding="utf-8"?>
            <html xmlns="http://www.w3.org/1999/xhtml"><head><title>c1</title></head><body>
              <h1>Chapter One</h1>
              <p>Hello <strong>EPUB</strong>.</p>
              <p><math display="block"><mrow><mi>E</mi><mo>=</mo><mi>m</mi><msup><mi>c</mi><mn>2</mn></msup></mrow></math></p>
              <table><tr><th>K</th><th>V</th></tr><tr><td>x</td><td>1</td></tr></table>
              <p><img src="../images/pic.png" alt="pic"/></p>
            </body></html>"#;

        {
            let file = std::fs::File::create(&epub_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let opts = SimpleFileOptions::default();
            zip.start_file("mimetype", opts).unwrap();
            zip.write_all(b"application/epub+zip").unwrap();
            zip.start_file("META-INF/container.xml", opts).unwrap();
            zip.write_all(container.as_bytes()).unwrap();
            zip.start_file("OEBPS/content.opf", opts).unwrap();
            zip.write_all(opf.as_bytes()).unwrap();
            zip.start_file("OEBPS/text/c1.xhtml", opts).unwrap();
            zip.write_all(chapter.as_bytes()).unwrap();
            zip.start_file("OEBPS/images/pic.png", opts).unwrap();
            zip.write_all(&png).unwrap();
            zip.finish().unwrap();
        }

        let db = Database::init(":memory:").unwrap();
        let data_dir = dir.join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let outcome =
            EpubService::import_one(&data_dir, &db, epub_path.to_str().unwrap(), None, false)
                .unwrap();

        assert_eq!(outcome.note.title, "Synthetic Book");
        assert_eq!(outcome.chapter_count, 1);
        assert_eq!(outcome.image_count, 1, "{:?}", outcome.warnings);
        let html = &outcome.note.content;
        assert!(html.contains("<h1>Chapter One</h1>"), "{html}");
        assert!(html.contains("<strong>EPUB</strong>"), "{html}");
        assert!(html.contains("$$E=mc^{2}$$"), "{html}");
        assert!(html.contains("<table><tbody>"), "{html}");
        assert!(html.contains("kb-asset://"), "{html}");
        assert!(html.contains("/epub-000-pic.png"), "{html}");
        assert!(html.contains("alt=\"pic\""), "{html}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_container_and_opf() {
        let container = r#"<?xml version="1.0"?>
            <container xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
              <rootfiles><rootfile full-path="EPUB/package.opf" media-type="application/oebps-package+xml"/></rootfiles>
            </container>"#;
        assert_eq!(parse_container(container).as_deref(), Some("EPUB/package.opf"));

        let opf = r#"<?xml version="1.0"?>
            <package xmlns="http://www.idpf.org/2007/opf" version="3.0">
              <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
                <dc:title>Test Book</dc:title>
              </metadata>
              <manifest>
                <item id="c1" href="xhtml/c1.xhtml" media-type="application/xhtml+xml"/>
                <item id="nav" href="xhtml/nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
                <item id="css" href="css/a.css" media-type="text/css"/>
              </manifest>
              <spine>
                <itemref idref="c1"/>
                <itemref idref="nav" linear="no"/>
              </spine>
            </package>"#;
        let parsed = parse_opf(opf).unwrap();
        assert_eq!(parsed.title.as_deref(), Some("Test Book"));
        assert_eq!(parsed.spine, vec!["xhtml/c1.xhtml"]);
    }
}
