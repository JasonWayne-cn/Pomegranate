//! Word / PowerPoint 文本抽取（供外部目录挂载的后台索引使用）
//!
//! - `.docx` / `.docm` 本质是 zip，正文在 `word/document.xml`。这里只抽文本，
//!   不在 Rust 侧重建富文本；富文本预览仍交给前端引擎 / 系统应用。
//!   表格按「单元格 Tab 分隔、行换行」输出，尽量保留列语义供搜索 / RAG 使用。
//! - `.doc` 先复用现有 converter 转成 `.docx`，再走同一套抽取。
//! - `.pptx` / `.pptm` 同样是 zip：按 `presentation.xml` 的幻灯片顺序抽
//!   `a:t` 文本，并附带备注页、图表/图示数据里的文字。

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use quick_xml::events::Event;
use quick_xml::Reader;

use crate::error::AppError;

/// Word 内嵌图片及其上下文图注。
#[derive(Debug, Clone)]
pub struct DocxImage {
    pub name: String,
    pub bytes: Vec<u8>,
    pub caption: String,
}

pub struct DocExtractService;

impl DocExtractService {
    /// 抽取 Word 文件正文（纯文本，段落之间用换行分隔）
    pub fn extract_word_text(path: &Path) -> Result<String, AppError> {
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        match ext.as_str() {
            "docx" | "docm" => Self::extract_docx_text(path),
            "doc" => {
                // 每次转换用独立目录：并发抽取多个 .doc 时共用 pid 目录会互相覆盖/删除。
                let temp_dir = std::env::temp_dir().join(format!(
                    "kb_mount_doc_{}_{}",
                    std::process::id(),
                    uuid::Uuid::new_v4()
                ));
                std::fs::create_dir_all(&temp_dir)?;
                let docx = crate::services::converter::convert_doc_to_docx(path, &temp_dir)?;
                let text = Self::extract_docx_text(&docx);
                let _ = std::fs::remove_file(&docx);
                let _ = std::fs::remove_dir_all(&temp_dir);
                text
            }
            _ => Err(AppError::InvalidInput(format!(
                "不是 Word 文件: {}",
                path.display()
            ))),
        }
    }

    /// 抽取 Word 内嵌图片（按 document.xml 中的引用顺序，附最近段落图注）。
    pub fn extract_word_images(path: &Path) -> Result<Vec<DocxImage>, AppError> {
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "docx" | "docm" => Self::extract_docx_images(path),
            "doc" => {
                let temp_dir = std::env::temp_dir().join(format!(
                    "kb_mount_doc_img_{}_{}",
                    std::process::id(),
                    uuid::Uuid::new_v4()
                ));
                std::fs::create_dir_all(&temp_dir)?;
                let docx = crate::services::converter::convert_doc_to_docx(path, &temp_dir)?;
                let result = Self::extract_docx_images(&docx);
                let _ = std::fs::remove_file(&docx);
                let _ = std::fs::remove_dir_all(&temp_dir);
                result
            }
            _ => Err(AppError::InvalidInput(format!(
                "不是 Word 文件: {}",
                path.display()
            ))),
        }
    }

    fn extract_docx_images(path: &Path) -> Result<Vec<DocxImage>, AppError> {
        let mut zip = open_zip(path)?;
        let Some(document) = read_zip_part(&mut zip, "word/document.xml")? else {
            return Ok(Vec::new());
        };
        let rels = read_zip_part(&mut zip, "word/_rels/document.xml.rels")?
            .map(|xml| docx_image_rels(&xml))
            .unwrap_or_default();
        if rels.is_empty() {
            return Ok(Vec::new());
        }
        let refs = docx_image_refs(&document);
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (rid, caption) in refs {
            let Some(target) = rels.get(&rid) else {
                continue;
            };
            let ext = target
                .rsplit('.')
                .next()
                .map(|value| value.to_ascii_lowercase())
                .unwrap_or_default();
            if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp") {
                continue;
            }
            let Some(bytes) = read_zip_bytes(&mut zip, target)? else {
                continue;
            };
            if bytes.len() < 1024 {
                continue;
            }
            let Ok(image) = image::load_from_memory(&bytes) else {
                continue;
            };
            if image.width() < 64 || image.height() < 64 {
                continue;
            }
            let hash = crate::services::hash::sha256_hex_bytes(&bytes);
            if !seen.insert(hash) {
                continue;
            }
            let name = target
                .rsplit('/')
                .next()
                .unwrap_or("image")
                .to_string();
            out.push(DocxImage {
                name,
                bytes,
                caption: caption.chars().take(120).collect(),
            });
        }
        Ok(out)
    }

    /// 抽取 PowerPoint 文件正文（幻灯片按放映顺序，备注与图表文字追加在末尾）
    pub fn extract_presentation_text(path: &Path) -> Result<String, AppError> {
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        match ext.as_str() {
            "pptx" | "pptm" => Self::extract_pptx_text(path),
            _ => Err(AppError::InvalidInput(format!(
                "不是 PowerPoint 文件: {}",
                path.display()
            ))),
        }
    }

    fn extract_docx_text(path: &Path) -> Result<String, AppError> {
        let mut zip = open_zip(path)?;
        let mut out = String::new();

        // 正文（表格感知）。页眉/页脚/脚注/尾注是独立 part，正文里没有。
        let body = read_zip_part(&mut zip, "word/document.xml")?.ok_or_else(|| {
            AppError::Custom("Word 文件缺少 document.xml".into())
        })?;
        out.push_str(&extract_docx_part(&body));

        let mut aux_parts: Vec<String> = zip
            .file_names()
            .filter(|name| {
                name.ends_with(".xml")
                    && (name.starts_with("word/header")
                        || name.starts_with("word/footer")
                        || *name == "word/footnotes.xml"
                        || *name == "word/endnotes.xml")
            })
            .map(|name| name.to_string())
            .collect();
        aux_parts.sort();
        for part in aux_parts {
            if let Some(xml) = read_zip_part(&mut zip, &part)? {
                let text = extract_docx_part(&xml);
                if !text.trim().is_empty() {
                    out.push('\n');
                    out.push_str(&text);
                }
            }
        }

        Ok(clean_text(&out))
    }

    fn extract_pptx_text(path: &Path) -> Result<String, AppError> {
        let mut zip = open_zip(path)?;
        let mut sections: Vec<String> = Vec::new();

        for (index, part) in pptx_slide_parts(&mut zip).iter().enumerate() {
            if let Some(xml) = read_zip_part(&mut zip, part)? {
                let text = extract_pptx_part(&xml);
                if !text.trim().is_empty() {
                    sections.push(format!("幻灯片 {}\n{}", index + 1, text.trim_end()));
                }
            }
        }

        // 演讲者备注：按文件名数字排序，内容追加在正文之后。
        let mut notes: Vec<String> = zip
            .file_names()
            .filter(|name| name.starts_with("ppt/notesSlides/") && name.ends_with(".xml"))
            .map(|name| name.to_string())
            .collect();
        notes.sort_by_key(|name| trailing_number(name));
        for part in notes {
            if let Some(xml) = read_zip_part(&mut zip, &part)? {
                let text = extract_pptx_part(&xml);
                if !text.trim().is_empty() {
                    sections.push(format!("备注\n{}", text.trim_end()));
                }
            }
        }

        // 图表 / SmartArt 数据里也有 a:t 文本，一并纳入索引。
        let mut media_texts: Vec<String> = zip
            .file_names()
            .filter(|name| {
                name.ends_with(".xml")
                    && (name.starts_with("ppt/charts/chart")
                        || name.starts_with("ppt/diagrams/data"))
            })
            .map(|name| name.to_string())
            .collect();
        media_texts.sort();
        for part in media_texts {
            if let Some(xml) = read_zip_part(&mut zip, &part)? {
                let text = extract_pptx_part(&xml);
                if !text.trim().is_empty() {
                    sections.push(text.trim_end().to_string());
                }
            }
        }

        Ok(clean_text(&sections.join("\n\n")))
    }
}

pub(crate) fn read_zip_bytes(
    zip: &mut zip::ZipArchive<std::fs::File>,
    name: &str,
) -> Result<Option<Vec<u8>>, AppError> {
    let mut entry = match zip.by_name(name) {
        Ok(entry) => entry,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(AppError::Custom(format!("读取 {name} 失败: {e}"))),
    };
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

fn attr_value(event: &quick_xml::events::BytesStart<'_>, name: &[u8]) -> Option<String> {
    event
        .attributes()
        .flatten()
        .find(|attr| attr.key.local_name().as_ref() == name)
        .map(|attr| String::from_utf8_lossy(&attr.value).into_owned())
}

fn docx_image_rels(xml: &str) -> HashMap<String, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut out = HashMap::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(event)) | Ok(Event::Empty(event)) => {
                if event.local_name().as_ref() != b"Relationship" {
                    continue;
                }
                let kind = attr_value(&event, b"Type").unwrap_or_default();
                if !kind.ends_with("/image") {
                    continue;
                }
                let Some(id) = attr_value(&event, b"Id") else {
                    continue;
                };
                let Some(target) = attr_value(&event, b"Target") else {
                    continue;
                };
                let target = target.trim().trim_start_matches('/');
                if target.is_empty() || target.starts_with("http") {
                    continue;
                }
                let zip_name = if target.starts_with("word/") {
                    target.to_string()
                } else {
                    format!("word/{target}")
                };
                out.insert(id, zip_name);
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

fn clean_caption(value: &str) -> String {
    let text = value.split_whitespace().collect::<Vec<_>>().join(" ");
    text.chars().take(120).collect()
}

/// 按 document.xml 顺序返回 (rId, 图注候选)。
fn docx_image_refs(xml: &str) -> Vec<(String, String)> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut paragraph = String::new();
    let mut last_paragraph = String::new();
    let mut alt_text = String::new();
    let mut in_paragraph = false;
    let mut out = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(event)) => match event.local_name().as_ref() {
                b"p" => {
                    in_paragraph = true;
                    paragraph.clear();
                }
                b"docPr" => {
                    if let Some(value) = attr_value(&event, b"descr")
                        .or_else(|| attr_value(&event, b"name"))
                    {
                        alt_text = value;
                    }
                }
                b"blip" => push_docx_image_ref(
                    &event,
                    &paragraph,
                    &last_paragraph,
                    &alt_text,
                    &mut out,
                ),
                _ => {}
            },
            Ok(Event::Empty(event)) => match event.local_name().as_ref() {
                b"docPr" => {
                    if let Some(value) = attr_value(&event, b"descr")
                        .or_else(|| attr_value(&event, b"name"))
                    {
                        alt_text = value;
                    }
                }
                b"blip" => push_docx_image_ref(
                    &event,
                    &paragraph,
                    &last_paragraph,
                    &alt_text,
                    &mut out,
                ),
                _ => {}
            },
            Ok(Event::Text(text)) => {
                if in_paragraph {
                    if let Ok(value) = text.unescape() {
                        paragraph.push_str(&value);
                    }
                }
            }
            Ok(Event::End(event)) => {
                if event.local_name().as_ref() == b"p" {
                    let value = paragraph.trim();
                    if !value.is_empty() {
                        last_paragraph = value.to_string();
                    }
                    in_paragraph = false;
                    paragraph.clear();
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

fn push_docx_image_ref(
    event: &quick_xml::events::BytesStart<'_>,
    paragraph: &str,
    last_paragraph: &str,
    alt_text: &str,
    out: &mut Vec<(String, String)>,
) {
    let Some(rid) = attr_value(event, b"embed") else {
        return;
    };
    let context = if !paragraph.trim().is_empty() {
        paragraph
    } else if !alt_text.trim().is_empty() {
        alt_text
    } else {
        last_paragraph
    };
    out.push((rid, clean_caption(context)));
}

pub(crate) fn open_zip(path: &Path) -> Result<zip::ZipArchive<std::fs::File>, AppError> {
    let file = std::fs::File::open(path)?;
    Ok(zip::ZipArchive::new(file)?)
}

pub(crate) fn read_zip_part(
    zip: &mut zip::ZipArchive<std::fs::File>,
    name: &str,
) -> Result<Option<String>, AppError> {
    let mut entry = match zip.by_name(name) {
        Ok(entry) => entry,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => {
            return Err(AppError::Custom(format!(
                "读取 {name} 失败: {e}"
            )))
        }
    };
    let mut xml = String::new();
    entry.read_to_string(&mut xml)?;
    Ok(Some(xml))
}

/// `word/document.xml` / 页眉页脚等 part 的文本抽取。
///
/// 表格：单元格内段落用空格连接，单元格之间 Tab，行末换行。
fn extract_docx_part(xml: &str) -> String {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut out = String::new();
    let mut in_text = false;
    let mut in_field = false;
    let mut cell_depth = 0usize;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => match e.local_name().as_ref() {
                b"t" => in_text = true,
                b"fld" => in_field = true,
                b"tc" => cell_depth += 1,
                _ => {}
            },
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                b"t" => in_text = false,
                b"fld" => in_field = false,
                b"p" => {
                    if cell_depth > 0 {
                        out.push(' ');
                    } else {
                        out.push('\n');
                    }
                }
                b"tc" => {
                    cell_depth = cell_depth.saturating_sub(1);
                    trim_trailing(&mut out, |ch| ch == '\n' || ch == ' ');
                    out.push('\t');
                }
                b"tr" => {
                    trim_trailing(&mut out, |ch| ch == '\t' || ch == '\n' || ch == ' ');
                    out.push('\n');
                }
                _ => {}
            },
            Ok(Event::Empty(e)) => match e.local_name().as_ref() {
                b"br" => out.push('\n'),
                b"tab" => out.push('\t'),
                _ => {}
            },
            Ok(Event::Text(e)) => {
                if in_text && !in_field {
                    match e.unescape() {
                        Ok(text) => out.push_str(text.as_ref()),
                        Err(err) => log::warn!("[docx] 文本解码失败: {err}"),
                    }
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => {
                return format!("解析 docx 失败: {e}");
            }
        }
    }
    out
}

/// `ppt/slides/*.xml`、备注页、图表 part 的文本抽取。
fn extract_pptx_part(xml: &str) -> String {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut out = String::new();
    let mut in_text = false;
    let mut in_field = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => match e.local_name().as_ref() {
                b"t" => in_text = true,
                b"fld" => in_field = true,
                _ => {}
            },
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                b"t" => in_text = false,
                b"fld" => in_field = false,
                b"p" => out.push('\n'),
                _ => {}
            },
            Ok(Event::Empty(e)) => {
                if e.local_name().as_ref() == b"br" {
                    out.push('\n');
                }
            }
            Ok(Event::Text(e)) => {
                if in_text && !in_field {
                    match e.unescape() {
                        Ok(text) => out.push_str(text.as_ref()),
                        Err(err) => log::warn!("[pptx] 文本解码失败: {err}"),
                    }
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => {
                return format!("解析 pptx 失败: {e}");
            }
        }
    }
    out
}

/// 按 `presentation.xml` 的 `sldIdLst` 顺序解析幻灯片 part；失败时按文件名数字兜底。
fn pptx_slide_parts(zip: &mut zip::ZipArchive<std::fs::File>) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    if let (Some(presentation), Some(rels)) = (
        read_zip_part(zip, "ppt/presentation.xml").ok().flatten(),
        read_zip_part(zip, "ppt/_rels/presentation.xml.rels")
            .ok()
            .flatten(),
    ) {
        let order = parse_slide_relation_ids(&presentation);
        let targets = parse_presentation_rels(&rels);
        for rid in order {
            if let Some(target) = targets.get(&rid) {
                let part = normalize_ppt_target(target);
                if zip.index_for_name(&part).is_some() && !parts.contains(&part) {
                    parts.push(part);
                }
            }
        }
    }

    if parts.is_empty() {
        let mut fallback: Vec<String> = zip
            .file_names()
            .filter(|name| name.starts_with("ppt/slides/slide") && name.ends_with(".xml"))
            .map(|name| name.to_string())
            .collect();
        fallback.sort_by_key(|name| trailing_number(name));
        parts = fallback;
    }
    parts
}

fn parse_slide_relation_ids(xml: &str) -> Vec<String> {
    let mut reader = Reader::from_str(xml);
    let mut ids = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if e.local_name().as_ref() == b"sldId" =>
            {
                for attr in e.attributes().flatten() {
                    // r:id 的 key 是 `r:id`；无命名空间的 id 是数字，跳过
                    if attr.key.as_ref().ends_with(b":id") {
                        ids.push(String::from_utf8_lossy(&attr.value).to_string());
                    }
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }
    ids
}

/// `_rels/presentation.xml.rels`：rId → Target（相对 `ppt/`）
fn parse_presentation_rels(xml: &str) -> std::collections::HashMap<String, String> {
    let mut reader = Reader::from_str(xml);
    let mut map = std::collections::HashMap::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if e.local_name().as_ref() == b"Relationship" =>
            {
                let mut id = None;
                let mut target = None;
                for attr in e.attributes().flatten() {
                    let value = String::from_utf8_lossy(&attr.value).to_string();
                    match attr.key.as_ref() {
                        b"Id" => id = Some(value),
                        b"Target" => target = Some(value),
                        _ => {}
                    }
                }
                if let (Some(id), Some(target)) = (id, target) {
                    map.insert(id, target);
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }
    map
}

fn normalize_ppt_target(target: &str) -> String {
    let target = target.trim_start_matches('/');
    if target.starts_with("ppt/") {
        target.to_string()
    } else {
        format!("ppt/{target}")
    }
}

fn trailing_number(name: &str) -> u32 {
    name.rsplit(|c: char| !c.is_ascii_digit())
        .find(|s| !s.is_empty())
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

fn trim_trailing(out: &mut String, pred: impl Fn(char) -> bool) {
    while out.chars().last().is_some_and(&pred) {
        out.pop();
    }
}

fn clean_text(raw: &str) -> String {
    let mut cleaned = String::with_capacity(raw.len());
    let mut run = 0usize;
    for ch in raw.chars() {
        if ch == '\n' {
            run += 1;
            if run <= 2 {
                cleaned.push(ch);
            }
        } else {
            run = 0;
            cleaned.push(ch);
        }
    }
    cleaned.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_zip(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("kb_docx_test_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        let file = std::fs::File::create(&path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opt = zip::write::SimpleFileOptions::default();
        for (part, content) in files {
            zip.start_file(*part, opt).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        path
    }

    #[test]
    fn extract_docx_returns_error_for_missing_file() {
        let r = DocExtractService::extract_word_text(Path::new("Z:/not-exists.docx"));
        assert!(r.is_err());
    }

    #[test]
    fn extract_docx_reads_paragraphs() {
        let path = temp_zip(
            "sample.docx",
            &[(
                "word/document.xml",
                r#"<?xml version="1.0" encoding="UTF-8"?>
                <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
                  <w:body>
                    <w:p><w:r><w:t>Hello</w:t></w:r></w:p>
                    <w:p><w:r><w:t>World</w:t></w:r></w:p>
                  </w:body>
                </w:document>"#,
            )],
        );
        let text = DocExtractService::extract_word_text(&path).unwrap();
        assert!(text.contains("Hello"));
        assert!(text.contains("World"));
        assert!(text.contains('\n'));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn extract_docm_uses_same_docx_parser() {
        let path = temp_zip(
            "macro.docm",
            &[(
                "word/document.xml",
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Macro 文档</w:t></w:r></w:p></w:body></w:document>"#,
            )],
        );
        let text = DocExtractService::extract_word_text(&path).unwrap();
        assert!(text.contains("Macro 文档"));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn extract_docx_separates_table_cells() {
        let path = temp_zip(
            "table.docx",
            &[(
                "word/document.xml",
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
                <w:tbl><w:tr><w:tc><w:p><w:r><w:t>A1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>B1</w:t></w:r></w:p></w:tc></w:tr>
                <w:tr><w:tc><w:p><w:r><w:t>A2</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>B2</w:t></w:r></w:p></w:tc></w:tr>
                </w:tbl></w:body></w:document>"#,
            )],
        );
        let text = DocExtractService::extract_word_text(&path).unwrap();
        assert!(text.contains("A1\tB1"), "got = {text:?}");
        assert!(text.contains("A2\tB2"), "got = {text:?}");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn extract_docx_includes_header_and_footnote() {
        let path = temp_zip(
            "aux.docx",
            &[
                (
                    "word/document.xml",
                    r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>正文</w:t></w:r></w:p></w:body></w:document>"#,
                ),
                (
                    "word/header1.xml",
                    r#"<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t>页眉文字</w:t></w:r></w:p></w:hdr>"#,
                ),
                (
                    "word/footnotes.xml",
                    r#"<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:footnote><w:p><w:r><w:t>脚注文字</w:t></w:r></w:p></w:footnote></w:footnotes>"#,
                ),
            ],
        );
        let text = DocExtractService::extract_word_text(&path).unwrap();
        assert!(text.contains("正文"));
        assert!(text.contains("页眉文字"));
        assert!(text.contains("脚注文字"));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn extract_pptx_follows_presentation_order_and_notes() {
        let path = temp_zip(
            "sample.pptx",
            &[
                (
                    "ppt/presentation.xml",
                    r#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="rId2"/></p:sldIdLst></p:presentation>"#,
                ),
                (
                    "ppt/_rels/presentation.xml.rels",
                    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId2" Target="slides/slide1.xml"/></Relationships>"#,
                ),
                (
                    "ppt/slides/slide1.xml",
                    r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>幻灯片正文</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#,
                ),
                (
                    "ppt/notesSlides/notesSlide1.xml",
                    r#"<p:notes xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>演讲者备注</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:notes>"#,
                ),
            ],
        );
        let text = DocExtractService::extract_presentation_text(&path).unwrap();
        assert!(text.contains("幻灯片正文"), "got = {text:?}");
        assert!(text.contains("演讲者备注"), "got = {text:?}");
        assert!(text.starts_with("幻灯片 1"), "got = {text:?}");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn extract_presentation_rejects_docx() {
        let r = DocExtractService::extract_presentation_text(Path::new("Z:/a.docx"));
        assert!(r.is_err());
    }

    #[test]
    fn extract_docx_images_reads_reference_and_caption() {
        let dir = std::env::temp_dir().join(format!("kb_docx_img_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("images.docx");
        let mut png = Vec::new();
        image::RgbImage::from_fn(100, 100, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x * y) % 256) as u8])
        })
        .write_to(
            &mut std::io::Cursor::new(&mut png),
            image::ImageFormat::Png,
        )
        .unwrap();

        let file = std::fs::File::create(&path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opt = zip::write::SimpleFileOptions::default();
        zip.start_file("word/document.xml", opt).unwrap();
        zip.write_all(
            r#"<?xml version="1.0" encoding="UTF-8"?>
            <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
              xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
              xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
              xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing">
              <w:body><w:p><w:r><w:t>产品架构图说明</w:t></w:r>
                <w:r><w:drawing><wp:inline><wp:docPr id="1" name="图 1" descr="产品架构"/>
                  <a:graphic><a:graphicData><a:blip r:embed="rId5"/></a:graphicData></a:graphic>
                </wp:inline></w:drawing></w:r></w:p></w:body>
            </w:document>"#
                .as_bytes(),
        )
        .unwrap();
        zip.start_file("word/_rels/document.xml.rels", opt).unwrap();
        zip.write_all(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
              <Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/>
            </Relationships>"#
                .as_bytes(),
        )
        .unwrap();
        zip.start_file("word/media/image1.png", opt).unwrap();
        zip.write_all(&png).unwrap();
        zip.finish().unwrap();

        let images = DocExtractService::extract_word_images(&path).unwrap();
        assert_eq!(images.len(), 1);
        assert!(images[0].caption.contains("产品架构"));
        assert_eq!(images[0].name, "image1.png");
        assert!(!images[0].bytes.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
