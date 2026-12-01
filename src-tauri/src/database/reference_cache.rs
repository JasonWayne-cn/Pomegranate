//! 学术文献检索缓存与文献去重查询。

use rusqlite::{params, OptionalExtension};

use crate::error::AppError;

use super::Database;

impl Database {
    /// 读取检索缓存：返回 (payload JSON, fetched_at 秒)。
    pub fn get_reference_cache(
        &self,
        query_hash: &str,
    ) -> Result<Option<(String, i64)>, AppError> {
        let conn = self.conn_lock()?;
        let row = conn
            .query_row(
                "SELECT payload, fetched_at FROM reference_cache WHERE query_hash = ?1",
                params![query_hash],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
            )
            .optional()?;
        Ok(row)
    }

    /// 写入检索缓存（同 key 覆盖）。
    pub fn put_reference_cache(
        &self,
        source: &str,
        query_hash: &str,
        page: i64,
        payload: &str,
        fetched_at: i64,
    ) -> Result<(), AppError> {
        let conn = self.conn_lock()?;
        conn.execute(
            "INSERT INTO reference_cache (source, query_hash, page, payload, fetched_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(source, query_hash, page) DO UPDATE SET
                payload = excluded.payload,
                fetched_at = excluded.fetched_at",
            params![source, query_hash, page, payload, fetched_at],
        )?;
        Ok(())
    }

    /// 按「归一化标题 + 年份」查找课题下已有文献，用于题录去重。
    ///
    /// 标题比较使用 `lower(trim(title))`；调用方传入已归一化的标题。
    pub fn find_research_literature_id(
        &self,
        project_id: i64,
        normalized_title: &str,
        year: Option<i64>,
    ) -> Result<Option<i64>, AppError> {
        let conn = self.conn_lock()?;
        let row = conn
            .query_row(
                "SELECT id FROM research_literature
                 WHERE project_id = ?1
                   AND lower(trim(title)) = ?2
                   AND COALESCE(year, 0) = COALESCE(?3, 0)
                 LIMIT 1",
                params![project_id, normalized_title, year],
                |row| row.get::<_, i64>(0),
            )
            .optional()?;
        Ok(row)
    }
}
