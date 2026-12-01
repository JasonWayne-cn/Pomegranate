//! 题录文件解析：RIS / EndNote tagged / RefWorks tagged / BibTeX / EndNote XML。
//!
//! 这些都是各平台「导出参考文献」的官方格式，解析只在本地进行。

use std::collections::HashMap;

use quick_xml::events::Event;

use crate::error::AppError;
use crate::models::research_search::ReferenceItem;

pub struct ParsedCitations {
    /// ris / endnote / refworks / bibtex / endnote_xml
    pub format: &'static str,
    pub items: Vec<ReferenceItem>,
}

/// 自动识别格式并解析。
pub fn parse(text: &str) -> Result<ParsedCitations, AppError> {
    let text = text.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        return Err(AppError::InvalidInput("题录内容为空".into()));
    }

    let head: String = text.chars().take(4000).collect();
    let head_trimmed = head.trim_start();

    let (format, items) = if head_trimmed.starts_with('@') {
        ("bibtex", parse_bibtex(text))
    } else if head_trimmed.starts_with('<') {
        ("endnote_xml", parse_endnote_xml(text)?)
    } else if let Some(fmt) = detect_tagged(&head) {
        (fmt, parse_tagged(text, fmt))
    } else {
        return Err(AppError::InvalidInput(
            "无法识别题录格式。请使用 RIS / EndNote / RefWorks / BibTeX / EndNote XML 导出。".into(),
        ));
    };

    if items.is_empty() {
        return Err(AppError::InvalidInput("未从题录中解析出任何文献".into()));
    }
    Ok(ParsedCitations { format, items })
}

// ─── 标签行格式（RIS / EndNote / RefWorks）──────────

fn detect_tagged(text: &str) -> Option<&'static str> {
    let mut ris = false;
    let mut endnote = false;
    let mut refworks = false;
    for line in text.lines().take(400) {
        let t = line.trim_start();
        if t.starts_with("TY  -") || t.starts_with("TY -") {
            ris = true;
        }
        if t.starts_with("%0") {
            endnote = true;
        }
        if t.starts_with("RT ") || t.starts_with("RT-") {
            refworks = true;
        }
    }
    if ris {
        Some("ris")
    } else if endnote {
        Some("endnote")
    } else if refworks {
        Some("refworks")
    } else {
        None
    }
}

/// 记录起始标签（出现即视为新记录开始）。
fn is_record_start(tag: &str, format: &str) -> bool {
    match format {
        "ris" => tag == "TY",
        "endnote" => tag == "%0",
        _ => tag == "RT",
    }
}

/// 把平台标签映射为统一字段名。
fn map_tag(tag: &str, format: &str) -> Option<&'static str> {
    match format {
        "ris" => match tag {
            "TI" | "T1" => Some("title"),
            "AU" | "A1" | "A2" => Some("author"),
            "PY" | "Y1" | "DA" => Some("year"),
            "JO" | "JF" | "T2" | "JA" | "BT" => Some("venue"),
            "AB" | "N2" => Some("abstract"),
            "DO" | "DI" => Some("doi"),
            "UR" | "L2" => Some("url"),
            _ => None,
        },
        "endnote" => match tag {
            "%0" | "%T" | "%t" => Some("title"),
            "%A" | "%a" => Some("author"),
            "%D" | "%d" => Some("year"),
            "%J" | "%j" | "%B" | "%b" => Some("venue"),
            "%X" | "%x" => Some("abstract"),
            "%R" | "%r" => Some("doi"),
            "%U" | "%u" => Some("url"),
            _ => None,
        },
        _ => match tag {
            "T1" | "TI" => Some("title"),
            "A1" | "AU" => Some("author"),
            "YR" | "PY" => Some("year"),
            "JF" | "JO" | "T2" => Some("venue"),
            "AB" | "N2" => Some("abstract"),
            "DO" => Some("doi"),
            "UL" | "UR" => Some("url"),
            _ => None,
        },
    }
}

fn parse_tagged(text: &str, format: &str) -> Vec<ReferenceItem> {
    let mut items = Vec::new();
    let mut map: HashMap<&'static str, String> = HashMap::new();

    for raw in text.lines() {
        let line = raw.trim_end();
        if line.trim().is_empty() {
            flush_tagged(&mut map, &mut items);
            continue;
        }

        let mut chars = line.chars();
        let (Some(c1), Some(c2)) = (chars.next(), chars.next()) else {
            continue;
        };
        let tag: String = line[..c1.len_utf8() + c2.len_utf8()].to_string();
        let rest = &line[c1.len_utf8() + c2.len_utf8()..];
        let value = rest
            .trim_start()
            .trim_start_matches('-')
            .trim_start_matches(':')
            .trim()
            .to_string();

        if is_record_start(&tag, format) {
            flush_tagged(&mut map, &mut items);
            // 记录起始行的值（如 JOUR）不参与字段映射，但继续读取后续行
            continue;
        }

        if let Some(field) = map_tag(&tag, format) {
            if value.is_empty() {
                continue;
            }
            let entry = map.entry(field).or_default();
            if !entry.is_empty() {
                // 作者/其它多值字段用逗号连接
                entry.push_str(", ");
            }
            entry.push_str(&value);
        }
    }
    flush_tagged(&mut map, &mut items);
    items
}

fn flush_tagged(
    map: &mut HashMap<&'static str, String>,
    items: &mut Vec<ReferenceItem>,
) {
    if let Some(item) = map_to_item(map) {
        items.push(item);
    }
    map.clear();
}

fn map_to_item(map: &HashMap<&'static str, String>) -> Option<ReferenceItem> {
    let title = map.get("title")?.trim().to_string();
    if title.is_empty() {
        return None;
    }
    let doi = map
        .get("doi")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let url = map
        .get("url")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    Some(ReferenceItem {
        source: "import".into(),
        external_id: doi.clone().unwrap_or_else(|| title.clone()),
        title,
        authors: map.get("author").cloned().unwrap_or_default(),
        year: map.get("year").and_then(|y| parse_year(y)),
        venue: map.get("venue").cloned().unwrap_or_default(),
        abstract_text: map.get("abstract").cloned().unwrap_or_default(),
        doi,
        url,
        cited_by: None,
        open_access_url: None,
    })
}

// ─── BibTeX ────────────────────────────────────

fn parse_bibtex(text: &str) -> Vec<ReferenceItem> {
    let chars: Vec<char> = text.chars().collect();
    let mut items = Vec::new();
    let mut idx = 0;

    while idx < chars.len() {
        if chars[idx] != '@' {
            idx += 1;
            continue;
        }
        // 找到条目体的起始 '{'
        let mut open = None;
        let mut j = idx + 1;
        while j < chars.len() {
            match chars[j] {
                '{' => {
                    open = Some(j);
                    break;
                }
                '\n' => break,
                _ => j += 1,
            }
        }
        let Some(open_idx) = open else {
            idx += 1;
            continue;
        };
        // 括号配对找条目体结束
        let mut depth = 0i32;
        let mut close = None;
        for (k, ch) in chars.iter().enumerate().skip(open_idx) {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(k);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(close_idx) = close else {
            break;
        };
        let body: String = chars[open_idx + 1..close_idx].iter().collect();
        if let Some(item) = parse_bibtex_entry(&body) {
            items.push(item);
        }
        idx = close_idx + 1;
    }

    items
}

fn parse_bibtex_entry(body: &str) -> Option<ReferenceItem> {
    let segments = split_bibtex_segments(body);
    // 第一段是 citekey，之后是 field = value
    let mut title = String::new();
    let mut authors = String::new();
    let mut year = String::new();
    let mut venue = String::new();
    let mut abstract_text = String::new();
    let mut doi = String::new();
    let mut url = String::new();

    for seg in segments.iter().skip(1) {
        let Some(eq) = seg.find('=') else { continue };
        let key = seg[..eq].trim().to_lowercase();
        let value = clean_bibtex_value(&seg[eq + 1..]);
        if value.is_empty() {
            continue;
        }
        match key.as_str() {
            "title" => title = value,
            "author" => {
                authors = value
                    .split(" and ")
                    .map(|a| a.trim())
                    .filter(|a| !a.is_empty())
                    .collect::<Vec<_>>()
                    .join(", ");
            }
            "year" => year = value,
            "journal" | "booktitle" | "publisher" | "school" | "institution" => {
                if venue.is_empty() {
                    venue = value;
                }
            }
            "abstract" => abstract_text = value,
            "doi" => doi = value,
            "url" => url = value,
            _ => {}
        }
    }

    let title = title.trim().to_string();
    if title.is_empty() {
        return None;
    }
    let doi = (!doi.trim().is_empty()).then(|| doi.trim().to_string());
    let url = (!url.trim().is_empty()).then(|| url.trim().to_string());

    Some(ReferenceItem {
        source: "import".into(),
        external_id: doi.clone().unwrap_or_else(|| title.clone()),
        title,
        authors,
        year: parse_year(&year),
        venue,
        abstract_text,
        doi,
        url,
        cited_by: None,
        open_access_url: None,
    })
}

/// 按顶层逗号切分 BibTeX 条目（忽略括号 / 引号内的逗号）。
fn split_bibtex_segments(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut in_quote = false;
    let mut cur = String::new();

    for ch in body.chars() {
        match ch {
            '{' if !in_quote => {
                depth += 1;
                cur.push(ch);
            }
            '}' if !in_quote => {
                depth -= 1;
                cur.push(ch);
            }
            '"' if depth == 0 => {
                in_quote = !in_quote;
                cur.push(ch);
            }
            ',' if depth == 0 && !in_quote => {
                out.push(cur.trim().to_string());
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

fn clean_bibtex_value(raw: &str) -> String {
    let raw = raw.trim().trim_end_matches(',').trim();
    let raw = if (raw.starts_with('{') && raw.ends_with('}'))
        || (raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2)
    {
        &raw[1..raw.len() - 1]
    } else {
        raw
    };
    raw.replace('{', "")
        .replace('}', "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

// ─── EndNote XML ────────────────────────────────

#[derive(Default)]
struct XmlRecord {
    title: String,
    authors: Vec<String>,
    venue: String,
    year: String,
    doi: String,
    url: String,
    abstract_text: String,
}

impl XmlRecord {
    fn into_item(self) -> Option<ReferenceItem> {
        let title = self.title.trim().to_string();
        if title.is_empty() {
            return None;
        }
        let doi = self.doi.trim().to_string();
        let url = self.url.trim().to_string();
        Some(ReferenceItem {
            source: "import".into(),
            external_id: if doi.is_empty() {
                title.clone()
            } else {
                doi.clone()
            },
            title,
            authors: self.authors.join(", "),
            year: parse_year(&self.year),
            venue: self.venue.trim().to_string(),
            abstract_text: self.abstract_text.trim().to_string(),
            doi: (!doi.is_empty()).then_some(doi),
            url: (!url.is_empty()).then_some(url),
            cited_by: None,
            open_access_url: None,
        })
    }
}

fn parse_endnote_xml(xml: &str) -> Result<Vec<ReferenceItem>, AppError> {
    let mut reader = quick_xml::Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut items = Vec::new();
    let mut in_record = false;
    let mut current: Option<String> = None;
    let mut buf = String::new();
    let mut record = XmlRecord::default();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if name == "record" {
                    in_record = true;
                    record = XmlRecord::default();
                } else if in_record {
                    current = Some(name);
                    buf.clear();
                }
            }
            Ok(Event::Text(e)) => {
                if in_record && current.is_some() {
                    if let Ok(text) = e.unescape() {
                        buf.push_str(text.as_ref());
                    }
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if name == "record" && in_record {
                    in_record = false;
                    if let Some(item) = std::mem::take(&mut record).into_item() {
                        items.push(item);
                    }
                } else if let Some(field) = current.take() {
                    match field.as_str() {
                        "title" => record.title = buf.trim().to_string(),
                        "secondary-title" | "full-title" => {
                            record.venue = buf.trim().to_string()
                        }
                        "author" => {
                            let name = buf.trim();
                            if !name.is_empty() {
                                record.authors.push(name.to_string());
                            }
                        }
                        "year" => record.year = buf.trim().to_string(),
                        "electronic-resource-num" => record.doi = buf.trim().to_string(),
                        "url" => record.url = buf.trim().to_string(),
                        "abstract" => record.abstract_text = buf.trim().to_string(),
                        _ => {}
                    }
                    buf.clear();
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => {
                return Err(AppError::Custom(format!("解析 EndNote XML 失败: {e}")));
            }
        }
    }

    Ok(items)
}

// ─── 工具 ──────────────────────────────────────

fn parse_year(value: &str) -> Option<i64> {
    let digits: String = value.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() >= 4 {
        digits[..4].parse::<i64>().ok()
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ris() {
        let text = "TY  - JOUR\nTI  - 深度学习在医疗影像中的应用\nAU  - 张三\nAU  - 李四\nPY  - 2021\nJO  - 计算机学报\nDO  - 10.1234/abc\nAB  - 这是一段摘要。\nER  - \n";
        let parsed = parse(text).unwrap();
        assert_eq!(parsed.format, "ris");
        assert_eq!(parsed.items.len(), 1);
        let item = &parsed.items[0];
        assert_eq!(item.title, "深度学习在医疗影像中的应用");
        assert_eq!(item.authors, "张三, 李四");
        assert_eq!(item.year, Some(2021));
        assert_eq!(item.venue, "计算机学报");
        assert_eq!(item.doi.as_deref(), Some("10.1234/abc"));
    }

    #[test]
    fn parses_endnote_tagged() {
        let text = "%0 Journal Article\n%T Test Paper\n%A Doe, John\n%D 2020\n%J Nature\n%R 10.1/x\n%X Abstract.\n";
        let parsed = parse(text).unwrap();
        assert_eq!(parsed.format, "endnote");
        assert_eq!(parsed.items.len(), 1);
        let item = &parsed.items[0];
        assert_eq!(item.title, "Test Paper");
        assert_eq!(item.authors, "Doe, John");
        assert_eq!(item.year, Some(2020));
        assert_eq!(item.venue, "Nature");
    }

    #[test]
    fn parses_refworks() {
        let text = "RT Journal Article\nT1 RefPaper\nA1 Alice\nYR 2019\nJF Journal Y\n";
        let parsed = parse(text).unwrap();
        assert_eq!(parsed.format, "refworks");
        assert_eq!(parsed.items[0].title, "RefPaper");
        assert_eq!(parsed.items[0].year, Some(2019));
    }

    #[test]
    fn parses_bibtex() {
        let text = "@article{a1,\n title={A Study},\n author={Alice and Bob},\n year={2022},\n journal={J. Test},\n doi={10.1/b}\n}";
        let parsed = parse(text).unwrap();
        assert_eq!(parsed.format, "bibtex");
        assert_eq!(parsed.items.len(), 1);
        let item = &parsed.items[0];
        assert_eq!(item.title, "A Study");
        assert_eq!(item.authors, "Alice, Bob");
        assert_eq!(item.venue, "J. Test");
        assert_eq!(item.year, Some(2022));
        assert_eq!(item.doi.as_deref(), Some("10.1/b"));
    }

    #[test]
    fn parses_endnote_xml() {
        let xml = r#"<?xml version="1.0"?>
<xml><records><record>
<ref-type name="Journal Article">17</ref-type>
<contributors><authors><author>Doe, John</author></authors></contributors>
<titles><title>XML Paper</title><secondary-title>Journal X</secondary-title></titles>
<dates><year>2018</year></dates>
<electronic-resource-num>10.9/z</electronic-resource-num>
<abstract>Abs.</abstract>
<urls><related-urls><url>https://example.com</url></related-urls></urls>
</record></records></xml>"#;
        let parsed = parse(xml).unwrap();
        assert_eq!(parsed.format, "endnote_xml");
        assert_eq!(parsed.items.len(), 1);
        let item = &parsed.items[0];
        assert_eq!(item.title, "XML Paper");
        assert_eq!(item.authors, "Doe, John");
        assert_eq!(item.venue, "Journal X");
        assert_eq!(item.year, Some(2018));
        assert_eq!(item.doi.as_deref(), Some("10.9/z"));
    }
}
