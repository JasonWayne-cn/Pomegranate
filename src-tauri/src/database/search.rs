use crate::error::AppError;
use crate::models::SearchFilters;

use super::Database;

/// 把筛选条件编译成 SQL 片段 + 绑定参数。
///
/// 返回的片段形如 `" AND n.folder_id IN (1,2) AND ..."`，可直接拼到 WHERE 尾部；
/// 无约束时返回空串。
///
/// 设计要点：
/// - **只生成条件，不做事后裁剪**。筛选必须下推到 SQL —— 若先取 top-N 再在 Rust 里
///   过滤，用户筛选后拿到的就不是 N 条而是 N 条里碰巧合规的那几条。
/// - i64 直接内联（整数无注入风险），字符串一律走占位符。
///   这样能避免与调用方已有的 n-gram 占位符编号打架。
fn build_filter_clause(
    filters: &SearchFilters,
    next_param_index: usize,
) -> (String, Vec<String>) {
    let mut sql = String::new();
    let mut binds: Vec<String> = Vec::new();
    let mut idx = next_param_index;

    if let Some(ids) = &filters.folder_ids {
        if !ids.is_empty() {
            let list = ids
                .iter()
                .map(|i| i.to_string())
                .collect::<Vec<_>>()
                .join(",");
            sql.push_str(&format!(" AND n.folder_id IN ({})", list));
        }
    }
    if filters.uncategorized == Some(true) {
        sql.push_str(" AND n.folder_id IS NULL");
    }
    if filters.exclude_daily == Some(true) {
        sql.push_str(" AND n.is_daily = 0");
    }

    if let Some(ids) = &filters.tag_ids {
        if !ids.is_empty() {
            // AND 语义：选了「工作」+「重要」= 两个标签都得有。
            // 用计数子查询而非多个 EXISTS —— 后者条件数随标签数线性膨胀。
            let list = ids
                .iter()
                .map(|i| i.to_string())
                .collect::<Vec<_>>()
                .join(",");
            sql.push_str(&format!(
                " AND (SELECT COUNT(DISTINCT nt.tag_id) FROM note_tags nt
                       WHERE nt.note_id = n.id AND nt.tag_id IN ({})) = {}",
                list,
                ids.len()
            ));
        }
    }

    if let Some(after) = &filters.updated_after {
        sql.push_str(&format!(" AND n.updated_at >= ?{}", idx));
        binds.push(after.clone());
        idx += 1;
    }
    if let Some(before) = &filters.updated_before {
        sql.push_str(&format!(" AND n.updated_at <= ?{}", idx));
        binds.push(before.clone());
        idx += 1;
    }

    if let Some(after) = &filters.created_after {
        sql.push_str(&format!(" AND n.created_at >= ?{}", idx));
        binds.push(after.clone());
        idx += 1;
    }
    if let Some(before) = &filters.created_before {
        sql.push_str(&format!(" AND n.created_at <= ?{}", idx));
        binds.push(before.clone());
        idx += 1;
    }

    if let Some(types) = &filters.note_types {
        if !types.is_empty() {
            let placeholders: Vec<String> = types
                .iter()
                .map(|t| {
                    let p = format!("?{}", idx);
                    binds.push(t.clone());
                    idx += 1;
                    p
                })
                .collect();
            sql.push_str(&format!(" AND n.note_type IN ({})", placeholders.join(",")));
        }
    }

    (sql, binds)
}

/// chunk_fts 检索命中的文档元信息（供统一检索拼装 `SearchResult`）
#[derive(Debug, Clone)]
pub struct ChunkSearchRow {
    pub chunk_id: i64,
    pub note_id: i64,
    pub title: String,
    pub updated_at: String,
    pub folder_id: Option<i64>,
    pub note_type: String,
    pub ext_index_only: bool,
    pub ext_rel_path: Option<String>,
    pub root_path: Option<String>,
    pub read_only: bool,
}

impl ChunkSearchRow {
    pub fn abs_path(&self) -> Option<String> {
        external_abs_path(self.root_path.clone(), self.ext_rel_path.clone())
    }
}

impl Database {
    /// chunk_fts 检索（筛选下推到 SQL），返回 chunk 命中及其文档元信息（BM25 排序）。
    ///
    /// 覆盖内部笔记与外部文档（两者共用 `note_chunks` / `chunk_fts`）；
    /// 摘要由调用方按 locator 现切正文生成（contentless FTS 不支持 `snippet()`）。
    pub fn search_chunks_with_meta(
        &self,
        fts_query: &str,
        limit: usize,
        filters: &SearchFilters,
    ) -> Result<Vec<ChunkSearchRow>, AppError> {
        let (filter_sql, filter_binds) = build_filter_clause(filters, 3);
        self.with_read_conn(|conn| {
        let match_expr = if filters.title_only == Some(true) {
            format!("title : ({})", fts_query)
        } else {
            fts_query.to_string()
        };
        let ext_only_expr = super::external_index_only_sql("n.id");
        let missing_expr = super::external_missing_sql("n.id");
        let sql = format!(
            "SELECT chunk_fts.rowid, n.id, n.title, n.updated_at, n.folder_id, n.note_type,
                    {ext_only_expr} AS ext_index_only,
                    n.ext_rel_path, m.root_path, m.read_only
               FROM chunk_fts
               JOIN note_chunks c ON c.id = chunk_fts.rowid
               JOIN notes n ON n.id = c.note_id
               LEFT JOIN external_mounts m ON m.id = n.mount_id
              WHERE chunk_fts MATCH ?1
                AND n.is_deleted = 0
                AND n.is_hidden = 0
                AND NOT {missing_expr}{filter}
              ORDER BY bm25(chunk_fts)
                     + (julianday('now') - julianday(n.updated_at)) * 0.005
              LIMIT ?2",
            filter = filter_sql
        );
        let mut stmt = conn.prepare(&sql)?;
        let mut binds: Vec<Box<dyn rusqlite::types::ToSql>> = vec![
            Box::new(match_expr),
            Box::new(limit as i64),
        ];
        binds.extend(
            filter_binds
                .into_iter()
                .map(|b| Box::new(b) as Box<dyn rusqlite::types::ToSql>),
        );
        let binds_ref: Vec<&dyn rusqlite::types::ToSql> =
            binds.iter().map(|b| b.as_ref()).collect();
        let rows = stmt
            .query_map(&*binds_ref, |row| {
                Ok(ChunkSearchRow {
                    chunk_id: row.get(0)?,
                    note_id: row.get(1)?,
                    title: row.get(2)?,
                    updated_at: row.get(3)?,
                    folder_id: row.get(4)?,
                    note_type: row.get(5)?,
                    ext_index_only: row.get::<_, Option<i32>>(6)?.unwrap_or(0) != 0,
                    ext_rel_path: row.get(7)?,
                    root_path: row.get(8)?,
                    read_only: row.get::<_, Option<i32>>(9)?.unwrap_or(0) != 0,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
        })
    }
}

/// 挂载根 + POSIX 相对路径 → 平台绝对路径。普通文档（root/rel 任一为空）返回 None。
fn external_abs_path(root: Option<String>, rel: Option<String>) -> Option<String> {
    let (root, rel) = (root?, rel?);
    let mut path = std::path::PathBuf::from(root);
    for part in rel.split('/').filter(|p| !p.is_empty()) {
        path.push(part);
    }
    Some(path.to_string_lossy().to_string())
}
