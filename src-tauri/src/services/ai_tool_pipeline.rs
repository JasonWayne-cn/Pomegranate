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
pub async fn pre_execute(ctx: &ToolExecutionCtx<'_>) -> Result<(), AppError> {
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
pub fn post_execute(ctx: &ToolExecutionCtx<'_>, result: &str) -> String {
    crate::services::ai_spill::maybe_spill(
        &ctx.state.data_dir,
        ctx.conversation_id,
        ctx.tool_call_id,
        result,
        ctx.result_limit,
    )
}
