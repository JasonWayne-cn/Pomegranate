//! 导入资料文档为 external 文档（SAG 双轨索引内核）
//!
//! 已拍板：PDF / Word / Excel / EPUB / CSV 等导入资料一律作为 external 文档——
//! 原文件是唯一真相，抽取产物落 `.converted/`，`notes.content` 不镜像正文。
//!
//! 流程：
//! 1. 拷入内置托管根（`app_data/sources`，`external_mounts.builtin = 1`）；
//! 2. 建 `notes` 业务行 + `documents` 元数据行；
//! 3. 立即切块建 FTS（`DocIndexService::index_file`）。

use std::path::Path;

use serde::Serialize;

use crate::database::Database;
use crate::error::AppError;
use crate::models::{DocumentRecord, NoteInput};
use crate::services::doc_conversion::{normalized_source_type, DocConversionService};
use crate::services::doc_indexer::DocIndexService;
use crate::services::hash::sha256_file_hex;
use crate::services::import::read_file_mtime;
use crate::services::safe_filename;
use crate::services::source_file::SourceFileService;

/// 导入结果（供 IPC / 调用方使用）
#[derive(Debug, Clone, Serialize)]
pub struct ExternalImportOutcome {
    pub note_id: i64,
    pub root_id: i64,
    pub rel_path: String,
    pub source_path: String,
    pub source_type: String,
    /// true = 命中已有内容相同的资料（复用，不新建文档）
    pub deduplicated: bool,
}

pub struct DocImportService;

impl DocImportService {
    /// 导入单个资料文件为 external 文档。
    ///
    /// 相同内容已存在于内置根时复用已有文档（`deduplicated = true`）。
    pub fn import_external(
        db: &Database,
        app_data_dir: &Path,
        source_path: &Path,
        folder_id: Option<i64>,
    ) -> Result<ExternalImportOutcome, AppError> {
        if !source_path.is_file() {
            return Err(AppError::NotFound(format!(
                "文件不存在: {}",
                source_path.display()
            )));
        }
        let source_type = normalized_source_type("", source_path);
        if !DocConversionService::is_text_type(&source_type)
            && !DocConversionService::is_binary_type(&source_type)
        {
            return Err(AppError::Custom(format!(
                "不支持的文件类型: .{} ({})",
                source_type,
                source_path.display()
            )));
        }

        let root_dir = SourceFileService::sources_dir(app_data_dir);
        std::fs::create_dir_all(&root_dir)?;
        let root_id = db.ensure_builtin_root(
            &root_dir.to_string_lossy(),
            "内置资料库",
        )?;

        let stem_raw = source_path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "未命名".to_string());

        // 拷入内置根（同名同内容复用，同名不同内容自动加 -N 后缀）
        let dst = safe_filename::save_unique_from_path(&root_dir, &stem_raw, &source_type, source_path)?;
        let rel_path = dst
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        if rel_path.is_empty() {
            return Err(AppError::Custom("资料落盘路径异常".into()));
        }
        let abs = dst.to_string_lossy().to_string();
        let source_hash = sha256_file_hex(&dst)
            .map_err(|e| AppError::Custom(format!("计算源文件哈希失败: {}", e)))?;

        // 命中已有文档（同路径同内容）→ 复用
        if let Some(existing) = db.find_document_by_root_rel(Some(root_id), &rel_path)? {
            if existing.source_hash == source_hash && existing.status != "missing" {
                // 补齐 legacy 兼容字段（老数据可能缺）
                let _ = db.set_note_source_file_legacy(existing.note_id, &abs, &source_type);
                // 尽量补齐索引（若上次失败）
                if existing.index_status != "ok" {
                    let _ = DocIndexService::index_file(
                        db, app_data_dir, Some(root_id), &root_dir, &dst, true,
                    );
                }
                return Ok(ExternalImportOutcome {
                    note_id: existing.note_id,
                    root_id,
                    rel_path,
                    source_path: abs,
                    source_type,
                    deduplicated: true,
                });
            }
        }

        // 新建业务行 + 元数据行
        let note = db.create_note(&NoteInput {
            title: stem_raw,
            content: String::new(),
            folder_id,
        })?;
        db.mark_note_external(note.id)?;
        db.set_note_source_file_legacy(note.id, &abs, &source_type)?;

        let size = std::fs::metadata(&dst).map(|m| m.len() as i64).unwrap_or(0);
        let mtime = read_file_mtime(&dst).unwrap_or(0);
        db.upsert_document(&DocumentRecord {
            note_id: note.id,
            root_id: Some(root_id),
            rel_path: rel_path.clone(),
            source_path: abs.clone(),
            source_type: source_type.clone(),
            source_hash,
            mtime,
            size,
            status: "ok".into(),
            index_status: "pending".into(),
            index_error: None,
            indexed_at: None,
        })?;

        // 立即建索引（失败保留文档行并标记 failed）
        DocIndexService::index_file(db, app_data_dir, Some(root_id), &root_dir, &dst, true)?;

        Ok(ExternalImportOutcome {
            note_id: note.id,
            root_id,
            rel_path,
            source_path: abs,
            source_type,
            deduplicated: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "pomegranate-doc-import-{}-{}-{}",
            tag,
            std::process::id(),
            n
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn imports_text_document_as_external() {
        let db = Database::init(":memory:").unwrap();
        let app_data = temp_dir("app");
        let inbox = temp_dir("inbox");
        let src = inbox.join("资料.md");
        std::fs::write(&src, "# 标题\n正文 alpha 内容 #标签\n").unwrap();

        let out = DocImportService::import_external(&db, &app_data, &src, None).unwrap();
        assert!(!out.deduplicated);
        assert!(Path::new(&out.source_path).is_file(), "源文件应落入内置根");
        assert_eq!(out.source_type, "md");
        assert!(src.is_file(), "原始选择文件不动");

        let note = db.get_note(out.note_id).unwrap().unwrap();
        assert_eq!(note.content, "", "external 文档不镜像正文");
        assert_eq!(
            note.source_file_type.as_deref(),
            Some("md"),
            "legacy source_file_type 应回填（前端只读/图标兼容）"
        );
        assert_eq!(
            note.source_file_path.as_deref(),
            Some(out.source_path.as_str()),
            "legacy source_file_path 应指向内置根副本（查看器兼容）"
        );
        let rec = db.get_document(out.note_id).unwrap().unwrap();
        assert_eq!(rec.root_id, Some(out.root_id));
        assert_eq!(rec.index_status, "ok");
        assert_eq!(rec.rel_path, out.rel_path);
        assert!(
            db.find_external_note(out.root_id, &out.rel_path)
                .unwrap()
                .is_none(),
            "内置托管根导入文档不应回填 legacy 挂载身份（避免旧挂载 UI 误判为挂载影子）"
        );

        assert!(db.count_note_chunks(out.note_id).unwrap() >= 1);

        // 相同内容再次导入 → 复用
        let again = DocImportService::import_external(&db, &app_data, &src, None).unwrap();
        assert!(again.deduplicated);
        assert_eq!(again.note_id, out.note_id);

        let _ = std::fs::remove_dir_all(&app_data);
        let _ = std::fs::remove_dir_all(&inbox);
    }

    #[test]
    fn rejects_unsupported_type_and_missing_file() {
        let db = Database::init(":memory:").unwrap();
        let app_data = temp_dir("app");
        let inbox = temp_dir("inbox");
        let bad = inbox.join("a.xyz");
        std::fs::write(&bad, "x").unwrap();
        assert!(DocImportService::import_external(&db, &app_data, &bad, None).is_err());
        assert!(DocImportService::import_external(
            &db,
            &app_data,
            &inbox.join("missing.md"),
            None
        )
        .is_err());
        let _ = std::fs::remove_dir_all(&app_data);
        let _ = std::fs::remove_dir_all(&inbox);
    }
}
