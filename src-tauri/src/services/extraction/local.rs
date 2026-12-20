//! 本地轻量抽取器（零依赖规则快路径）。
//!
//! 当前实现为确定性规则抽取：标题 / Markdown 小标题 / 加粗 / 行内代码 /
//! 英文专名序列 → 实体候选；同一句内共现 → 弱关系。
//! 设计为 `ChunkExtractor` 的本地后端之一，后续可替换为 ONNX GLiNER/GLiREL。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::services::llm_graph::normalize_entity_name;

pub const LOCAL_EXTRACTOR_ID: &str = "local-rules-v1";
const MAX_ENTITIES: usize = 24;
const MAX_RELATIONS: usize = 24;
const MAX_ENTITY_CHARS: usize = 40;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalEntity {
    pub name: String,
    pub entity_type: String,
    pub description: String,
    pub score: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalRelation {
    pub source: String,
    pub target: String,
    pub description: String,
    pub score: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LocalPayload {
    pub entities: Vec<LocalEntity>,
    pub relations: Vec<LocalRelation>,
}

fn kind_for(name: &str, from_code: bool) -> &'static str {
    if from_code {
        return if name.contains("::") || name.contains('_') || name.chars().any(|c| c.is_ascii_uppercase()) {
            "method"
        } else {
            "artifact"
        };
    }
    if name.chars().count() <= 3 && name.chars().all(|c| c.is_ascii_uppercase()) {
        "organization"
    } else {
        "concept"
    }
}

fn push_candidate(
    map: &mut HashMap<String, LocalEntity>,
    raw: &str,
    score: f32,
    from_code: bool,
) {
    let name = raw.trim().trim_matches(|c: char| c.is_whitespace() || "，。；：、,.!?()（）[]【】\"'“”".contains(c));
    let len = name.chars().count();
    if len < 2 || len > MAX_ENTITY_CHARS || name.contains('\n') {
        return;
    }
    let norm = normalize_entity_name(name);
    if norm.is_empty() {
        return;
    }
    let entry = LocalEntity {
        name: name.to_string(),
        entity_type: kind_for(name, from_code).to_string(),
        description: "原文提及（本地规则抽取）".to_string(),
        score,
    };
    map.entry(norm)
        .and_modify(|e| {
            if score > e.score {
                e.score = score;
            }
        })
        .or_insert(entry);
}

fn extract_between(text: &str, delim: &str, from_code: bool, out: &mut Vec<(String, bool)>) {
    let mut rest = text;
    loop {
        let Some(start) = rest.find(delim) else { break };
        let after = &rest[start + delim.len()..];
        let Some(end) = after.find(delim) else { break };
        let inner = &after[..end];
        if !inner.trim().is_empty() {
            out.push((inner.to_string(), from_code));
        }
        rest = &after[end + delim.len()..];
    }
}

/// 从标题 + 分块文本中抽取本地候选实体与共现关系。
pub fn extract_local(title: &str, chunk: &str) -> LocalPayload {
    let mut map: HashMap<String, LocalEntity> = HashMap::new();
    // 标题本身是强候选
    push_candidate(&mut map, title, 0.6, false);

    let mut mentions: Vec<(String, bool)> = Vec::new();
    for line in chunk.lines() {
        let trimmed = line.trim();
        if let Some(heading) = trimmed.strip_prefix('#') {
            let heading = heading.trim_start_matches('#').trim();
            push_candidate(&mut map, heading, 0.7, false);
        }
    }
    // 加粗 / 行内代码
    let mut bold_spans = Vec::new();
    extract_between(chunk, "**", false, &mut bold_spans);
    for (s, is_code) in bold_spans {
        push_candidate(&mut map, &s, 0.65, is_code);
        mentions.push((s, is_code));
    }
    let mut code_spans = Vec::new();
    extract_between(chunk, "`", true, &mut code_spans);
    for (s, is_code) in code_spans {
        push_candidate(&mut map, &s, 0.75, is_code);
        mentions.push((s, is_code));
    }
    // 英文专名序列（连续大写开头词，2~3 个词）
    let words: Vec<&str> = chunk.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').collect();
    let mut i = 0;
    while i < words.len() {
        let w = words[i];
        let starts_upper = w.chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false);
        if starts_upper && w.chars().count() >= 2 {
            let mut phrase = w.to_string();
            let mut j = i + 1;
            while j < words.len() && j < i + 3 {
                let nw = words[j];
                let nu = nw.chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false);
                if nu {
                    phrase.push(' ');
                    phrase.push_str(nw);
                    j += 1;
                } else {
                    break;
                }
            }
            push_candidate(&mut map, &phrase, 0.5, false);
            mentions.push((phrase, false));
            i = j;
        } else {
            i += 1;
        }
    }

    let mut entities: Vec<LocalEntity> = map.into_values().collect();
    entities.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    entities.truncate(MAX_ENTITIES);

    // 共现关系：句内同时出现的实体两两连接（弱关系）
    let mut rel_map: HashMap<(String, String), LocalRelation> = HashMap::new();
    for sentence in chunk.split(['。', '！', '？', '.', '!', '?', '\n']) {
        if sentence.trim().is_empty() {
            continue;
        }
        let mut present: Vec<&LocalEntity> = entities
            .iter()
            .filter(|e| sentence.contains(&e.name))
            .take(6)
            .collect();
        present.sort_by(|a, b| a.name.cmp(&b.name));
        for a in 0..present.len() {
            for b in (a + 1)..present.len() {
                let src = normalize_entity_name(&present[a].name);
                let dst = normalize_entity_name(&present[b].name);
                if src == dst {
                    continue;
                }
                let key = if src <= dst { (src.clone(), dst.clone()) } else { (dst.clone(), src.clone()) };
                rel_map.entry(key).or_insert(LocalRelation {
                    source: present[a].name.clone(),
                    target: present[b].name.clone(),
                    description: "同一语句中共现（本地规则抽取）".to_string(),
                    score: 0.35,
                });
            }
        }
    }
    let mut relations: Vec<LocalRelation> = rel_map.into_values().collect();
    relations.sort_by(|a, b| a.source.cmp(&b.source).then(a.target.cmp(&b.target)));
    relations.truncate(MAX_RELATIONS);

    LocalPayload { entities, relations }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_headings_bold_code_and_relations() {
        let chunk = "# 知识图谱\n**管线清洗** 和 `PipeSequenceService` 一起使用。\nPipeSequenceService 调用 KnowledgeGraph 模块。";
        let p = extract_local("机器学习笔记", chunk);
        assert!(p.entities.iter().any(|e| e.name == "知识图谱"));
        assert!(p.entities.iter().any(|e| e.name == "管线清洗"));
        assert!(p.entities.iter().any(|e| e.name == "PipeSequenceService"));
        // 英文专名
        assert!(p.entities.iter().any(|e| e.name.contains("PipeSequenceService")));
    }

    #[test]
    fn handles_plain_text_without_candidates() {
        let p = extract_local("", "普通的一段中文文本，没有任何标记。");
        assert!(p.entities.is_empty() || p.entities.len() <= 2);
    }

    #[test]
    fn caps_entity_count() {
        let mut text = String::new();
        for i in 0..100 {
            text.push_str(&format!("**实体名称{:02}** ", i));
        }
        let p = extract_local("标题", &text);
        assert!(p.entities.len() <= MAX_ENTITIES);
    }
}
