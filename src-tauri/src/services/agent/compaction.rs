//! 手动压缩与持久化摘要：把早期消息压成 checkpoint，
//! 保留 UI 历史原文不删，只在模型请求时跳过已摘要的旧消息。

use serde::Serialize;

use crate::database::Database;
use crate::error::AppError;
use crate::models::AiMessage;
use crate::services::ai_compaction;

/// 手动压缩结果
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactResult {
    pub summary: String,
    pub through_message_id: i64,
    pub compacted_messages: usize,
    pub kept_messages: usize,
}

/// 默认保留最近消息条数
pub const DEFAULT_KEEP_LAST: usize = 6;

/// 手动压缩会话：把除最近 `keep_last` 条外的历史压成持久化摘要。
pub fn compact_conversation(
    db: &Database,
    conversation_id: i64,
    keep_last: usize,
) -> Result<CompactResult, AppError> {
    let messages = db.list_ai_messages(conversation_id)?;
    let keep_last = keep_last.max(2);
    if messages.len() <= keep_last {
        return Err(AppError::InvalidInput(format!(
            "历史消息不足（{} 条），无需压缩",
            messages.len()
        )));
    }
    let (summary, through_id) = ai_compaction::manual_compact(&messages, keep_last)
        .ok_or_else(|| AppError::InvalidInput("没有可压缩的历史消息".into()))?;
    let compacted = messages.iter().filter(|m| m.id <= through_id).count();
    db.upsert_ai_conversation_summary(conversation_id, &summary, through_id)?;
    Ok(CompactResult {
        summary,
        through_message_id: through_id,
        compacted_messages: compacted,
        kept_messages: messages.len() - compacted,
    })
}

/// 在构建模型上下文前应用持久化摘要：跳过已摘要消息并返回摘要文本。
pub fn apply_persisted_summary(
    db: &Database,
    conversation_id: i64,
    mut history: Vec<AiMessage>,
) -> Result<(Vec<AiMessage>, Option<String>), AppError> {
    let Some((summary, through_id)) = db.get_ai_conversation_summary(conversation_id)? else {
        return Ok((history, None));
    };
    history.retain(|m| m.id > through_id);
    Ok((history, Some(summary)))
}

/// 清除持久化摘要（例如删除历史消息后）
pub fn clear_persisted_summary(db: &Database, conversation_id: i64) -> Result<(), AppError> {
    db.clear_ai_conversation_summary(conversation_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(id: i64, role: &str, content: &str) -> AiMessage {
        AiMessage {
            id,
            conversation_id: 1,
            role: role.into(),
            content: content.into(),
            references: None,
            skill_calls: None,
            turn_meta: None,
            created_at: String::new(),
        }
    }

    #[test]
    fn apply_summary_skips_old_messages() {
        let msgs = vec![
            msg(1, "user", "old"),
            msg(2, "assistant", "old a"),
            msg(3, "user", "new"),
            msg(4, "assistant", "new a"),
        ];
        let (summary, through) = ai_compaction::manual_compact(&msgs, 2).unwrap();
        assert_eq!(through, 2);
        assert!(summary.contains("old"));
        let remaining: Vec<AiMessage> = msgs.into_iter().filter(|m| m.id > through).collect();
        assert_eq!(remaining.len(), 2);
        assert_eq!(remaining[0].id, 3);
    }
}
