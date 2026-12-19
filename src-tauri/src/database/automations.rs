//! Automations（定时 Agent 任务）数据访问。
//!
//! 表：ai_automations。`next_run_at` 使用本地时间字符串 `YYYY-MM-DD HH:MM:SS`，
//! 可直接做字典序比较以查询到期任务。

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::error::AppError;

use super::Database;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiAutomation {
    pub id: i64,
    pub name: String,
    pub prompt: String,
    /// 调度表达式：`once:YYYY-MM-DD HH:MM` / `every:N`（分钟）/ 5 字段 cron
    pub schedule: String,
    /// 结果写入的会话；None = 每次执行新建会话
    pub conversation_id: Option<i64>,
    /// 模型；None = 使用默认模型
    pub model_id: Option<i64>,
    pub enabled: bool,
    pub last_run_at: Option<String>,
    pub next_run_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

fn row_to_automation(row: &rusqlite::Row) -> rusqlite::Result<AiAutomation> {
    Ok(AiAutomation {
        id: row.get(0)?,
        name: row.get(1)?,
        prompt: row.get(2)?,
        schedule: row.get(3)?,
        conversation_id: row.get(4)?,
        model_id: row.get(5)?,
        enabled: row.get::<_, i32>(6)? != 0,
        last_run_at: row.get(7)?,
        next_run_at: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

const AUTOMATION_COLS: &str = "id, name, prompt, schedule, conversation_id, model_id, enabled, last_run_at, next_run_at, created_at, updated_at";

impl Database {
    pub fn create_ai_automation(
        &self,
        name: &str,
        prompt: &str,
        schedule: &str,
        conversation_id: Option<i64>,
        model_id: Option<i64>,
        enabled: bool,
        next_run_at: Option<&str>,
    ) -> Result<AiAutomation, AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "INSERT INTO ai_automations
                (name, prompt, schedule, conversation_id, model_id, enabled, next_run_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                name,
                prompt,
                schedule,
                conversation_id,
                model_id,
                if enabled { 1 } else { 0 },
                next_run_at
            ],
        )?;
        let id = conn.last_insert_rowid();
        drop(conn);
        self.get_ai_automation(id)?
            .ok_or_else(|| AppError::NotFound(format!("自动化任务 {id} 创建后未找到")))
    }

    pub fn list_ai_automations(&self) -> Result<Vec<AiAutomation>, AppError> {
        let conn = self.conn_lock()?;
        let sql = format!(
            "SELECT {AUTOMATION_COLS} FROM ai_automations ORDER BY id DESC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map([], row_to_automation)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn get_ai_automation(&self, id: i64) -> Result<Option<AiAutomation>, AppError> {
        let conn = self.conn_lock()?;
        let sql = format!("SELECT {AUTOMATION_COLS} FROM ai_automations WHERE id = ?1");
        let row = conn
            .query_row(&sql, params![id], row_to_automation)
            .optional()?;
        Ok(row)
    }

    /// 更新可变字段；None 表示保持不变
    pub fn update_ai_automation(
        &self,
        id: i64,
        name: Option<&str>,
        prompt: Option<&str>,
        schedule: Option<&str>,
        enabled: Option<bool>,
        conversation_id: Option<Option<i64>>,
        model_id: Option<Option<i64>>,
        next_run_at: Option<Option<&str>>,
    ) -> Result<(), AppError> {
        let existing = self
            .get_ai_automation(id)?
            .ok_or_else(|| AppError::NotFound(format!("自动化任务 {id} 不存在")))?;
        let conn = self.conn_lock()?;
        conn.execute(
            "UPDATE ai_automations SET
                name = ?2, prompt = ?3, schedule = ?4, enabled = ?5,
                conversation_id = ?6, model_id = ?7, next_run_at = ?8,
                updated_at = datetime('now', 'localtime')
             WHERE id = ?1",
            params![
                id,
                name.unwrap_or(&existing.name),
                prompt.unwrap_or(&existing.prompt),
                schedule.unwrap_or(&existing.schedule),
                if enabled.unwrap_or(existing.enabled) { 1 } else { 0 },
                conversation_id.unwrap_or(existing.conversation_id),
                model_id.unwrap_or(existing.model_id),
                match next_run_at {
                    Some(v) => v,
                    None => existing.next_run_at.as_deref(),
                },
            ],
        )?;
        Ok(())
    }

    pub fn delete_ai_automation(&self, id: i64) -> Result<bool, AppError> {
        let conn = self.conn_lock()?;
        let affected = conn.execute("DELETE FROM ai_automations WHERE id = ?1", params![id])?;
        Ok(affected > 0)
    }

    /// 查询到期的已启用任务
    pub fn list_due_ai_automations(&self, now_local: &str) -> Result<Vec<AiAutomation>, AppError> {
        let conn = self.conn_lock()?;
        let sql = format!(
            "SELECT {AUTOMATION_COLS} FROM ai_automations
             WHERE enabled = 1 AND next_run_at IS NOT NULL AND next_run_at <= ?1
             ORDER BY next_run_at ASC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params![now_local], row_to_automation)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// 记录一次运行：更新 last_run_at / next_run_at，并在 next_run 为 None 时禁用
    pub fn mark_ai_automation_run(
        &self,
        id: i64,
        last_run_at: &str,
        next_run_at: Option<&str>,
    ) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "UPDATE ai_automations SET
                last_run_at = ?2,
                next_run_at = ?3,
                enabled = CASE WHEN ?3 IS NULL THEN 0 ELSE enabled END,
                updated_at = datetime('now', 'localtime')
             WHERE id = ?1",
            params![id, last_run_at, next_run_at],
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
    fn automation_crud_and_due_query() {
        let db = test_db();
        let a = db
            .create_ai_automation(
                "每日摘要",
                "总结今天的笔记",
                "every:60",
                None,
                None,
                true,
                Some("2026-01-01 09:00:00"),
            )
            .unwrap();
        assert_eq!(a.name, "每日摘要");
        assert!(a.enabled);

        let due = db.list_due_ai_automations("2026-01-01 09:00:00").unwrap();
        assert_eq!(due.len(), 1);
        let not_due = db.list_due_ai_automations("2025-12-31 23:59:59").unwrap();
        assert!(not_due.is_empty());

        db.mark_ai_automation_run(a.id, "2026-01-01 09:00:00", Some("2026-01-01 10:00:00"))
            .unwrap();
        let updated = db.get_ai_automation(a.id).unwrap().unwrap();
        assert_eq!(updated.next_run_at.as_deref(), Some("2026-01-01 10:00:00"));
        assert_eq!(updated.last_run_at.as_deref(), Some("2026-01-01 09:00:00"));

        // once 类型 next_run=None → 自动禁用
        db.mark_ai_automation_run(a.id, "2026-01-01 10:00:00", None)
            .unwrap();
        let updated = db.get_ai_automation(a.id).unwrap().unwrap();
        assert!(!updated.enabled);
        assert!(updated.next_run_at.is_none());
        assert!(db.list_due_ai_automations("2099-01-01 00:00:00").unwrap().is_empty());

        assert!(db.delete_ai_automation(a.id).unwrap());
        assert!(db.get_ai_automation(a.id).unwrap().is_none());
    }
}
