//! 文档切块器（SAG 双轨索引内核）
//!
//! 按标题把 Markdown 切成 chunk，只产出定位（locator / 行区间 / 字节区间）与
//! 内容指纹；正文仅传给 FTS 写倒排，不落 `note_chunks`。
//!
//! - 有标题：每段从标题开始到下一个标题（任意级别）开始；`heading` 存标题路径（`A > B`）。
//! - 无标题 / 超长段：按行切成不超过 `MAX_CHUNK_CHARS` 的窗口。
//! - 所有偏移都是 UTF-8 字节偏移，按需现切时可直接 `&text[byte_start..byte_end]`。

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::models::{ChunkInput, ChunkLocator};
use crate::services::hash::sha256_hex;

/// 单个 chunk 的字符上限（超过按行再切）
pub const MAX_CHUNK_CHARS: usize = 4000;

pub struct Chunker;

struct HeadingMark {
    start: usize,
    level: u8,
    text: String,
}

struct Section {
    heading: String,
    start: usize,
    end: usize,
}

fn heading_level(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn collect_headings(text: &str) -> Vec<HeadingMark> {
    let parser = Parser::new_ext(text, Options::all()).into_offset_iter();
    let mut out = Vec::new();
    let mut current: Option<(usize, u8, String)> = None;

    for (event, range) in parser {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                current = Some((range.start, heading_level(level), String::new()));
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((start, level, txt)) = current.take() {
                    out.push(HeadingMark {
                        start,
                        level,
                        text: txt.trim().to_string(),
                    });
                }
            }
            Event::Text(t) | Event::Code(t) => {
                if let Some((_, _, txt)) = current.as_mut() {
                    txt.push_str(&t);
                }
            }
            _ => {}
        }
    }
    out
}

fn build_sections(text: &str, headings: &[HeadingMark]) -> Vec<Section> {
    if headings.is_empty() {
        return vec![Section {
            heading: String::new(),
            start: 0,
            end: text.len(),
        }];
    }

    let mut sections = Vec::new();
    if headings[0].start > 0 {
        sections.push(Section {
            heading: String::new(),
            start: 0,
            end: headings[0].start,
        });
    }

    // 标题路径栈：[(level, text)]
    let mut stack: Vec<(u8, String)> = Vec::new();
    for (i, h) in headings.iter().enumerate() {
        while stack.last().map(|(lv, _)| *lv >= h.level).unwrap_or(false) {
            stack.pop();
        }
        stack.push((h.level, h.text.clone()));
        let path = stack
            .iter()
            .map(|(_, t)| t.as_str())
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" > ");
        let end = headings.get(i + 1).map(|n| n.start).unwrap_or(text.len());
        sections.push(Section {
            heading: path,
            start: h.start,
            end,
        });
    }
    sections
}

fn char_boundary_before(text: &str, mut byte: usize) -> usize {
    byte = byte.min(text.len());
    while byte > 0 && !text.is_char_boundary(byte) {
        byte -= 1;
    }
    byte
}

fn char_boundary_after(text: &str, mut byte: usize) -> usize {
    byte = byte.min(text.len());
    while byte < text.len() && !text.is_char_boundary(byte) {
        byte += 1;
    }
    byte
}

fn cut_by_chars(text: &str, start: usize, end: usize, max_chars: usize) -> usize {
    let mut n = 0usize;
    for (i, _c) in text[start..end].char_indices() {
        if n == max_chars {
            return start + i;
        }
        n += 1;
    }
    end
}

/// 把一个区间按「字符数 ≤ MAX_CHUNK_CHARS」切成若干子区间（按行优先）。
fn split_range(text: &str, start: usize, end: usize) -> Vec<(usize, usize)> {
    if text[start..end].chars().count() <= MAX_CHUNK_CHARS {
        return vec![(start, end)];
    }

    let mut out = Vec::new();
    let mut cur_start = start;
    let mut cur_chars = 0usize;
    let mut pos = start;

    while pos < end {
        let line_end = match text[pos..end].find('\n') {
            Some(i) => pos + i + 1,
            None => end,
        };
        let line_len = text[pos..line_end].chars().count();

        if line_len > MAX_CHUNK_CHARS {
            // 先把已累积的行 flush
            if cur_chars > 0 {
                out.push((cur_start, pos));
                cur_chars = 0;
            }
            let mut p = pos;
            while p < line_end {
                let cut = cut_by_chars(text, p, line_end, MAX_CHUNK_CHARS);
                if cut <= p {
                    break;
                }
                out.push((p, cut));
                p = cut;
            }
            cur_start = line_end;
            cur_chars = 0;
            pos = line_end;
            continue;
        }

        if cur_chars > 0 && cur_chars + line_len > MAX_CHUNK_CHARS {
            out.push((cur_start, pos));
            cur_start = pos;
            cur_chars = 0;
        }
        cur_chars += line_len;
        pos = line_end;
    }

    if cur_start < end {
        out.push((cur_start, end));
    }
    out
}

fn line_of(text: &str, byte: usize) -> i64 {
    let n = byte.min(text.len());
    text.as_bytes()[..n]
        .iter()
        .filter(|b| **b == b'\n')
        .count() as i64
        + 1
}

fn make_chunk(
    text: &str,
    source_type: &str,
    heading: &str,
    start: usize,
    end: usize,
    index: usize,
) -> Option<ChunkInput> {
    let start = char_boundary_before(text, start);
    let end = char_boundary_after(text, end);
    if end <= start {
        return None;
    }
    let slice = &text[start..end];
    let trimmed = slice.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lead = trimmed.as_ptr() as usize - slice.as_ptr() as usize;
    let s = start + lead;
    let e = s + trimmed.len();

    let start_line = line_of(text, s);
    let end_line = if e > s { line_of(text, e - 1) } else { start_line };
    let locator = ChunkLocator {
        line_start: Some(start_line as usize),
        line_end: Some(end_line as usize),
        byte_start: Some(s),
        byte_end: Some(e),
        ..Default::default()
    };

    Some(ChunkInput {
        chunk_index: index as i64,
        source_type: source_type.to_string(),
        heading: heading.to_string(),
        locator: serde_json::to_string(&locator).unwrap_or_else(|_| "{}".into()),
        start_line: Some(start_line),
        end_line: Some(end_line),
        content_hash: sha256_hex(trimmed),
        body: trimmed.to_string(),
    })
}

impl Chunker {
    /// 把文档正文切块。`source_type` 会原样写进每个 chunk 的 `source_type`。
    pub fn chunk(source_type: &str, text: &str) -> Vec<ChunkInput> {
        if text.trim().is_empty() {
            return Vec::new();
        }
        let headings = collect_headings(text);
        let sections = build_sections(text, &headings);

        let mut out = Vec::new();
        let mut index = 0usize;
        for section in sections {
            let ranges = split_range(text, section.start, section.end);
            for (s, e) in ranges {
                if let Some(c) = make_chunk(text, source_type, &section.heading, s, e, index) {
                    index += 1;
                    out.push(c);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_text_produces_no_chunks() {
        assert!(Chunker::chunk("md", "").is_empty());
        assert!(Chunker::chunk("md", "   \n\n ").is_empty());
    }

    #[test]
    fn markdown_headings_split_with_path_and_lines() {
        let text = "前言内容\n\n# 第一章\n第一章正文\n\n## 小节\n小节正文\n\n# 第二章\n第二章正文\n";
        let chunks = Chunker::chunk("md", text);
        assert_eq!(chunks.len(), 4);

        assert_eq!(chunks[0].heading, "");
        assert!(chunks[0].body.contains("前言内容"));
        assert_eq!(chunks[0].start_line, Some(1));

        assert_eq!(chunks[1].heading, "第一章");
        assert!(chunks[1].body.contains("第一章正文"));
        assert_eq!(chunks[1].start_line, Some(3));

        assert_eq!(chunks[2].heading, "第一章 > 小节");
        assert!(chunks[2].body.contains("小节正文"));

        assert_eq!(chunks[3].heading, "第二章");
        assert!(chunks[3].body.contains("第二章正文"));

        for (i, c) in chunks.iter().enumerate() {
            assert_eq!(c.chunk_index, i as i64);
            assert_eq!(c.source_type, "md");
            let loc: ChunkLocator = serde_json::from_str(&c.locator).unwrap();
            let s = loc.byte_start.unwrap();
            let e = loc.byte_end.unwrap();
            assert_eq!(&text[s..e], c.body);
            assert_eq!(loc.line_start, c.start_line.map(|v| v as usize));
            assert_eq!(loc.line_end, c.end_line.map(|v| v as usize));
            assert_eq!(c.content_hash, sha256_hex(&c.body));
        }
    }

    #[test]
    fn plain_text_without_headings_single_chunk() {
        let text = "第一行\n第二行\n第三行";
        let chunks = Chunker::chunk("txt", text);
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].heading, "");
        assert_eq!(chunks[0].body, text);
        assert_eq!(chunks[0].start_line, Some(1));
        assert_eq!(chunks[0].end_line, Some(3));
    }

    #[test]
    fn long_section_splits_under_max_chars() {
        let line = "abcdefghij".repeat(20); // 200 chars
        let mut text = String::from("# 长章节\n");
        for _ in 0..60 {
            text.push_str(&line);
            text.push('\n');
        }
        // 12000+ chars，应切多块
        let chunks = Chunker::chunk("md", &text);
        assert!(chunks.len() >= 3, "超长章节应被切块，实际 {}", chunks.len());
        let mut prev_end = 0usize;
        for (i, c) in chunks.iter().enumerate() {
            assert_eq!(c.chunk_index, i as i64);
            assert_eq!(c.heading, "长章节");
            assert!(c.body.chars().count() <= MAX_CHUNK_CHARS);
            let loc: ChunkLocator = serde_json::from_str(&c.locator).unwrap();
            let s = loc.byte_start.unwrap();
            let e = loc.byte_end.unwrap();
            assert!(s >= prev_end, "各块区间不应重叠");
            assert_eq!(&text[s..e], c.body);
            prev_end = e;
        }
    }

    #[test]
    fn oversized_single_line_is_hard_split() {
        let text = format!("# 标题\n{}", "中".repeat(MAX_CHUNK_CHARS + 500));
        let chunks = Chunker::chunk("md", &text);
        assert!(chunks.len() >= 2);
        for c in &chunks {
            assert!(c.body.chars().count() <= MAX_CHUNK_CHARS);
            let loc: ChunkLocator = serde_json::from_str(&c.locator).unwrap();
            let s = loc.byte_start.unwrap();
            let e = loc.byte_end.unwrap();
            assert_eq!(&text[s..e], c.body);
        }
    }
}
