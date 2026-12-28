//! chunk 定位与 contentless FTS5 DAO（SAG 双轨索引内核）
//!
//! - `note_chunks` 只存定位（heading / locator / 行区间）与内容指纹，不存正文；
//! - `chunk_fts` 是 contentless FTS5，只存倒排，rowid 对齐 `note_chunks.id`；
//! - 正文读取走统一 `doc_text` 接口，按 locator 现切。

use rusqlite::{params, OptionalExtension};

use crate::error::AppError;
use crate::models::{ChunkInput, DocumentChunk};

use super::Database;

fn row_to_chunk(row: &rusqlite::Row<'_>) -> rusqlite::Result<DocumentChunk> {
    Ok(DocumentChunk {
        id: row.get(0)?,
        note_id: row.get(1)?,
        chunk_index: row.get(2)?,
        source_type: row.get(3)?,
        heading: row.get(4)?,
        locator: row.get(5)?,
        start_line: row.get(6)?,
        end_line: row.get(7)?,
        content_hash: row.get(8)?,
    })
}

impl Database {
    /// 原子替换某篇文档的全部 chunk 与 FTS 行。
    ///
    /// 先删旧 chunk_fts 行（按旧 chunk id），再删 note_chunks，最后写入新行并
    /// 以新 chunk id 为 rowid 写 `chunk_fts`。整个操作在一个事务里。
    pub fn replace_note_chunks(
        &self,
        note_id: i64,
        title: &str,
        chunks: &[ChunkInput],
    ) -> Result<(), AppError> {
        let mut conn = self.conn_lock()?;
        let tx = conn.transaction()?;

        // 1. 删除旧 FTS 行（rowid = 旧 note_chunks.id）
        {
            let mut old_ids: Vec<i64> = Vec::new();
            {
                let mut stmt = tx.prepare("SELECT id FROM note_chunks WHERE note_id = ?1")?;
                let rows = stmt.query_map([note_id], |r| r.get::<_, i64>(0))?;
                for r in rows {
                    old_ids.push(r?);
                }
            }
            for id in old_ids {
                tx.execute("DELETE FROM chunk_fts WHERE rowid = ?1", [id])?;
            }
        }
        tx.execute("DELETE FROM note_chunks WHERE note_id = ?1", [note_id])?;

        // 2. 写入新 chunk + FTS（同一 rowid）
        // FTS 侧对中文追加 2/3-gram 倒排，查询侧用 build_fts_match_query 做子串召回；
        // contentless 表不存原文，chunk 表仍只存定位。
        let fts_title = crate::database::cjk::expand_for_fts(title);
        for c in chunks {
            tx.execute(
                "INSERT INTO note_chunks
                    (note_id, chunk_index, source_type, heading, locator,
                     start_line, end_line, content_hash)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    note_id,
                    c.chunk_index,
                    c.source_type,
                    c.heading,
                    c.locator,
                    c.start_line,
                    c.end_line,
                    c.content_hash,
                ],
            )?;
            let chunk_id = tx.last_insert_rowid();
            let fts_heading = crate::database::cjk::expand_for_fts(&c.heading);
            let fts_body = crate::database::cjk::expand_for_fts(&c.body);
            tx.execute(
                "INSERT INTO chunk_fts(rowid, title, heading, body) VALUES (?1, ?2, ?3, ?4)",
                params![chunk_id, fts_title, fts_heading, fts_body],
            )?;
        }

        tx.commit()?;
        Ok(())
    }

    pub fn delete_note_chunks(&self, note_id: i64) -> Result<usize, AppError> {
        let mut conn = self.conn_lock()?;
        let tx = conn.transaction()?;
        let ids: Vec<i64> = {
            let mut stmt = tx.prepare("SELECT id FROM note_chunks WHERE note_id = ?1")?;
            let rows = stmt.query_map([note_id], |r| r.get::<_, i64>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        for id in &ids {
            tx.execute("DELETE FROM chunk_fts WHERE rowid = ?1", [id])?;
        }
        tx.execute("DELETE FROM note_chunks WHERE note_id = ?1", [note_id])?;
        tx.commit()?;
        Ok(ids.len())
    }

    pub fn list_note_chunks(&self, note_id: i64) -> Result<Vec<DocumentChunk>, AppError> {
        let conn = self.conn_lock()?;
        let mut stmt = conn.prepare(
            "SELECT id, note_id, chunk_index, source_type, heading, locator,
                    start_line, end_line, content_hash
               FROM note_chunks WHERE note_id = ?1 ORDER BY chunk_index",
        )?;
        let rows = stmt
            .query_map([note_id], row_to_chunk)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn get_chunk(&self, chunk_id: i64) -> Result<Option<DocumentChunk>, AppError> {
        let conn = self.conn_lock()?;
        let rec = conn
            .query_row(
                "SELECT id, note_id, chunk_index, source_type, heading, locator,
                        start_line, end_line, content_hash
                   FROM note_chunks WHERE id = ?1",
                [chunk_id],
                row_to_chunk,
            )
            .optional()?;
        Ok(rec)
    }

    pub fn count_note_chunks(&self, note_id: i64) -> Result<i64, AppError> {
        let conn = self.conn_lock()?;
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM note_chunks WHERE note_id = ?1",
            [note_id],
            |r| r.get(0),
        )?;
        Ok(n)
    }

    /// 列出可参与向量索引的 chunk：仅未删除 / 未隐藏 / 未加密的笔记
    pub fn list_note_chunks_for_embedding(
        &self,
        note_id: i64,
    ) -> Result<Vec<DocumentChunk>, AppError> {
        let conn = self.conn_lock()?;
        let mut stmt = conn.prepare(
            "SELECT c.id, c.note_id, c.chunk_index, c.source_type, c.heading, c.locator,
                    c.start_line, c.end_line, c.content_hash
               FROM note_chunks c
               JOIN notes n ON n.id = c.note_id
              WHERE c.note_id = ?1
                AND n.is_deleted = 0 AND n.is_hidden = 0 AND n.is_encrypted = 0
              ORDER BY c.chunk_index",
        )?;
        let rows = stmt
            .query_map([note_id], row_to_chunk)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// FTS 命中 chunk id 列表（按 BM25 排序，过滤回收站/隐藏文档）。
    /// 查询串须为合法 FTS5 语法（可用 `cjk::build_fts_match_query` 构造）。
    pub fn search_chunk_ids(&self, fts_query: &str, limit: usize) -> Result<Vec<i64>, AppError> {
        let conn = self.conn_lock()?;
        let mut stmt = conn.prepare(
            "SELECT chunk_fts.rowid
               FROM chunk_fts
               JOIN note_chunks c ON c.id = chunk_fts.rowid
               JOIN notes n ON n.id = c.note_id
              WHERE chunk_fts MATCH ?1
                AND n.is_deleted = 0
                AND n.is_hidden = 0
              ORDER BY bm25(chunk_fts)
              LIMIT ?2",
        )?;
        let ids = stmt
            .query_map(params![fts_query, limit as i64], |r| r.get::<_, i64>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    /// 是否存在未建 chunk 的非空可见笔记（任意类型：含尚未迁移的旧挂载影子文档）
    ///
    /// 统一检索据此决定是否需要合并旧检索结果，避免「有 chunk 命中时漏掉旧数据」。
    pub fn has_notes_without_chunks(&self) -> Result<bool, AppError> {
        let conn = self.conn_lock()?;
        let exists: i64 = conn.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM notes n
                 WHERE n.is_deleted = 0 AND n.is_hidden = 0 AND n.is_encrypted = 0
                   AND TRIM(COALESCE(n.content, '')) <> ''
                   AND NOT EXISTS (SELECT 1 FROM note_chunks c WHERE c.note_id = n.id)
            )",
            [],
            |r| r.get(0),
        )?;
        Ok(exists != 0)
    }

    /// 是否存在未建 chunk 的非空内部笔记（启动后台补齐的判定）
    pub fn has_internal_notes_without_chunks(&self) -> Result<bool, AppError> {
        let conn = self.conn_lock()?;
        let exists: i64 = conn.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM notes n
                 WHERE n.kind = 'internal' AND n.is_deleted = 0 AND n.is_encrypted = 0
                   AND TRIM(COALESCE(n.content, '')) <> ''
                   AND NOT EXISTS (SELECT 1 FROM note_chunks c WHERE c.note_id = n.id)
            )",
            [],
            |r| r.get(0),
        )?;
        Ok(exists != 0)
    }

    /// 列出未建 chunk 的非空内部笔记 id（启动后台补齐 / 增量重建用）
    pub fn list_internal_note_ids_without_chunks(&self) -> Result<Vec<i64>, AppError> {
        let conn = self.conn_lock()?;
        let mut stmt = conn.prepare(
            "SELECT n.id FROM notes n
              WHERE n.kind = 'internal' AND n.is_deleted = 0 AND n.is_encrypted = 0
                AND TRIM(COALESCE(n.content, '')) <> ''
                AND NOT EXISTS (SELECT 1 FROM note_chunks c WHERE c.note_id = n.id)
              ORDER BY n.id",
        )?;
        let ids = stmt
            .query_map([], |r| r.get::<_, i64>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    /// 列出所有未删除的内部笔记 id（内部笔记 chunk 重建用）
    pub fn list_internal_note_ids(&self) -> Result<Vec<i64>, AppError> {
        let conn = self.conn_lock()?;
        let mut stmt = conn.prepare(
            "SELECT id FROM notes
              WHERE kind = 'internal' AND is_deleted = 0
              ORDER BY id",
        )?;
        let ids = stmt
            .query_map([], |r| r.get::<_, i64>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::NoteInput;

    fn make_note(db: &Database) -> i64 {
        db.create_note(&NoteInput {
            title: "测试文档".into(),
            content: "## 标题\n正文内容".into(),
            folder_id: None,
        })
        .unwrap()
        .id
    }

    fn chunk(index: i64, heading: &str, body: &str) -> ChunkInput {
        ChunkInput {
            chunk_index: index,
            source_type: "md".into(),
            heading: heading.into(),
            locator: r#"{"line_start":0,"line_end":2}"#.into(),
            start_line: Some(0),
            end_line: Some(2),
            content_hash: format!("h{}", index),
            body: body.into(),
        }
    }

    #[test]
    fn contentless_fts_supports_insert_match_delete() {
        let db = Database::init(":memory:").unwrap();
        let note_id = make_note(&db);
        db.replace_note_chunks(
            note_id,
            "测试文档",
            &[
                chunk(0, "架构", "本地优先 knowledge vault 同步"),
                chunk(1, "检索", "全文检索 chunk_fts 倒排"),
            ],
        )
        .unwrap();

        assert_eq!(db.count_note_chunks(note_id).unwrap(), 2);
        let hits = db.search_chunk_ids("vault", 10).unwrap();
        assert_eq!(hits.len(), 1);
        let c = db.get_chunk(hits[0]).unwrap().unwrap();
        assert_eq!(c.heading, "架构");
        assert_eq!(c.note_id, note_id);

        // 替换后旧 FTS 行被清理、新行可检索
        // 注：默认 unicode61 分词器把连续中文当一个 token，这里用 ASCII token 验证内核机制；
        // 中文召回将在 P2 检索层用 n-gram 展开处理。
        db.replace_note_chunks(note_id, "测试文档", &[chunk(0, "新标题", "重新索引后的 reindex 正文")])
            .unwrap();
        assert!(db.search_chunk_ids("vault", 10).unwrap().is_empty());
        assert_eq!(db.search_chunk_ids("reindex", 10).unwrap().len(), 1);
        assert_eq!(db.count_note_chunks(note_id).unwrap(), 1);

        // 显式删除清理干净
        db.delete_note_chunks(note_id).unwrap();
        assert_eq!(db.count_note_chunks(note_id).unwrap(), 0);
        assert!(db.search_chunk_ids("reindex", 10).unwrap().is_empty());
    }

    #[test]
    fn delete_note_cascades_chunks() {
        let db = Database::init(":memory:").unwrap();
        let note_id = make_note(&db);
        db.replace_note_chunks(note_id, "测试文档", &[chunk(0, "headtoken", "bodytoken")])
            .unwrap();
        db.delete_note(note_id).unwrap();
        assert_eq!(db.count_note_chunks(note_id).unwrap(), 0);
        assert!(
            db.search_chunk_ids("bodytoken", 10).unwrap().is_empty(),
            "级联删除必须同步清理 chunk_fts"
        );
    }

    #[test]
    fn detects_internal_notes_without_chunks() {
        let db = Database::init(":memory:").unwrap();
        assert!(!db.has_internal_notes_without_chunks().unwrap());

        let note_id = make_note(&db);
        assert!(db.has_internal_notes_without_chunks().unwrap());

        db.replace_note_chunks(note_id, "测试文档", &[chunk(0, "h", "body")])
            .unwrap();
        assert!(!db.has_internal_notes_without_chunks().unwrap());

        // 加密笔记不计入
        let other = make_note(&db);
        {
            let conn = db.conn_lock().unwrap();
            conn.execute("UPDATE notes SET is_encrypted = 1 WHERE id = ?1", [other])
                .unwrap();
        }
        assert!(!db.has_internal_notes_without_chunks().unwrap());
    }
}
