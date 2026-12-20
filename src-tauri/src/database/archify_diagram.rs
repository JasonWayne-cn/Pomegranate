//! 独立保存的 Archify 框图数据访问层（表 `note_archify_diagrams`）。
//!
//! 框图按 `note_id` 关联文档但不修改文档正文；`status='draft'` 保存 AI 生成后
//! 尚未确认的候选（同一文档最多 1 条，由部分唯一索引保证），`status='saved'`
//! 为用户确认保存的框图。

use std::collections::HashMap;

use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::database::Database;
use crate::error::AppError;
use crate::models::ArchifyDiagram;

const DIAGRAM_COLUMNS: &str =
    "id, note_id, title, diagram_type, ir_json, status, created_at, updated_at";

fn row_to_diagram(row: &Row<'_>) -> rusqlite::Result<ArchifyDiagram> {
    Ok(ArchifyDiagram {
        id: row.get(0)?,
        note_id: row.get(1)?,
        title: row.get(2)?,
        diagram_type: row.get(3)?,
        ir_json: row.get(4)?,
        status: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

fn select_diagram(conn: &Connection, id: i64) -> Result<Option<ArchifyDiagram>, AppError> {
    let sql = format!("SELECT {DIAGRAM_COLUMNS} FROM note_archify_diagrams WHERE id = ?1");
    let row = conn
        .query_row(&sql, params![id], row_to_diagram)
        .optional()?;
    Ok(row)
}

impl Database {
    /// 列出某篇文档保存的全部框图（含草稿），按最近更新倒序
    pub fn list_archify_diagrams(&self, note_id: i64) -> Result<Vec<ArchifyDiagram>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let sql = format!(
            "SELECT {DIAGRAM_COLUMNS} FROM note_archify_diagrams
             WHERE note_id = ?1
             ORDER BY updated_at DESC, id DESC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![note_id], row_to_diagram)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn get_archify_diagram(&self, id: i64) -> Result<Option<ArchifyDiagram>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        select_diagram(&conn, id)
    }

    /// 取某篇文档当前的生成草稿（没有则 None）
    pub fn get_archify_diagram_draft(
        &self,
        note_id: i64,
    ) -> Result<Option<ArchifyDiagram>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let sql = format!(
            "SELECT {DIAGRAM_COLUMNS} FROM note_archify_diagrams
             WHERE note_id = ?1 AND status = 'draft'
             ORDER BY updated_at DESC, id DESC
             LIMIT 1"
        );
        let row = conn.query_row(&sql, params![note_id], row_to_diagram).optional()?;
        Ok(row)
    }

    /// 插入一条框图记录（status 由调用方指定）
    pub fn insert_archify_diagram(
        &self,
        note_id: i64,
        title: &str,
        diagram_type: &str,
        ir_json: &str,
        status: &str,
    ) -> Result<ArchifyDiagram, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        conn.execute(
            "INSERT INTO note_archify_diagrams (note_id, title, diagram_type, ir_json, status)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![note_id, title, diagram_type, ir_json, status],
        )?;
        let id = conn.last_insert_rowid();
        select_diagram(&conn, id)?.ok_or_else(|| AppError::Custom("保存框图后读取失败".into()))
    }

    /// 覆盖保存某篇文档的生成草稿：先清掉旧草稿再插入新草稿（同一事务）
    pub fn save_archify_diagram_draft(
        &self,
        note_id: i64,
        title: &str,
        diagram_type: &str,
        ir_json: &str,
    ) -> Result<ArchifyDiagram, AppError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM note_archify_diagrams WHERE note_id = ?1 AND status = 'draft'",
            params![note_id],
        )?;
        tx.execute(
            "INSERT INTO note_archify_diagrams (note_id, title, diagram_type, ir_json, status)
             VALUES (?1, ?2, ?3, ?4, 'draft')",
            params![note_id, title, diagram_type, ir_json],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        select_diagram(&conn, id)?.ok_or_else(|| AppError::Custom("保存草稿后读取失败".into()))
    }

    /// 草稿转正：标记为 saved 并刷新 updated_at
    pub fn promote_archify_diagram(
        &self,
        id: i64,
    ) -> Result<Option<ArchifyDiagram>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let affected = conn.execute(
            "UPDATE note_archify_diagrams
             SET status = 'saved', updated_at = datetime('now','localtime')
             WHERE id = ?1",
            params![id],
        )?;
        if affected == 0 {
            return Ok(None);
        }
        select_diagram(&conn, id)
    }

    pub fn rename_archify_diagram(
        &self,
        id: i64,
        title: &str,
    ) -> Result<Option<ArchifyDiagram>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let affected = conn.execute(
            "UPDATE note_archify_diagrams
             SET title = ?2, updated_at = datetime('now','localtime')
             WHERE id = ?1",
            params![id, title],
        )?;
        if affected == 0 {
            return Ok(None);
        }
        select_diagram(&conn, id)
    }

    pub fn delete_archify_diagram(&self, id: i64) -> Result<bool, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let affected = conn.execute(
            "DELETE FROM note_archify_diagrams WHERE id = ?1",
            params![id],
        )?;
        Ok(affected > 0)
    }

    /// 批量统计文档已保存（status = 'saved'）的框图数量，供文档列表判断「是否有框图」
    pub fn count_saved_archify_diagrams(
        &self,
        note_ids: &[i64],
    ) -> Result<HashMap<i64, u32>, AppError> {
        let mut out = HashMap::new();
        if note_ids.is_empty() {
            return Ok(out);
        }
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let placeholders = vec!["?"; note_ids.len()].join(",");
        let sql = format!(
            "SELECT note_id, COUNT(*) FROM note_archify_diagrams
             WHERE status = 'saved' AND note_id IN ({placeholders})
             GROUP BY note_id"
        );
        let mut stmt = conn.prepare(&sql)?;
        let params: Vec<&dyn rusqlite::types::ToSql> =
            note_ids.iter().map(|id| id as &dyn rusqlite::types::ToSql).collect();
        let rows = stmt.query_map(params.as_slice(), |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
        })?;
        for row in rows {
            let (note_id, count) = row?;
            out.insert(note_id, count.max(0) as u32);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::NoteInput;

    fn create_test_note(db: &Database) -> i64 {
        db.create_note(&NoteInput {
            title: "框图测试文档".into(),
            content: "# 测试".into(),
            folder_id: None,
        })
        .unwrap()
        .id
    }

    #[test]
    fn draft_is_single_row_per_note_and_can_be_promoted() {
        let db = Database::init(":memory:").unwrap();
        let note_id = create_test_note(&db);
        let ir = r#"{"components":[{"id":"a","label":"A"}]}"#;

        let d1 = db
            .save_archify_diagram_draft(note_id, "草稿1", "architecture", ir)
            .unwrap();
        let d2 = db
            .save_archify_diagram_draft(note_id, "草稿2", "workflow", ir)
            .unwrap();
        assert_ne!(d1.id, d2.id);
        assert_eq!(d2.status, "draft");

        let all = db.list_archify_diagrams(note_id).unwrap();
        assert_eq!(all.len(), 1, "同一文档只应保留一份草稿");
        assert_eq!(all[0].title, "草稿2");

        let promoted = db.promote_archify_diagram(d2.id).unwrap().unwrap();
        assert_eq!(promoted.status, "saved");
        assert!(db.get_archify_diagram_draft(note_id).unwrap().is_none());

        // 转正后可再保存新的草稿，且与已保存框图共存
        let _d3 = db
            .save_archify_diagram_draft(note_id, "草稿3", "workflow", ir)
            .unwrap();
        assert_eq!(db.list_archify_diagrams(note_id).unwrap().len(), 2);
    }

    #[test]
    fn saved_diagram_rename_and_cascade_delete() {
        let db = Database::init(":memory:").unwrap();
        let note_id = create_test_note(&db);
        let ir = r#"{"components":[{"id":"a","label":"A"}]}"#;
        let saved = db
            .insert_archify_diagram(note_id, "原图", "architecture", ir, "saved")
            .unwrap();
        assert_eq!(saved.status, "saved");

        let renamed = db.rename_archify_diagram(saved.id, "新标题").unwrap().unwrap();
        assert_eq!(renamed.title, "新标题");

        // 文档移入回收站再永久删除后，框图随外键级联清理
        db.soft_delete_note(note_id).unwrap();
        db.permanent_delete_note(note_id).unwrap();
        assert!(db.list_archify_diagrams(note_id).unwrap().is_empty());
    }
}
