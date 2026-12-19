//! AI 上下文压缩（Harness compaction 的轻量实现）。
//!
//! 目标：智能模式不再把全部历史与全部工具结果无脑塞进请求。
//! - 历史：按字符预算从最新往回选；被丢弃的旧消息压成一段「较早对话摘要」
//! - 工具结果：优先剪枝较早轮次的结果（保留最近一轮），仍超预算再继续剪
//!
//! 这里刻意不引入额外模型调用：摘要是抽取式的，只保留每条旧消息的首行，
//! 成本可预期、不会在工具循环里再打一次 LLM。

use serde_json::Value;

use crate::models::AiMessage;

/// CJK 约 1.5 字符 / token 的粗略估算，与其他预算代码保持一致
const CHARS_PER_TOKEN_CJK: f64 = 1.5;

/// 历史预算：模型上下文的 25%，下限 4K 字符（与 RAG 路径同口径）
pub fn history_budget_chars(max_context: i64) -> usize {
    ((max_context.max(1) as f64) * CHARS_PER_TOKEN_CJK * 0.25).max(4000.0) as usize
}

/// 结合上次请求的上下文占用（token 估算）收紧历史预算。
///
/// `reported_tokens` 为 None / 0 时回退静态比例；有值时按剩余上下文
/// 的 60% 计算，并保证不低于 4K 字符（避免预算塌到 0 导致无历史）。
pub fn history_budget_chars_with_usage(
    max_context: i64,
    reported_tokens: Option<usize>,
) -> usize {
    let base = history_budget_chars(max_context);
    let Some(used) = reported_tokens.filter(|t| *t > 0) else {
        return base;
    };
    let remaining_tokens = (max_context.max(1) as i64) - used as i64;
    if remaining_tokens <= 0 {
        return 4000;
    }
    let budget = ((remaining_tokens as f64) * CHARS_PER_TOKEN_CJK * 0.6).max(4000.0) as usize;
    budget.min(base.max(4000)).max(4000)
}

/// 工具结果总预算：模型上下文的 45%（单结果另有 15% 上限，这里防多结果叠加）
pub fn tool_result_budget_chars(max_context: i64) -> usize {
    ((max_context.max(1) as f64) * CHARS_PER_TOKEN_CJK * 0.45).max(8000.0) as usize
}

/// 按预算从最新往回选历史；返回选中消息与一段抽取式摘要。
pub fn select_history(history: &[AiMessage], budget_chars: usize) -> (Vec<AiMessage>, Option<String>) {
    if history.is_empty() {
        return (Vec::new(), None);
    }

    let mut start = history.len();
    let mut used = 0usize;
    for i in (0..history.len()).rev() {
        let cost = history[i].content.chars().count() + 32;
        // 至少保留最新一条，避免预算极小时返回空历史
        if start < history.len() && used + cost > budget_chars {
            break;
        }
        used += cost;
        start = i;
    }

    // 不要从 assistant 消息开头（模型协议要求历史以 user 起始更稳）
    let slice_start = history[start..]
        .iter()
        .position(|m| m.role == "user")
        .map(|offset| start + offset)
        .unwrap_or(start);

    let selected = history[slice_start..].to_vec();
    let dropped = &history[..slice_start];
    let summary = if dropped.is_empty() {
        None
    } else {
        Some(summarize_dropped(dropped))
    };
    (selected, summary)
}

/// 手动压缩：把除最近 `keep_last` 条外的历史压成摘要；
/// 返回 `(summary, through_message_id)`，无旧消息时返回 None。
pub fn manual_compact(history: &[AiMessage], keep_last: usize) -> Option<(String, i64)> {
    if history.len() <= keep_last.max(1) {
        return None;
    }
    let cut = history.len() - keep_last.max(1);
    let dropped = &history[..cut];
    let through = dropped.last()?.id;
    if dropped.is_empty() {
        return None;
    }
    let goal = dropped
        .iter()
        .find(|m| m.role == "user")
        .and_then(|m| m.content.lines().find(|l| !l.trim().is_empty()))
        .unwrap_or("")
        .trim()
        .chars()
        .take(160)
        .collect::<String>();
    let last_progress = dropped
        .iter()
        .rev()
        .find(|m| m.role == "assistant")
        .and_then(|m| m.content.lines().find(|l| !l.trim().is_empty()))
        .unwrap_or("")
        .trim()
        .chars()
        .take(160)
        .collect::<String>();
    let header = format!(
        "【会话压缩检查点】\n- 目标：{goal}\n- 最近进展：{last_progress}\n- 已压缩 {} 条消息（截至消息 #{}）\n",
        dropped.len(),
        through
    );
    Some((format!("{header}{}", summarize_dropped(dropped)), through))
}

/// 抽取式摘要：旧消息逐条取首行，总长封顶 2K 字符。
fn summarize_dropped(dropped: &[AiMessage]) -> String {
    const MAX_SUMMARY_CHARS: usize = 2000;
    const PER_MESSAGE_CHARS: usize = 160;

    let mut out = String::from("以下是较早对话的自动摘要（已从上下文移除原文）：\n");
    for msg in dropped {
        let first = msg
            .content
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim();
        if first.is_empty() {
            continue;
        }
        let clipped: String = first.chars().take(PER_MESSAGE_CHARS).collect();
        let ellipsis = if first.chars().count() > PER_MESSAGE_CHARS {
            "…"
        } else {
            ""
        };
        let role = if msg.role == "user" { "用户" } else { "助手" };
        out.push_str(&format!("- {role}：{clipped}{ellipsis}\n"));
        if out.chars().count() >= MAX_SUMMARY_CHARS {
            out.push_str("- （更早内容已省略）\n");
            break;
        }
    }
    out
}

/// 剪枝较早轮次的工具结果，直到总字符数落入预算。
///
/// `keep_last` = 最近一轮的工具消息条数，这些保持完整；更早的按「最旧优先」
/// 替换成占位文本。返回被剪枝的条数。
pub fn prune_tool_messages(messages: &mut [Value], budget_chars: usize, keep_last: usize) -> usize {
    let tool_indices: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter(|(_, m)| m.get("role").and_then(|r| r.as_str()) == Some("tool"))
        .map(|(i, _)| i)
        .collect();
    if tool_indices.is_empty() {
        return 0;
    }

    let mut total: usize = tool_indices
        .iter()
        .filter_map(|&i| messages[i].get("content").and_then(|c| c.as_str()))
        .map(|s| s.chars().count())
        .sum();
    if total <= budget_chars {
        return 0;
    }

    let protected = keep_last.min(tool_indices.len());
    let prunable = &tool_indices[..tool_indices.len() - protected];
    let mut pruned = 0usize;
    for &idx in prunable {
        if total <= budget_chars {
            break;
        }
        let Some(content) = messages[idx].get("content").and_then(|c| c.as_str()) else {
            continue;
        };
        let len = content.chars().count();
        if len == 0 {
            continue;
        }
        let placeholder = format!(
            "（较早的工具结果已折叠以节省上下文，原文约 {len} 字符。如确需原文，请重新调用该工具并缩小查询范围。）"
        );
        messages[idx]["content"] = Value::String(placeholder);
        total = total.saturating_sub(len);
        pruned += 1;
    }
    pruned
}

/// 多工具结果的总量裁剪：超出总预算时按比例截断，保留每条结果的头部。
pub fn trim_results_for_total(results: &mut [String], budget_chars: usize) {
    let total: usize = results.iter().map(|r| r.chars().count()).sum();
    if total <= budget_chars || results.is_empty() {
        return;
    }
    // 平均分配，但至少给每条 500 字符，避免短结果被长结果挤没
    let per = (budget_chars / results.len()).max(500);
    for result in results.iter_mut() {
        let len = result.chars().count();
        if len <= per {
            continue;
        }
        let head: String = result.chars().take(per).collect();
        *result = format!(
            "{head}\n…（已按上下文预算截断，原结果 {len} 字符；可缩小查询范围；若本结果包含 spill_id，可用 read_spill 读取全文）"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(role: &str, content: &str) -> AiMessage {
        AiMessage {
            id: 0,
            conversation_id: 0,
            role: role.into(),
            content: content.into(),
            references: None,
            skill_calls: None,
            turn_meta: None,
            created_at: String::new(),
        }
    }

    #[test]
    fn history_keeps_newest_and_summarizes_dropped() {
        let history = vec![
            msg("user", "旧问题第一行\n第二行"),
            msg("assistant", "旧回答"),
            msg("user", "新问题"),
            msg("assistant", "新回答"),
        ];
        let (selected, summary) = select_history(&history, 20);
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].content, "新回答");
        let summary = summary.expect("应生成摘要");
        assert!(summary.contains("旧问题第一行"));
        assert!(summary.contains("旧回答"));
    }

    #[test]
    fn prune_keeps_last_round_and_folds_old() {
        let mut messages = vec![
            serde_json::json!({"role":"tool","tool_call_id":"a","content":"x".repeat(5000)}),
            serde_json::json!({"role":"tool","tool_call_id":"b","content":"y".repeat(5000)}),
        ];
        let pruned = prune_tool_messages(&mut messages, 6000, 1);
        assert_eq!(pruned, 1);
        let first = messages[0]["content"].as_str().unwrap();
        assert!(first.contains("已折叠"));
        let second = messages[1]["content"].as_str().unwrap();
        assert_eq!(second.len(), 5000);
    }

    #[test]
    fn trim_results_keeps_each_head() {
        let mut results = vec!["a".repeat(10_000), "b".repeat(10_000)];
        trim_results_for_total(&mut results, 4_000);
        for r in &results {
            assert!(r.chars().count() < 5_000);
            assert!(r.contains("已按上下文预算截断"));
        }
    }

    #[test]
    fn budget_shrinks_when_usage_is_high() {
        let base = history_budget_chars(128_000);
        // 用了 120K token，剩余 8K → 预算应显著小于基础预算
        let tight = history_budget_chars_with_usage(128_000, Some(120_000));
        assert!(tight < base);
        assert!(tight >= 4000);
        // 无用量或超限都保持安全下限
        assert_eq!(history_budget_chars_with_usage(128_000, None), base);
        assert_eq!(history_budget_chars_with_usage(128_000, Some(200_000)), 4000);
    }

    #[test]
    fn manual_compact_returns_tail_cut() {
        let history = vec![
            msg("user", "第一条"),
            msg("assistant", "第一条答复"),
            msg("user", "第二条"),
            msg("assistant", "第二条答复"),
        ];
        let (summary, through) = manual_compact(&history, 2).expect("应可压缩");
        assert!(summary.contains("第一条"));
        assert_eq!(through, 0);
        assert!(manual_compact(&history, 10).is_none());
    }
}
