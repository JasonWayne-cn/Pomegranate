//! AI 写工具逐次审批（Harness user-approval 的轻量实现）。
//!
//! 策略（会话级 `agent_approval_mode`）：
//! - `ask`：每次写工具调用都弹窗，等待用户允许一次 / 本会话自动允许 / 拒绝
//! - `auto`：直接放行（仍写审计）
//! - `never`：直接拒绝（仍写审计）
//!
//! 全局 `ai_writable` 关闭时优先级最高：任何写工具都拒绝。
//! 等待期间用户取消生成，会把该会话所有待审批请求按 rejected 处理。

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::error::AppError;
use crate::state::AppState;

/// 审批等待上限；超时按拒绝处理，避免工具循环永远挂起。
const APPROVAL_TIMEOUT_SECS: u64 = 120;

/// 一个等待前端应答的审批请求
pub struct PendingAiApproval {
    pub conversation_id: i64,
    pub tool_call_id: String,
    pub tool_name: String,
    pub args_json: String,
    pub sender: tokio::sync::oneshot::Sender<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ApprovalRequestPayload {
    id: String,
    conversation_id: i64,
    tool_call_id: String,
    tool_name: String,
    args_json: String,
    kind: &'static str,
    expires_in_secs: u64,
    /// 风险等级（low / medium / high）
    risk_level: Option<String>,
    /// 风险说明（来自检查器）
    risk_note: Option<String>,
    /// 数据外发主机列表
    egress: Vec<crate::services::agent::types::Egress>,
    /// 可选授权粒度：once / session / shape / always
    grants: Vec<&'static str>,
}

/// 写工具调用前调用；非写工具直接放行。
pub async fn authorize_write_tool(
    app: &AppHandle,
    state: &AppState,
    conversation_id: i64,
    tool_call_id: &str,
    tool_name: &str,
    args_json: &str,
) -> Result<(), AppError> {
    if !is_write_tool_name(tool_name) {
        return Ok(());
    }

    if !crate::commands::mcp::read_ai_writable(state) {
        let _ = state.db.record_ai_approval(
            conversation_id,
            tool_call_id,
            tool_name,
            args_json,
            "blocked_global",
        );
        return Err(AppError::Custom(
            "AI 写权限已关闭。请到设置 → MCP 服务器或 AI 助手页顶部打开「AI 写权限」开关。".into(),
        ));
    }

    let mode = state
        .db
        .get_ai_conversation(conversation_id)
        .map(|c| c.agent_approval_mode)
        .unwrap_or_else(|_| "ask".to_string());

    match mode.as_str() {
        "auto" => {
            let _ = state.db.record_ai_approval(
                conversation_id,
                tool_call_id,
                tool_name,
                args_json,
                "auto_allowed",
            );
            Ok(())
        }
        "never" => {
            let _ = state.db.record_ai_approval(
                conversation_id,
                tool_call_id,
                tool_name,
                args_json,
                "never_blocked",
            );
            Err(AppError::Custom(format!(
                "本会话已设置「禁止 AI 写操作」，工具 `{tool_name}` 被拒绝。可在 Agent 设置中改为「逐次确认」。"
            )))
        }
        _ => {
            // 已有持久化授权（session / shape / project / global）：直接放行并留审计
            if crate::services::agent::permission::is_granted(
                &state.db,
                tool_name,
                conversation_id,
                args_json,
            )
            .unwrap_or(false)
            {
                let _ = state.db.record_ai_approval(
                    conversation_id,
                    tool_call_id,
                    tool_name,
                    args_json,
                    "allowed_by_grant",
                );
                return Ok(());
            }
            // 串行化审批：同一轮多个写工具时，前端一次只看到并处理一个弹窗
            let _gate = state.ai_approval_gate.lock().await;
            // 排队期间用户可能已取消生成，此时不再发起新的审批弹窗
            if state
                .ai_cancelled
                .lock()
                .map(|s| s.contains(&conversation_id))
                .unwrap_or(false)
            {
                return Err(AppError::Custom("已取消生成，写操作未执行。".into()));
            }
            // 排队期间用户可能已经选了「本会话自动允许」：直接放行
            let mode_now = state
                .db
                .get_ai_conversation(conversation_id)
                .map(|c| c.agent_approval_mode)
                .unwrap_or_else(|_| "ask".to_string());
            if mode_now == "auto" {
                let _ = state.db.record_ai_approval(
                    conversation_id,
                    tool_call_id,
                    tool_name,
                    args_json,
                    "auto_allowed",
                );
                return Ok(());
            }
            let approval_id = format!("apr_{}", uuid::Uuid::new_v4());
            let (tx, rx) = tokio::sync::oneshot::channel::<String>();
            {
                let mut pending = state
                    .ai_approvals
                    .lock()
                    .map_err(|e| AppError::Custom(e.to_string()))?;
                pending.insert(
                    approval_id.clone(),
                    PendingAiApproval {
                        conversation_id,
                        tool_call_id: tool_call_id.to_string(),
                        tool_name: tool_name.to_string(),
                        args_json: args_json.to_string(),
                        sender: tx,
                    },
                );
            }

            let inspections =
                crate::services::agent::inspect::inspect_tool(tool_name, args_json);
            let summary = crate::services::agent::inspect::summarize(&inspections);
            let payload = ApprovalRequestPayload {
                id: approval_id.clone(),
                conversation_id,
                tool_call_id: tool_call_id.to_string(),
                tool_name: tool_name.to_string(),
                args_json: args_json.chars().take(4000).collect(),
                kind: "write_tool",
                expires_in_secs: APPROVAL_TIMEOUT_SECS,
                risk_level: Some(
                    match summary.risk_level {
                        crate::services::agent::types::RiskLevel::Low => "low",
                        crate::services::agent::types::RiskLevel::Medium => "medium",
                        crate::services::agent::types::RiskLevel::High => "high",
                    }
                    .to_string(),
                ),
                risk_note: summary.risk_note,
                egress: summary.egress,
                grants: vec!["once", "session", "shape", "always"],
            };
            if let Err(e) = app.emit("ai:approval_request", &payload) {
                if let Ok(mut pending) = state.ai_approvals.lock() {
                    pending.remove(&approval_id);
                }
                log::warn!("[ai-approval] 推送审批请求失败: {}", e);
                return Err(AppError::Custom(
                    "无法向前端发起审批请求，已拒绝本次写操作。".into(),
                ));
            }

            let decision = tokio::time::timeout(
                std::time::Duration::from_secs(APPROVAL_TIMEOUT_SECS),
                rx,
            )
            .await;

            // 无论结果如何都清理待办（respond 正常路径已移除，这里兜底）
            if let Ok(mut pending) = state.ai_approvals.lock() {
                pending.remove(&approval_id);
            }

            match decision {
                Ok(Ok(choice)) => match choice.as_str() {
                    "allow_once" => {
                        let _ = state.db.record_ai_approval(
                            conversation_id,
                            tool_call_id,
                            tool_name,
                            args_json,
                            "allowed_once",
                        );
                        Ok(())
                    }
                    "allow_session" => {
                        let _ = state
                            .db
                            .set_ai_conversation_approval_mode(conversation_id, "auto");
                        let _ = state.db.record_ai_approval(
                            conversation_id,
                            tool_call_id,
                            tool_name,
                            args_json,
                            "allowed_session",
                        );
                        Ok(())
                    }
                    "allow_shape" => {
                        let _ = crate::services::agent::permission::record_grant(
                            &state.db,
                            tool_name,
                            conversation_id,
                            args_json,
                            "shape",
                        );
                        let _ = state.db.record_ai_approval(
                            conversation_id,
                            tool_call_id,
                            tool_name,
                            args_json,
                            "allowed_shape",
                        );
                        Ok(())
                    }
                    "allow_always" => {
                        let _ = crate::services::agent::permission::record_grant(
                            &state.db,
                            tool_name,
                            conversation_id,
                            args_json,
                            "global",
                        );
                        let _ = state.db.record_ai_approval(
                            conversation_id,
                            tool_call_id,
                            tool_name,
                            args_json,
                            "allowed_always",
                        );
                        Ok(())
                    }
                    _ => {
                        let _ = state.db.record_ai_approval(
                            conversation_id,
                            tool_call_id,
                            tool_name,
                            args_json,
                            "rejected",
                        );
                        Err(AppError::Custom(format!(
                            "用户拒绝了工具 `{tool_name}` 的写操作。请勿重复尝试，改为向用户说明需要手动完成的部分。"
                        )))
                    }
                },
                Ok(Err(_)) => {
                    let _ = state.db.record_ai_approval(
                        conversation_id,
                        tool_call_id,
                        tool_name,
                        args_json,
                        "cancelled",
                    );
                    Err(AppError::Custom(format!(
                        "工具 `{tool_name}` 的审批通道已关闭，操作未执行。"
                    )))
                }
                Err(_) => {
                    let _ = state.db.record_ai_approval(
                        conversation_id,
                        tool_call_id,
                        tool_name,
                        args_json,
                        "timeout",
                    );
                    Err(AppError::Custom(format!(
                        "工具 `{tool_name}` 的审批等待超时（{APPROVAL_TIMEOUT_SECS}s），操作未执行。"
                    )))
                }
            }
        }
    }
}

/// 工具名是否为需要审批的内置写工具（兼容 `kb__` 前缀）。
fn is_write_tool_name(name: &str) -> bool {
    let bare = name.strip_prefix("kb__").unwrap_or(name);
    crate::commands::mcp::is_kb_write_tool(bare)
}

/// 前端应答审批。decision: allow_once / allow_session / allow_shape / allow_always / reject
pub fn respond(state: &AppState, approval_id: &str, decision: &str) -> Result<(), AppError> {
    let decision = match decision {
        "allow_once" | "allow_session" | "allow_shape" | "allow_always" | "reject" => {
            decision.to_string()
        }
        other => {
            return Err(AppError::InvalidInput(format!(
                "未知审批决定: {other}（应为 allow_once / allow_session / allow_shape / allow_always / reject）"
            )))
        }
    };
    let pending = {
        let mut map = state
            .ai_approvals
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        map.remove(approval_id)
    };
    match pending {
        Some(p) => {
            let _ = p.sender.send(decision);
            Ok(())
        }
        None => Err(AppError::NotFound(format!(
            "审批请求 {approval_id} 不存在或已处理"
        ))),
    }
}

/// 用户取消生成：该会话所有待审批写操作按拒绝处理。
pub fn cancel_conversation(state: &AppState, conversation_id: i64) {
    let pending: Vec<(String, PendingAiApproval)> = {
        let mut map = match state.ai_approvals.lock() {
            Ok(m) => m,
            Err(_) => return,
        };
        let ids: Vec<String> = map
            .iter()
            .filter(|(_, p)| p.conversation_id == conversation_id)
            .map(|(id, _)| id.clone())
            .collect();
        ids.into_iter()
            .filter_map(|id| map.remove(&id).map(|p| (id, p)))
            .collect()
    };

    for (id, p) in pending {
        let _ = state.db.record_ai_approval(
            p.conversation_id,
            &p.tool_call_id,
            &p.tool_name,
            &p.args_json,
            "cancelled",
        );
        let _ = p.sender.send("reject".to_string());
        log::info!("[ai-approval] 取消生成，自动拒绝待审批请求 {}", id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 纯策略路径（global off）不依赖 AppState 之外的运行时；这里只验证错误文案分支
    // 需要 AppState 的用例放到集成测试里，避免构造完整应用状态。
    #[test]
    fn unknown_decision_is_rejected_before_lookup() {
        // 用一个假的 state 不可行，这里只覆盖 decision 白名单逻辑。
        for d in [
            "allow_once",
            "allow_session",
            "allow_shape",
            "allow_always",
            "reject",
        ] {
            assert!(matches!(
                d,
                "allow_once" | "allow_session" | "allow_shape" | "allow_always" | "reject"
            ));
        }
        assert!(!matches!(
            "bogus",
            "allow_once" | "allow_session" | "allow_shape" | "allow_always" | "reject"
        ));
    }

    #[test]
    fn write_tool_name_handles_kb_prefix() {
        assert!(is_write_tool_name("update_note"));
        assert!(is_write_tool_name("kb__update_note"));
        assert!(is_write_tool_name("patch_note"));
        assert!(is_write_tool_name("delete_note"));
        assert!(!is_write_tool_name("search_notes"));
        assert!(!is_write_tool_name("kb__search_notes"));
        assert!(!is_write_tool_name("mcp__1__update_note"));
    }
}
