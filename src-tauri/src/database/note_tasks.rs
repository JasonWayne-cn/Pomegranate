//! 「笔记任务」用到的查询：找出正文里可能含 Markdown 任务框（`[ ]` / `[x]`）的笔记。
//! 解析在 services::note_tasks。

use crate::error::AppError;

use super::Database;

/// 一篇候选笔记（正文原样带回，由 service 逐行解析）
#[derive(Debug, Clone)]
pub struct TaskNoteRow {
    pub id: i64,
    pub title: String,
    pub folder_id: Option<i64>,
    pub content: String,
    pub updated_at: String,
    pub is_daily: bool,
    /// 日记对应的日期（yyyy-mm-dd）；非日记为 None
    pub daily_date: Option<String>,
}

fn map_task_note_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TaskNoteRow> {
    Ok(TaskNoteRow {
        id: row.get(0)?,
        title: row.get(1)?,
        folder_id: row.get(2)?,
        content: row.get(3)?,
        updated_at: row.get(4)?,
        is_daily: row.get::<_, i64>(5)? != 0,
        daily_date: row.get(6)?,
    })
}

impl Database {
    /// 可见范围与侧栏 / 搜索一致：排除回收站、隐藏笔记（T-003，要输 PIN 才能看）、临时编辑的外部 md；
    /// 加密笔记的 content 只是占位符，白板的 content 是 JSON，都不扫。
    ///
    /// LIKE 只是粗筛（`[ ]` 也可能出现在普通文字里），真正是不是任务由 service 按行判断。
    ///
    /// ⚠️ 全库扫描：notes.content 总量可能很大，打开弹窗 / 日历别用这个，用
    /// `get_task_note_row`（单篇）或 `list_daily_task_note_candidates`（仅日记）。
    pub fn list_task_note_candidates(&self) -> Result<Vec<TaskNoteRow>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let mut stmt = conn.prepare(
            "SELECT id, title, folder_id, content, updated_at, is_daily, daily_date
             FROM notes
             WHERE is_deleted = 0 AND is_hidden = 0 AND is_encrypted = 0
               AND note_type = 'markdown'
               AND (content LIKE '%[ ]%' OR content LIKE '%[x]%' OR content LIKE '%[X]%')
             ORDER BY updated_at DESC, id DESC",
        )?;
        let rows = stmt
            .query_map([], map_task_note_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// 只查一篇笔记（主键查询）。文档任务弹层 / 某天日记任务弹窗用，避免全库 LIKE 扫描。
    pub fn get_task_note_row(&self, note_id: i64) -> Result<Option<TaskNoteRow>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let mut stmt = conn.prepare(
            "SELECT id, title, folder_id, content, updated_at, is_daily, daily_date
             FROM notes
             WHERE id = ?1
               AND is_deleted = 0 AND is_hidden = 0 AND is_encrypted = 0
               AND note_type = 'markdown'",
        )?;
        let mut rows = stmt.query_map([note_id], map_task_note_row)?;
        match rows.next() {
            Some(r) => Ok(Some(r?)),
            None => Ok(None),
        }
    }

    /// 只查日记（is_daily = 1）。传 date 时走 idx_notes_daily 只取当天这一篇。
    pub fn list_daily_task_note_candidates(
        &self,
        date: Option<&str>,
    ) -> Result<Vec<TaskNoteRow>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let sql = if date.is_some() {
            // 强制走 (daily_date, updated_at) 部分索引，避免误选低选择性布尔索引全表扫描。
            "SELECT id, title, folder_id, content, updated_at, is_daily, daily_date
             FROM notes INDEXED BY idx_notes_daily_active
             WHERE is_daily = 1 AND daily_date = ?1 AND is_deleted = 0
               AND is_hidden = 0 AND is_encrypted = 0
               AND note_type = 'markdown'
               AND (content LIKE '%[ ]%' OR content LIKE '%[x]%' OR content LIKE '%[X]%')
             ORDER BY updated_at DESC, id DESC"
        } else {
            "SELECT id, title, folder_id, content, updated_at, is_daily, daily_date
             FROM notes
             WHERE is_daily = 1
               AND is_deleted = 0 AND is_hidden = 0 AND is_encrypted = 0
               AND note_type = 'markdown'
               AND (content LIKE '%[ ]%' OR content LIKE '%[x]%' OR content LIKE '%[X]%')
             ORDER BY updated_at DESC, id DESC"
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = match date {
            Some(d) => stmt
                .query_map([d], map_task_note_row)?
                .collect::<Result<Vec<_>, _>>()?,
            None => stmt
                .query_map([], map_task_note_row)?
                .collect::<Result<Vec<_>, _>>()?,
        };
        Ok(rows)
    }

    /// 只查 `daily_date` 落在 [start, end] 的日记任务候选（月历可见范围最多 6 周）。
    /// 走 idx_notes_daily_active，避免把全部历史日记正文扫一遍。
    pub fn list_daily_task_note_candidates_range(
        &self,
        start_date: &str,
        end_date: &str,
    ) -> Result<Vec<TaskNoteRow>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let mut stmt = conn.prepare(
            "SELECT id, title, folder_id, content, updated_at, is_daily, daily_date
             FROM notes INDEXED BY idx_notes_daily_active
             WHERE is_daily = 1 AND daily_date >= ?1 AND daily_date <= ?2
               AND is_deleted = 0 AND is_hidden = 0 AND is_encrypted = 0
               AND note_type = 'markdown'
               AND (content LIKE '%[ ]%' OR content LIKE '%[x]%' OR content LIKE '%[X]%')
             ORDER BY updated_at DESC, id DESC",
        )?;
        let rows = stmt
            .query_map([start_date, end_date], map_task_note_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}
