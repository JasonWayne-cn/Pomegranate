//! 外部文档索引内核（SAG 双轨索引内核）
//!
//! 单个文件的三级增量判定：
//! 1. `mtime`、`size` 未变且 hash 相同 → 跳过；
//! 2. hash 未变、仅 `mtime`/`size` 变 → 只更新元数据（touched）；
//! 3. hash 变了 / 强制重建 → 重新读取正文、切块、重建 FTS。
//!
//! 正文唯一真相是磁盘文件：`notes.content` 不写入，`documents` 存元数据，
//! `note_chunks` 只存定位，`chunk_fts` 只存倒排。

use std::path::Path;

use crate::database::Database;
use crate::error::AppError;
use crate::models::{DocumentRecord, NoteInput};
use crate::services::chunker::Chunker;
use crate::services::doc_conversion::{normalized_source_type, DocConversionService};
use crate::services::hash::sha256_file_hex;
use crate::services::import::read_file_mtime;

/// 单文件索引结果
#[derive(Debug, Clone)]
pub struct IndexOutcome {
    /// skipped / touched / indexed / updated
    pub action: &'static str,
    pub note_id: i64,
    /// 本次重建的 chunk 数（skipped / touched 为 0）
    pub chunks: usize,
}

pub struct DocIndexService;

fn rel_path_of(root: &Path, file: &Path) -> String {
    match file.strip_prefix(root) {
        Ok(p) => p
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => file
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default(),
    }
}

/// 计算文件相对根的 POSIX 路径（与 `documents.rel_path` 同口径）
pub fn relative_path(root: &Path, file: &Path) -> String {
    rel_path_of(root, file)
}

/// 是否为可索引的文档类型（文本类或受支持的二进制类型）
pub fn is_indexable_path(file: &Path) -> bool {
    let st = normalized_source_type("", file);
    DocConversionService::is_text_type(&st) || DocConversionService::is_binary_type(&st)
}

fn file_stem_or_default(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "未命名".to_string())
}

fn derive_title(file_path: &Path, source_type: &str, text: &str) -> String {
    if DocConversionService::is_text_type(source_type) {
        if let (Some(fm), _) = crate::services::markdown::parse_frontmatter(text) {
            if let Some(t) = fm.title {
                let t = t.trim();
                if !t.is_empty() {
                    return t.to_string();
                }
            }
        }
    }
    file_stem_or_default(file_path)
}

fn sync_tags_and_links(db: &Database, note_id: i64, text: &str) {
    let (fm, body) = crate::services::markdown::parse_frontmatter(text);
    let mut tags: Vec<String> = fm.map(|f| f.tags).unwrap_or_default();
    tags.extend(crate::services::import::extract_inline_hashtags(&body));
    if let Err(e) = db.sync_note_tags(note_id, &tags) {
        log::warn!("[indexer] 同步标签失败 note={}: {}", note_id, e);
    }
    if let Err(e) = db.rebuild_note_links_from_content(note_id, &body) {
        log::warn!("[indexer] 重建双链失败 note={}: {}", note_id, e);
    }
}

impl DocIndexService {
    /// 索引一个外部文件（增量判定）。
    ///
    /// `root_id` 为文档所属根（外部挂载 / 内置托管根）；`root_path` 用于计算 `rel_path`。
    /// `force = true` 时跳过增量判定，强制重切块、重建 FTS。
    pub fn index_file(
        db: &Database,
        app_data_dir: &Path,
        root_id: Option<i64>,
        root_path: &Path,
        file_path: &Path,
        force: bool,
    ) -> Result<IndexOutcome, AppError> {
        let source_type = normalized_source_type("", file_path);
        if !DocConversionService::is_text_type(&source_type)
            && !DocConversionService::is_binary_type(&source_type)
        {
            return Err(AppError::Custom(format!(
                "不支持的文档类型: {} ({})",
                source_type,
                file_path.display()
            )));
        }

        let meta = std::fs::metadata(file_path)
            .map_err(|e| AppError::Custom(format!("读取文件元数据失败 {}: {}", file_path.display(), e)))?;
        let size = meta.len() as i64;
        let mtime = read_file_mtime(file_path).unwrap_or(0);
        let rel_path = rel_path_of(root_path, file_path);

        let existing = db.find_document_by_root_rel(root_id, &rel_path)?;
        // 快速路径：mtime/size 未变且已建有效索引 → 无需再算哈希（大库启动对账省大量 I/O）
        if let Some(rec) = &existing {
            if !force
                && rec.index_status == "ok"
                && rec.status == "ok"
                && !rec.source_hash.is_empty()
                && rec.mtime == mtime
                && rec.size == size
            {
                return Ok(IndexOutcome {
                    action: "skipped",
                    note_id: rec.note_id,
                    chunks: 0,
                });
            }
        }

        let source_hash = sha256_file_hex(file_path)
            .map_err(|e| AppError::Custom(format!("计算文件哈希失败 {}: {}", file_path.display(), e)))?;

        if let Some(rec) = existing {
            let unchanged_hash = rec.source_hash == source_hash && !force;
            if unchanged_hash && rec.index_status == "ok" {
                // hash 未变，仅 mtime/size 变 → 只更新元数据
                db.touch_document_fingerprint(rec.note_id, mtime, size)?;
                return Ok(IndexOutcome {
                    action: "touched",
                    note_id: rec.note_id,
                    chunks: 0,
                });
            }

            // hash 变了 / 强制重建 / 上次索引失败 → 重新索引
            return Self::build_index(
                db,
                app_data_dir,
                rec.note_id,
                file_path,
                &source_type,
                &source_hash,
                mtime,
                size,
                "updated",
            );
        }

        // 旧挂载影子文档接管（M1 双写过渡）：同一挂载根下已有 `mount_id + ext_rel_path`
        // 的影子 note 时复用其 note_id，避免业务行（标签/双链/文件夹）分裂成两份。
        let shadow = match root_id {
            Some(rid) => db.find_external_note(rid, &rel_path)?,
            None => None,
        };
        let note_id = if let Some(row) = shadow {
            db.mark_note_external(row.id)?;
            row.id
        } else {
            // 新文档：创建 business note 行
            let title = file_stem_or_default(file_path);
            let note = db.create_note(&NoteInput {
                title,
                content: String::new(),
                folder_id: None,
            })?;
            db.mark_note_external(note.id)?;
            note.id
        };
        if let Some(rid) = root_id {
            // 内置托管根（导入资料）不写 legacy 挂载身份/镜像文件夹，
            // 避免被旧挂载 UI 当成外部影子文档（标签写回等会被误拒）。
            if !db.is_builtin_root(rid).unwrap_or(false) {
                // 双写：回填 legacy 挂载身份列，旧挂载扫描/文件树可定位同一行
                let _ = db.set_note_mount_identity(note_id, rid, &rel_path);
                // M3：挂载根下的新文档归入镜像文件夹，保持旧文档树结构
                if let Ok(Some(mount)) = db.get_external_mount_by_id(rid) {
                    if let Some(root_folder) = mount.root_folder_id {
                        let parent = rel_path
                            .rsplit_once('/')
                            .map(|(p, _)| p.to_string())
                            .unwrap_or_default();
                        if let Ok(folder_id) =
                            db.ensure_external_folder(rid, Some(root_folder), &parent)
                        {
                            if folder_id.is_some() {
                                let _ = db.move_note_to_folder(note_id, folder_id);
                            }
                        }
                    }
                }
            }
        }
        db.upsert_document(&DocumentRecord {
            note_id,
            root_id,
            rel_path,
            source_path: file_path.to_string_lossy().to_string(),
            source_type: source_type.clone(),
            source_hash: source_hash.clone(),
            mtime,
            size,
            status: "ok".into(),
            index_status: "pending".into(),
            index_error: None,
            indexed_at: None,
        })?;

        Self::build_index(
            db,
            app_data_dir,
            note_id,
            file_path,
            &source_type,
            &source_hash,
            mtime,
            size,
            "indexed",
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build_index(
        db: &Database,
        app_data_dir: &Path,
        note_id: i64,
        file_path: &Path,
        source_type: &str,
        source_hash: &str,
        mtime: i64,
        size: i64,
        action: &'static str,
    ) -> Result<IndexOutcome, AppError> {
        // 兼容字段：仅内置托管根（导入资料的副本）回填 legacy source_file_path，
        // 避免永久删除文档时误删用户挂载目录里的原文件。
        let is_builtin = db
            .get_document(note_id)?
            .and_then(|d| d.root_id)
            .map(|rid| db.is_builtin_root(rid).unwrap_or(false))
            .unwrap_or(false);
        let is_binary = DocConversionService::is_binary_type(source_type);

        let text = match DocConversionService::load_text(
            db,
            app_data_dir,
            file_path,
            source_type,
            source_hash,
        ) {
            Ok(t) => t,
            Err(e) => {
                let err = e.to_string();
                let _ = db.set_document_index_status(note_id, "failed", Some(&err));
                if !is_builtin {
                    let _ = db.sync_note_external_index_meta(
                        note_id, source_hash, mtime, size, "failed", Some(&err), is_binary,
                    );
                }
                return Err(e);
            }
        };

        let title = derive_title(file_path, source_type, &text);
        let chunks = Chunker::chunk(source_type, &text);
        let chunk_count = chunks.len();

        db.update_external_note_title(note_id, &title)?;
        if is_builtin {
            let _ = db.set_note_source_file_legacy(
                note_id,
                &file_path.to_string_lossy(),
                source_type,
            );
        } else {
            let _ = db.set_note_source_file_type(note_id, source_type);
            // M3 双写：回填 legacy ext_* 指纹/状态（旧挂载 UI 读取），二进制标记 index-only
            let _ = db.sync_note_external_index_meta(
                note_id, source_hash, mtime, size, "ok", None, is_binary,
            );
        }
        sync_tags_and_links(db, note_id, &text);
        db.replace_note_chunks(note_id, &title, &chunks)?;
        db.update_document_fingerprint(note_id, source_hash, mtime, size)?;
        db.mark_document_indexed(note_id)?;
        // chunk 已替换：重新排队 chunk 级向量（未启用 embedding 时静默忽略）
        crate::services::index_queue::enqueue_note(note_id);

        Ok(IndexOutcome {
            action,
            note_id,
            chunks: chunk_count,
        })
    }

    /// 内部笔记切块来源：白板取 `search_text`（画布纯文字），其余取正文。
    pub fn internal_note_text(
        db: &Database,
        note: &crate::models::Note,
    ) -> Result<(String, String), AppError> {
        if note.note_type == crate::models::note_type::WHITEBOARD {
            Ok((
                "txt".to_string(),
                db.get_note_search_text(note.id)?.unwrap_or_default(),
            ))
        } else {
            Ok(("md".to_string(), note.content.clone()))
        }
    }

    /// 为内部笔记（正文在 `notes.content`）重建 chunk / FTS。
    ///
    /// - 外部文档（存在 `documents` 行）走 `index_file`，这里直接跳过；
    /// - 加密笔记正文是占位符/密文，清掉旧 chunk 不索引；
    /// - 白板笔记切 `notes.search_text`（画布纯文字），而非 Excalidraw JSON；
    /// - 返回切出的 chunk 数。
    pub fn index_internal_note(db: &Database, note_id: i64) -> Result<usize, AppError> {
        if db.get_document(note_id)?.is_some() {
            return Ok(0);
        }
        let Some(note) = db.get_note(note_id)? else {
            let _ = db.delete_note_chunks(note_id);
            return Ok(0);
        };
        if note.is_encrypted {
            let _ = db.delete_note_chunks(note_id);
            return Ok(0);
        }
        let (source_type, text) = Self::internal_note_text(db, &note)?;
        let chunks = Chunker::chunk(&source_type, &text);
        let count = chunks.len();
        db.replace_note_chunks(note_id, &note.title, &chunks)?;
        Ok(count)
    }

    /// 全量重建所有内部笔记的 chunk（后台/手动触发）
    pub fn rebuild_all_internal(
        db: &Database,
        on_progress: impl FnMut(usize, usize),
    ) -> Result<usize, AppError> {
        let ids = db.list_internal_note_ids()?;
        Ok(Self::rebuild_internal_ids(db, &ids, on_progress))
    }

    /// 增量补齐未建 chunk 的非空内部笔记（启动后台自动执行）
    pub fn rebuild_internal_missing(
        db: &Database,
        on_progress: impl FnMut(usize, usize),
    ) -> Result<usize, AppError> {
        let ids = db.list_internal_note_ids_without_chunks()?;
        Ok(Self::rebuild_internal_ids(db, &ids, on_progress))
    }

    /// 逐篇重建内部 chunk：分批让出线程 + 记录耗时（大库后台重建不独占 CPU）
    fn rebuild_internal_ids(
        db: &Database,
        ids: &[i64],
        mut on_progress: impl FnMut(usize, usize),
    ) -> usize {
        let total = ids.len();
        let started = std::time::Instant::now();
        let mut ok = 0usize;
        const YIELD_EVERY: usize = 100;
        for (i, id) in ids.iter().enumerate() {
            on_progress(i + 1, total);
            match Self::index_internal_note(db, *id) {
                Ok(_) => ok += 1,
                Err(e) => log::warn!("[indexer] 内部笔记 {} 切块失败: {}", id, e),
            }
            if (i + 1) % YIELD_EVERY == 0 {
                std::thread::yield_now();
            }
        }
        log::info!(
            "[indexer] 内部笔记 chunk 重建完成: {}/{} 篇, 耗时 {}ms",
            ok,
            total,
            started.elapsed().as_millis()
        );
        ok
    }

    /// 标记文件缺失（保留索引，状态置为 missing）。
    pub fn mark_missing(
        db: &Database,
        root_id: Option<i64>,
        rel_path: &str,
    ) -> Result<Option<i64>, AppError> {
        let Some(rec) = db.find_document_by_root_rel(root_id, rel_path)? else {
            return Ok(None);
        };
        if rec.status != "missing" {
            db.set_document_status(rec.note_id, "missing")?;
            // 双写：同步 legacy 缺失标记（旧挂载 UI 读取）
            let _ = db.set_note_ext_missing(rec.note_id, true);
        }
        Ok(Some(rec.note_id))
    }

    /// 彻底移除外部文档（notes 删除级联清理 documents / chunks / FTS）。
    pub fn remove_file(
        db: &Database,
        root_id: Option<i64>,
        rel_path: &str,
    ) -> Result<bool, AppError> {
        let Some(rec) = db.find_document_by_root_rel(root_id, rel_path)? else {
            return Ok(false);
        };
        db.delete_note(rec.note_id)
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
            "pomegranate-doc-indexer-{}-{}-{}",
            tag,
            std::process::id(),
            n
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn index_file_creates_external_doc_and_chunks() {
        let db = Database::init(":memory:").unwrap();
        let root = temp_dir("root");
        let app_data = temp_dir("app");
        let file = root.join("a.md");
        std::fs::write(
            &file,
            "---\ntitle: 测试标题\n---\n# 第一章\nalpha 内容\n",
        )
        .unwrap();

        let out = DocIndexService::index_file(&db, &app_data, None, &root, &file, false).unwrap();
        assert_eq!(out.action, "indexed");
        assert!(out.chunks >= 1);
        let note_id = out.note_id;

        let rec = db.get_document(note_id).unwrap().unwrap();
        assert_eq!(rec.rel_path, "a.md");
        assert_eq!(rec.source_type, "md");
        assert_eq!(rec.status, "ok");
        assert_eq!(rec.index_status, "ok");
        assert!(!rec.source_hash.is_empty());

        {
            let conn = db.conn_lock().unwrap();
            let (title, content, kind): (String, String, String) = conn
                .query_row(
                    "SELECT title, content, kind FROM notes WHERE id = ?1",
                    [note_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap();
            assert_eq!(title, "测试标题");
            assert_eq!(content, "", "外部文档正文不落 notes.content");
            assert_eq!(kind, "external");
        }

        assert!(db.count_note_chunks(note_id).unwrap() >= 1);
        assert!(!db.search_chunk_ids("alpha", 10).unwrap().is_empty());

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    #[test]
    fn index_file_takes_over_legacy_shadow_note() {
        use crate::models::{ExternalMountInput, MountSyncScope, SyncTypeSettings};

        let db = Database::init(":memory:").unwrap();
        let root = temp_dir("takeover-root");
        let app_data = temp_dir("app");
        let file = root.join("legacy.md");
        std::fs::write(&file, "# 旧影子\nalpha 正文\n").unwrap();

        let mount = db
            .create_external_mount(&ExternalMountInput {
                name: "测试挂载".into(),
                root_path: root.to_string_lossy().to_string(),
                read_only: false,
                index_enabled: true,
                daily_mode: false,
                scan_interval: 10,
                sync_types: SyncTypeSettings::default(),
                sync_scope: MountSyncScope::default(),
            })
            .unwrap();
        // 旧挂载轮询产生的影子文档（notes.content 镜像 + ext_* 字段，无 documents 行）
        let (shadow_id, _) = db
            .upsert_external_note(
                mount.id,
                "legacy.md",
                mount.root_folder_id,
                "旧影子",
                "# 旧影子\nalpha 正文",
                "h",
                "ch",
                "ch",
                1,
                10,
                Some(&file.to_string_lossy()),
                Some("md"),
                Some("ok"),
                None,
                false,
            )
            .unwrap();
        assert!(db.get_document(shadow_id).unwrap().is_none());

        let out =
            DocIndexService::index_file(&db, &app_data, Some(mount.id), &root, &file, false)
                .unwrap();

        assert_eq!(out.note_id, shadow_id, "应接管旧影子 note，而非新建 note");
        assert_eq!(out.action, "indexed");
        let rec = db.get_document(shadow_id).unwrap().unwrap();
        assert_eq!(rec.rel_path, "legacy.md");
        assert_eq!(rec.root_id, Some(mount.id));
        assert!(db.count_note_chunks(shadow_id).unwrap() >= 1);
        let note_count: i64 = {
            let conn = db.conn_lock().unwrap();
            conn.query_row("SELECT COUNT(*) FROM notes", [], |r| r.get(0)).unwrap()
        };
        assert_eq!(note_count, 1, "不应产生重复 note");

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    /// M3 双写：挂载根下新文档归入镜像文件夹，并回填 legacy ext_* 元数据
    #[test]
    fn mounting_index_mirrors_folder_and_legacy_meta() {
        use crate::models::{ExternalMountInput, MountSyncScope, SyncTypeSettings};

        let db = Database::init(":memory:").unwrap();
        let root = temp_dir("mirror-root");
        let app_data = temp_dir("app");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        let file = root.join("sub/a.md");
        std::fs::write(&file, "# 子文档\n正文\n").unwrap();

        let mount = db
            .create_external_mount(&ExternalMountInput {
                name: "挂载".into(),
                root_path: root.to_string_lossy().to_string(),
                read_only: false,
                index_enabled: true,
                daily_mode: false,
                scan_interval: 10,
                sync_types: SyncTypeSettings::default(),
                sync_scope: MountSyncScope::default(),
            })
            .unwrap();

        let out =
            DocIndexService::index_file(&db, &app_data, Some(mount.id), &root, &file, false)
                .unwrap();
        let note = db.get_note(out.note_id).unwrap().unwrap();
        assert!(note.folder_id.is_some(), "应归入镜像文件夹");
        assert_ne!(note.folder_id, mount.root_folder_id, "应归入 sub 子文件夹");

        let row = db
            .find_external_note(mount.id, "sub/a.md")
            .unwrap()
            .expect("legacy 挂载身份应可查到");
        assert_eq!(row.id, out.note_id);
        assert_eq!(row.source_type.as_deref(), Some("md"));
        assert_eq!(row.source_size, Some(file.metadata().unwrap().len() as i64));
        assert_eq!(row.status.as_deref(), Some("ok"));

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    /// 白板笔记按画布纯文字（search_text）建 chunk，而非 Excalidraw JSON
    #[test]
    fn whiteboard_note_chunks_canvas_search_text() {
        let db = Database::init(":memory:").unwrap();
        let app_data = temp_dir("wb-app");
        let note = db
            .create_note(&NoteInput {
                title: "白板".into(),
                content: r#"{"type":"excalidraw","elements":[]}"#.into(),
                folder_id: None,
            })
            .unwrap();
        db.set_note_type(
            note.id,
            crate::models::note_type::WHITEBOARD,
            Some("canvasword 画布上的文字"),
        )
        .unwrap();

        let n = DocIndexService::index_internal_note(&db, note.id).unwrap();
        assert!(n >= 1);
        let hits = crate::services::chunk_search::ChunkSearchService::search(
            &db,
            &app_data,
            "canvasword",
            Some(10),
        )
        .unwrap();
        assert!(
            hits.iter().any(|h| h.note_id == note.id),
            "白板应按画布文字可检索"
        );

        // NoteService::update（如改标题）后仍保留画布文字 chunk
        crate::services::note::NoteService::update(
            &db,
            note.id,
            &NoteInput {
                title: "白板改名".into(),
                content: r#"{"type":"excalidraw","elements":[]}"#.into(),
                folder_id: None,
            },
        )
        .unwrap();
        let hits2 = crate::services::chunk_search::ChunkSearchService::search(
            &db,
            &app_data,
            "canvasword",
            Some(10),
        )
        .unwrap();
        assert!(hits2.iter().any(|h| h.note_id == note.id));

        let _ = std::fs::remove_dir_all(&app_data);
    }

    #[test]
    fn incremental_states_skipped_touched_updated() {
        let db = Database::init(":memory:").unwrap();
        let root = temp_dir("root");
        let app_data = temp_dir("app");
        let file = root.join("b.md");
        std::fs::write(&file, "# T\nalpha\n").unwrap();

        let out1 = DocIndexService::index_file(&db, &app_data, None, &root, &file, false).unwrap();
        assert_eq!(out1.action, "indexed");
        let note_id = out1.note_id;

        // 无变化 → skipped
        let out2 = DocIndexService::index_file(&db, &app_data, None, &root, &file, false).unwrap();
        assert_eq!(out2.action, "skipped");

        // 元数据被改（模拟 mtime 变化但 hash 相同）→ touched
        db.touch_document_fingerprint(note_id, 0, 0).unwrap();
        let out3 = DocIndexService::index_file(&db, &app_data, None, &root, &file, false).unwrap();
        assert_eq!(out3.action, "touched");
        let rec = db.get_document(note_id).unwrap().unwrap();
        assert_ne!(rec.mtime, 0, "touched 应回写真实 mtime");

        // 内容变化 → updated，FTS 重建
        std::fs::write(&file, "# T\nbeta\n").unwrap();
        let out4 = DocIndexService::index_file(&db, &app_data, None, &root, &file, false).unwrap();
        assert_eq!(out4.action, "updated");
        assert_eq!(out4.note_id, note_id);
        assert!(db.search_chunk_ids("alpha", 10).unwrap().is_empty());
        assert!(!db.search_chunk_ids("beta", 10).unwrap().is_empty());

        // 强制重建
        let out5 = DocIndexService::index_file(&db, &app_data, None, &root, &file, true).unwrap();
        assert_eq!(out5.action, "updated");

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    #[test]
    fn unsupported_and_missing_states() {
        let db = Database::init(":memory:").unwrap();
        let root = temp_dir("root");
        let app_data = temp_dir("app");

        let bad = root.join("x.xyz");
        std::fs::write(&bad, "x").unwrap();
        assert!(DocIndexService::index_file(&db, &app_data, None, &root, &bad, false).is_err());

        let good = root.join("ok.txt");
        std::fs::write(&good, "hello world").unwrap();
        let out = DocIndexService::index_file(&db, &app_data, None, &root, &good, false).unwrap();
        assert_eq!(out.action, "indexed");

        let marked = DocIndexService::mark_missing(&db, None, "ok.txt").unwrap();
        assert_eq!(marked, Some(out.note_id));
        assert_eq!(
            db.get_document(out.note_id).unwrap().unwrap().status,
            "missing"
        );

        assert!(DocIndexService::remove_file(&db, None, "ok.txt").unwrap());
        assert!(db.get_document(out.note_id).unwrap().is_none());
        assert!(db.get_note(out.note_id).unwrap().is_none());

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    #[test]
    fn indexing_syncs_tags_and_wiki_links() {
        let db = Database::init(":memory:").unwrap();
        let root = temp_dir("tags");
        let app_data = temp_dir("app");

        // 链接目标文档需先存在
        let target = db
            .create_note(&NoteInput {
                title: "目标文档".into(),
                content: String::new(),
                folder_id: None,
            })
            .unwrap();

        let file = root.join("a.md");
        std::fs::write(
            &file,
            "---\ntags: [项目, 学习]\n---\n# 标题\n正文 #标签一 参见 [[目标文档]]\n",
        )
        .unwrap();
        let out = DocIndexService::index_file(&db, &app_data, None, &root, &file, false).unwrap();

        let tags = db.get_note_tags(out.note_id).unwrap();
        let names: Vec<String> = tags.into_iter().map(|t| t.name).collect();
        assert!(names.contains(&"项目".to_string()), "frontmatter tags: {:?}", names);
        assert!(names.contains(&"学习".to_string()));
        assert!(names.contains(&"标签一".to_string()), "inline hashtag: {:?}", names);

        let conn = db.conn_lock().unwrap();
        let link_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM note_links WHERE source_id = ?1 AND target_id = ?2",
                [out.note_id, target.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(link_count, 1, "应解析 [[目标文档]] 出链");

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    #[test]
    fn internal_note_chunking_and_encrypted_skip() {
        let db = Database::init(":memory:").unwrap();
        let app_data = temp_dir("app");
        let note = db
            .create_note(&NoteInput {
                title: "内部笔记".into(),
                content: "# 标题\nalpha 内容\n".into(),
                folder_id: None,
            })
            .unwrap();

        let n = DocIndexService::index_internal_note(&db, note.id).unwrap();
        assert!(n >= 1);
        assert!(db.get_document(note.id).unwrap().is_none());
        let hits = crate::services::chunk_search::ChunkSearchService::search(
            &db,
            &app_data,
            "alpha",
            Some(10),
        )
        .unwrap();
        assert!(hits.iter().any(|h| h.note_id == note.id));

        // 更新正文后重建：旧 token 消失、新 token 可检索
        db.update_note(
            note.id,
            &NoteInput {
                title: "内部笔记".into(),
                content: "# 标题\nbeta 新内容\n".into(),
                folder_id: None,
            },
        )
        .unwrap();
        DocIndexService::index_internal_note(&db, note.id).unwrap();
        assert!(db.search_chunk_ids("alpha", 10).unwrap().is_empty());
        assert!(!db.search_chunk_ids("beta", 10).unwrap().is_empty());

        // 加密笔记清空 chunk、不索引
        {
            let conn = db.conn_lock().unwrap();
            conn.execute("UPDATE notes SET is_encrypted = 1 WHERE id = ?1", [note.id])
                .unwrap();
        }
        DocIndexService::index_internal_note(&db, note.id).unwrap();
        assert_eq!(db.count_note_chunks(note.id).unwrap(), 0);

        let _ = std::fs::remove_dir_all(&app_data);
    }

    #[test]
    fn rebuild_internal_missing_only_touches_unchunked_non_empty() {
        let db = Database::init(":memory:").unwrap();
        let a = db
            .create_note(&NoteInput {
                title: "A".into(),
                content: "alpha token".into(),
                folder_id: None,
            })
            .unwrap();
        DocIndexService::index_internal_note(&db, a.id).unwrap();
        let b = db
            .create_note(&NoteInput {
                title: "B".into(),
                content: "".into(),
                folder_id: None,
            })
            .unwrap();
        let c = db
            .create_note(&NoteInput {
                title: "C".into(),
                content: "beta token".into(),
                folder_id: None,
            })
            .unwrap();

        let ok = DocIndexService::rebuild_internal_missing(&db, |_, _| {}).unwrap();
        assert_eq!(ok, 1, "只应处理未建 chunk 的非空笔记");
        assert!(db.count_note_chunks(a.id).unwrap() >= 1);
        assert_eq!(db.count_note_chunks(b.id).unwrap(), 0);
        assert!(db.count_note_chunks(c.id).unwrap() >= 1);
    }

    #[test]
    fn rebuild_all_internal_chunks_and_note_service_hook() {
        let db = Database::init(":memory:").unwrap();
        let n1 = db
            .create_note(&NoteInput {
                title: "一".into(),
                content: "firsttoken 内容".into(),
                folder_id: None,
            })
            .unwrap();
        let n2 = db
            .create_note(&NoteInput {
                title: "二".into(),
                content: "secondtoken 内容".into(),
                folder_id: None,
            })
            .unwrap();

        let ok = DocIndexService::rebuild_all_internal(&db, |_, _| {}).unwrap();
        assert_eq!(ok, 2);
        assert!(db.count_note_chunks(n1.id).unwrap() >= 1);
        assert!(db.count_note_chunks(n2.id).unwrap() >= 1);

        // NoteService::create/update 自动维护 chunk
        let note = crate::services::note::NoteService::create(
            &db,
            &NoteInput {
                title: "服务笔记".into(),
                content: "firsttoken 正文".into(),
                folder_id: None,
            },
        )
        .unwrap();
        assert!(
            db.count_note_chunks(note.id).unwrap() >= 1,
            "NoteService::create 应同步内部笔记 chunk"
        );

        crate::services::note::NoteService::update(
            &db,
            note.id,
            &NoteInput {
                title: "服务笔记".into(),
                content: "thirdtoken 正文".into(),
                folder_id: None,
            },
        )
        .unwrap();
        let hits = db.search_chunk_ids("thirdtoken", 50).unwrap();
        assert!(!hits.is_empty());
        let chunks = db.list_note_chunks(note.id).unwrap();
        assert!(chunks
            .iter()
            .all(|c| !c.content_hash.is_empty()));
    }
}
