//! 外部文档元数据与转换产物映射 DAO（SAG 双轨索引内核）
//!
//! `documents` 1:1 关联 `notes.id`：notes 保留业务字段，documents 存放路径身份、
//! 内容指纹与索引状态。`conversions` 只记录「二进制原文件 → .converted/ 产物」路径映射。

use rusqlite::{params, OptionalExtension};

use crate::error::AppError;
use crate::models::{ConversionRecord, DocumentRecord};

use super::Database;

fn row_to_document(row: &rusqlite::Row<'_>) -> rusqlite::Result<DocumentRecord> {
    Ok(DocumentRecord {
        note_id: row.get(0)?,
        root_id: row.get(1)?,
        rel_path: row.get(2)?,
        source_path: row.get(3)?,
        source_type: row.get(4)?,
        source_hash: row.get(5)?,
        mtime: row.get(6)?,
        size: row.get(7)?,
        status: row.get(8)?,
        index_status: row.get(9)?,
        index_error: row.get(10)?,
        indexed_at: row.get(11)?,
    })
}

const DOCUMENT_COLS: &str = "note_id, root_id, rel_path, source_path, source_type, source_hash, mtime, size, status, index_status, index_error, indexed_at";

impl Database {
    /// 插入或更新一条外部文档元数据（按 `note_id` upsert）
    pub fn upsert_document(&self, rec: &DocumentRecord) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "INSERT INTO documents
                (note_id, root_id, rel_path, source_path, source_type, source_hash,
                 mtime, size, status, index_status, index_error, indexed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(note_id) DO UPDATE SET
                root_id = excluded.root_id,
                rel_path = excluded.rel_path,
                source_path = excluded.source_path,
                source_type = excluded.source_type,
                source_hash = excluded.source_hash,
                mtime = excluded.mtime,
                size = excluded.size,
                status = excluded.status,
                index_status = excluded.index_status,
                index_error = excluded.index_error,
                indexed_at = excluded.indexed_at",
            params![
                rec.note_id,
                rec.root_id,
                rec.rel_path,
                rec.source_path,
                rec.source_type,
                rec.source_hash,
                rec.mtime,
                rec.size,
                rec.status,
                rec.index_status,
                rec.index_error,
                rec.indexed_at,
            ],
        )?;
        Ok(())
    }

    pub fn get_document(&self, note_id: i64) -> Result<Option<DocumentRecord>, AppError> {
        let conn = self.conn_lock()?;
        let sql = format!("SELECT {DOCUMENT_COLS} FROM documents WHERE note_id = ?1");
        let rec = conn
            .query_row(&sql, [note_id], row_to_document)
            .optional()?;
        Ok(rec)
    }

    pub fn find_document_by_path(&self, source_path: &str) -> Result<Option<DocumentRecord>, AppError> {
        let conn = self.conn_lock()?;
        let sql = format!("SELECT {DOCUMENT_COLS} FROM documents WHERE source_path = ?1");
        let rec = conn
            .query_row(&sql, [source_path], row_to_document)
            .optional()?;
        Ok(rec)
    }

    pub fn find_document_by_root_rel(
        &self,
        root_id: Option<i64>,
        rel_path: &str,
    ) -> Result<Option<DocumentRecord>, AppError> {
        let conn = self.conn_lock()?;
        let sql = if root_id.is_some() {
            format!(
                "SELECT {DOCUMENT_COLS} FROM documents WHERE root_id = ?1 AND rel_path = ?2"
            )
        } else {
            format!(
                "SELECT {DOCUMENT_COLS} FROM documents WHERE root_id IS NULL AND rel_path = ?1"
            )
        };
        let rec = match root_id {
            Some(rid) => conn
                .query_row(&sql, params![rid, rel_path], row_to_document)
                .optional()?,
            None => conn
                .query_row(&sql, [rel_path], row_to_document)
                .optional()?,
        };
        Ok(rec)
    }

    pub fn list_documents_by_root(&self, root_id: i64) -> Result<Vec<DocumentRecord>, AppError> {
        let conn = self.conn_lock()?;
        let sql = format!("SELECT {DOCUMENT_COLS} FROM documents WHERE root_id = ?1 ORDER BY rel_path");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map([root_id], row_to_document)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn list_all_documents(&self) -> Result<Vec<DocumentRecord>, AppError> {
        let conn = self.conn_lock()?;
        let sql = format!("SELECT {DOCUMENT_COLS} FROM documents ORDER BY note_id");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map([], row_to_document)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// 仅更新指纹元数据（hash 未变、只 mtime/size 变化时走这里）
    pub fn touch_document_fingerprint(
        &self,
        note_id: i64,
        mtime: i64,
        size: i64,
    ) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "UPDATE documents SET mtime = ?2, size = ?3, status = 'ok' WHERE note_id = ?1",
            params![note_id, mtime, size],
        )?;
        Ok(())
    }

    /// 更新完整指纹（hash 变化 / 重新索引后）
    pub fn update_document_fingerprint(
        &self,
        note_id: i64,
        source_hash: &str,
        mtime: i64,
        size: i64,
    ) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "UPDATE documents SET source_hash = ?2, mtime = ?3, size = ?4, status = 'ok' WHERE note_id = ?1",
            params![note_id, source_hash, mtime, size],
        )?;
        Ok(())
    }

    pub fn set_document_status(&self, note_id: i64, status: &str) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "UPDATE documents SET status = ?2 WHERE note_id = ?1",
            params![note_id, status],
        )?;
        Ok(())
    }

    pub fn set_document_index_status(
        &self,
        note_id: i64,
        status: &str,
        error: Option<&str>,
    ) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "UPDATE documents SET index_status = ?2, index_error = ?3 WHERE note_id = ?1",
            params![note_id, status, error],
        )?;
        Ok(())
    }

    pub fn mark_document_indexed(&self, note_id: i64) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "UPDATE documents
                SET index_status = 'ok', index_error = NULL,
                    indexed_at = datetime('now','localtime')
              WHERE note_id = ?1",
            [note_id],
        )?;
        Ok(())
    }

    pub fn delete_document(&self, note_id: i64) -> Result<bool, AppError> {
        let conn = self.conn_lock()?;
        let n = conn.execute("DELETE FROM documents WHERE note_id = ?1", [note_id])?;
        Ok(n > 0)
    }

    /// 更新挂载根状态：active / partial / error
    pub fn set_external_mount_status(&self, root_id: i64, status: &str) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "UPDATE external_mounts SET status = ?2 WHERE id = ?1",
            params![root_id, status],
        )?;
        Ok(())
    }

    /// 挂载根是否存在（轻量判定，避免在途事件向已删除挂载写孤儿文档）
    pub fn external_mount_exists(&self, root_id: i64) -> Result<bool, AppError> {
        let conn = self.conn_lock()?;
        let exists: i64 = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM external_mounts WHERE id = ?1)",
            [root_id],
            |r| r.get(0),
        )?;
        Ok(exists != 0)
    }

    /// 该挂载根是否为内置托管根（导入资料落盘目录）
    pub fn is_builtin_root(&self, root_id: i64) -> Result<bool, AppError> {
        let conn = self.conn_lock()?;
        let builtin: Option<i64> = conn
            .query_row(
                "SELECT builtin FROM external_mounts WHERE id = ?1",
                [root_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(builtin.unwrap_or(0) != 0)
    }

    /// 获取或创建内置托管根（导入资料落盘目录，builtin = 1）
    ///
    /// 按 `root_path` 去重：已存在（含用户手动挂载过同一目录）则直接复用其 id。
    pub fn ensure_builtin_root(&self, root_path: &str, name: &str) -> Result<i64, AppError> {
        let conn = self.conn_lock()?;
        if let Some(id) = conn
            .query_row(
                "SELECT id FROM external_mounts WHERE root_path = ?1",
                [root_path],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
        {
            return Ok(id);
        }
        conn.execute(
            "INSERT INTO external_mounts
                (name, root_path, read_only, index_enabled, daily_mode, scan_interval, builtin, status)
             VALUES (?1, ?2, 0, 1, 0, 600, 1, 'active')",
            params![name, root_path],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// 把 note 标记为 external 文档（双轨：正文不落 notes.content）
    pub fn mark_note_external(&self, note_id: i64) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "UPDATE notes SET kind = 'external', storage_kind = 'external' WHERE id = ?1",
            [note_id],
        )?;
        Ok(())
    }

    /// 回填 legacy `notes.source_file_type`（前端只读判定 / 图标 / 查看器路由兼容）。
    ///
    /// 新模型下源文件类型以 `documents.source_type` 为准；此列只为过渡期兼容。
    pub fn set_note_source_file_type(&self, note_id: i64, source_type: &str) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "UPDATE notes SET source_file_type = ?2 WHERE id = ?1",
            params![note_id, source_type],
        )?;
        Ok(())
    }

    /// 回填 legacy `notes.source_file_path` + `source_file_type`（过渡期兼容）。
    ///
    /// 前端 Office/PDF 查看器、`officePathForNote`、只读判定都依赖这两列；
    /// 新模型下 `documents.source_path/source_type` 才是权威来源。
    pub fn set_note_source_file_legacy(
        &self,
        note_id: i64,
        source_path: &str,
        source_type: &str,
    ) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "UPDATE notes SET source_file_path = ?2, source_file_type = ?3 WHERE id = ?1",
            params![note_id, source_path, source_type],
        )?;
        Ok(())
    }

    /// M1 双写：为新 external 文档回填 legacy 挂载身份列（mount_id + ext_rel_path），
    /// 使旧挂载文件树 / 扫描能定位到同一行，不产生重复影子文档。
    pub fn set_note_mount_identity(
        &self,
        note_id: i64,
        mount_id: i64,
        rel_path: &str,
    ) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "UPDATE notes SET mount_id = ?2, ext_rel_path = ?3, storage_kind = 'external' WHERE id = ?1",
            params![note_id, mount_id, rel_path],
        )?;
        Ok(())
    }

    /// 读取笔记缓存的正文指纹 `notes.content_hash`
    pub fn get_note_cached_hash(&self, note_id: i64) -> Result<Option<String>, AppError> {
        let conn = self.conn_lock()?;
        let h = conn
            .query_row(
                "SELECT content_hash FROM notes WHERE id = ?1",
                [note_id],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?;
        Ok(h.flatten())
    }

    /// M3 双写：把新内核索引结果回填 legacy `ext_*` 指纹/状态列（旧挂载 UI 读取）。
    /// 内置托管根（导入资料）不写 legacy 挂载语义。
    #[allow(clippy::too_many_arguments)]
    pub fn sync_note_external_index_meta(
        &self,
        note_id: i64,
        source_hash: &str,
        mtime: i64,
        size: i64,
        status: &str,
        error: Option<&str>,
        index_only: bool,
    ) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "UPDATE notes
                SET ext_hash = ?2, ext_mtime = ?3, ext_size = ?4,
                    ext_index_status = ?5, ext_index_error = ?6,
                    ext_missing = 0, ext_stale = 0, ext_index_only = ?7,
                    ext_indexed_at = datetime('now','localtime')
              WHERE id = ?1",
            params![
                note_id,
                source_hash,
                mtime,
                size,
                status,
                error,
                index_only as i32,
            ],
        )?;
        Ok(())
    }

    /// M3 双写：同步 legacy `ext_missing` 标记
    pub fn set_note_ext_missing(&self, note_id: i64, missing: bool) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "UPDATE notes SET ext_missing = ?2 WHERE id = ?1",
            params![note_id, missing as i32],
        )?;
        Ok(())
    }

    /// M3：清空外部文档正文镜像（去「第二真相」），cached hash 对齐源指纹。
    ///
    /// 只清理已被新内核接管（存在 documents 行）的文档，避免未迁移的影子文档
    /// 在打开时丢失缓存正文。返回清理条数。
    pub fn clear_external_mirror_content(&self, root_id: Option<i64>) -> Result<usize, AppError> {
        let conn = self.conn_lock()?;
        let n = conn.execute(
            "UPDATE notes
                SET content = '', content_hash = COALESCE(ext_hash, content_hash)
              WHERE TRIM(COALESCE(content, '')) <> ''
                -- 用户编辑过的影子（content_hash 偏离抽取基线）保留，不覆盖未写回编辑
                AND NOT (
                    content_hash IS NOT NULL AND content_hash <> ''
                    AND ext_indexed_hash IS NOT NULL AND ext_indexed_hash <> ''
                    AND content_hash <> ext_indexed_hash
                )
                AND EXISTS (
                    SELECT 1 FROM documents d
                     WHERE d.note_id = notes.id
                       AND (?1 IS NULL OR d.root_id = ?1)
                )",
            params![root_id],
        )?;
        Ok(n)
    }

    /// 外部文档写盘后同步 cached hash 并清空正文镜像（不再写 notes.content）
    pub fn sync_external_note_hash(&self, note_id: i64, hash: &str) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "UPDATE notes
                SET content = '', content_hash = ?2,
                    ext_indexed_hash = ?2,
                    updated_at = datetime('now','localtime')
              WHERE id = ?1",
            params![note_id, hash],
        )?;
        Ok(())
    }

    /// 更新外部文档的标题（保持 title_normalized 与 links 解析一致）
    pub fn update_external_note_title(&self, note_id: i64, title: &str) -> Result<(), AppError> {
        let normalized = crate::database::links::normalize_title(title);
        let conn = self.conn_lock()?;
        conn.execute(
            "UPDATE notes
                SET title = ?2, title_normalized = ?3,
                    updated_at = datetime('now','localtime')
              WHERE id = ?1",
            params![note_id, title, normalized],
        )?;
        Ok(())
    }

    // ─── conversions ──────────────────────────────

    pub fn upsert_conversion(&self, rec: &ConversionRecord) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "INSERT INTO conversions
                (source, source_hash, output, output_hash, valid, mtime, size)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(source, source_hash) DO UPDATE SET
                output = excluded.output,
                output_hash = excluded.output_hash,
                valid = excluded.valid,
                mtime = excluded.mtime,
                size = excluded.size",
            params![
                rec.source,
                rec.source_hash,
                rec.output,
                rec.output_hash,
                if rec.valid { 1 } else { 0 },
                rec.mtime,
                rec.size,
            ],
        )?;
        Ok(())
    }

    pub fn get_valid_conversion(
        &self,
        source: &str,
        source_hash: &str,
    ) -> Result<Option<ConversionRecord>, AppError> {
        let conn = self.conn_lock()?;
        let rec = conn
            .query_row(
                "SELECT source, source_hash, output, output_hash, valid, mtime, size
                   FROM conversions
                  WHERE source = ?1 AND source_hash = ?2 AND valid = 1",
                params![source, source_hash],
                |row| {
                    Ok(ConversionRecord {
                        source: row.get(0)?,
                        source_hash: row.get(1)?,
                        output: row.get(2)?,
                        output_hash: row.get(3)?,
                        valid: row.get::<_, i64>(4)? != 0,
                        mtime: row.get(5)?,
                        size: row.get(6)?,
                    })
                },
            )
            .optional()?;
        Ok(rec)
    }

    pub fn invalidate_conversions_for_source(&self, source: &str) -> Result<usize, AppError> {
        let conn = self.conn_lock()?;
        let n = conn.execute(
            "UPDATE conversions SET valid = 0 WHERE source = ?1",
            [source],
        )?;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::NoteInput;

    fn make_note(db: &Database) -> i64 {
        db.create_note(&NoteInput {
            title: "doc".into(),
            content: String::new(),
            folder_id: None,
        })
        .unwrap()
        .id
    }

    fn make_document(note_id: i64) -> DocumentRecord {
        DocumentRecord {
            note_id,
            root_id: None,
            rel_path: "notes/a.md".into(),
            source_path: "/vault/notes/a.md".into(),
            source_type: "md".into(),
            source_hash: "abc123".into(),
            mtime: 100,
            size: 12,
            status: "ok".into(),
            index_status: "pending".into(),
            index_error: None,
            indexed_at: None,
        }
    }

    #[test]
    fn upsert_and_read_document() {
        let db = Database::init(":memory:").unwrap();
        let note_id = make_note(&db);
        let rec = make_document(note_id);

        db.upsert_document(&rec).unwrap();
        let got = db.get_document(note_id).unwrap().unwrap();
        assert_eq!(got.rel_path, "notes/a.md");
        assert_eq!(got.source_type, "md");
        assert_eq!(got.status, "ok");

        // upsert 更新
        let mut rec2 = rec.clone();
        rec2.source_hash = "def456".into();
        rec2.mtime = 200;
        db.upsert_document(&rec2).unwrap();
        let got2 = db.get_document(note_id).unwrap().unwrap();
        assert_eq!(got2.source_hash, "def456");
        assert_eq!(got2.mtime, 200);
    }

    #[test]
    fn find_by_path_and_root_rel() {
        let db = Database::init(":memory:").unwrap();
        let note_id = make_note(&db);
        db.upsert_document(&make_document(note_id)).unwrap();

        assert!(db
            .find_document_by_path("/vault/notes/a.md")
            .unwrap()
            .is_some());
        assert!(db.find_document_by_path("/nope.md").unwrap().is_none());
        assert!(db
            .find_document_by_root_rel(None, "notes/a.md")
            .unwrap()
            .is_some());
        assert!(db
            .find_document_by_root_rel(None, "notes/b.md")
            .unwrap()
            .is_none());
        assert_eq!(db.list_all_documents().unwrap().len(), 1);
    }

    #[test]
    fn status_and_fingerprint_updates() {
        let db = Database::init(":memory:").unwrap();
        let note_id = make_note(&db);
        db.upsert_document(&make_document(note_id)).unwrap();

        db.touch_document_fingerprint(note_id, 300, 30).unwrap();
        let got = db.get_document(note_id).unwrap().unwrap();
        assert_eq!((got.mtime, got.size), (300, 30));
        assert_eq!(got.source_hash, "abc123", "touch 不改 hash");

        db.set_document_index_status(note_id, "failed", Some("boom"))
            .unwrap();
        let got = db.get_document(note_id).unwrap().unwrap();
        assert_eq!(got.index_status, "failed");
        assert_eq!(got.index_error.as_deref(), Some("boom"));

        db.mark_document_indexed(note_id).unwrap();
        let got = db.get_document(note_id).unwrap().unwrap();
        assert_eq!(got.index_status, "ok");
        assert!(got.index_error.is_none());
        assert!(got.indexed_at.is_some());

        // 删除 note 级联删除 documents
        db.delete_document(note_id).unwrap();
        assert!(db.get_document(note_id).unwrap().is_none());
    }

    #[test]
    fn conversion_roundtrip_and_invalidate() {
        let db = Database::init(":memory:").unwrap();
        let rec = ConversionRecord {
            source: "/vault/a.pdf".into(),
            source_hash: "h1".into(),
            output: "/data/.converted/a.pdf.md".into(),
            output_hash: "o1".into(),
            valid: true,
            mtime: 1,
            size: 2,
        };
        db.upsert_conversion(&rec).unwrap();
        let got = db
            .get_valid_conversion("/vault/a.pdf", "h1")
            .unwrap()
            .unwrap();
        assert_eq!(got.output, "/data/.converted/a.pdf.md");

        db.invalidate_conversions_for_source("/vault/a.pdf")
            .unwrap();
        assert!(db
            .get_valid_conversion("/vault/a.pdf", "h1")
            .unwrap()
            .is_none());
    }

    #[test]
    fn sets_legacy_source_file_type_compat() {
        let db = Database::init(":memory:").unwrap();
        let note_id = make_note(&db);
        db.set_note_source_file_type(note_id, "pdf").unwrap();
        let note = db.get_note(note_id).unwrap().unwrap();
        assert_eq!(note.source_file_type.as_deref(), Some("pdf"));
    }

    #[test]
    fn builtin_root_flag_roundtrip() {
        let db = Database::init(":memory:").unwrap();
        let root_id = db.ensure_builtin_root("/data/sources", "内置资料库").unwrap();
        assert!(db.is_builtin_root(root_id).unwrap());
        // 幂等：同一路径复用
        let again = db.ensure_builtin_root("/data/sources", "内置资料库").unwrap();
        assert_eq!(again, root_id);
        assert!(!db.is_builtin_root(9999).unwrap());
    }
}
