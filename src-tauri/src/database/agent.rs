//! Agent 相关数据访问：工具授权缓存、回合检查点、会话持久化摘要。

use rusqlite::{params, OptionalExtension};

use crate::error::AppError;

use super::Database;

impl Database {
    /// 记录一条工具授权（scope：session / shape / project / global）
    pub fn record_ai_tool_permission(
        &self,
        tool_name: &str,
        scope: &str,
        conversation_id: Option<i64>,
        context_hash: Option<&str>,
        expires_at: Option<&str>,
    ) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "INSERT INTO ai_tool_permissions
                (tool_name, scope, conversation_id, context_hash, allowed, expires_at)
             VALUES (?1, ?2, ?3, ?4, 1, ?5)",
            params![tool_name, scope, conversation_id, context_hash, expires_at],
        )?;
        Ok(())
    }

    /// 查询是否存在有效授权（allowed=1 且未过期），按优先级匹配：
    /// session（同会话同类工具）、shape（同会话同参数指纹）、project/global（无条件）。
    pub fn has_ai_tool_permission(
        &self,
        tool_name: &str,
        conversation_id: i64,
        context_hash: &str,
    ) -> Result<bool, AppError> {
        let conn = self.conn_lock()?;
        let found: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM ai_tool_permissions
                 WHERE tool_name = ?1 AND allowed = 1
                   AND (expires_at IS NULL OR expires_at > datetime('now', 'localtime'))
                   AND (
                       (scope = 'session' AND conversation_id = ?2)
                       OR (scope = 'shape' AND conversation_id = ?2 AND context_hash = ?3)
                       OR scope IN ('project', 'global')
                   )
                 LIMIT 1",
                params![tool_name, conversation_id, context_hash],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    /// 清除授权：Some(conv_id) 清理该会话 + 全局；None 全部清理
    pub fn clear_ai_tool_permissions(&self, conversation_id: Option<i64>) -> Result<usize, AppError> {
        let conn = self.conn_lock()?;
        let affected = match conversation_id {
            Some(id) => conn.execute(
                "DELETE FROM ai_tool_permissions WHERE conversation_id = ?1 OR scope IN ('project', 'global')",
                params![id],
            )?,
            None => conn.execute("DELETE FROM ai_tool_permissions", [])?,
        };
        Ok(affected)
    }

    /// 写入一次回合检查点
    pub fn save_ai_turn_checkpoint(
        &self,
        conversation_id: i64,
        turn_id: &str,
        state_json: &str,
    ) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "INSERT INTO ai_turn_checkpoints (conversation_id, turn_id, state_json)
             VALUES (?1, ?2, ?3)",
            params![conversation_id, turn_id, state_json],
        )?;
        Ok(())
    }

    /// 读取某会话最近一条检查点：(turn_id, state_json)
    pub fn latest_ai_turn_checkpoint(
        &self,
        conversation_id: i64,
    ) -> Result<Option<(String, String)>, AppError> {
        let conn = self.conn_lock()?;
        let row: Option<(String, String)> = conn
            .query_row(
                "SELECT turn_id, state_json FROM ai_turn_checkpoints
                 WHERE conversation_id = ?1 ORDER BY id DESC LIMIT 1",
                params![conversation_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        Ok(row)
    }

    /// 清理会话的检查点（成功后调用；保留用于排障时可保留最近若干）
    pub fn clear_ai_turn_checkpoints(&self, conversation_id: i64) -> Result<usize, AppError> {
        let conn = self.conn_lock()?;
        let affected = conn.execute(
            "DELETE FROM ai_turn_checkpoints WHERE conversation_id = ?1",
            params![conversation_id],
        )?;
        Ok(affected)
    }

    /// 读取会话持久化摘要：(summary, through_message_id)
    pub fn get_ai_conversation_summary(
        &self,
        conversation_id: i64,
    ) -> Result<Option<(String, i64)>, AppError> {
        let conn = self.conn_lock()?;
        let row: Option<(String, i64)> = conn
            .query_row(
                "SELECT summary, through_message_id FROM ai_conversation_summaries
                 WHERE conversation_id = ?1",
                params![conversation_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        Ok(row)
    }

    /// 写入 / 覆盖会话持久化摘要
    pub fn upsert_ai_conversation_summary(
        &self,
        conversation_id: i64,
        summary: &str,
        through_message_id: i64,
    ) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "INSERT INTO ai_conversation_summaries (conversation_id, summary, through_message_id, updated_at)
             VALUES (?1, ?2, ?3, datetime('now', 'localtime'))
             ON CONFLICT(conversation_id) DO UPDATE SET
               summary = excluded.summary,
               through_message_id = excluded.through_message_id,
               updated_at = excluded.updated_at",
            params![conversation_id, summary, through_message_id],
        )?;
        Ok(())
    }

    /// 清除会话持久化摘要
    pub fn clear_ai_conversation_summary(&self, conversation_id: i64) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "DELETE FROM ai_conversation_summaries WHERE conversation_id = ?1",
            params![conversation_id],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_db() -> Database {
        Database::init(":memory:").expect("内存数据库初始化")
    }

    #[test]
    fn permission_grant_scopes() {
        let db = test_db();
        let hash = "h1";
        assert!(!db.has_ai_tool_permission("update_note", 1, hash).unwrap());

        // session 级：只对该会话生效
        db.record_ai_tool_permission("update_note", "session", Some(1), None, None)
            .unwrap();
        assert!(db.has_ai_tool_permission("update_note", 1, hash).unwrap());
        assert!(!db.has_ai_tool_permission("update_note", 2, hash).unwrap());

        // shape 级：同会话 + 同参数指纹
        db.record_ai_tool_permission("delete_note", "shape", Some(1), Some("abc"), None)
            .unwrap();
        assert!(db.has_ai_tool_permission("delete_note", 1, "abc").unwrap());
        assert!(!db.has_ai_tool_permission("delete_note", 1, "other").unwrap());

        // global 级：任意会话任意参数
        db.record_ai_tool_permission("patch_note", "global", None, None, None)
            .unwrap();
        assert!(db.has_ai_tool_permission("patch_note", 99, "zzz").unwrap());

        // 过期授权不再生效
        db.record_ai_tool_permission(
            "expired_tool",
            "global",
            None,
            None,
            Some("2000-01-01 00:00:00"),
        )
        .unwrap();
        assert!(!db.has_ai_tool_permission("expired_tool", 1, hash).unwrap());

        // 清理
        db.clear_ai_tool_permissions(Some(1)).unwrap();
        assert!(!db.has_ai_tool_permission("update_note", 1, hash).unwrap());
        assert!(!db.has_ai_tool_permission("patch_note", 1, hash).unwrap());
    }

    #[test]
    fn checkpoints_and_summaries_roundtrip() {
        let db = test_db();
        assert!(db.latest_ai_turn_checkpoint(5).unwrap().is_none());
        db.save_ai_turn_checkpoint(5, "turn-1", r#"{"state":"requesting_model"}"#)
            .unwrap();
        db.save_ai_turn_checkpoint(5, "turn-2", r#"{"state":"executing_tools"}"#)
            .unwrap();
        let (turn_id, state) = db.latest_ai_turn_checkpoint(5).unwrap().unwrap();
        assert_eq!(turn_id, "turn-2");
        assert!(state.contains("executing_tools"));
        assert_eq!(db.clear_ai_turn_checkpoints(5).unwrap(), 2);
        assert!(db.latest_ai_turn_checkpoint(5).unwrap().is_none());

        assert!(db.get_ai_conversation_summary(5).unwrap().is_none());
        db.upsert_ai_conversation_summary(5, "summary v1", 10).unwrap();
        db.upsert_ai_conversation_summary(5, "summary v2", 20).unwrap();
        let (summary, through) = db.get_ai_conversation_summary(5).unwrap().unwrap();
        assert_eq!(summary, "summary v2");
        assert_eq!(through, 20);
        db.clear_ai_conversation_summary(5).unwrap();
        assert!(db.get_ai_conversation_summary(5).unwrap().is_none());
    }
}
