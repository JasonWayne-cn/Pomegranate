//! 统一文档文本读取接口（SAG 双轨索引内核）
//!
//! - 外部文档：按 `documents` 元数据读磁盘原文（文本类）或 `.converted/` 转换产物（二进制）；
//! - 内部笔记：读 `notes.content`；
//! - chunk 正文按 `note_chunks.locator`（字节区间 / 行区间）现切，不重复落盘。

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::database::Database;
use crate::error::AppError;
use crate::models::{ChunkLocator, DocumentChunk};
use crate::services::doc_conversion::DocConversionService;

/// 进程级 data_dir：供没有 AppState 的外围业务（AI / 白板摘要等）读取外部文档。
static GLOBAL_DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

pub struct DocTextService;

fn extract_lines(text: &str, start_line: usize, end_line: usize) -> String {
    let s = start_line.max(1);
    let e = end_line.max(s);
    text.lines()
        .skip(s - 1)
        .take(e - s + 1)
        .collect::<Vec<_>>()
        .join("\n")
}

impl DocTextService {
    /// 注入进程级 data_dir（在 lib.rs setup 中调用一次）
    pub fn init_data_dir(dir: &Path) {
        let _ = GLOBAL_DATA_DIR.set(dir.to_path_buf());
    }

    pub fn global_data_dir() -> Option<&'static Path> {
        GLOBAL_DATA_DIR.get().map(|p| p.as_path())
    }

    /// 统一全文读取（外围业务用，无需调用方传 data_dir）
    ///
    /// - 内部笔记：直接读 `notes.content`
    /// - 外部文档：用全局 `data_dir` 解析转换产物；未初始化时文本类直接读磁盘原文
    pub fn full_text_anywhere(db: &Database, note_id: i64) -> Result<String, AppError> {
        if db.get_document(note_id)?.is_none() {
            let note = db
                .get_note(note_id)?
                .ok_or_else(|| AppError::NotFound(format!("文档 {} 不存在", note_id)))?;
            if note.note_type == crate::models::note_type::WHITEBOARD {
                return Ok(db.get_note_search_text(note_id)?.unwrap_or_default());
            }
            return Ok(note.content);
        }
        if let Some(dir) = Self::global_data_dir() {
            return Self::read_full_text(db, dir, note_id);
        }
        // 全局 data_dir 未初始化（如单测 / 早期调用）：仅文本类可直接读源文件
        if let Some(rec) = db.get_document(note_id)? {
            if DocConversionService::is_text_type(&rec.source_type) {
                return crate::services::import::read_text_auto_encoding(Path::new(&rec.source_path));
            }
        }
        Err(AppError::Custom(
            "数据目录未初始化，无法读取外部文档转换产物".into(),
        ))
    }

    /// 读取文档全文（外部文档 → 磁盘/转换产物；内部笔记 → notes.content）
    pub fn read_full_text(
        db: &Database,
        app_data_dir: &Path,
        note_id: i64,
    ) -> Result<String, AppError> {
        if let Some(rec) = db.get_document(note_id)? {
            let path = Path::new(&rec.source_path);
            return DocConversionService::load_text(
                db,
                app_data_dir,
                path,
                &rec.source_type,
                &rec.source_hash,
            );
        }
        let note = db
            .get_note(note_id)?
            .ok_or_else(|| AppError::NotFound(format!("文档 {} 不存在", note_id)))?;
        if note.note_type == crate::models::note_type::WHITEBOARD {
            return Ok(db.get_note_search_text(note_id)?.unwrap_or_default());
        }
        Ok(note.content)
    }

    /// 按 chunk 定位从全文现切片段
    pub fn chunk_text(
        db: &Database,
        app_data_dir: &Path,
        chunk: &DocumentChunk,
    ) -> Result<String, AppError> {
        let full = Self::read_full_text(db, app_data_dir, chunk.note_id)?;
        let loc: ChunkLocator = serde_json::from_str(&chunk.locator).unwrap_or_default();

        if let (Some(s), Some(e)) = (loc.byte_start, loc.byte_end) {
            if s <= e
                && e <= full.len()
                && full.is_char_boundary(s)
                && full.is_char_boundary(e)
            {
                return Ok(full[s..e].to_string());
            }
        }
        if let (Some(ls), Some(le)) = (loc.line_start, loc.line_end) {
            return Ok(extract_lines(&full, ls, le));
        }
        Ok(full)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::doc_indexer::DocIndexService;
    use crate::models::NoteInput;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "pomegranate-doc-text-{}-{}-{}",
            tag,
            std::process::id(),
            n
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn external_document_reads_slice_by_locator() {
        let db = Database::init(":memory:").unwrap();
        let root = temp_dir("root");
        let app_data = temp_dir("app");
        let file = root.join("a.md");
        std::fs::write(&file, "# 标题\n第一段 alpha\n\n## 第二节\n第二段 beta\n").unwrap();

        let out = DocIndexService::index_file(&db, &app_data, None, &root, &file, false).unwrap();
        let full = DocTextService::read_full_text(&db, &app_data, out.note_id).unwrap();
        assert!(full.contains("alpha"));

        let chunks = db.list_note_chunks(out.note_id).unwrap();
        assert!(!chunks.is_empty());
        for c in &chunks {
            let text = DocTextService::chunk_text(&db, &app_data, c).unwrap();
            assert!(!text.is_empty());
            assert!(full.contains(&text) || text == full);
        }
        let second = chunks
            .iter()
            .find(|c| c.heading.contains("第二节"))
            .unwrap();
        let second_text = DocTextService::chunk_text(&db, &app_data, second).unwrap();
        assert!(second_text.contains("beta"));

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    #[test]
    fn full_text_anywhere_reads_external_text_doc() {
        let db = Database::init(":memory:").unwrap();
        let root = temp_dir("root-any");
        let app_data = temp_dir("app-any");
        let file = root.join("x.md");
        std::fs::write(&file, "外部正文 anywheretoken").unwrap();
        let out = DocIndexService::index_file(&db, &app_data, None, &root, &file, false).unwrap();
        let text = DocTextService::full_text_anywhere(&db, out.note_id).unwrap();
        assert!(text.contains("anywheretoken"));

        // 内部笔记走 notes.content
        let note = db
            .create_note(&NoteInput {
                title: "内部".into(),
                content: "内部正文".into(),
                folder_id: None,
            })
            .unwrap();
        assert_eq!(
            DocTextService::full_text_anywhere(&db, note.id).unwrap(),
            "内部正文"
        );

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    #[test]
    fn internal_note_reads_notes_content() {
        let db = Database::init(":memory:").unwrap();
        let dir = temp_dir("internal");
        let note = db
            .create_note(&NoteInput {
                title: "内部".into(),
                content: "第一行\n第二行".into(),
                folder_id: None,
            })
            .unwrap();
        let full = DocTextService::read_full_text(&db, &dir, note.id).unwrap();
        assert_eq!(full, "第一行\n第二行");

        let chunk = DocumentChunk {
            id: 1,
            note_id: note.id,
            chunk_index: 0,
            source_type: "md".into(),
            heading: String::new(),
            locator: r#"{"line_start":2,"line_end":2}"#.into(),
            start_line: Some(2),
            end_line: Some(2),
            content_hash: String::new(),
        };
        assert_eq!(
            DocTextService::chunk_text(&db, &dir, &chunk).unwrap(),
            "第二行"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
