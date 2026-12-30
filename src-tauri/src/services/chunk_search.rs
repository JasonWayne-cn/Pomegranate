//! chunk 级全文检索（SAG 双轨索引内核）
//!
//! 读取路径：`chunk_fts`（contentless，只存倒排）命中 chunk id → `note_chunks`
//! 取定位 → `DocTextService::chunk_text` 按 locator 现切正文 → 自行生成带
//! `<mark>` 的摘要（contentless FTS 不支持 `snippet()` / `highlight()`）。
//!
//! 中文：索引侧对 CJK 追加 2/3-gram 倒排（见 `database::cjk::expand_for_fts`），
//! 查询侧用 `build_fts_match_query` 展开，支持两字及以上子串召回。

use std::path::Path;

use serde::Serialize;

use crate::database::{cjk, Database};
use crate::error::AppError;
use crate::services::doc_text::DocTextService;

#[derive(Debug, Clone, Serialize)]
pub struct ChunkSearchHit {
    pub chunk_id: i64,
    pub note_id: i64,
    pub title: String,
    pub heading: String,
    pub snippet: String,
    pub start_line: Option<i64>,
    pub end_line: Option<i64>,
}

pub struct ChunkSearchService;

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// 从查询串提取高亮词（长词优先；长中文补充 2-gram）
pub(crate) fn collect_query_terms(query: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for token in cjk::split_tokens(query) {
        let chars: Vec<char> = token.chars().collect();
        let has_cjk = chars.iter().any(|c| cjk::is_cjk(*c));
        if has_cjk && chars.len() > 2 {
            for w in chars.windows(2) {
                out.push(w.iter().collect::<String>());
            }
        }
        out.push(token);
    }
    out.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()));
    out.dedup();
    out.retain(|t| !t.trim().is_empty());
    out
}

/// 在窗口文本中高亮匹配词并做 HTML 转义
fn highlight_and_escape(text: &str, terms: &[String]) -> String {
    let lower = text.to_lowercase();
    let mut marks: Vec<(usize, usize)> = Vec::new();
    if lower.len() == text.len() {
        for t in terms {
            let lt = t.to_lowercase();
            if lt.is_empty() {
                continue;
            }
            let mut from = 0usize;
            while from < lower.len() {
                let Some(pos) = lower[from..].find(&lt) else {
                    break;
                };
                let s = from + pos;
                let e = s + lt.len();
                marks.push((s, e));
                from = e;
                if marks.len() > 64 {
                    break;
                }
            }
        }
    }
    marks.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (s, e) in marks {
        if let Some(last) = merged.last_mut() {
            if s <= last.1 {
                last.1 = last.1.max(e);
                continue;
            }
        }
        merged.push((s, e));
    }

    let mut out = String::new();
    let mut cursor = 0usize;
    for (s, e) in merged {
        if s < cursor || e > text.len() {
            continue;
        }
        out.push_str(&escape_html(&text[cursor..s]));
        out.push_str("<mark>");
        out.push_str(&escape_html(&text[s..e]));
        out.push_str("</mark>");
        cursor = e;
    }
    out.push_str(&escape_html(&text[cursor..]));
    out
}

/// 生成摘要：围绕第一个命中词开窗，未命中取开头
pub(crate) fn make_snippet(text: &str, terms: &[String], max_chars: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = flat.chars().collect();
    if chars.is_empty() {
        return String::new();
    }
    if chars.len() <= max_chars {
        return highlight_and_escape(&flat, terms);
    }

    let lower = flat.to_lowercase();
    let mut best: Option<usize> = None;
    if lower.len() == flat.len() {
        for t in terms {
            let lt = t.to_lowercase();
            if lt.is_empty() {
                continue;
            }
            if let Some(pos) = lower.find(&lt) {
                let char_pos = lower[..pos].chars().count();
                if best.map(|b| char_pos < b).unwrap_or(true) {
                    best = Some(char_pos);
                }
            }
        }
    }

    let lead = max_chars / 3;
    let start = best.map(|p| p.saturating_sub(lead)).unwrap_or(0).min(chars.len());
    let end = (start + max_chars).min(chars.len());
    let window: String = chars[start..end].iter().collect();
    let mut snippet = highlight_and_escape(&window, terms);
    if start > 0 {
        snippet.insert_str(0, "…");
    }
    if end < chars.len() {
        snippet.push('…');
    }
    snippet
}

/// 用现有的加权 n-gram 阈值做二次过滤，挡住「只撞上一个通用二字词」的误召回。
pub(crate) fn passes_groups(groups: &[cjk::TokenPatterns], hay: &str) -> bool {
    let hay_lower = hay.to_lowercase();
    groups.iter().all(|g| {
        let score: i32 = g
            .patterns
            .iter()
            .filter(|p| hay_lower.contains(&p.term.to_lowercase()))
            .map(|p| p.weight)
            .sum();
        score >= g.threshold
    })
}

impl ChunkSearchService {
    /// 关键词检索：返回带 locator 的片段命中。
    pub fn search(
        db: &Database,
        app_data_dir: &Path,
        query: &str,
        limit: Option<usize>,
    ) -> Result<Vec<ChunkSearchHit>, AppError> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let Some(match_expr) = cjk::build_fts_match_query(query) else {
            return Ok(Vec::new());
        };
        let limit = limit.unwrap_or(30).clamp(1, 200);
        let groups = cjk::expand_query(query);
        // FTS 召回放宽一些，二次过滤后再截断到 limit
        let fetch_limit = limit.saturating_mul(4).max(limit);
        let ids = db.search_chunk_ids(&match_expr, fetch_limit)?;
        let terms = collect_query_terms(query);

        let mut hits = Vec::with_capacity(limit);
        for id in ids {
            let Some(chunk) = db.get_chunk(id)? else {
                continue;
            };
            let Some(note) = db.get_note(chunk.note_id)? else {
                continue;
            };
            let text = DocTextService::chunk_text(db, app_data_dir, &chunk).unwrap_or_default();
            if !groups.is_empty() {
                let hay = format!("{} {} {}", note.title, chunk.heading, text);
                if !passes_groups(&groups, &hay) {
                    continue;
                }
            }
            hits.push(ChunkSearchHit {
                chunk_id: chunk.id,
                note_id: chunk.note_id,
                title: note.title.clone(),
                heading: chunk.heading.clone(),
                snippet: make_snippet(&text, &terms, 160),
                start_line: chunk.start_line,
                end_line: chunk.end_line,
            });
            if hits.len() >= limit {
                break;
            }
        }
        Ok(hits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::file_watch::scan_root;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "pomegranate-chunk-search-{}-{}-{}",
            tag,
            std::process::id(),
            n
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn chinese_and_ascii_search_with_snippet() {
        let db = Database::init(":memory:").unwrap();
        let root = temp_dir("root");
        let app_data = temp_dir("app");
        std::fs::write(
            root.join("arch.md"),
            "---\ntitle: 架构\n---\n# 架构\n本地仓库说明：docker deploy 流程\n\n## 检索\n全文检索与仓库定位\n",
        )
        .unwrap();
        std::fs::write(root.join("other.md"), "# 其他\n今天天气不错，说明会推迟\n").unwrap();

        let report = scan_root(&db, &app_data, None, &root, false, |_, _, _| {}).unwrap();
        assert_eq!(report.indexed, 2);

        // 中文两字子串
        let hits = ChunkSearchService::search(&db, &app_data, "仓库", Some(10)).unwrap();
        assert!(!hits.is_empty());
        assert!(hits.iter().any(|h| h.note_id == hits[0].note_id && h.snippet.contains("<mark>仓库</mark>")));

        // 不连续中文（本地说明 → 命中「本地仓库说明」），同时过滤掉只撞上一个二字词的无关文档
        let hits = ChunkSearchService::search(&db, &app_data, "本地说明", Some(10)).unwrap();
        assert!(
            hits.iter().any(|h| h.title == "架构"),
            "n-gram 展开应召回不连续中文: {:?}",
            hits.iter().map(|h| &h.title).collect::<Vec<_>>()
        );
        assert!(
            hits.iter().all(|h| h.title != "其他"),
            "加权阈值应过滤单二字词误召回: {:?}",
            hits.iter().map(|h| &h.title).collect::<Vec<_>>()
        );

        // 英文 token
        let hits = ChunkSearchService::search(&db, &app_data, "docker", Some(10)).unwrap();
        assert_eq!(hits.len(), 1);
        assert!(hits[0].snippet.contains("<mark>docker</mark>"));
        assert!(!hits[0].heading.is_empty());

        // 空查询
        assert!(ChunkSearchService::search(&db, &app_data, "  ", None).unwrap().is_empty());

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    #[test]
    fn snippet_escapes_html_and_marks_window() {
        let text = format!("<script>alert(1)</script> {}", "x".repeat(300));
        let terms = vec!["script".to_string()];
        let snip = make_snippet(&text, &terms, 80);
        assert!(snip.contains("&lt;"), "HTML 必须转义: {}", snip);
        assert!(snip.contains("&gt;"));
        assert!(!snip.contains("<script>"), "不能出现未转义标签: {}", snip);
        assert!(snip.contains("<mark>script</mark>"));
        assert!(snip.ends_with('…'));
    }
}
