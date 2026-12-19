//! 工具执行流水线的统一挂点（Harness tools/pre-execute / post-execute 的轻量版）。
//!
//! 目前承担两件事：
//! - pre：写工具审批（`ai_approval`），非写工具直接放行
//! - post：超长结果溢写（`ai_spill`），失败时保留原结果
//!
//! 后续的脱敏、审计、指标等横向策略都应加在这里，而不是散落到 dispatch 各分支。

use tauri::AppHandle;

use crate::error::AppError;
use crate::state::AppState;

pub struct ToolExecutionCtx<'a> {
    pub app: &'a AppHandle,
    pub state: &'a AppState,
    pub conversation_id: i64,
    pub tool_call_id: &'a str,
    pub tool_name: &'a str,
    pub args_json: &'a str,
    pub result_limit: usize,
}

/// dispatch 之前调用；返回 Err 表示该调用被策略拒绝，不应执行。
///
/// 顺序：PreToolUse hooks → Inspector 链（安全 / 外发 / 权限）→ 写工具审批（含授权粒度与持久化授权）。
pub async fn pre_execute(ctx: &ToolExecutionCtx<'_>) -> Result<(), AppError> {
    // PreToolUse hooks：脚本可阻断（退出码 2 或输出 {"decision":"block"}）
    let hook_payload = serde_json::json!({
        "event": "PreToolUse",
        "tool": ctx.tool_name,
        "args": serde_json::from_str::<serde_json::Value>(ctx.args_json)
            .unwrap_or_else(|_| serde_json::Value::String(ctx.args_json.to_string())),
        "conversationId": ctx.conversation_id,
        "toolCallId": ctx.tool_call_id,
    });
    let hook_outcome = crate::services::agent::hooks::run_hooks(
        &ctx.state.data_dir,
        crate::services::agent::hooks::EVENT_PRE_TOOL_USE,
        &hook_payload,
    )
    .await;
    if let Some(reason) = hook_outcome.blocked {
        let _ = ctx.state.db.record_ai_approval(
            ctx.conversation_id,
            ctx.tool_call_id,
            ctx.tool_name,
            ctx.args_json,
            "blocked_hook",
        );
        return Err(AppError::Custom(format!(
            "工具 `{}` 被插件 hook 阻断：{}",
            ctx.tool_name, reason
        )));
    }

    let inspections = crate::services::agent::inspect::inspect_tool(ctx.tool_name, ctx.args_json);
    let summary = crate::services::agent::inspect::summarize(&inspections);
    if let Some(reason) = summary.deny_reason {
        let _ = ctx.state.db.record_ai_approval(
            ctx.conversation_id,
            ctx.tool_call_id,
            ctx.tool_name,
            ctx.args_json,
            "blocked_inspector",
        );
        return Err(AppError::Custom(format!(
            "工具 `{}` 被安全策略拒绝：{}",
            ctx.tool_name, reason
        )));
    }
    crate::services::ai_approval::authorize_write_tool(
        ctx.app,
        ctx.state,
        ctx.conversation_id,
        ctx.tool_call_id,
        ctx.tool_name,
        ctx.args_json,
    )
    .await
}

/// dispatch 成功之后调用；返回最终回注给模型的文本。
///
/// 顺序：PostToolUse hooks（只观察/记录，不回溯阻断）→ 超长结果溢写。
pub async fn post_execute(ctx: &ToolExecutionCtx<'_>, result: &str) -> String {
    let preview: String = result.chars().take(2000).collect();
    let hook_payload = serde_json::json!({
        "event": "PostToolUse",
        "tool": ctx.tool_name,
        "args": serde_json::from_str::<serde_json::Value>(ctx.args_json)
            .unwrap_or_else(|_| serde_json::Value::String(ctx.args_json.to_string())),
        "result": preview,
        "conversationId": ctx.conversation_id,
        "toolCallId": ctx.tool_call_id,
    });
    let _ = crate::services::agent::hooks::run_hooks(
        &ctx.state.data_dir,
        crate::services::agent::hooks::EVENT_POST_TOOL_USE,
        &hook_payload,
    )
    .await;
    crate::services::ai_spill::maybe_spill(
        &ctx.state.data_dir,
        ctx.conversation_id,
        ctx.tool_call_id,
        result,
        ctx.result_limit,
    )
}
