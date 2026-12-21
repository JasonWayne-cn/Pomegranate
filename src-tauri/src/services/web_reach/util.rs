//! 渠道解析共用的小工具：HTML 清理、实体解码、时间格式化、JSON 提取。

use std::sync::OnceLock;

use chrono::{TimeZone, Utc};
use regex::Regex;
use serde_json::Value;

/// 去掉 HTML 标签并解码常见实体（B 站搜索标题、V2EX/雪球片段会带标记）。
pub fn strip_html(input: &str) -> String {
    static TAG_RE: OnceLock<Regex> = OnceLock::new();
    let re = TAG_RE.get_or_init(|| Regex::new(r"<[^>]*>").expect("valid tag regex"));
    let stripped = re.replace_all(input, "");
    decode_entities(&stripped)
}

pub fn decode_entities(input: &str) -> String {
    static NUM_RE: OnceLock<Regex> = OnceLock::new();
    let re = NUM_RE.get_or_init(|| Regex::new(r"&#([xX]?[0-9A-Fa-f]+);").expect("valid entity regex"));
    let with_named = input
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&");
    re.replace_all(&with_named, |caps: &regex::Captures| {
        let raw = &caps[1];
        let code = if let Some(hex) = raw.strip_prefix('x').or_else(|| raw.strip_prefix('X')) {
            u32::from_str_radix(hex, 16).ok()
        } else {
            raw.parse::<u32>().ok()
        };
        code.and_then(char::from_u32)
            .map(|c| c.to_string())
            .unwrap_or_default()
    })
    .into_owned()
}

/// 从 JSON 值取可选字符串字段（空串按缺失处理）。
pub fn opt_string(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

pub fn field_str(value: &Value, key: &str) -> Option<String> {
    opt_string(value.get(key))
}

pub fn unix_to_iso(seconds: Option<i64>) -> Option<String> {
    let seconds = seconds?;
    if seconds <= 0 {
        return None;
    }
    Utc.timestamp_opt(seconds, 0)
        .single()
        .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string())
}

pub fn decode_gbk(bytes: &[u8]) -> String {
    encoding_rs::GBK.decode(bytes).0.into_owned()
}

pub fn decode_utf8_lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// 截断到最多 `max_chars` 个字符（按 Unicode 标量，避免切坏中文）。
pub fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    text.chars().take(max_chars).collect()
}

/// 在 HTML 中找到 `marker = {...}` 形式的 JS 赋值并解析为 JSON 对象。
///
/// YouTube 页面的 `ytInitialPlayerResponse` / `ytInitialData` 不是独立 JSON 文档，
/// 这里用「定位赋值 → 花括号平衡扫描（处理字符串与转义）→ serde_json 解析」，
/// 比按行正则稳健；同一 marker 可能出现多次，逐个尝试直到解析成功。
pub fn extract_balanced_json(html: &str, marker: &str) -> Option<Value> {
    let mut search_from = 0usize;
    while let Some(rel) = html[search_from..].find(marker) {
        let marker_pos = search_from + rel;
        let after_marker = marker_pos + marker.len();
        if let Some(eq_rel) = html[after_marker..].find('=') {
            // 赋值号应紧邻 marker（允许少量空白），太远说明是别的用法
            if eq_rel <= 40 {
                let eq_pos = after_marker + eq_rel;
                let bytes = html.as_bytes();
                let mut start = eq_pos + 1;
                while start < bytes.len() && bytes[start].is_ascii_whitespace() {
                    start += 1;
                }
                if start < bytes.len() && bytes[start] == b'{' {
                    if let Some(end) = find_matching_brace(html, start) {
                        if let Ok(value) = serde_json::from_str::<Value>(&html[start..=end]) {
                            if value.is_object() {
                                return Some(value);
                            }
                        }
                    }
                }
            }
        }
        search_from = after_marker;
    }
    None
}

fn find_matching_brace(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth: i32 = 0;
    let mut in_string = false;
    let mut escaped = false;
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
        } else {
            match b {
                b'"' => in_string = true,
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn strips_tags_and_entities() {
        let s = strip_html("<em class=\"keyword\">Python</em> &amp; AI &#x4E2D;&#25991;");
        assert_eq!(s, "Python & AI 中文");
    }

    #[test]
    fn unix_timestamp_formats_iso() {
        assert_eq!(
            unix_to_iso(Some(1700000000)).as_deref(),
            Some("2023-11-14T22:13:20Z")
        );
        assert_eq!(unix_to_iso(Some(0)), None);
        assert_eq!(unix_to_iso(None), None);
    }

    #[test]
    fn extracts_balanced_json_with_strings_containing_braces() {
        let html = r#"<script>var ytInitialPlayerResponse = {"a":{"b":"} not end"},"c":[1,2]};var x=1;</script>"#;
        let v = extract_balanced_json(html, "ytInitialPlayerResponse").unwrap();
        assert_eq!(v["a"]["b"], "} not end");
        assert_eq!(v, json!({"a":{"b":"} not end"},"c":[1,2]}));
    }

    #[test]
    fn extract_skips_invalid_marker_occurrence() {
        let html = r#"<script>var ytInitialData = null; var name="ytInitialData"; var ytInitialData = {"ok":true};</script>"#;
        let v = extract_balanced_json(html, "ytInitialData").unwrap();
        assert_eq!(v["ok"], true);
    }
}
