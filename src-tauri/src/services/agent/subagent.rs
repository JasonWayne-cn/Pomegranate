//! 子代理（delegate_task）：把子任务委派给独立的一次性模型调用，
//! 上下文与主对话隔离，只回传摘要与引用到的笔记 ID。
//!
//! 工具白名单：子代理只允许只读检索类能力（`search_notes` / `get_note`），
//! 由本模块在调用模型前预先检索并注入上下文；不允许写工具与外部 MCP。

use serde::Deserialize;

use crate::database::Database;
use crate::error::AppError;
use crate::services::ai::AiService;

/// 允许的只读检索工具名
pub const ALLOWED_SUBAGENT_TOOLS: &[&str] = &["search_notes", "get_note"];

#[derive(Debug, Deserialize)]
struct DelegateArgs {
    task: String,
    #[serde(default)]
    tools: Option<Vec<String>>,
    #[serde(default)]
    max_sources: Option<usize>,
}

/// 子代理最多引用的笔记条数
const MAX_SOURCES_DEFAULT: usize = 3;
const SNIPPET_CHARS: usize = 1800;

/// 执行子代理任务并返回摘要（含引用笔记 ID）
pub async fn run_subagent(
    db: &Database,
    conversation_id: i64,
    args_json: &str,
    result_limit: usize,
) -> Result<String, AppError> {
    let args: DelegateArgs = serde_json::from_str(args_json)
        .map_err(|e| AppError::Custom(format!("delegate_task 参数非法: {e}")))?;
    let task = args.task.trim();
    if task.is_empty() {
        return Err(AppError::InvalidInput("delegate_task.task 不能为空".into()));
    }
    // 工具白名单校验：非白名单工具直接拒绝，避免子代理越权
    if let Some(tools) = &args.tools {
        for t in tools {
            if !ALLOWED_SUBAGENT_TOOLS.contains(&t.as_str()) {
                return Err(AppError::InvalidInput(format!(
                    "子代理不允许使用工具 `{t}`（仅支持 {}）",
                    ALLOWED_SUBAGENT_TOOLS.join(" / ")
                )));
            }
        }
    }

    let conv = db.get_ai_conversation(conversation_id)?;
    let max_sources = args
        .max_sources
        .unwrap_or(MAX_SOURCES_DEFAULT)
        .clamp(1, 5);
    let want_search = args
        .tools
        .as_deref()
        .map(|t| t.is_empty() || t.iter().any(|x| x == "search_notes"))
        .unwrap_or(true);

    // 上下文检索：复用现有 RAG 检索（只读）
    let mut context = String::new();
    let mut cited_ids: Vec<i64> = Vec::new();
    if want_search {
        let data_dir = crate::services::doc_text::DocTextService::global_data_dir()
            .unwrap_or_else(|| std::path::Path::new(""));
        if let Ok(hits) = crate::services::search::SearchService::rag_search(
            db, data_dir, task, max_sources, None,
        ) {
            for (id, title, snippet) in hits {
                cited_ids.push(id);
                let clipped: String = snippet.chars().take(SNIPPET_CHARS).collect();
                context.push_str(&format!(
                    "\n--- 笔记 #{id}：{title} ---\n{clipped}\n"
                ));
            }
        }
    }

    let prompt = format!(
        "你是一个只读子代理，只能基于给定资料完成任务，不能修改任何数据。\n\
         子任务：{task}\n\
         {context_section}\n\
         要求：用中文给出简洁的结论（不超过 800 字）；如引用了资料请标注笔记 ID；\
         资料不足时明确说明缺口，不要编造。",
        context_section = if context.is_empty() {
            String::new()
        } else {
            format!("可用资料：{context}")
        }
    );

    let summary = AiService::complete_once(db, &prompt, Some(conv.model_id)).await?;
    let summary = summary.trim();
    let budget = result_limit.max(1000);
    let mut out: String = summary.chars().take(budget).collect();
    if !cited_ids.is_empty() {
        out.push_str(&format!(
            "\n\n（子代理引用笔记：{}）",
            cited_ids
                .iter()
                .map(|id| format!("#{id}"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok(out)
}

/// 子代理工具白名单（供 registry/approval 判定使用）
pub fn is_whitelisted_tool(name: &str) -> bool {
    ALLOWED_SUBAGENT_TOOLS.contains(&name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitelist_only_readonly_tools() {
        assert!(is_whitelisted_tool("search_notes"));
        assert!(is_whitelisted_tool("get_note"));
        assert!(!is_whitelisted_tool("update_note"));
        assert!(!is_whitelisted_tool("delete_note"));
        assert!(!is_whitelisted_tool("mcp__1__anything"));
    }

    #[test]
    fn parse_args_validation() {
        let ok: DelegateArgs = serde_json::from_str(r#"{"task":"总结","tools":["search_notes"]}"#).unwrap();
        assert_eq!(ok.task, "总结");
        assert!(serde_json::from_str::<DelegateArgs>(r#"{"tools":[]}"#).is_err());
    }
}
