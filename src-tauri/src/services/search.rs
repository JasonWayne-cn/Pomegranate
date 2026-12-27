//! 搜索服务
//!
//! 统一检索路径（`search_filtered_unified`）：优先走 `chunk_fts`（覆盖内部笔记与外部文档），
//! 命中后按 locator 现切正文生成 `<mark>` 摘要；无命中时回退旧 `notes_fts` / LIKE 链路，
//! 让尚未建立 chunk 的历史数据仍可被搜到。

use std::collections::HashSet;
use std::path::Path;

use crate::database::{cjk, Database};
use crate::error::AppError;
use crate::models::{SearchFilters, SearchResult};
use crate::services::chunk_search;
use crate::services::doc_text::DocTextService;

/// 搜索服务
pub struct SearchService;

impl SearchService {
    /// 兼容旧调用：无筛选条件的搜索（旧链路）。
    pub fn search(
        db: &Database,
        query: &str,
        limit: Option<usize>,
    ) -> Result<Vec<SearchResult>, AppError> {
        Self::search_filtered(db, query, limit, None)
    }

    /// 旧检索链路（`notes_fts` + LIKE 兜底）。
    ///
    /// `filters = None` 与全部维度都没勾等价，走原有行为。
    pub fn search_filtered(
        db: &Database,
        query: &str,
        limit: Option<usize>,
        filters: Option<SearchFilters>,
    ) -> Result<Vec<SearchResult>, AppError> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }

        let limit = limit.unwrap_or(50).min(200);
        let filters = filters.unwrap_or_default();

        // 传原始查询给 Database 层，由它分别处理 FTS 和 LIKE
        db.search_notes_filtered(query, limit, &filters)
    }

    /// 统一检索：优先 `chunk_fts`（内外部文档）；若库中仍有未建 chunk 的旧数据
    /// （如尚未迁移的旧挂载影子文档），合并旧检索结果按文档 id 去重，避免漏召回。
    pub fn search_filtered_unified(
        db: &Database,
        app_data_dir: &Path,
        query: &str,
        limit: Option<usize>,
        filters: Option<SearchFilters>,
    ) -> Result<Vec<SearchResult>, AppError> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }

        let limit = limit.unwrap_or(50).min(200);
        let filters = filters.unwrap_or_default();
        if filters.has_empty_selection() {
            return Ok(Vec::new());
        }

        let mut hits = Self::search_chunks(db, app_data_dir, query, limit, &filters)?;

        // 旧数据兜底：存在未建 chunk 的非空笔记（旧挂载影子文档等）时合并旧检索
        let has_legacy = db.has_notes_without_chunks().unwrap_or(true);
        if has_legacy && hits.len() < limit {
            let legacy = db.search_notes_filtered(query, limit, &filters)?;
            let mut seen: HashSet<i64> = hits.iter().map(|h| h.id).collect();
            for l in legacy {
                if hits.len() >= limit {
                    break;
                }
                if seen.insert(l.id) {
                    hits.push(l);
                }
            }
        }
        Ok(hits)
    }

    fn search_chunks(
        db: &Database,
        app_data_dir: &Path,
        query: &str,
        limit: usize,
        filters: &SearchFilters,
    ) -> Result<Vec<SearchResult>, AppError> {
        let Some(match_expr) = cjk::build_fts_match_query(query) else {
            return Ok(Vec::new());
        };
        let groups = cjk::expand_query(query);
        // 同一文档可能命中多个 chunk，多取一些再按文档去重/过滤
        let fetch_limit = limit.saturating_mul(4).max(limit);
        let rows = db.search_chunks_with_meta(&match_expr, fetch_limit, filters)?;
        let terms = chunk_search::collect_query_terms(query);

        let mut accepted_notes: HashSet<i64> = HashSet::new();
        let mut out: Vec<SearchResult> = Vec::with_capacity(limit);

        for row in rows {
            let Some(chunk) = db.get_chunk(row.chunk_id)? else {
                continue;
            };
            let text = DocTextService::chunk_text(db, app_data_dir, &chunk).unwrap_or_default();

            if !groups.is_empty() {
                let hay = format!("{} {} {}", row.title, chunk.heading, text);
                if !chunk_search::passes_groups(&groups, &hay) {
                    continue;
                }
            }
            if !accepted_notes.insert(row.note_id) {
                continue;
            }

            out.push(SearchResult {
                id: row.note_id,
                title: row.title.clone(),
                snippet: chunk_search::make_snippet(&text, &terms, 160),
                updated_at: row.updated_at.clone(),
                folder_id: row.folder_id,
                note_type: row.note_type.clone(),
                abs_path: row.abs_path(),
                ext_index_only: row.ext_index_only,
                read_only: row.read_only,
            });
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::NoteInput;
    use crate::services::doc_import::DocImportService;
    use crate::services::note::NoteService;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "pomegranate-search-{}-{}-{}",
            tag,
            std::process::id(),
            n
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn unified_search_hits_internal_and_external_documents() {
        let db = Database::init(":memory:").unwrap();
        let app_data = temp_dir("app");
        let inbox = temp_dir("inbox");

        // 内部笔记（NoteService::create 自动建 chunk）
        let internal = NoteService::create(
            &db,
            &NoteInput {
                title: "内部笔记".into(),
                content: "# 标题\nchunksearchtoken 本地说明\n".into(),
                folder_id: None,
            },
        )
        .unwrap();

        // 外部文档（导入为 external 并建 chunk）
        let src = inbox.join("资料.md");
        std::fs::write(&src, "# 资料\nexternaltoken 部署说明\n").unwrap();
        let imported = DocImportService::import_external(&db, &app_data, &src, None).unwrap();

        let hits = SearchService::search_filtered_unified(
            &db,
            &app_data,
            "chunksearchtoken",
            Some(10),
            None,
        )
        .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, internal.id);
        assert!(hits[0].snippet.contains("<mark>chunksearchtoken</mark>"));

        let hits = SearchService::search_filtered_unified(
            &db,
            &app_data,
            "externaltoken",
            Some(10),
            None,
        )
        .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, imported.note_id);

        // n-gram 展开召回不连续中文
        let hits = SearchService::search_filtered_unified(
            &db,
            &app_data,
            "本地说明",
            Some(10),
            None,
        )
        .unwrap();
        assert!(hits.iter().any(|h| h.id == internal.id));

        let _ = std::fs::remove_dir_all(&app_data);
        let _ = std::fs::remove_dir_all(&inbox);
    }

    #[test]
    fn unified_search_falls_back_to_legacy_for_unchunked_notes() {
        let db = Database::init(":memory:").unwrap();
        let app_data = temp_dir("app");

        // 直接 db.create_note：没有建 chunk，模拟历史数据
        let legacy = db
            .create_note(&NoteInput {
                title: "历史文档".into(),
                content: "legacyuniquetoken 旧数据".into(),
                folder_id: None,
            })
            .unwrap();
        assert_eq!(db.count_note_chunks(legacy.id).unwrap(), 0);

        let hits = SearchService::search_filtered_unified(
            &db,
            &app_data,
            "legacyuniquetoken",
            Some(10),
            None,
        )
        .unwrap();
        assert!(
            hits.iter().any(|h| h.id == legacy.id),
            "chunk 无命中应回退旧检索"
        );

        let _ = std::fs::remove_dir_all(&app_data);
    }

    #[test]
    fn unified_search_respects_filters() {
        let db = Database::init(":memory:").unwrap();
        let app_data = temp_dir("app");

        let note = NoteService::create(
            &db,
            &NoteInput {
                title: "筛选测试".into(),
                content: "filtertoken 正文".into(),
                folder_id: None,
            },
        )
        .unwrap();

        // note_types 命中
        let filters = SearchFilters {
            note_types: Some(vec!["markdown".into()]),
            ..Default::default()
        };
        let hits = SearchService::search_filtered_unified(
            &db,
            &app_data,
            "filtertoken",
            Some(10),
            Some(filters),
        )
        .unwrap();
        assert!(hits.iter().any(|h| h.id == note.id));

        // note_types 不匹配 → 空
        let filters = SearchFilters {
            note_types: Some(vec!["whiteboard".into()]),
            ..Default::default()
        };
        let hits = SearchService::search_filtered_unified(
            &db,
            &app_data,
            "filtertoken",
            Some(10),
            Some(filters),
        )
        .unwrap();
        assert!(hits.is_empty());

        // title_only：正文里的词不应命中
        let filters = SearchFilters {
            title_only: Some(true),
            ..Default::default()
        };
        let hits = SearchService::search_filtered_unified(
            &db,
            &app_data,
            "filtertoken",
            Some(10),
            Some(filters),
        )
        .unwrap();
        assert!(hits.is_empty());

        // 但标题词能命中
        let hits = SearchService::search_filtered_unified(
            &db,
            &app_data,
            "筛选测试",
            Some(10),
            Some(SearchFilters { title_only: Some(true), ..Default::default() }),
        )
        .unwrap();
        assert!(hits.iter().any(|h| h.id == note.id));

        let _ = std::fs::remove_dir_all(&app_data);
    }

    #[test]
    fn chunk_index_updates_visible_in_unified_search() {
        let db = Database::init(":memory:").unwrap();
        let app_data = temp_dir("app");

        let note = NoteService::create(
            &db,
            &NoteInput {
                title: "更新".into(),
                content: "oldtoken 内容".into(),
                folder_id: None,
            },
        )
        .unwrap();
        NoteService::update(
            &db,
            note.id,
            &NoteInput {
                title: "更新".into(),
                content: "newtoken 内容".into(),
                folder_id: None,
            },
        )
        .unwrap();

        let old = SearchService::search_filtered_unified(&db, &app_data, "oldtoken", Some(10), None)
            .unwrap();
        assert!(old.iter().all(|h| h.id != note.id));
        let new = SearchService::search_filtered_unified(&db, &app_data, "newtoken", Some(10), None)
            .unwrap();
        assert!(new.iter().any(|h| h.id == note.id));

        let _ = std::fs::remove_dir_all(&app_data);
    }

    #[test]
    fn unified_search_merges_legacy_results_when_chunk_hits_exist() {
        let db = Database::init(":memory:").unwrap();
        let app_data = temp_dir("app");

        // 有 chunk 的新数据
        let chunked = NoteService::create(
            &db,
            &NoteInput {
                title: "新文档".into(),
                content: "mergetoken 新数据".into(),
                folder_id: None,
            },
        )
        .unwrap();
        // 未建 chunk 的旧数据（模拟旧挂载影子文档）
        let legacy = db
            .create_note(&NoteInput {
                title: "旧影子".into(),
                content: "mergetoken 旧数据".into(),
                folder_id: None,
            })
            .unwrap();
        assert_eq!(db.count_note_chunks(legacy.id).unwrap(), 0);
        assert!(db.has_notes_without_chunks().unwrap());

        let hits =
            SearchService::search_filtered_unified(&db, &app_data, "mergetoken", Some(10), None)
                .unwrap();
        let ids: Vec<i64> = hits.iter().map(|h| h.id).collect();
        assert!(ids.contains(&chunked.id), "chunk 命中应保留: {:?}", ids);
        assert!(ids.contains(&legacy.id), "旧数据也应合并进来: {:?}", ids);

        let _ = std::fs::remove_dir_all(&app_data);
    }
}
