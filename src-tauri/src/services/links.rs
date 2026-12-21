use crate::database::Database;
use crate::error::AppError;
use crate::models::{GraphData, NoteLink, NoteLinkSummary, WikiLinkSuggestItem};

pub struct LinkService;

impl LinkService {
    pub fn sync_links(db: &Database, source_id: i64, target_ids: Vec<i64>) -> Result<(), AppError> {
        db.sync_note_links(source_id, target_ids)
    }

    pub fn get_backlinks(db: &Database, note_id: i64) -> Result<Vec<NoteLink>, AppError> {
        db.get_backlinks(note_id)
    }

    /// 批量入链数（文档列表「链入 N」）。超过 500 截断防 SQL 变量过多
    pub fn get_backlink_counts(
        db: &Database,
        note_ids: Vec<i64>,
    ) -> Result<Vec<(i64, i64)>, AppError> {
        let ids: Vec<i64> = note_ids.into_iter().take(500).collect();
        db.get_backlink_counts(&ids)
    }

    /// 当前文档的链接全貌（出链 + 入链 + 断链），编辑器底部状态条用
    pub fn get_link_summary(db: &Database, note_id: i64) -> Result<NoteLinkSummary, AppError> {
        db.get_note_link_summary(note_id)
    }

    /// 从正文重新解析 `[[wiki]]` 并同步出链（日记页保存后调用）
    pub fn rebuild_links(db: &Database, note_id: i64, content: &str) -> Result<(), AppError> {
        db.rebuild_note_links_from_content(note_id, content)
    }

    pub fn find_note_id_by_title_loose(
        db: &Database,
        title: &str,
    ) -> Result<Option<i64>, AppError> {
        db.find_note_id_by_title_loose(title)
    }

    pub fn search_link_targets(
        db: &Database,
        keyword: &str,
        limit: usize,
    ) -> Result<Vec<WikiLinkSuggestItem>, AppError> {
        db.search_notes_by_title(keyword, limit)
    }

    pub fn get_graph_data(db: &Database, folder_id: Option<i64>) -> Result<GraphData, AppError> {
        db.get_graph_data(folder_id)
    }
}
