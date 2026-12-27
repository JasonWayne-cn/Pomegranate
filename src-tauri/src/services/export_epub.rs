//! 导出为 EPUB 3（单篇 / 文件夹合并）。
//!
//! 管线刻意复用现有导出栈：
//! - 正文：pulldown-cmark（与 HTML 导出同一套 markdown 选项）；
//! - 公式：`$...$` / `$$...$$` → `latex2mathml` → 内嵌 MathML（可选中、可缩放）；
//! - 图片：`kb-asset://` 等本地资源复制进 `OEBPS/images/` 并改写相对路径；
//! - 打包：zip crate 直接内存组装，`mimetype` 作为第一个 Stored 条目。

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use latex2mathml::{latex_to_mathml, DisplayStyle};
use pulldown_cmark::{html::push_html, Options, Parser};
use regex::{Regex, RegexBuilder};
use serde::Serialize;

use crate::database::Database;
use crate::error::AppError;
use crate::services::asset_path::resolve_content_url;
use crate::services::export_html::guess_mime;
use crate::services::export_merge::MergeExportService;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EpubExportResult {
    pub file_path: String,
    /// 合并进 EPUB 的章节数
    pub chapters: usize,
    /// 复制进 EPUB 的图片数
    pub images_embedded: usize,
    pub images_missing: usize,
    /// 成功转成 MathML 的公式数
    pub math_converted: usize,
    /// 转换失败、已降级为文本的公式数
    pub math_failed: usize,
}

#[derive(Default)]
struct ChapterStats {
    images_embedded: usize,
    images_missing: usize,
    math_converted: usize,
    math_failed: usize,
}

struct Chapter {
    title: String,
    href: String,
}

pub struct EpubExportService;

impl EpubExportService {
    /// 单篇文档导出为一本 EPUB。
    pub fn export_single(
        db: &Database,
        data_dir: &Path,
        note_id: i64,
        target_path: &Path,
    ) -> Result<EpubExportResult, AppError> {
        let note = db
            .get_note(note_id)?
            .ok_or_else(|| AppError::NotFound(format!("文档 {note_id} 不存在")))?;
        // 统一文本读取：外部文档从磁盘/转换产物读正文
        let content = crate::services::doc_text::DocTextService::full_text_anywhere(db, note_id)
            .unwrap_or_else(|_| note.content.clone());
        if content.trim().is_empty() {
            return Err(AppError::Custom("文档内容为空，无法导出".into()));
        }

        let mut book = EpubBook::new(&note.title);
        let lang = detect_language(&content);
        book.language = lang;
        book.add_chapter(&note.title, &content, data_dir, true)?;
        book.write(target_path)
    }

    /// 文件夹（或全库）合并导出为一本带章节的 EPUB。
    ///
    /// Office / PDF 及其对应的外部影子文档由 collect_notes 统一排除。
    pub fn export_merged(
        db: &Database,
        data_dir: &Path,
        folder_id: Option<i64>,
        recursive: bool,
        root_title: &str,
        target_path: &Path,
    ) -> Result<EpubExportResult, AppError> {
        let notes = MergeExportService::collect_notes(db, folder_id, recursive)?;
        if notes.is_empty() {
            return Err(AppError::Custom(
                "该范围下没有可导出的文档（回收站中的文档、Office/PDF 及影子文档不计入）".into(),
            ));
        }
        let title = if root_title.trim().is_empty() {
            "知识库导出"
        } else {
            root_title.trim()
        };
        let mut book = EpubBook::new(title);
        let joined = notes
            .iter()
            .map(|n| n.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        book.language = detect_language(&joined);
        for note in &notes {
            book.add_chapter(&note.title, &note.content, data_dir, true)?;
        }
        book.write(target_path)
    }
}

struct EpubBook {
    title: String,
    language: String,
    chapters: Vec<Chapter>,
    /// OEBPS 下的资源文件（不含 mimetype / container / OPF）
    files: Vec<(String, Vec<u8>)>,
    manifest_images: Vec<(String, String)>, // (href, media-type)
    image_by_source: HashMap<PathBuf, String>,
    image_seq: usize,
    stats: ChapterStats,
}

impl EpubBook {
    fn new(title: &str) -> Self {
        Self {
            title: title.trim().to_string(),
            language: "zh-CN".to_string(),
            chapters: Vec::new(),
            files: Vec::new(),
            manifest_images: Vec::new(),
            image_by_source: HashMap::new(),
            image_seq: 0,
            stats: ChapterStats::default(),
        }
    }

    /// 追加一章。`inject_title=true`（单篇）时，若正文没有自带一级标题则补上文档标题。
    fn add_chapter(
        &mut self,
        title: &str,
        markdown: &str,
        assets_root: &Path,
        inject_title: bool,
    ) -> Result<(), AppError> {
        let index = self.chapters.len() + 1;
        let href = format!("text/ch{index:03}.xhtml");
        let body = self.render_body(markdown, assets_root, title, inject_title)?;
        let xhtml = chapter_xhtml(title, &body, &self.language);
        self.files.push((href.clone(), xhtml.into_bytes()));
        self.chapters.push(Chapter {
            title: title.to_string(),
            href,
        });
        Ok(())
    }

    fn render_body(
        &mut self,
        markdown: &str,
        assets_root: &Path,
        title: &str,
        inject_title: bool,
    ) -> Result<String, AppError> {
        let mut options = Options::empty();
        options.insert(Options::ENABLE_TABLES);
        options.insert(Options::ENABLE_STRIKETHROUGH);
        options.insert(Options::ENABLE_TASKLISTS);
        options.insert(Options::ENABLE_FOOTNOTES);
        if crate::services::markdown::math_is_safe(markdown) {
            options.insert(Options::ENABLE_MATH);
        }
        let parser = Parser::new_ext(markdown, options);
        let mut body = String::new();
        push_html(&mut body, parser);

        body = self.convert_math(&body);
        body = self.rewrite_images(&body, assets_root)?;
        body = strip_unsafe(&body);
        body = normalize_xhtml(&body);

        if inject_title && !has_leading_h1(markdown, &body, title) {
            body = format!("<h1>{}</h1>\n{}", escape_html(title), body);
        }
        Ok(body)
    }

    /// `$...$` / `$$...$$` 的渲染结果（`<span class="math math-inline">TeX</span>`）→ MathML。
    fn convert_math(&mut self, body: &str) -> String {
        let inline_re = Regex::new(r#"(?s)<span class="math math-inline">(.*?)</span>"#).ok();
        let display_re = Regex::new(r#"(?s)<span class="math math-display">(.*?)</span>"#).ok();

        let mut out = body.to_string();
        if let Some(re) = display_re {
            out = re
                .replace_all(&out, |caps: &regex::Captures| {
                    self.replace_math(&caps[1], DisplayStyle::Block)
                })
                .into_owned();
        }
        if let Some(re) = inline_re {
            out = re
                .replace_all(&out, |caps: &regex::Captures| {
                    self.replace_math(&caps[1], DisplayStyle::Inline)
                })
                .into_owned();
        }
        out
    }

    fn replace_math(&mut self, escaped_tex: &str, style: DisplayStyle) -> String {
        let tex = unescape_html(escaped_tex).trim().to_string();
        if tex.is_empty() {
            return String::new();
        }
        match latex_to_mathml(&tex, style) {
            Ok(mathml) => {
                self.stats.math_converted += 1;
                mathml
            }
            Err(_) => {
                self.stats.math_failed += 1;
                format!("<code>{}</code>", escape_html(&tex))
            }
        }
    }

    fn rewrite_images(&mut self, body: &str, assets_root: &Path) -> Result<String, AppError> {
        let re = RegexBuilder::new(r#"(?is)<img\b[^>]*?\bsrc\s*=\s*(?:"([^"]*)"|'([^']*)')[^>]*>"#)
            .build()
            .map_err(|e| AppError::Custom(format!("图片正则构建失败: {e}")))?;

        let mut out = String::with_capacity(body.len());
        let mut last = 0usize;
        for caps in re.captures_iter(body) {
            let whole = caps.get(0).unwrap();
            out.push_str(&body[last..whole.start()]);
            last = whole.end();

            let tag = whole.as_str();
            let src = caps
                .get(1)
                .or_else(|| caps.get(2))
                .map(|m| m.as_str())
                .unwrap_or("");
            let alt = extract_attr(tag, "alt").unwrap_or_default();

            if src.starts_with("data:") || src.starts_with("http://") || src.starts_with("https://") {
                out.push_str(tag);
                continue;
            }

            let Some(abs) = resolve_content_url(src, assets_root) else {
                // 无法解析成本地文件：可能是外链变体，原样保留
                out.push_str(tag);
                continue;
            };

            if let Some(href) = self.image_by_source.get(&abs) {
                // 章节在 OEBPS/text/ 下，图片在 OEBPS/images/ 下 → 必须 ../images/...
                let src = format!("../{}", href);
                out.push_str(&format!(
                    "<img src=\"{}\" alt=\"{}\"/>",
                    escape_html(&src),
                    escape_html(&alt)
                ));
                continue;
            }

            let bytes = match std::fs::read(&abs) {
                Ok(bytes) => bytes,
                Err(_) => {
                    self.stats.images_missing += 1;
                    continue; // 本地文件真的没了：移除图片，避免包里出现坏引用
                }
            };
            let ext = abs
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_else(|| "bin".to_string());
            let stem = abs
                .file_stem()
                .and_then(|s| s.to_str())
                .map(sanitize_asset_name)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "image".to_string());
            self.image_seq += 1;
            let name = format!("images/{:04}-{}.{}", self.image_seq, stem, ext);
            let mime = guess_mime(&abs);
            self.manifest_images.push((name.clone(), mime));
            self.files.push((name.clone(), bytes));
            self.image_by_source.insert(abs, name.clone());
            self.stats.images_embedded += 1;
            let src = format!("../{}", name);
            out.push_str(&format!(
                "<img src=\"{}\" alt=\"{}\"/>",
                escape_html(&src),
                escape_html(&alt)
            ));
        }
        out.push_str(&body[last..]);
        Ok(out)
    }

    fn write(mut self, target_path: &Path) -> Result<EpubExportResult, AppError> {
        if self.chapters.is_empty() {
            return Err(AppError::Custom("没有可导出的章节".into()));
        }
        let modified = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let uuid = uuid::Uuid::new_v4();

        // nav.xhtml
        let mut toc = String::new();
        for ch in &self.chapters {
            toc.push_str(&format!(
                "<li><a href=\"{}\">{}</a></li>\n",
                escape_html(&ch.href),
                escape_html(&ch.title)
            ));
        }
        let nav = format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" lang="{lang}" xml:lang="{lang}">
<head><meta charset="utf-8"/><title>目录</title></head>
<body>
<nav epub:type="toc" id="toc"><h1>目录</h1><ol>
{toc}</ol></nav>
</body></html>"#,
            lang = self.language,
            toc = toc
        );
        self.files.push(("nav.xhtml".into(), nav.into_bytes()));

        // styles/main.css
        self.files
            .push(("styles/main.css".into(), MAIN_CSS.as_bytes().to_vec()));

        // content.opf
        let mut manifest = String::new();
        manifest.push_str(r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>"#);
        manifest.push_str("\n");
        manifest.push_str(r#"<item id="css" href="styles/main.css" media-type="text/css"/>"#);
        manifest.push_str("\n");
        let mut spine = String::new();
        for (i, ch) in self.chapters.iter().enumerate() {
            manifest.push_str(&format!(
                "<item id=\"ch{i}\" href=\"{}\" media-type=\"application/xhtml+xml\"/>\n",
                escape_html(&ch.href)
            ));
            spine.push_str(&format!("<itemref idref=\"ch{i}\"/>\n"));
        }
        for (i, (href, mime)) in self.manifest_images.iter().enumerate() {
            manifest.push_str(&format!(
                "<item id=\"img{i}\" href=\"{}\" media-type=\"{}\"/>\n",
                escape_html(href),
                escape_html(mime)
            ));
        }
        let opf = format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="bookid" xml:lang="{lang}">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:identifier id="bookid">urn:uuid:{uuid}</dc:identifier>
<dc:title>{title}</dc:title>
<dc:language>{lang}</dc:language>
<meta property="dcterms:modified">{modified}</meta>
</metadata>
<manifest>
{manifest}</manifest>
<spine>
{spine}</spine>
</package>"#,
            lang = self.language,
            uuid = uuid,
            title = escape_html(&self.title),
            modified = modified,
            manifest = manifest,
            spine = spine
        );
        self.files.push(("content.opf".into(), opf.into_bytes()));

        let container = r#"<?xml version="1.0" encoding="utf-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
<rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#;

        // 写 zip：mimetype 必须是第一个条目且不压缩
        let file = std::fs::File::create(target_path)?;
        let mut zip = zip::ZipWriter::new(file);
        let stored = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        let deflated = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);

        zip.start_file("mimetype", stored)?;
        zip.write_all(b"application/epub+zip")?;
        zip.start_file("META-INF/container.xml", deflated)?;
        zip.write_all(container.as_bytes())?;

        for (path, bytes) in &self.files {
            zip.start_file(format!("OEBPS/{path}"), deflated)?;
            zip.write_all(bytes)?;
        }
        zip.finish()?;

        Ok(EpubExportResult {
            file_path: target_path.to_string_lossy().into(),
            chapters: self.chapters.len(),
            images_embedded: self.stats.images_embedded,
            images_missing: self.stats.images_missing,
            math_converted: self.stats.math_converted,
            math_failed: self.stats.math_failed,
        })
    }
}

const MAIN_CSS: &str = r#"body { font-family: serif; line-height: 1.65; margin: 0 1em; }
h1, h2, h3, h4, h5, h6 { line-height: 1.3; margin: 1.2em 0 0.5em; }
p { margin: 0.6em 0; }
img { max-width: 100%; height: auto; }
figure { margin: 1em 0; text-align: center; }
figcaption { font-size: 0.9em; color: #555; }
table { border-collapse: collapse; width: 100%; margin: 1em 0; }
th, td { border: 1px solid #999; padding: 0.35em 0.5em; vertical-align: top; }
pre { white-space: pre-wrap; background: #f5f5f5; padding: 0.75em; overflow-wrap: anywhere; }
code { font-family: monospace; }
blockquote { margin: 1em 0; padding-left: 1em; border-left: 3px solid #ccc; color: #555; }
math { font-size: 1em; }
.math-display, math[display="block"] { display: block; text-align: center; margin: 1em 0; }
"#;

fn chapter_xhtml(title: &str, body: &str, lang: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" lang="{lang}" xml:lang="{lang}">
<head><meta charset="utf-8"/><title>{title}</title>
<link rel="stylesheet" type="text/css" href="../styles/main.css"/></head>
<body>
{body}
</body></html>"#,
        lang = escape_html(lang),
        title = escape_html(title),
        body = body
    )
}

/// 判断正文是否已经以一级标题开头（避免导出时标题重复）。
fn has_leading_h1(markdown: &str, body: &str, title: &str) -> bool {
    let first_md = markdown
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    if let Some(rest) = first_md.strip_prefix("# ") {
        if normalize_title(rest) == normalize_title(title) {
            return true;
        }
    }
    let first_html = body.trim_start();
    if let Some(rest) = first_html.strip_prefix("<h1>") {
        if let Some(end) = rest.find("</h1>") {
            return normalize_title(&rest[..end]) == normalize_title(title);
        }
    }
    false
}

fn normalize_title(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_lowercase()
}

fn extract_attr(tag: &str, name: &str) -> Option<String> {
    let pattern = format!(
        r#"(?is)\b{}\s*=\s*(?:"([^"]*)"|'([^']*)')"#,
        regex::escape(name)
    );
    let re = Regex::new(&pattern).ok()?;
    let caps = re.captures(tag)?;
    caps.get(1)
        .or_else(|| caps.get(2))
        .map(|m| unescape_html(m.as_str()))
}

/// 去掉脚本与事件处理器，避免 EPUB 阅读器执行笔记里夹带的 HTML。
fn strip_unsafe(html: &str) -> String {
    let mut out = html.to_string();
    if let Ok(re) = Regex::new(r#"(?is)<script\b[^>]*>.*?</script\s*>"#) {
        out = re.replace_all(&out, "").into_owned();
    }
    if let Ok(re) = Regex::new(r#"(?is)\son[a-z]+\s*=\s*(?:"[^"]*"|'[^']*')"#) {
        out = re.replace_all(&out, "").into_owned();
    }
    out
}

/// XHTML 规范化：
/// 1. 把 HTML 命名实体换成字符（`&nbsp;` 在 XML 里没有定义）；
/// 2. 裸露的 `&` 转义成 `&amp;`；
/// 3. 空元素（br/hr/img 等）统一自闭合。
fn normalize_xhtml(html: &str) -> String {
    let with_entities = normalize_entities(html);
    match Regex::new(r#"(?is)<(br|hr|img|input|col|source|wbr|area|base|embed|param|track)(\s[^<>]*?)?\s*/?>"#) {
        Ok(re) => re
            .replace_all(&with_entities, |caps: &regex::Captures| {
                let attrs = caps.get(2).map(|m| m.as_str().trim()).unwrap_or("");
                let attrs = attrs.trim_end_matches('/').trim();
                if attrs.is_empty() {
                    format!("<{}/>", &caps[1])
                } else {
                    format!("<{} {}/>", &caps[1], attrs)
                }
            })
            .into_owned(),
        Err(_) => with_entities,
    }
}

fn normalize_entities(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(idx) = rest.find('&') {
        out.push_str(&rest[..idx]);
        let after = &rest[idx + 1..];
        if let Some(semi) = after.find(';') {
            let name = &after[..semi];
            // XML 预定义实体原样保留；HTML 专有命名实体换字符。
            if matches!(name, "amp" | "lt" | "gt" | "quot" | "apos") {
                out.push('&');
                out.push_str(name);
                out.push(';');
                rest = &after[semi + 1..];
                continue;
            }
            if let Some(ch) = lookup_entity(name) {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
            if name.starts_with('#') {
                // 数字实体在 XML 里合法，原样保留
                out.push('&');
                out.push_str(name);
                out.push(';');
                rest = &after[semi + 1..];
                continue;
            }
        }
        // 未识别 / 裸 &：转义
        out.push_str("&amp;");
        rest = after;
    }
    out.push_str(rest);
    out
}

fn lookup_entity(name: &str) -> Option<char> {
    Some(match name {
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
        "middot" => '\u{00B7}',
        "copy" => '\u{00A9}',
        "reg" => '\u{00AE}',
        "trade" => '\u{2122}',
        "alpha" => '\u{03B1}',
        "beta" => '\u{03B2}',
        "gamma" => '\u{03B3}',
        "theta" => '\u{03B8}',
        "lambda" => '\u{03BB}',
        "mu" => '\u{03BC}',
        "pi" => '\u{03C0}',
        "sigma" => '\u{03C3}',
        "omega" => '\u{03C9}',
        "Delta" => '\u{0394}',
        "Omega" => '\u{03A9}',
        _ => return None,
    })
}

/// 反向：HTML 转义 → 文本（给公式 TeX 用）。
fn unescape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(idx) = rest.find('&') {
        out.push_str(&rest[..idx]);
        let after = &rest[idx + 1..];
        if let Some(semi) = after.find(';') {
            let name = &after[..semi];
            if let Some(ch) = decode_entity(name) {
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

fn decode_entity(name: &str) -> Option<char> {
    if let Some(hex) = name
        .strip_prefix("#x")
        .or_else(|| name.strip_prefix("#X"))
    {
        return u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
    }
    if let Some(dec) = name.strip_prefix('#') {
        return dec.parse::<u32>().ok().and_then(char::from_u32);
    }
    lookup_entity(name)
}

fn sanitize_asset_name(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn detect_language(text: &str) -> String {
    let cjk = text
        .chars()
        .take(4000)
        .filter(|c| ('\u{4E00}'..='\u{9FFF}').contains(c))
        .count();
    if cjk >= 10 {
        "zh-CN".to_string()
    } else {
        "en".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn options() -> Options {
        let mut o = Options::empty();
        o.insert(Options::ENABLE_TABLES);
        o.insert(Options::ENABLE_MATH);
        o
    }

    fn render(markdown: &str) -> String {
        let mut body = String::new();
        push_html(&mut body, Parser::new_ext(markdown, options()));
        body
    }

    #[test]
    fn markdown_math_becomes_mathml() {
        let html = render("行内 $E=mc^2$ 与\n\n$$\\frac{1}{N}\\sum_{i=1}^{N} x_i$$\n");
        let mut book = EpubBook::new("t");
        let out = book.convert_math(&html);
        assert!(out.contains("<math"), "{out}");
        assert!(out.contains(r#"display="inline""#), "{out}");
        assert!(out.contains("x_i") || out.contains("<msub>"), "{out}");
        assert!(!out.contains("math math-inline"), "{out}");
        assert_eq!(book.stats.math_converted, 2);
    }

    #[test]
    fn invalid_latex_falls_back_to_code() {
        let html = r#"<span class="math math-inline">\frac{1</span>"#;
        let mut book = EpubBook::new("t");
        let out = book.convert_math(html);
        assert!(out.contains("<code>"), "{out}");
        assert_eq!(book.stats.math_failed, 1);
    }

    #[test]
    fn normalize_entities_and_void_tags() {
        let html = r#"<p>A&nbsp;B & C<br><img src="a.png" alt="x"><hr></p>"#;
        let out = normalize_xhtml(html);
        assert!(out.contains("A\u{a0}B &amp; C"), "{out}");
        assert!(out.contains("<br/>"), "{out}");
        assert!(out.contains("<img src=\"a.png\" alt=\"x\"/>"), "{out}");
        assert!(out.contains("<hr/>"), "{out}");
    }

    #[test]
    fn builds_valid_epub_zip() {
        let dir = std::env::temp_dir().join(format!("kb_epub_export_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("book.epub");

        let mut book = EpubBook::new("测试书");
        book.add_chapter(
            "第一章",
            "# 第一章\n\n正文 $x^2$。\n\n| A | B |\n|---|---|\n| 1 | 2 |\n",
            &dir,
            false,
        )
        .unwrap();
        let result = book.write(&target).unwrap();
        assert_eq!(result.chapters, 1);
        assert_eq!(result.math_converted, 1);

        let file = std::fs::File::open(&target).unwrap();
        let mut zip = zip::ZipArchive::new(file).unwrap();
        assert_eq!(zip.by_name("mimetype").unwrap().compression(), zip::CompressionMethod::Stored);
        let mut mime = String::new();
        zip.by_name("mimetype").unwrap().read_to_string(&mut mime).unwrap();
        assert_eq!(mime, "application/epub+zip");
        assert!(zip.by_name("META-INF/container.xml").is_ok());
        let mut opf = String::new();
        zip.by_name("OEBPS/content.opf").unwrap().read_to_string(&mut opf).unwrap();
        assert!(opf.contains("测试书"), "{opf}");
        assert!(opf.contains("nav.xhtml"), "{opf}");
        let mut chapter = String::new();
        zip.by_name("OEBPS/text/ch001.xhtml").unwrap().read_to_string(&mut chapter).unwrap();
        assert!(chapter.contains("<math"), "{chapter}");
        assert!(chapter.contains("<table>"), "{chapter}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn copies_local_image_with_relative_href() {
        let dir = std::env::temp_dir().join(format!("kb_epub_img_{}", uuid::Uuid::new_v4()));
        let assets = dir.join("assets");
        std::fs::create_dir_all(assets.join("images/n1")).unwrap();
        let img = image::RgbImage::from_fn(64, 64, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(img)
            .write_to(
                &mut std::io::Cursor::new(&mut png),
                image::ImageFormat::Png,
            )
            .unwrap();
        std::fs::write(assets.join("images/n1/pic.png"), &png).unwrap();

        let target = dir.join("book.epub");
        let mut book = EpubBook::new("图片测试");
        book.add_chapter(
            "图",
            "正文\n\n![示意图](kb-asset://images/n1/pic.png)\n",
            &assets,
            false,
        )
        .unwrap();
        let r = book.write(&target).unwrap();
        assert_eq!(r.images_embedded, 1);

        let z = std::fs::File::open(&target).unwrap();
        let mut zip = zip::ZipArchive::new(z).unwrap();
        let mut chapter = String::new();
        zip.by_name("OEBPS/text/ch001.xhtml")
            .unwrap()
            .read_to_string(&mut chapter)
            .unwrap();
        assert!(chapter.contains("src=\"../images/"), "{chapter}");
        assert!(zip.by_name("OEBPS/images/0001-pic.png").is_ok());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 手工冒烟：`KB_EPUB_EXPORT_OUT=<path> cargo test --lib services::export_epub -- --ignored`
    #[test]
    #[ignore]
    fn smoke_write_epub_file() {
        let Ok(out) = std::env::var("KB_EPUB_EXPORT_OUT") else {
            return;
        };
        let mut book = EpubBook::new("导出验证");
        book.add_chapter(
            "测试章节",
            "# 测试章节\n\n段落 $E=mc^2$ 与块级公式：\n\n$$\\int_0^1 x \\, dx$$\n\n| A | B |\n|---|---|\n| 1 | 2 |\n",
            Path::new("."),
            false,
        )
        .unwrap();
        let r = book.write(Path::new(&out)).unwrap();
        println!("chapters={} math={} file={}", r.chapters, r.math_converted, r.file_path);
    }

    #[test]
    fn detects_language() {
        assert_eq!(detect_language("这是一段足够长的中文正文内容，用于语言检测。"), "zh-CN");
        assert_eq!(detect_language("This is an English paragraph used for detection."), "en");
    }
}
