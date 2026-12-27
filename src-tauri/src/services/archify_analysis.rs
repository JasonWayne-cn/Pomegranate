//! 文档 Archify 适用性分析（规则引擎 `rules-v1`）。
//!
//! - `analyze_content`：纯函数，扫描正文结构特征，输出建议图型与等级
//! - `analyze_notes`：批量分析 + 持久化（content_hash + engine_version 命中缓存跳过）
//! - `get_statuses`：读取持久化结果并计算 `is_stale`
//!
//! 规则对齐 docs/archify-doc-analysis-plan.md 的落点建议；加密 / 白板文档不解密不分析。

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use serde_json::{json, Map, Value};
use tauri::{AppHandle, Emitter};

use crate::database::archify_analysis::{ArchifyAnalysisRow, ArchifyNoteSource};
use crate::database::Database;
use crate::error::AppError;
use crate::models::{ArchifyAnalysisStatus, ArchifyGeneratedDiagram, ArchifyTypeSuggestion};
use crate::services::ai::AiService;
use crate::services::hash::sha256_hex;

pub const ENGINE_VERSION: &str = "rules-v1";
const MAX_SCAN_BYTES: usize = 512 * 1024;
const MIN_CONTENT_CHARS: usize = 120;
const PROGRESS_EVENT: &str = "archify-analysis:progress";
const PROGRESS_EVERY: usize = 20;

pub const SUITABILITY_RECOMMENDED: &str = "recommended";
pub const SUITABILITY_MAYBE: &str = "maybe";
pub const SUITABILITY_NOT_SUITABLE: &str = "not_suitable";
pub const SUITABILITY_NOT_APPLICABLE: &str = "not_applicable";

#[derive(Debug, Clone, Serialize)]
struct ArchifyAnalysisProgress {
    total: usize,
    done: usize,
    note_id: i64,
    note_title: String,
}

/// 规则引擎分析结果（纯函数输出）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchifyRulesResult {
    pub has_archify: bool,
    pub archify_block_count: u32,
    pub suitability: &'static str,
    pub score: u32,
    pub suggested_types: Vec<ArchifyTypeSuggestion>,
    pub reasons: Vec<String>,
}

#[derive(Default)]
struct ContentScan {
    char_count: usize,
    lower: String,
    headings_lower: String,
    archify_blocks: u32,
    mermaid_kinds: HashMap<&'static str, u32>,
    box_lines: u32,
    tree_lines: u32,
    arrow_lines: u32,
    chain_lines: u32,
    stage_arrow_lines: u32,
    storage_arrow_lines: u32,
    numbered_lines: u32,
    timestamp_lines: u32,
    table_sep_lines: u32,
    create_table: u32,
    interface_defs: u32,
    trait_impls: u32,
    invoke_calls: u32,
    command_attrs: u32,
}

struct TypeAcc {
    kind: &'static str,
    raw: u32,
    categories: u32,
    facts: Vec<String>,
}

impl TypeAcc {
    fn new(kind: &'static str) -> Self {
        Self {
            kind,
            raw: 0,
            categories: 0,
            facts: Vec::new(),
        }
    }

    fn add(&mut self, points: u32, fact: impl Into<String>) {
        if points == 0 {
            return;
        }
        self.raw += points;
        self.categories += 1;
        self.facts.push(fact.into());
    }
}

fn truncate_to_char_boundary(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn is_numbered_step(trimmed: &str) -> bool {
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == 0 || i > 3 {
        return false;
    }
    let rest = &trimmed[i..];
    rest.starts_with(". ")
        || rest.starts_with("、")
        || rest.starts_with(")")
        || rest.starts_with("）")
        || rest.starts_with(".　")
}

fn looks_like_timestamp(line: &str) -> bool {
    let bytes = line.as_bytes();
    if bytes.len() < 10 {
        return false;
    }
    for i in 0..=bytes.len() - 10 {
        let win = &bytes[i..i + 10];
        if win[0].is_ascii_digit()
            && win[1].is_ascii_digit()
            && win[2].is_ascii_digit()
            && win[3].is_ascii_digit()
            && win[4] == b'-'
            && win[5].is_ascii_digit()
            && win[6].is_ascii_digit()
            && win[7] == b'-'
            && win[8].is_ascii_digit()
            && win[9].is_ascii_digit()
        {
            return true;
        }
    }
    false
}

fn is_table_separator(trimmed: &str) -> bool {
    if !trimmed.contains('|') || !trimmed.contains("---") {
        return false;
    }
    trimmed
        .chars()
        .all(|c| c == '|' || c == '-' || c == ':' || c == ' ' || c == '\t')
}

fn fence_open(line: &str) -> Option<(char, usize, &str)> {
    let trimmed = line.trim_start();
    let indent = line.len() - trimmed.len();
    if indent > 3 {
        return None;
    }
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|c| *c == first).count();
    if count < 3 {
        return None;
    }
    let rest = &trimmed[count..];
    if first == '`' && rest.contains('`') {
        return None;
    }
    Some((first, count, rest.trim()))
}

/// 统计“数字 + ms”形式的耗时数值（避免 commands/items 之类单词里的 ms 误命中）
fn count_duration_hits(lower: &str) -> usize {
    lower
        .match_indices("ms")
        .filter(|(idx, _)| {
            lower[..*idx]
                .trim_end()
                .chars()
                .last()
                .map(|c| c.is_ascii_digit())
                .unwrap_or(false)
        })
        .count()
}

fn scan_content(content: &str) -> ContentScan {
    let text = truncate_to_char_boundary(content, MAX_SCAN_BYTES);
    let mut scan = ContentScan {
        char_count: text.trim().chars().count(),
        lower: text.to_lowercase(),
        ..Default::default()
    };

    let mut open_fence: Option<(char, usize)> = None;
    let mut current_lang = String::new();
    let mut mermaid_recorded = false;

    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((fence_char, fence_len, info)) = fence_open(raw) {
            match open_fence {
                None => {
                    open_fence = Some((fence_char, fence_len));
                    current_lang = info
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .to_lowercase();
                    mermaid_recorded = false;
                    if current_lang == "archify" {
                        scan.archify_blocks += 1;
                    }
                    continue;
                }
                Some((open_char, open_len))
                    if fence_char == open_char && fence_len >= open_len && info.is_empty() =>
                {
                    open_fence = None;
                    current_lang.clear();
                    continue;
                }
                Some(_) => {}
            }
        }

        let in_fence = open_fence.is_some();
        let lower_line = trimmed.to_lowercase();

        if in_fence {
            match current_lang.as_str() {
                "mermaid" if !mermaid_recorded && !lower_line.starts_with("%%") => {
                    mermaid_recorded = true;
                    let kind = if lower_line.starts_with("sequencediagram") {
                        Some("sequence")
                    } else if lower_line.starts_with("statediagram") {
                        Some("lifecycle")
                    } else if lower_line.starts_with("erdiagram") {
                        Some("erd")
                    } else if lower_line.starts_with("classdiagram") {
                        Some("class")
                    } else if lower_line.starts_with("flowchart")
                        || lower_line.starts_with("graph")
                    {
                        Some("flow")
                    } else if lower_line.starts_with("timeline") {
                        Some("timeline")
                    } else {
                        None
                    };
                    if let Some(kind) = kind {
                        *scan.mermaid_kinds.entry(kind).or_insert(0) += 1;
                    }
                }
                "sql" => {
                    if lower_line.contains("create table") {
                        scan.create_table += 1;
                    }
                }
                "ts" | "typescript" | "tsx" | "js" | "javascript" => {
                    if lower_line.contains("interface ") {
                        scan.interface_defs += 1;
                    }
                    if lower_line.contains("implements ") || lower_line.contains("extends ") {
                        scan.trait_impls += 1;
                    }
                }
                "rust" => {
                    if lower_line.contains("trait ")
                        || lower_line.contains("impl ")
                        || lower_line.contains("struct ")
                    {
                        scan.trait_impls += 1;
                    }
                }
                _ => {}
            }
        } else if trimmed.starts_with('#') {
            scan.headings_lower.push_str(&lower_line);
            scan.headings_lower.push('\n');
        }

        // 结构统计对围栏内外都生效：ASCII 框图 / 调用链通常写在代码块里
        if raw
            .chars()
            .any(|c| matches!(c, '─' | '┌' | '┐' | '└' | '┘' | '├' | '┤' | '│'))
        {
            scan.box_lines += 1;
        }
        if raw.contains("├──") || raw.contains("└──") || raw.contains("├─") || raw.contains("└─")
        {
            scan.tree_lines += 1;
        }
        let has_arrow = trimmed.contains('→') || trimmed.contains("->");
        if has_arrow {
            scan.arrow_lines += 1;
            if ["invoke", "command", "service", "事件", "emit", "listen"]
                .iter()
                .any(|kw| lower_line.contains(kw))
            {
                scan.chain_lines += 1;
            }
            if lower_line.contains("stage")
                || lower_line.contains("status")
                || lower_line.contains("状态")
            {
                scan.stage_arrow_lines += 1;
            }
            if [
                ".md", ".json", ".svg", ".pptx", "sqlite", "数据库", "文件", "缓存", "素材",
                "产物",
            ]
            .iter()
            .any(|kw| lower_line.contains(kw))
            {
                scan.storage_arrow_lines += 1;
            }
        }
        if is_numbered_step(trimmed) {
            scan.numbered_lines += 1;
        }
        if looks_like_timestamp(trimmed) {
            scan.timestamp_lines += 1;
        }
        if is_table_separator(trimmed) {
            scan.table_sep_lines += 1;
        }
        scan.invoke_calls += lower_line.matches("invoke(").count() as u32;
        if lower_line.contains("#[tauri::command]") {
            scan.command_attrs += 1;
        }
    }

    scan
}

/// 命中关键词：返回 (不同关键词命中数, 命中的关键词列表)
fn matched_cues<'a>(lower: &str, cues: &[&'a str]) -> (u32, Vec<&'a str>) {
    let mut hits = Vec::new();
    for cue in cues {
        if lower.contains(cue) {
            hits.push(*cue);
        }
    }
    (hits.len() as u32, hits)
}

fn summarize_hits(hits: &[&str]) -> String {
    hits.iter().take(4).copied().collect::<Vec<_>>().join("、")
}

fn build_type_accs(scan: &ContentScan) -> Vec<TypeAcc> {
    let lower = scan.lower.as_str();
    let mut accs: Vec<TypeAcc> = Vec::new();

    // ── architecture ──
    let mut arch = TypeAcc::new("architecture");
    let arch_cues = [
        "架构", "分层", "模块", "组件", "子系统", "依赖", "边界", "ipc", "插件", "服务层",
        "命令层", "数据访问", "前端", "后端",
    ];
    let (n, hits) = matched_cues(lower, &arch_cues);
    if n >= 3 {
        arch.add(
            4,
            format!("命中架构关键词 {} 个：{}", n, summarize_hits(&hits)),
        );
    }
    if ["架构", "分层", "模块", "集成", "设计"]
        .iter()
        .any(|kw| scan.headings_lower.contains(kw))
    {
        arch.add(2, "标题含架构 / 分层 / 模块结构");
    }
    if scan.box_lines >= 5 {
        arch.add(3, format!("含 {} 行 ASCII 框线图", scan.box_lines));
    }
    if scan.invoke_calls >= 2 || scan.command_attrs >= 1 {
        arch.add(2, "代码块含 Tauri Command / invoke 结构");
    }
    if scan.mermaid_kinds.get("flow").copied().unwrap_or(0) > 0 {
        arch.add(2, "含 mermaid flowchart / graph 代码块");
    }
    accs.push(arch);

    // ── workflow ──
    let mut workflow = TypeAcc::new("workflow");
    let (n, hits) = matched_cues(lower, &["流程", "步骤", "阶段", "工作流", "runbook", "审批"]);
    if n >= 2 {
        workflow.add(3, format!("命中流程关键词：{}", summarize_hits(&hits)));
    }
    if scan.numbered_lines >= 4 {
        workflow.add(3, format!("含 {} 行编号步骤", scan.numbered_lines));
    }
    if scan.arrow_lines >= 3 {
        workflow.add(2, format!("含 {} 行箭头链路", scan.arrow_lines));
    }
    if scan.mermaid_kinds.get("flow").copied().unwrap_or(0) > 0 {
        workflow.add(3, "含 mermaid flowchart 代码块");
    }
    accs.push(workflow);

    // ── sequence ──
    let mut sequence = TypeAcc::new("sequence");
    let (n, hits) = matched_cues(lower, &["时序", "调用链", "请求链路", "响应", "回执"]);
    if n >= 1 && hits.iter().any(|h| matches!(*h, "时序" | "调用链" | "请求链路")) {
        sequence.add(4, format!("命中时序关键词：{}", summarize_hits(&hits)));
    }
    if scan.chain_lines >= 3 {
        sequence.add(
            4,
            format!("含 {} 行 invoke / Command / Service 调用链", scan.chain_lines),
        );
    }
    if scan.mermaid_kinds.get("sequence").copied().unwrap_or(0) > 0 {
        sequence.add(5, "含 mermaid sequenceDiagram 代码块");
    }
    accs.push(sequence);

    // ── lifecycle ──
    let mut lifecycle = TypeAcc::new("lifecycle");
    let (n, hits) = matched_cues(
        lower,
        &["状态机", "终态", "重试", "取消", "超时", "生命周期", "stage", "status"],
    );
    if n >= 2 {
        lifecycle.add(4, format!("命中状态 / 生命周期关键词：{}", summarize_hits(&hits)));
    }
    if scan.stage_arrow_lines >= 1 {
        lifecycle.add(3, "含 stage / status 状态流转链路");
    }
    if scan.mermaid_kinds.get("lifecycle").copied().unwrap_or(0) > 0 {
        lifecycle.add(5, "含 mermaid stateDiagram 代码块");
    }
    accs.push(lifecycle);

    // ── erd ──
    let mut erd = TypeAcc::new("erd");
    if scan.create_table >= 1 {
        erd.add(4, format!("含 {} 处 CREATE TABLE 语句", scan.create_table));
    }
    let (n, hits) = matched_cues(
        lower,
        &["表结构", "主键", "外键", "字段", "索引", "数据库表", "er 关系", "er图", "表设计"],
    );
    if n >= 2 {
        erd.add(3, format!("命中表结构关键词：{}", summarize_hits(&hits)));
    }
    if scan.table_sep_lines >= 1 && hits.iter().any(|h| *h == "字段") {
        erd.add(2, "含 Markdown 字段表");
    }
    if scan.mermaid_kinds.get("erd").copied().unwrap_or(0) > 0 {
        erd.add(5, "含 mermaid erDiagram 代码块");
    }
    accs.push(erd);

    // ── dataflow ──
    let mut dataflow = TypeAcc::new("dataflow");
    let (n, hits) = matched_cues(
        lower,
        &["数据流", "数据流动", "管道", "转换", "写回", "导出", "同步", "血缘", "etl"],
    );
    if n >= 2 {
        dataflow.add(3, format!("命中数据流关键词：{}", summarize_hits(&hits)));
    }
    if scan.storage_arrow_lines >= 3 {
        dataflow.add(
            4,
            format!("含 {} 行数据 / 文件流转链路", scan.storage_arrow_lines),
        );
    }
    accs.push(dataflow);

    // ── tree ──
    let mut tree = TypeAcc::new("tree");
    let (n, hits) = matched_cues(
        lower,
        &["目录结构", "层级", "包含关系", "能力拆解", "树形", "父子"],
    );
    if n >= 2 {
        tree.add(4, format!("命中层级关键词：{}", summarize_hits(&hits)));
    }
    if scan.tree_lines >= 3 {
        tree.add(3, format!("含 {} 行树形结构", scan.tree_lines));
    }
    accs.push(tree);

    // ── class ──
    let mut class = TypeAcc::new("class");
    let (n, hits) = matched_cues(
        lower,
        &["接口", "契约", "实现", "继承", "implements", "trait", "interface", "抽象类"],
    );
    if n >= 2 {
        class.add(3, format!("命中接口 / 实现关键词：{}", summarize_hits(&hits)));
    }
    if scan.interface_defs + scan.trait_impls >= 2 {
        class.add(3, "代码块含 interface / trait / impl 定义");
    }
    if scan.mermaid_kinds.get("class").copied().unwrap_or(0) > 0 {
        class.add(5, "含 mermaid classDiagram 代码块");
    }
    accs.push(class);

    // ── timeline ──（需真实时间戳，避免示意数据）
    let mut timeline = TypeAcc::new("timeline");
    let (n, hits) = matched_cues(lower, &["时间线", "时间轴", "复盘", "发布历史", "故障"]);
    if n >= 1 {
        timeline.add(2, format!("命中时间线关键词：{}", summarize_hits(&hits)));
    }
    if scan.timestamp_lines >= 5 {
        timeline.add(3, format!("含 {} 行带日期的事件记录", scan.timestamp_lines));
    }
    accs.push(timeline);

    // ── waterfall ──（需真实耗时数值）
    let mut waterfall = TypeAcc::new("waterfall");
    let (n, hits) = matched_cues(lower, &["耗时", "延迟", "span", "性能剖析"]);
    if n >= 1 {
        waterfall.add(2, format!("命中耗时关键词：{}", summarize_hits(&hits)));
    }
    let duration_ms = count_duration_hits(lower);
    let duration_cn = lower.contains("毫秒")
        && lower.chars().any(|c| c.is_ascii_digit());
    if duration_ms >= 2 || duration_cn {
        waterfall.add(3, "含耗时数值（ms / 毫秒）");
    }
    accs.push(waterfall);

    accs
}

/// 纯规则分析：扫描正文并给出适用等级、建议图型与理由
pub fn analyze_content(content: &str, note_type: &str, is_encrypted: bool) -> ArchifyRulesResult {
    let scan = scan_content(content);
    let has_archify = scan.archify_blocks > 0;

    if note_type == "whiteboard" {
        return ArchifyRulesResult {
            has_archify,
            archify_block_count: scan.archify_blocks,
            suitability: SUITABILITY_NOT_APPLICABLE,
            score: 0,
            suggested_types: Vec::new(),
            reasons: vec!["白板文档（Excalidraw 场景）不适用 Markdown 框图分析".into()],
        };
    }
    if is_encrypted {
        return ArchifyRulesResult {
            has_archify,
            archify_block_count: scan.archify_blocks,
            suitability: SUITABILITY_NOT_APPLICABLE,
            score: 0,
            suggested_types: Vec::new(),
            reasons: vec!["加密文档不参与分析".into()],
        };
    }

    // 过短正文：除非已包含 archify 图，否则不推荐
    if scan.char_count < MIN_CONTENT_CHARS {
        let mut reasons = vec![format!("正文过短（{} 字）", scan.char_count)];
        if has_archify {
            reasons.insert(0, format!("已包含 {} 个 archify 代码块", scan.archify_blocks));
        }
        return ArchifyRulesResult {
            has_archify,
            archify_block_count: scan.archify_blocks,
            suitability: if has_archify {
                SUITABILITY_MAYBE
            } else {
                SUITABILITY_NOT_SUITABLE
            },
            score: if has_archify { 40 } else { 0 },
            suggested_types: Vec::new(),
            reasons,
        };
    }

    let mut accs = build_type_accs(&scan);
    accs.sort_by(|a, b| b.raw.cmp(&a.raw).then(a.kind.cmp(b.kind)));
    let best_raw = accs.first().map(|a| a.raw).unwrap_or(0);
    let best_categories = accs.first().map(|a| a.categories).unwrap_or(0);

    let suggested_types: Vec<ArchifyTypeSuggestion> = accs
        .iter()
        .filter(|a| a.raw > 0)
        .take(3)
        .map(|a| ArchifyTypeSuggestion {
            diagram_type: a.kind.to_string(),
            score: (a.raw * 10).min(100),
        })
        .collect();

    let mut suitability = if best_raw >= 7 && best_categories >= 2 {
        SUITABILITY_RECOMMENDED
    } else if best_raw >= 4 {
        SUITABILITY_MAYBE
    } else {
        SUITABILITY_NOT_SUITABLE
    };
    let mut score = (best_raw * 10).min(100);
    if has_archify && suitability == SUITABILITY_NOT_SUITABLE {
        suitability = SUITABILITY_MAYBE;
        score = score.max(40);
    }

    let mut reasons: Vec<String> = Vec::new();
    if has_archify {
        reasons.push(format!("已包含 {} 个 archify 代码块", scan.archify_blocks));
    }
    for acc in accs.iter().filter(|a| a.raw > 0).take(3) {
        reasons.extend(acc.facts.iter().cloned());
    }
    if reasons.is_empty() && !has_archify {
        reasons.push("未命中足够的图表结构信号".into());
    }
    reasons.truncate(6);

    ArchifyRulesResult {
        has_archify,
        archify_block_count: scan.archify_blocks,
        suitability,
        score,
        suggested_types,
        reasons,
    }
}

fn row_to_status(row: &ArchifyAnalysisRow, is_stale: bool) -> ArchifyAnalysisStatus {
    let suggested_types: Vec<ArchifyTypeSuggestion> =
        serde_json::from_str(&row.suggested_types).unwrap_or_default();
    let reasons: Vec<String> = serde_json::from_str(&row.reasons).unwrap_or_default();
    ArchifyAnalysisStatus {
        note_id: row.note_id,
        has_archify: row.has_archify,
        archify_block_count: row.archify_block_count.max(0) as u32,
        suitability: row.suitability.clone(),
        score: row.score.max(0) as u32,
        suggested_types,
        reasons,
        is_stale,
        engine_version: row.engine_version.clone(),
        analyzed_at: row.analyzed_at.clone(),
    }
}

fn emit_progress(
    app: Option<&AppHandle>,
    total: usize,
    done: usize,
    note_id: i64,
    note_title: &str,
) {
    if total < PROGRESS_EVERY {
        return;
    }
    if let Some(app) = app {
        let _ = app.emit(
            PROGRESS_EVENT,
            ArchifyAnalysisProgress {
                total,
                done,
                note_id,
                note_title: note_title.to_string(),
            },
        );
    }
}

/// 批量分析文档并持久化（命中 content_hash + engine_version 缓存时复用）
pub fn analyze_notes(
    db: &Database,
    note_ids: &[i64],
    app: Option<&AppHandle>,
) -> Result<Vec<ArchifyAnalysisStatus>, AppError> {
    let mut ids: Vec<i64> = Vec::new();
    let mut seen: HashSet<i64> = HashSet::new();
    for id in note_ids {
        if seen.insert(*id) {
            ids.push(*id);
        }
    }
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let sources = db.list_archify_note_sources(&ids)?;
    let source_map: HashMap<i64, ArchifyNoteSource> =
        sources.into_iter().map(|s| (s.id, s)).collect();

    let existing_rows = db.get_archify_analysis_rows(&ids)?;
    let mut existing_map: HashMap<i64, ArchifyAnalysisRow> =
        existing_rows.into_iter().map(|r| (r.note_id, r)).collect();

    let total = ids.len();
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let mut statuses: Vec<ArchifyAnalysisStatus> = Vec::new();
    let mut pending_rows: Vec<ArchifyAnalysisRow> = Vec::new();

    for (idx, note_id) in ids.iter().enumerate() {
        let Some(source) = source_map.get(note_id) else {
            continue;
        };
        let content_hash = sha256_hex(&source.content);

        if let Some(row) = existing_map.get(note_id) {
            if row.content_hash == content_hash && row.engine_version == ENGINE_VERSION {
                statuses.push(row_to_status(row, false));
                emit_progress(app, total, idx + 1, *note_id, &source.title);
                continue;
            }
        }

        let rules = analyze_content(&source.content, &source.note_type, source.is_encrypted);
        let row = ArchifyAnalysisRow {
            note_id: *note_id,
            content_hash,
            engine_version: ENGINE_VERSION.to_string(),
            has_archify: rules.has_archify,
            archify_block_count: rules.archify_block_count as i64,
            suitability: rules.suitability.to_string(),
            score: rules.score as i64,
            suggested_types: serde_json::to_string(&rules.suggested_types)
                .map_err(|e| AppError::Custom(e.to_string()))?,
            reasons: serde_json::to_string(&rules.reasons)
                .map_err(|e| AppError::Custom(e.to_string()))?,
            analyzed_at: now.clone(),
        };
        statuses.push(row_to_status(&row, false));
        pending_rows.push(row);
        emit_progress(app, total, idx + 1, *note_id, &source.title);
    }

    if !pending_rows.is_empty() {
        db.upsert_archify_analysis_rows(&pending_rows)?;
    }
    // 分析后原有 map 不再使用，显式丢弃避免误用
    existing_map.clear();

    Ok(statuses)
}

/// 读取持久化分析状态并计算过期标记（未分析过的文档不返回）
pub fn get_statuses(
    db: &Database,
    note_ids: &[i64],
) -> Result<Vec<ArchifyAnalysisStatus>, AppError> {
    let mut ids: Vec<i64> = Vec::new();
    let mut seen: HashSet<i64> = HashSet::new();
    for id in note_ids {
        if seen.insert(*id) {
            ids.push(*id);
        }
    }
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let rows = db.get_archify_analysis_rows(&ids)?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let sources = db.list_archify_note_sources(&ids)?;
    let hash_map: HashMap<i64, String> = sources
        .into_iter()
        .map(|s| (s.id, sha256_hex(&s.content)))
        .collect();
    let row_map: HashMap<i64, ArchifyAnalysisRow> =
        rows.into_iter().map(|r| (r.note_id, r)).collect();

    let mut out = Vec::new();
    for id in ids {
        let Some(row) = row_map.get(&id) else {
            continue;
        };
        let is_stale = match hash_map.get(&id) {
            Some(hash) => *hash != row.content_hash || row.engine_version != ENGINE_VERSION,
            None => true,
        };
        out.push(row_to_status(row, is_stale));
    }
    Ok(out)
}

/// AI 生成框图时发送给模型的文档正文上限（字符）
const MAX_GENERATE_DOC_CHARS: usize = 8_000;
/// AI 生成框图的最大输出 token（给推理型模型留出思考余量，避免 JSON 被截断）
const GENERATE_MAX_TOKENS: u32 = 4096;

fn take_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

fn sanitize_id(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if ch == '_' || ch == '-' || ch.is_whitespace() {
            if !out.ends_with('-') && !out.is_empty() {
                out.push('-');
            }
        }
    }
    out.trim_matches('-').to_string()
}

fn diagram_type_focus(diagram_type: &str) -> &'static str {
    match diagram_type {
        "workflow" => "流程（步骤顺序、分支与判断条件，连线标注动作或条件）",
        "lifecycle" => "状态机（状态、迁移事件、终态与失败/重试路径）",
        "sequence" => "调用时序（参与者与调用/返回链路，连线标注请求或事件）",
        "erd" => "表/实体及字段关系（字段信息放 sublabel）",
        "dataflow" => "数据流转与转换（输入 → 处理 → 存储/输出）",
        "tree" => "层级拆解（父级包含子级）",
        "class" => "接口/类型及其依赖、实现关系",
        "timeline" => "时间线事件顺序",
        _ => "系统架构（组件、分层与依赖）",
    }
}

fn build_generate_prompt(title: &str, content: &str, diagram_type: &str) -> String {
    format!(
        r#"你是 Archify 框图生成器。请依据给定文档内容，输出一幅 Archify architecture 框图。

只输出 JSON，不要代码块标记或解释。JSON 必须严格遵守以下结构：
{{
  "schema_version": 1,
  "diagram_type": "architecture",
  "meta": {{ "title": "简短标题", "locale": "zh-CN", "quality_profile": "showcase" }},
  "layout": {{ "mode": "auto" }},
  "components": [
    {{ "id": "c1", "type": "frontend|backend|database|cloud|security|messagebus|external", "label": "节点名", "sublabel": "可选短说明", "tag": "可选小标签" }}
  ],
  "boundaries": [
    {{ "kind": "region", "label": "分组名", "wraps": ["c1", "c2"] }}
  ],
  "connections": [
    {{ "id": "e1", "from": "c1", "to": "c2", "label": "关系/条件（可空）", "variant": "default|emphasis|security|dashed" }}
  ],
  "cards": [
    {{ "dot": "cyan", "title": "说明", "items": ["要点1"] }}
  ]
}}

本次侧重图型：{focus}
规则：
- 只允许 diagram_type 为 "architecture"（不要把图型写成其他值），用上述结构表达该图型的关系；
- 重要：不要输出思考过程、分析、解释或 Markdown 代码块；输出必须以 {{ 开头、以 }} 结尾，且是合法 JSON；
- components 取 8~14 个关键节点；label 简洁（中文 ≤10 字 / 英文 ≤16 字符），sublabel ≤12 字；
- id 只用小写字母、数字、连字符（如 c1、c2）；connections 的 from/to 与 boundaries 的 wraps 必须引用已存在的 id；
- boundaries 互不重叠，每个 boundary 的 wraps 至少 2 个组件；
- connections 端点不能相同，数量不超过组件的 1.5 倍，label ≤12 字；
- type 语义选择：界面/前端→frontend，服务/逻辑/步骤→backend，存储/数据→database，外部系统/用户→external，安全/审批→security，消息/队列/异步→messagebus；
- 流程/状态类文档：把步骤或状态作为 components 按顺序连接，connections 的 label 写动作/条件，可用 boundaries 按阶段分组；
- 只依据文档内容，不编造原文没有的信息；信息不足可减少节点；
- cards 可选 1 张，items 1~2 条，总结关键约束或阅读提示；不需要时省略该字段。

文档标题：{title}

文档正文：
{content}"#,
        focus = diagram_type_focus(diagram_type),
        title = title,
        content = content,
    )
}

fn raw_preview(raw: &str) -> String {
    let cleaned: String = raw.trim().chars().take(120).collect();
    cleaned.replace(['\n', '\r'], " ")
}

/// 宽松剥离代码块围栏 + BOM：模型可能先输出一段说明再给 ```json 代码块
fn strip_code_fences_loose(raw: &str) -> String {
    let mut text = raw.trim().trim_start_matches('\u{feff}');
    if let Some(start) = text.find("```") {
        let after = &text[start + 3..];
        if let Some(nl) = after.find('\n') {
            let inner = &after[nl + 1..];
            if let Some(end) = inner.rfind("```") {
                text = inner[..end].trim();
            }
        }
    }
    text.to_string()
}

/// 去掉 JSON 对象/数组末尾的多余逗号（模型常见小毛病），不改动字符串内部内容
fn remove_trailing_commas(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut in_string = false;
    let mut escaped = false;
    for (i, ch) in chars.iter().copied().enumerate() {
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        if ch == '"' {
            in_string = true;
            out.push(ch);
            continue;
        }
        if ch == ',' {
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j < chars.len() && (chars[j] == '}' || chars[j] == ']') {
                continue;
            }
        }
        out.push(ch);
    }
    out
}

/// 规范化模型返回的 JSON，使其满足 vendored architecture 渲染器的基本约束
pub fn normalize_generated_ir(
    raw: &str,
    note_title: &str,
    _requested_type: &str,
) -> Result<Value, AppError> {
    let body = strip_code_fences_loose(raw);
    // 兼容部分模型误用全角大括号的情况
    let normalized = body.replace('｛', "{").replace('｝', "}");
    let start = normalized.find('{').ok_or_else(|| {
        AppError::Custom(format!(
            "模型输出不是有效 JSON（缺少对象起点）；模型返回：{}",
            raw_preview(raw)
        ))
    })?;
    let end = normalized
        .rfind('}')
        .filter(|end| *end > start)
        .ok_or_else(|| {
            AppError::Custom(format!(
                "模型输出不是有效 JSON（缺少对象结尾）；模型返回：{}",
                raw_preview(raw)
            ))
        })?;
    let json_text = &normalized[start..=end];
    let mut root: Value = match serde_json::from_str(json_text) {
        Ok(v) => v,
        Err(first_err) => {
            let repaired = remove_trailing_commas(json_text);
            serde_json::from_str(&repaired).map_err(|_| {
                AppError::Custom(format!(
                    "模型输出 JSON 解析失败：{}；模型返回：{}",
                    first_err,
                    raw_preview(raw)
                ))
            })?
        }
    };
    let obj = root
        .as_object_mut()
        .ok_or_else(|| AppError::Custom("模型输出顶层必须是 JSON 对象".into()))?;

    obj.insert("schema_version".into(), json!(1));
    obj.insert("diagram_type".into(), json!("architecture"));
    obj.insert("layout".into(), json!({ "mode": "auto" }));

    // meta：补齐渲染器必需字段（output 等）
    let meta_out = match obj.get("meta").and_then(|v| v.as_object()) {
        Some(meta) => {
            let mut out = meta.clone();
            let has_title = out
                .get("title")
                .and_then(|v| v.as_str())
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            if !has_title {
                out.insert("title".into(), json!(note_title));
            }
            out.insert("output".into(), json!("inline.html"));
            out.insert("locale".into(), json!("zh-CN"));
            out.insert("quality_profile".into(), json!("showcase"));
            out.insert("visual_preset".into(), json!("classic"));
            out
        }
        None => json!({
            "title": note_title,
            "output": "inline.html",
            "locale": "zh-CN",
            "quality_profile": "showcase",
            "visual_preset": "classic",
        })
        .as_object()
        .cloned()
        .unwrap_or_default(),
    };
    obj.insert("meta".into(), Value::Object(meta_out));

    // components
    const ALLOWED_TYPES: [&str; 7] = [
        "frontend",
        "backend",
        "database",
        "cloud",
        "security",
        "messagebus",
        "external",
    ];
    let raw_components = obj
        .get("components")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut used_ids: HashSet<String> = HashSet::new();
    let mut id_map: HashMap<String, String> = HashMap::new();
    let mut components_out: Vec<Value> = Vec::new();
    for (idx, comp) in raw_components.iter().take(24).enumerate() {
        let Some(cobj) = comp.as_object() else {
            continue;
        };
        let raw_id = cobj
            .get("id")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("c{}", idx + 1));
        let base_id = {
            let s = sanitize_id(&raw_id);
            if s.is_empty() {
                format!("c{}", idx + 1)
            } else {
                s
            }
        };
        let mut id = base_id.clone();
        let mut suffix = 2;
        while used_ids.contains(&id) {
            id = format!("{}-{}", base_id, suffix);
            suffix += 1;
        }
        used_ids.insert(id.clone());
        // 重复 id 时保留首次出现的映射，避免后续边界/连线引用被改指向重命名后的节点
        id_map.entry(raw_id).or_insert_with(|| id.clone());

        let label = cobj
            .get("label")
            .and_then(|v| v.as_str())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(|s| take_chars(s, 40))
            .unwrap_or_else(|| "节点".to_string());
        let ctype = cobj
            .get("type")
            .and_then(|v| v.as_str())
            .filter(|t| ALLOWED_TYPES.contains(t))
            .unwrap_or("backend");
        let mut out = Map::new();
        out.insert("id".into(), json!(id));
        out.insert("type".into(), json!(ctype));
        out.insert("label".into(), json!(label));
        if let Some(s) = cobj
            .get("sublabel")
            .and_then(|v| v.as_str())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            out.insert("sublabel".into(), json!(take_chars(s, 40)));
        }
        if let Some(s) = cobj
            .get("tag")
            .and_then(|v| v.as_str())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            out.insert("tag".into(), json!(take_chars(s, 24)));
        }
        if cobj.get("emphasis").and_then(|v| v.as_bool()).unwrap_or(false) {
            out.insert("emphasis".into(), json!(true));
        }
        components_out.push(Value::Object(out));
    }
    if components_out.is_empty() {
        return Err(AppError::Custom(
            "模型未生成有效的框图组件（components 为空），请重试".into(),
        ));
    }
    obj.insert("components".into(), Value::Array(components_out));

    // boundaries：映射 id、互不重叠、至少 2 个成员
    let mut assigned: HashSet<String> = HashSet::new();
    let mut boundaries_out: Vec<Value> = Vec::new();
    if let Some(raw_boundaries) = obj.get("boundaries").and_then(|v| v.as_array()).cloned() {
        for boundary in raw_boundaries.iter().take(8) {
            let Some(bobj) = boundary.as_object() else {
                continue;
            };
            let mut wraps_out: Vec<String> = Vec::new();
            if let Some(wraps) = bobj.get("wraps").and_then(|v| v.as_array()) {
                for wrap in wraps {
                    let Some(raw_id) = wrap.as_str() else {
                        continue;
                    };
                    let Some(id) = id_map.get(raw_id.trim()).cloned() else {
                        continue;
                    };
                    if !assigned.contains(&id) && !wraps_out.contains(&id) {
                        wraps_out.push(id);
                    }
                }
            }
            if wraps_out.len() < 2 {
                continue;
            }
            for id in &wraps_out {
                assigned.insert(id.clone());
            }
            let label = bobj
                .get("label")
                .and_then(|v| v.as_str())
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(|s| take_chars(s, 30))
                .unwrap_or_else(|| "分组".to_string());
            let kind = if bobj.get("kind").and_then(|v| v.as_str()) == Some("security-group") {
                "security-group"
            } else {
                "region"
            };
            boundaries_out.push(json!({ "kind": kind, "label": label, "wraps": wraps_out }));
        }
    }
    if boundaries_out.is_empty() {
        obj.remove("boundaries");
    } else {
        obj.insert("boundaries".into(), Value::Array(boundaries_out));
    }

    // connections：端点必须存在且不同
    let mut connections_out: Vec<Value> = Vec::new();
    if let Some(raw_connections) = obj.get("connections").and_then(|v| v.as_array()).cloned() {
        for (idx, conn) in raw_connections.iter().take(60).enumerate() {
            let Some(cobj) = conn.as_object() else {
                continue;
            };
            let Some(from) = cobj
                .get("from")
                .and_then(|v| v.as_str())
                .and_then(|s| id_map.get(s.trim()))
                .cloned()
            else {
                continue;
            };
            let Some(to) = cobj
                .get("to")
                .and_then(|v| v.as_str())
                .and_then(|s| id_map.get(s.trim()))
                .cloned()
            else {
                continue;
            };
            if from == to {
                continue;
            }
            let conn_id = cobj
                .get("id")
                .and_then(|v| v.as_str())
                .map(sanitize_id)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("e{}", idx + 1));
            let mut out = Map::new();
            out.insert("id".into(), json!(conn_id));
            out.insert("from".into(), json!(from));
            out.insert("to".into(), json!(to));
            if let Some(label) = cobj
                .get("label")
                .and_then(|v| v.as_str())
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            {
                out.insert("label".into(), json!(take_chars(label, 30)));
            }
            let variant = cobj
                .get("variant")
                .and_then(|v| v.as_str())
                .filter(|v| matches!(*v, "default" | "emphasis" | "security" | "dashed"))
                .unwrap_or("default");
            out.insert("variant".into(), json!(variant));
            connections_out.push(Value::Object(out));
        }
    }
    if connections_out.is_empty() {
        obj.remove("connections");
    } else {
        obj.insert("connections".into(), Value::Array(connections_out));
    }

    // cards：只保留结构完整的，最多 2 张
    let mut cards_out: Vec<Value> = Vec::new();
    if let Some(raw_cards) = obj.get("cards").and_then(|v| v.as_array()).cloned() {
        for card in raw_cards.iter().take(2) {
            let Some(card_obj) = card.as_object() else {
                continue;
            };
            let title = card_obj
                .get("title")
                .and_then(|v| v.as_str())
                .map(|s| s.trim())
                .filter(|s| !s.is_empty());
            let items: Vec<String> = card_obj
                .get("items")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str())
                        .map(|s| take_chars(s.trim(), 80))
                        .filter(|s| !s.is_empty())
                        .take(4)
                        .collect()
                })
                .unwrap_or_default();
            if let (Some(title), false) = (title, items.is_empty()) {
                let mut out = Map::new();
                if let Some(dot) = card_obj
                    .get("dot")
                    .and_then(|v| v.as_str())
                    .filter(|d| !d.is_empty())
                {
                    out.insert("dot".into(), json!(take_chars(dot, 16)));
                }
                out.insert("title".into(), json!(take_chars(title, 30)));
                out.insert("items".into(), json!(items));
                cards_out.push(Value::Object(out));
            }
        }
    }
    if cards_out.is_empty() {
        obj.remove("cards");
    } else {
        obj.insert("cards".into(), Value::Array(cards_out));
    }

    Ok(root)
}

/// 调用默认 AI 模型为文档生成 Archify 框图（architecture IR）
pub async fn generate_diagram(
    db: &Database,
    note_id: i64,
    diagram_type: Option<String>,
) -> Result<ArchifyGeneratedDiagram, AppError> {
    let note = db
        .get_note(note_id)?
        .ok_or_else(|| AppError::NotFound("文档不存在".into()))?;
    if note.note_type == "whiteboard" {
        return Err(AppError::Custom("白板文档不支持生成 Markdown 框图".into()));
    }
    if note.is_encrypted {
        return Err(AppError::Custom("加密文档不支持生成框图".into()));
    }
    // 统一文本读取：外部文档从磁盘/转换产物读正文
    let content = crate::services::doc_text::DocTextService::full_text_anywhere(db, note_id)
        .unwrap_or_else(|_| note.content.clone());
    if content.trim().is_empty() {
        return Err(AppError::Custom("文档内容为空，无法生成框图".into()));
    }

    let rules = analyze_content(&content, &note.note_type, note.is_encrypted);
    let chosen = diagram_type
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| rules.suggested_types.first().map(|t| t.diagram_type.clone()))
        .unwrap_or_else(|| "architecture".to_string());

    // 生成 + 一次重试：首次输出不可用（无 JSON / 解析失败 / 空组件）时缩短正文再试
    let mut last_err: Option<AppError> = None;
    for attempt in 0..2 {
        let max_chars = if attempt == 0 {
            MAX_GENERATE_DOC_CHARS
        } else {
            4_000
        };
        let content_for_prompt = truncate_to_char_boundary(&content, max_chars);
        let mut prompt = build_generate_prompt(&note.title, content_for_prompt, &chosen);
        if attempt > 0 {
            prompt.push_str(
                "\n\n【重试要求】上一次输出不是有效的 JSON 对象。本次必须且只能输出一个 JSON 对象：第一个非空字符是 {，最后一个是 }；不要输出思考过程、分析、解释或 Markdown 代码块。",
            );
        }
        let raw = match AiService::complete_once_json(db, &prompt, None, GENERATE_MAX_TOKENS).await
        {
            Ok(raw) => raw,
            Err(e) => {
                let err = AppError::Custom(format!("AI 生成失败：{}", e));
                last_err = Some(err);
                continue;
            }
        };
        match normalize_generated_ir(&raw, &note.title, &chosen) {
            Ok(ir) => {
                let archify_json = serde_json::to_string_pretty(&ir)
                    .map_err(|e| AppError::Custom(format!("序列化框图 JSON 失败：{}", e)))?;
                let title = ir
                    .get("meta")
                    .and_then(|m| m.get("title"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| note.title.clone());
                return Ok(ArchifyGeneratedDiagram {
                    note_id,
                    diagram_type: chosen,
                    title,
                    archify_json,
                });
            }
            Err(err) => {
                log::warn!(
                    "archify 框图生成输出无效（第 {} 次尝试）：{}；raw={}",
                    attempt + 1,
                    err,
                    take_chars(&raw, 800)
                );
                last_err = Some(err);
            }
        }
    }

    Err(last_err.unwrap_or_else(|| AppError::Custom("AI 生成失败：没有返回内容".into())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::NoteInput;

    const ARCH_DOC: &str = r#"# 系统架构设计

## 分层架构

```
┌────────────────────────────┐
│ 前端 React                 │
├────────────────────────────┤
│ commands 命令层            │
├────────────────────────────┤
│ services 服务层            │
├────────────────────────────┤
│ database 数据访问层        │
└────────────────────────────┘
```

模块依赖说明：commands 层依赖 services 与 database 模块，前端通过 IPC 调用后端服务。
后端命令层提供 invoke 接口，各模块保持边界清晰，便于独立测试与演进。

```rust
#[tauri::command]
fn list_items() -> Result<(), String> {
    invoke("list_items");
    Ok(())
}
```
"#;

    const SEQUENCE_DOC: &str = r#"# 请求时序说明

用户点击保存后，前端调用 invoke("save_note")，命令层转给 Service，Service 写入数据库并返回结果。
整体调用链如下，便于排查请求链路问题。

```mermaid
sequenceDiagram
  participant U as 用户
  participant FE as 前端
  participant CMD as Command
  participant DB as 数据库
  U->>FE: 点击保存
  FE->>CMD: invoke("update_note")
  CMD->>DB: 写入正文
  DB-->>FE: 返回结果
```

异常时同样沿该链路回传错误信息，前端据此提示用户重试或检查网络状态。
"#;

    const ERD_DOC: &str = r#"# 数据库表结构设计

主键与外键约定：notes 表通过 folder_id 外键关联 folders 表，note_tags 为多对多关联表。
表结构中每个字段都需要明确类型与默认值，并为高频查询字段建立索引。

```sql
CREATE TABLE notes (
  id INTEGER PRIMARY KEY,
  title TEXT NOT NULL,
  folder_id INTEGER REFERENCES folders(id)
);
```

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| id | INTEGER | 主键 |
| title | TEXT | 标题 |
| folder_id | INTEGER | 所属文件夹外键 |
"#;

    const LIFECYCLE_DOC: &str = r#"# PPT 生成阶段状态机

生成流程包含多个阶段，支持取消、超时与失败重试，最终进入终态；下面给出状态流转顺序。

stage: style → outline_ready → rendering_draft → draft_ready → exporting → done
status: ready | running | succeeded | failed | cancelled

每个阶段都有明确的输入与输出，失败时记录错误信息并允许用户重新发起生成任务。
"#;

    const PLAIN_DOC: &str = r#"今天天气很好，早上去公园散步，看到很多人在锻炼身体。中午和朋友一起吃了午饭，
聊了聊最近的读书计划，下午回家整理了书架，把旧杂志捆好准备周末送去回收站。
晚上准备早点休息，明天还要早起赶车去外地开会。"#;

    const ARCHIFY_DOC: &str = r#"# 已有框图的方案说明

这里记录一份已经画好框图的方案，正文用于说明背景与结论，图表内容由下方的 archify 代码块负责呈现。

```archify
{"schema_version":1,"diagram_type":"architecture","components":[]}
```

补充说明：图表后续会随方案演进而更新，正文只保留关键结论与决策背景。
"#;

    #[test]
    fn architecture_doc_is_recommended() {
        let r = analyze_content(ARCH_DOC, "markdown", false);
        assert_eq!(r.suitability, SUITABILITY_RECOMMENDED, "reasons: {:?}", r.reasons);
        assert!(!r.has_archify);
        assert_eq!(r.suggested_types[0].diagram_type, "architecture");
    }

    #[test]
    fn sequence_doc_is_recommended() {
        let r = analyze_content(SEQUENCE_DOC, "markdown", false);
        assert_eq!(r.suitability, SUITABILITY_RECOMMENDED, "reasons: {:?}", r.reasons);
        assert_eq!(r.suggested_types[0].diagram_type, "sequence");
    }

    #[test]
    fn erd_doc_is_recommended() {
        let r = analyze_content(ERD_DOC, "markdown", false);
        assert_eq!(r.suitability, SUITABILITY_RECOMMENDED, "reasons: {:?}", r.reasons);
        assert_eq!(r.suggested_types[0].diagram_type, "erd");
    }

    #[test]
    fn lifecycle_doc_is_recommended() {
        let r = analyze_content(LIFECYCLE_DOC, "markdown", false);
        assert_eq!(r.suitability, SUITABILITY_RECOMMENDED, "reasons: {:?}", r.reasons);
        assert_eq!(r.suggested_types[0].diagram_type, "lifecycle");
    }

    #[test]
    fn plain_doc_is_not_suitable() {
        let r = analyze_content(PLAIN_DOC, "markdown", false);
        assert_eq!(r.suitability, SUITABILITY_NOT_SUITABLE);
        assert!(r.suggested_types.is_empty());
    }

    #[test]
    fn detects_archify_blocks_and_marks_maybe() {
        let r = analyze_content(ARCHIFY_DOC, "markdown", false);
        assert!(r.has_archify);
        assert_eq!(r.archify_block_count, 1);
        assert_eq!(r.suitability, SUITABILITY_MAYBE);
        assert!(r.reasons.iter().any(|s| s.contains("archify 代码块")));
    }

    #[test]
    fn counts_multiple_archify_blocks() {
        let content = format!(
            "{}\n\n```archify\n{{}}\n```\n\n```archify\n{{}}\n```",
            ARCHIFY_DOC
        );
        let r = analyze_content(&content, "markdown", false);
        assert_eq!(r.archify_block_count, 3);
    }

    #[test]
    fn whiteboard_and_encrypted_are_not_applicable() {
        let w = analyze_content(ARCH_DOC, "whiteboard", false);
        assert_eq!(w.suitability, SUITABILITY_NOT_APPLICABLE);
        assert!(w.suggested_types.is_empty());
        let e = analyze_content(ARCH_DOC, "markdown", true);
        assert_eq!(e.suitability, SUITABILITY_NOT_APPLICABLE);
        assert!(e.suggested_types.is_empty());
    }

    #[test]
    fn short_plain_doc_is_not_suitable() {
        let r = analyze_content("hello", "markdown", false);
        assert_eq!(r.suitability, SUITABILITY_NOT_SUITABLE);
        assert_eq!(r.score, 0);
    }

    #[test]
    fn analyze_notes_persists_and_marks_stale() {
        let db = Database::init(":memory:").unwrap();
        let note = db
            .create_note(&NoteInput {
                title: "架构文档".into(),
                content: ARCH_DOC.into(),
                folder_id: None,
            })
            .unwrap();
        let out = analyze_notes(&db, &[note.id], None).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].suitability, SUITABILITY_RECOMMENDED);
        assert!(!out[0].is_stale);

        // 内容未变：第二次走缓存
        let again = analyze_notes(&db, &[note.id], None).unwrap();
        assert_eq!(again[0].suitability, SUITABILITY_RECOMMENDED);

        let statuses = get_statuses(&db, &[note.id]).unwrap();
        assert_eq!(statuses.len(), 1);
        assert!(!statuses[0].is_stale);

        // 修改正文后应标记过期
        db.update_note(
            note.id,
            &NoteInput {
                title: "架构文档".into(),
                content: format!("{ARCH_DOC}\n\n新增一段普通说明文字。"),
                folder_id: None,
            },
        )
        .unwrap();
        let stale = get_statuses(&db, &[note.id]).unwrap();
        assert!(stale[0].is_stale);

        // 删除文档应级联清理分析行
        db.delete_note(note.id).unwrap();
        let rows = db.get_archify_analysis_rows(&[note.id]).unwrap();
        assert!(rows.is_empty());
    }

    #[test]
    fn normalize_generated_ir_cleans_model_output() {
        let raw = "```\n{\"components\":[{\"id\":\"A 1\",\"type\":\"weird\",\"label\":\"步骤一\"},{\"id\":\"b\",\"type\":\"backend\",\"label\":\"步骤二\"},{\"id\":\"b\",\"type\":\"database\",\"label\":\"步骤三\"}],\"boundaries\":[{\"kind\":\"region\",\"label\":\"组1\",\"wraps\":[\"A 1\",\"b\"]},{\"kind\":\"region\",\"label\":\"重叠组\",\"wraps\":[\"b\"]}],\"connections\":[{\"from\":\"A 1\",\"to\":\"b\",\"label\":\"下一步\"},{\"from\":\"missing\",\"to\":\"b\"},{\"from\":\"b\",\"to\":\"b\"}],\"cards\":[{\"title\":\"说明\",\"items\":[\"要点\"]}]}\n```";
        let ir = normalize_generated_ir(raw, "测试文档", "workflow").unwrap();
        assert_eq!(ir["schema_version"], 1);
        assert_eq!(ir["diagram_type"], "architecture");
        assert_eq!(ir["layout"]["mode"], "auto");
        assert_eq!(ir["meta"]["output"], "inline.html");
        let comps = ir["components"].as_array().unwrap();
        assert_eq!(comps.len(), 3);
        assert_eq!(comps[0]["id"], "a-1");
        assert_eq!(comps[0]["type"], "backend");
        let boundaries = ir["boundaries"].as_array().unwrap();
        assert_eq!(boundaries.len(), 1);
        assert_eq!(boundaries[0]["wraps"], serde_json::json!(["a-1", "b"]));
        let conns = ir["connections"].as_array().unwrap();
        assert_eq!(conns.len(), 1);
        assert_eq!(conns[0]["from"], "a-1");
        assert_eq!(conns[0]["to"], "b");
    }

    #[test]
    fn normalize_generated_ir_rejects_empty_components() {
        let err = normalize_generated_ir("{\"components\":[]}", "t", "workflow").unwrap_err();
        assert!(err.to_string().contains("components"));
    }

    #[test]
    fn normalize_generated_ir_accepts_prose_fence_and_trailing_commas() {
        let raw = "以下是生成的框图：\n```json\n{\"components\":[{\"id\":\"a\",\"type\":\"backend\",\"label\":\"A\",},],}\n```";
        let ir = normalize_generated_ir(raw, "t", "architecture").unwrap();
        assert_eq!(ir["components"].as_array().unwrap().len(), 1);
        assert_eq!(ir["components"][0]["id"], "a");
    }

    #[test]
    fn normalize_generated_ir_reports_preview_when_no_braces() {
        let err = normalize_generated_ir("抱歉，我无法生成这个图。", "t", "workflow").unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("缺少对象起点"));
        assert!(msg.contains("抱歉"));
    }
}
