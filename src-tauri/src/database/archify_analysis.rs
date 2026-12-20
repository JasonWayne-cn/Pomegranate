//! 文档 Archify 适用性分析结果的数据访问层。
//!
//! 分析结果按文档存一行缓存（主键 note_id，跟随 notes 级联删除）。
//! 该层只做 SQL；规则计算与缓存判定在 `services::archify_analysis`。

use rusqlite::params_from_iter;

use crate::database::Database;
use crate::error::AppError;

/// 批量 SQL 的 id 分块大小（远低于 SQLite 变量上限 999）
const ID_CHUNK: usize = 500;

/// 分析所需的文档源数据（不含加密正文）
pub struct ArchifyNoteSource {
    pub id: i64,
    pub title: String,
    pub content: String,
    pub note_type: String,
    pub is_encrypted: bool,
}

/// 持久化的分析结果行
#[derive(Debug, Clone)]
pub struct ArchifyAnalysisRow {
    pub note_id: i64,
    pub content_hash: String,
    pub engine_version: String,
    pub has_archify: bool,
    pub archify_block_count: i64,
    pub suitability: String,
    pub score: i64,
    /// JSON: [{diagram_type, score}]
    pub suggested_types: String,
    /// JSON: string[]
    pub reasons: String,
    pub analyzed_at: String,
}

fn dedupe_ids(note_ids: &[i64]) -> Vec<i64> {
    let mut ids: Vec<i64> = note_ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    ids
}

impl Database {
    /// 批量读取分析结果行（缺失的 id 不出现在结果里）
    pub fn get_archify_analysis_rows(
        &self,
        note_ids: &[i64],
    ) -> Result<Vec<ArchifyAnalysisRow>, AppError> {
        let ids = dedupe_ids(note_ids);
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let mut out = Vec::new();
        for chunk in ids.chunks(ID_CHUNK) {
            let placeholders = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(",");
            let sql = format!(
                "SELECT note_id, content_hash, engine_version, has_archify, archify_block_count,
                        suitability, score, suggested_types, reasons, analyzed_at
                 FROM note_archify_analysis
                 WHERE note_id IN ({placeholders})"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(chunk.iter()), |r| {
                Ok(ArchifyAnalysisRow {
                    note_id: r.get(0)?,
                    content_hash: r.get(1)?,
                    engine_version: r.get(2)?,
                    has_archify: r.get::<_, i64>(3)? != 0,
                    archify_block_count: r.get(4)?,
                    suitability: r.get(5)?,
                    score: r.get(6)?,
                    suggested_types: r.get(7)?,
                    reasons: r.get(8)?,
                    analyzed_at: r.get(9)?,
                })
            })?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    }

    /// 批量读取分析所需的文档源数据（按传入 id 去重）
    pub fn list_archify_note_sources(
        &self,
        note_ids: &[i64],
    ) -> Result<Vec<ArchifyNoteSource>, AppError> {
        let ids = dedupe_ids(note_ids);
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let mut out = Vec::new();
        for chunk in ids.chunks(ID_CHUNK) {
            let placeholders = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(",");
            let sql = format!(
                "SELECT id, title, content, note_type, is_encrypted
                 FROM notes
                 WHERE id IN ({placeholders})"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(chunk.iter()), |r| {
                Ok(ArchifyNoteSource {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    content: r.get(2)?,
                    note_type: r.get(3)?,
                    is_encrypted: r.get::<_, i64>(4)? != 0,
                })
            })?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    }

    /// 单事务批量写入 / 更新分析结果
    pub fn upsert_archify_analysis_rows(
        &self,
        rows: &[ArchifyAnalysisRow],
    ) -> Result<(), AppError> {
        if rows.is_empty() {
            return Ok(());
        }
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO note_archify_analysis (
                    note_id, content_hash, engine_version, has_archify, archify_block_count,
                    suitability, score, suggested_types, reasons, analyzed_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(note_id) DO UPDATE SET
                    content_hash = excluded.content_hash,
                    engine_version = excluded.engine_version,
                    has_archify = excluded.has_archify,
                    archify_block_count = excluded.archify_block_count,
                    suitability = excluded.suitability,
                    score = excluded.score,
                    suggested_types = excluded.suggested_types,
                    reasons = excluded.reasons,
                    analyzed_at = excluded.analyzed_at",
            )?;
            for row in rows {
                stmt.execute(rusqlite::params![
                    row.note_id,
                    row.content_hash,
                    row.engine_version,
                    if row.has_archify { 1 } else { 0 },
                    row.archify_block_count,
                    row.suitability,
                    row.score,
                    row.suggested_types,
                    row.reasons,
                    row.analyzed_at,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}
