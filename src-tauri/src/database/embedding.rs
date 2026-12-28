//! Embedding 配置与文档向量的数据访问层。
//!
//! 向量以 float32 小端序 BLOB 存储，检索用 sqlite-vec 的 `vec_distance_cosine`
//! 标量函数（维度不固定，切换 embedding 模型时按 model/dim 过滤即可）。

use rusqlite::{params, OptionalExtension};

use crate::error::AppError;
use crate::models::{EmbeddingConfig, EmbeddingConfigInput};

use super::Database;

impl Database {
    /// 获取 embedding 配置（单行，无则 None）
    pub fn get_embedding_config(&self) -> Result<Option<EmbeddingConfig>, AppError> {
        let conn = self.conn_lock()?;
        let row = conn
            .query_row(
                "SELECT api_url, api_key, model_id, dim, is_enabled
                 FROM ai_embedding_config WHERE id = 1",
                [],
                |r| {
                    Ok(EmbeddingConfig {
                        api_url: r.get(0)?,
                        api_key: r.get(1)?,
                        model_id: r.get(2)?,
                        dim: r.get(3)?,
                        is_enabled: r.get(4).map(|v: i64| v != 0)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    /// 保存 embedding 配置（单行 upsert）。
    ///
    /// `dim` 为探测到的向量维度（测试探活时回填）；`api_key: None` 表示保留旧值。
    pub fn save_embedding_config(
        &self,
        input: &EmbeddingConfigInput,
        dim: i64,
    ) -> Result<(), AppError> {
        let conn = self.conn_lock()?;

        // 保留旧 key：先查当前值
        let api_key = match &input.api_key {
            Some(k) => k.clone(),
            None => conn
                .query_row(
                    "SELECT api_key FROM ai_embedding_config WHERE id = 1",
                    [],
                    |r| r.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten()
                .unwrap_or_default(),
        };

        conn.execute(
            "INSERT INTO ai_embedding_config (id, api_url, api_key, model_id, dim, is_enabled, updated_at)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, datetime('now','localtime'))
             ON CONFLICT(id) DO UPDATE SET
               api_url = excluded.api_url,
               api_key = excluded.api_key,
               model_id = excluded.model_id,
               dim = excluded.dim,
               is_enabled = excluded.is_enabled,
               updated_at = excluded.updated_at",
            params![
                input.api_url,
                api_key,
                input.model_id,
                dim,
                input.is_enabled as i64,
            ],
        )?;
        Ok(())
    }

    /// 删除 legacy `note_embeddings` 中一篇文档的全部向量（旧表清理，trash 永久删除时用）
    pub fn delete_note_embeddings(&self, note_id: i64) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "DELETE FROM note_embeddings WHERE note_id = ?1",
            params![note_id],
        )?;
        Ok(())
    }

    /// 笔记是否可参与向量索引（未删除 / 未隐藏 / 未加密）
    pub fn note_is_embeddable(&self, note_id: i64) -> Result<bool, AppError> {
        let conn = self.conn_lock()?;
        let exists: i64 = conn.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM notes
                 WHERE id = ?1 AND is_deleted = 0 AND is_hidden = 0 AND is_encrypted = 0
            )",
            [note_id],
            |r| r.get(0),
        )?;
        Ok(exists != 0)
    }

    /// 列出所有可检索文档的 id（全量/增量 `All` 索引任务用）。
    ///
    /// 覆盖两类：有正文的内部笔记（可能尚未切 chunk），以及已有 chunk 的外部文档
    /// （正文在磁盘，`notes.content` 为空）。
    pub fn list_note_ids_for_embedding(&self) -> Result<Vec<i64>, AppError> {
        let conn = self.conn_lock()?;
        let mut stmt = conn.prepare(
            "SELECT n.id FROM notes n
              WHERE n.is_deleted = 0 AND n.is_hidden = 0 AND n.is_encrypted = 0
                AND (TRIM(COALESCE(n.content, '')) <> ''
                     OR EXISTS (SELECT 1 FROM note_chunks c WHERE c.note_id = n.id))
              ORDER BY n.id",
        )?;
        let rows = stmt
            .query_map([], |r| r.get::<_, i64>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    // ─── chunk 级向量（SAG 双轨：chunk_embeddings，不存文本副本） ───

    /// 事务替换一篇文档所有 chunk 的向量（先删旧 chunk 向量，再写新）
    pub fn replace_note_chunk_embeddings(
        &self,
        note_id: i64,
        model: &str,
        dim: i64,
        rows: &[(i64, Vec<f32>)],
    ) -> Result<(), AppError> {
        let mut conn = self.conn_lock()?;
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM chunk_embeddings
              WHERE chunk_id IN (SELECT id FROM note_chunks WHERE note_id = ?1)",
            params![note_id],
        )?;
        for (chunk_id, vec) in rows {
            let blob = crate::services::embedding::to_bytes(vec);
            tx.execute(
                "INSERT INTO chunk_embeddings (chunk_id, model, dim, vector)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(chunk_id, model) DO UPDATE SET
                   dim = excluded.dim,
                   vector = excluded.vector,
                   created_at = datetime('now','localtime')",
                params![chunk_id, model, dim, blob],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// 删除一篇文档所有 chunk 的向量
    pub fn delete_note_chunk_embeddings(&self, note_id: i64) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "DELETE FROM chunk_embeddings
              WHERE chunk_id IN (SELECT id FROM note_chunks WHERE note_id = ?1)",
            params![note_id],
        )?;
        Ok(())
    }

    /// 清空所有 chunk 向量（全量重建前调用；同时清理 legacy note_embeddings 遗留数据）
    pub fn clear_all_chunk_embeddings(&self) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute("DELETE FROM chunk_embeddings", [])?;
        let _ = conn.execute("DELETE FROM note_embeddings", []);
        Ok(())
    }

    pub fn count_chunk_embeddings(&self, note_id: i64) -> Result<i64, AppError> {
        let conn = self.conn_lock()?;
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM chunk_embeddings
              WHERE chunk_id IN (SELECT id FROM note_chunks WHERE note_id = ?1)",
            params![note_id],
            |r| r.get(0),
        )?;
        Ok(n)
    }

    pub fn count_all_chunk_embeddings(&self) -> Result<i64, AppError> {
        let conn = self.conn_lock()?;
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM chunk_embeddings", [], |r| r.get(0))?;
        Ok(n)
    }

    /// 旧表 note_embeddings 是否仍有遗留向量（升级后触发自动重建用）
    pub fn has_legacy_note_embeddings(&self) -> Result<bool, AppError> {
        let conn = self.conn_lock()?;
        let exists: i64 = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='note_embeddings')",
            [],
            |r| r.get(0),
        )?;
        if exists == 0 {
            return Ok(false);
        }
        let any: i64 = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM note_embeddings LIMIT 1)",
            [],
            |r| r.get(0),
        )?;
        Ok(any != 0)
    }

    /// chunk 级向量检索：每个文档取最相似 chunk。
    /// 返回 `(note_id, title, chunk_id, distance)`，distance 越小越相似。
    pub fn search_chunks_vector(
        &self,
        query_vec: &[f32],
        model: &str,
        dim: i64,
        top_k: usize,
        folder_ids: Option<&[i64]>,
    ) -> Result<Vec<(i64, String, i64, f64)>, AppError> {
        let conn = self.conn_lock()?;
        let query_blob = crate::services::embedding::to_bytes(query_vec);
        let folder_clause = match folder_ids {
            Some(ids) if !ids.is_empty() => {
                let list = ids
                    .iter()
                    .map(|id| id.to_string())
                    .collect::<Vec<_>>()
                    .join(",");
                format!(" AND n.folder_id IN ({})", list)
            }
            _ => String::new(),
        };
        let sql = format!(
            "SELECT c.note_id, n.title, c.id,
                    MIN(vec_distance_cosine(ce.vector, ?1)) AS distance
             FROM chunk_embeddings ce
             JOIN note_chunks c ON c.id = ce.chunk_id
             JOIN notes n ON n.id = c.note_id
             WHERE ce.model = ?2 AND ce.dim = ?3
               AND n.is_deleted = 0 AND n.is_hidden = 0 AND n.is_encrypted = 0{folder}
             GROUP BY c.note_id
             ORDER BY distance ASC
             LIMIT ?4",
            folder = folder_clause,
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params![query_blob, model, dim, top_k as i64], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

#[cfg(test)]
mod chunk_vector_tests {
    use super::*;
    use crate::models::NoteInput;
    use std::path::Path;

    #[test]
    fn chunk_embedding_roundtrip_search_and_cascade() {
        let db = Database::init(":memory:").unwrap();
        let note = db
            .create_note(&NoteInput {
                title: "向量文档".into(),
                content: "# 第一章\nalpha 文本\n\n## 第二章\nbeta 文本\n".into(),
                folder_id: None,
            })
            .unwrap();
        crate::services::doc_indexer::DocIndexService::index_internal_note(&db, note.id).unwrap();
        let chunks = db.list_note_chunks(note.id).unwrap();
        assert!(!chunks.is_empty());

        let vec_a = vec![1.0f32, 0.0, 0.0, 0.0];
        let vec_b = vec![0.0f32, 1.0, 0.0, 0.0];
        let rows: Vec<(i64, Vec<f32>)> = chunks
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id, if i == 0 { vec_a.clone() } else { vec_b.clone() }))
            .collect();
        db.replace_note_chunk_embeddings(note.id, "m1", 4, &rows)
            .unwrap();
        assert_eq!(
            db.count_chunk_embeddings(note.id).unwrap(),
            rows.len() as i64
        );

        let hits = db
            .search_chunks_vector(&vec_a, "m1", 4, 5, None)
            .unwrap();
        assert_eq!(hits.len(), 1, "同一文档应聚合为一条命中");
        assert_eq!(hits[0].0, note.id);
        assert_eq!(hits[0].1, "向量文档");
        assert_eq!(hits[0].2, chunks[0].id, "应命中距离最近的 chunk");
        assert!(hits[0].3.abs() < 1e-3, "同向量距离应接近 0");

        assert!(db
            .search_chunks_vector(&vec_a, "other-model", 4, 5, None)
            .unwrap()
            .is_empty());

        // 删除笔记 → note_chunks 级联删除 → chunk_embeddings 级联清理
        db.delete_note(note.id).unwrap();
        assert_eq!(db.count_chunk_embeddings(note.id).unwrap(), 0);
        assert_eq!(db.count_all_chunk_embeddings().unwrap(), 0);
    }

    #[test]
    fn prepare_chunk_texts_slices_internal_chunks_and_cleans_deleted() {
        let db = Database::init(":memory:").unwrap();
        let note = db
            .create_note(&NoteInput {
                title: "内部".into(),
                content: "firsttoken 正文内容".into(),
                folder_id: None,
            })
            .unwrap();
        let prepared =
            crate::services::embedding::prepare_chunk_texts(&db, Path::new(""), note.id).unwrap();
        assert!(!prepared.is_empty());
        assert!(prepared.iter().any(|(_, t)| t.contains("firsttoken")));

        db.delete_note(note.id).unwrap();
        let gone =
            crate::services::embedding::prepare_chunk_texts(&db, Path::new(""), note.id).unwrap();
        assert!(gone.is_empty(), "已删除文档不应产生 chunk 文本");
    }

    #[test]
    fn prepare_chunk_texts_skips_soft_deleted_note_without_rechunking() {
        let db = Database::init(":memory:").unwrap();
        let note = db
            .create_note(&NoteInput {
                title: "回收站".into(),
                content: "softtoken 正文".into(),
                folder_id: None,
            })
            .unwrap();
        db.soft_delete_notes_batch(&[note.id]).unwrap();
        db.delete_note_chunks(note.id).unwrap();

        let out =
            crate::services::embedding::prepare_chunk_texts(&db, Path::new(""), note.id).unwrap();
        assert!(out.is_empty());
        assert_eq!(
            db.count_note_chunks(note.id).unwrap(),
            0,
            "回收站文档不应被重建 chunk"
        );
    }

    #[test]
    fn embedding_targets_include_external_documents_with_chunks() {
        use crate::services::doc_import::DocImportService;
        let db = Database::init(":memory:").unwrap();
        let base = std::env::temp_dir().join(format!(
            "pomegranate-embed-target-{}",
            uuid::Uuid::new_v4()
        ));
        let inbox = base.join("inbox");
        std::fs::create_dir_all(&inbox).unwrap();
        let src = inbox.join("doc.md");
        std::fs::write(&src, "# 外部\nexternaltoken 内容\n").unwrap();
        let out = DocImportService::import_external(&db, &base, &src, None).unwrap();

        let ids = db.list_note_ids_for_embedding().unwrap();
        assert!(
            ids.contains(&out.note_id),
            "external 文档有 chunk 但 notes.content 为空，也应进入向量索引目标: {:?}",
            ids
        );
    }
}
