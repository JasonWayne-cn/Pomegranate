//! 外部目录挂载 DAO
//!
//! 外部 `.md` 文件仍在磁盘上，这里只维护它们在 `notes` / `folders` 中的影子行，
//! 让 FTS、标签、双链等既有能力复用同一套 note.id。

use std::path::Path;

use rusqlite::{params, params_from_iter, OptionalExtension};

use crate::error::AppError;
use crate::models::{
    ExternalEntry, ExternalMount, ExternalMountInput, ExternalMountUpdate, MountScanResult,
    MountSyncScope, SyncTypeSettings,
};



fn parse_sync_types(raw: Option<String>) -> SyncTypeSettings {
    raw.and_then(|s| serde_json::from_str::<SyncTypeSettings>(&s).ok())
        .unwrap_or_default()
}

fn parse_sync_scope(raw: Option<String>) -> MountSyncScope {
    raw.and_then(|s| serde_json::from_str::<MountSyncScope>(&s).ok())
        .unwrap_or_default()
}

/// DB 里的相对路径统一用 `/`；拼成磁盘路径前换成平台分隔符。
///
/// Windows 的 `\\?\` 扩展路径不接受正斜杠，混用会直接返回 os error 123
///（“文件名、目录名或卷标语法不正确”），导致 PDF/Office 打不开。
fn native_rel_path(rel: &str) -> String {
    if cfg!(windows) {
        rel.replace('/', "\\")
    } else {
        rel.to_string()
    }
}

fn category_for_ext(ext: &str) -> Option<&'static str> {
    match ext {
        "md" | "markdown" | "txt" | "text" => Some("text"),
        "pdf" => Some("pdf"),
        "epub" => Some("epub"),
        "docx" | "docm" | "doc" => Some("word"),
        "pptx" | "pptm" => Some("slide"),
        "xlsx" | "xls" | "xlsm" | "xlsb" | "ods" | "csv" | "tsv" => Some("sheet"),
        _ => None,
    }
}

use super::Database;

/// 外部文档的定位信息（Service 层读写文件时用）
#[derive(Debug, Clone)]
pub struct ExternalNoteMeta {
    pub note_id: i64,
    pub mount_id: i64,
    pub mount_name: String,
    pub root_path: String,
    pub rel_path: String,
    pub abs_path: String,
    pub read_only: bool,
    pub missing: bool,
    pub mtime: i64,
    pub size: i64,
    pub source_type: Option<String>,
    pub content_hash: Option<String>,
    pub indexed_hash: Option<String>,
    pub indexed_at: Option<String>,
    pub stale: bool,
    pub status: Option<String>,
    pub error: Option<String>,
}

/// 镜像文件夹所属的挂载点信息（删除判断 / 磁盘存在性检查用）
#[derive(Debug, Clone)]
pub struct FolderMountInfo {
    pub mount_id: i64,
    /// 镜像相对路径；挂载根为空串
    pub ext_rel_path: Option<String>,
    pub root_path: String,
}

/// 扫描前的影子文档路径快照（用于识别外部移动/归档）
#[derive(Debug, Clone)]
pub struct ExternalPathRow {
    pub id: i64,
    pub rel_path: String,
    pub folder_id: Option<i64>,
    pub mtime: Option<i64>,
    pub size: Option<i64>,
    pub source_type: Option<String>,
    pub source_hash: Option<String>,
    pub title_normalized: String,
    pub missing: bool,
}

/// 影子文档的索引状态快照
#[derive(Debug, Clone)]
pub struct ExternalNoteRow {
    pub id: i64,
    pub source_hash: Option<String>,
    pub source_mtime: Option<i64>,
    pub source_size: Option<i64>,
    pub content_hash: Option<String>,
    pub indexed_hash: Option<String>,
    pub indexed_at: Option<String>,
    pub stale: bool,
    pub status: Option<String>,
    pub error: Option<String>,
    pub source_type: Option<String>,
}

impl ExternalNoteRow {
    /// 用户是否改过影子文档正文（当前 content_hash 与上次抽取基线不同）
    pub fn user_edited(&self) -> bool {
        match (&self.content_hash, &self.indexed_hash) {
            (Some(cur), Some(base)) => cur != base,
            // 有内容但还没有抽取基线（升级前的老数据）→ 保守按未编辑处理，
            // 让下一次外部变化可以安全重建基线。
            (Some(_), None) => false,
            _ => false,
        }
    }
}

impl Database {
    // ─── 挂载点 CRUD ─────────────────────────────

    /// 新增挂载点，并创建对应的根文件夹
    pub fn create_external_mount(
        &self,
        input: &ExternalMountInput,
    ) -> Result<ExternalMount, AppError> {
        let mount_id = {
            let conn = self
                .conn
                .lock()
                .map_err(|e| AppError::Custom(e.to_string()))?;

            let sync_types_json = serde_json::to_string(&input.sync_types)
                .map_err(|e| AppError::Custom(format!("序列化同步类型失败: {}", e)))?;
            let sync_scope_json = serde_json::to_string(&input.sync_scope)
                .map_err(|e| AppError::Custom(format!("序列化同步范围失败: {}", e)))?;
            let tx = conn.unchecked_transaction()?;
            tx.execute(
                "INSERT INTO external_mounts
                    (name, root_path, read_only, index_enabled, daily_mode, scan_interval, sync_types, sync_scope)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    input.name,
                    input.root_path,
                    input.read_only as i32,
                    input.index_enabled as i32,
                    input.daily_mode as i32,
                    input.scan_interval.max(2),
                    sync_types_json,
                    sync_scope_json
                ],
            )?;
            let mount_id = tx.last_insert_rowid();

            // 根文件夹：ext_rel_path 为空串，便于唯一索引定位
            tx.execute(
                "INSERT INTO folders (name, parent_id, mount_id, ext_rel_path)
                 VALUES (?1, NULL, ?2, '')",
                params![input.name, mount_id],
            )?;
            let folder_id = tx.last_insert_rowid();
            tx.execute(
                "UPDATE external_mounts SET root_folder_id = ?1 WHERE id = ?2",
                params![folder_id, mount_id],
            )?;
            tx.commit()?;
            mount_id
        };

        self.get_external_mount_by_id(mount_id)?
            .ok_or_else(|| AppError::Custom("创建挂载点后读取失败".into()))
    }

    /// 列出全部挂载点，附带文档数 / 缺失数 / 可用状态
    pub fn list_external_mounts(&self) -> Result<Vec<ExternalMount>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;

        let mut stmt = conn.prepare(
            "SELECT m.id, m.name, m.root_path, m.root_folder_id,
                    m.read_only, m.index_enabled, m.daily_mode, m.scan_interval,
                    m.created_at, m.last_scan_at,
                    (SELECT COUNT(*) FROM notes n
                       WHERE n.mount_id = m.id AND n.is_deleted = 0 AND n.ext_missing = 0) AS note_count,
                    (SELECT COUNT(*) FROM notes n
                       WHERE n.mount_id = m.id AND n.is_deleted = 0 AND n.ext_missing = 1) AS missing_count,
                    m.sync_types, m.sync_scope
             FROM external_mounts m
             ORDER BY m.created_at, m.id",
        )?;

        let rows = stmt.query_map([], |row| {
            let root_path: String = row.get(2)?;
            Ok(ExternalMount {
                id: row.get(0)?,
                name: row.get(1)?,
                root_path: root_path.clone(),
                root_folder_id: row.get(3)?,
                read_only: row.get::<_, i32>(4)? != 0,
                index_enabled: row.get::<_, i32>(5)? != 0,
                daily_mode: row.get::<_, i32>(6)? != 0,
                scan_interval: row.get(7)?,
                sync_types: parse_sync_types(row.get(12)?),
                sync_scope: parse_sync_scope(row.get(13)?),
                created_at: row.get(8)?,
                last_scan_at: row.get(9)?,
                note_count: row.get::<_, i64>(10)? as usize,
                missing_count: row.get::<_, i64>(11)? as usize,
                available: Path::new(&root_path).is_dir(),
            })
        })?;

        rows.collect::<Result<Vec<_>, _>>().map_err(AppError::from)
    }

    /// 按 id 读取挂载点（不存在返回 None）
    pub fn get_external_mount_by_id(&self, id: i64) -> Result<Option<ExternalMount>, AppError> {
        Ok(self.list_external_mounts()?.into_iter().find(|m| m.id == id))
    }

    /// 更新最近扫描时间
    pub fn touch_external_mount_scan(&self, id: i64) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        conn.execute(
            "UPDATE external_mounts SET last_scan_at = datetime('now', 'localtime') WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }

    /// 更新挂载点设置（只更新传入字段；改名时同步镜像根文件夹）
    pub fn update_external_mount_settings(
        &self,
        id: i64,
        input: &ExternalMountUpdate,
    ) -> Result<(), AppError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let tx = conn.transaction()?;

        let root_folder_id: Option<i64> = tx
            .query_row(
                "SELECT root_folder_id FROM external_mounts WHERE id = ?1",
                params![id],
                |r| r.get::<_, Option<i64>>(0),
            )
            .optional()?
            .flatten();

        let sync_types_json = match &input.sync_types {
            Some(s) => Some(
                serde_json::to_string(s)
                    .map_err(|e| AppError::Custom(format!("序列化同步类型失败: {}", e)))?,
            ),
            None => None,
        };
        let sync_scope_json = match &input.sync_scope {
            Some(s) => Some(
                serde_json::to_string(s)
                    .map_err(|e| AppError::Custom(format!("序列化同步范围失败: {}", e)))?,
            ),
            None => None,
        };

        let affected = tx.execute(
            "UPDATE external_mounts
             SET name = COALESCE(?1, name),
                 read_only = COALESCE(?2, read_only),
                 index_enabled = COALESCE(?3, index_enabled),
                 daily_mode = COALESCE(?4, daily_mode),
                 scan_interval = COALESCE(?5, scan_interval),
                 sync_types = COALESCE(?6, sync_types),
                 sync_scope = COALESCE(?7, sync_scope)
             WHERE id = ?8",
            params![
                input.name,
                input.read_only.map(|b| b as i32),
                input.index_enabled.map(|b| b as i32),
                input.daily_mode.map(|b| b as i32),
                input.scan_interval,
                sync_types_json,
                sync_scope_json,
                id
            ],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound(format!("挂载点 {} 不存在", id)));
        }

        if let (Some(name), Some(folder_id)) = (input.name.as_deref(), root_folder_id) {
            tx.execute(
                "UPDATE folders SET name = ?1 WHERE id = ?2",
                params![name, folder_id],
            )?;
        }

        tx.commit()?;
        Ok(())
    }

    /// 按文件类别暂停/恢复已索引文档。
    ///
    /// 暂停时保留正文，只把状态改为 `paused`；恢复时清空状态，等下一轮扫描重抽。
    pub fn set_external_notes_paused(
        &self,
        mount_id: i64,
        extensions: &[&str],
        paused: bool,
    ) -> Result<usize, AppError> {
        if extensions.is_empty() {
            return Ok(0);
        }
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let placeholders = (0..extensions.len())
            .map(|i| format!("?{}", i + 4))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "UPDATE notes
             SET ext_index_status = ?1,
                 ext_stale = CASE WHEN ?2 = 1 THEN 0 ELSE ext_stale END
             WHERE mount_id = ?3 AND source_file_type IN ({})",
            placeholders
        );
        let mut values: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
        values.push(Box::new(if paused {
            Some("paused")
        } else {
            None::<&str>
        }));
        values.push(Box::new(paused as i32));
        values.push(Box::new(mount_id));
        for ext in extensions {
            values.push(Box::new(ext.to_string()));
        }
        let refs: Vec<&dyn rusqlite::types::ToSql> =
            values.iter().map(|v| v.as_ref()).collect();
        let affected = conn.execute(&sql, refs.as_slice())?;
        Ok(affected)
    }

    /// 永久删除一批影子文档（只删数据库行，不动磁盘原文件）。
    ///
    /// 用于同步范围变更：被移出范围的挂载文档应从程序里消失，而不是留在回收站。
    pub fn delete_notes_by_ids(&self, ids: &[i64]) -> Result<usize, AppError> {
        if ids.is_empty() {
            return Ok(0);
        }
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let tx = conn.transaction()?;
        let mut total = 0;
        for chunk in ids.chunks(500) {
            let placeholders = (1..=chunk.len())
                .map(|i| format!("?{}", i))
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!("DELETE FROM notes WHERE id IN ({})", placeholders);
            total += tx.execute(&sql, params_from_iter(chunk.iter().copied()))?;
        }
        tx.commit()?;
        Ok(total)
    }

    /// 删除挂载点（级联删除影子文档和镜像文件夹，不碰磁盘文件）
    pub fn delete_external_mount(&self, id: i64) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        conn.execute("DELETE FROM external_mounts WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// 卸载但保留内容：影子文档转成普通本地文档，文件夹树丢弃
    pub fn detach_external_mount(&self, id: i64) -> Result<(), AppError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let tx = conn.transaction()?;
        // 先把文档移出外部文件夹，避免 folder 删除后 folder_id 指向不存在的行
        tx.execute("UPDATE notes SET folder_id = NULL WHERE mount_id = ?1", params![id])?;
        tx.execute("DELETE FROM folders WHERE mount_id = ?1", params![id])?;
        tx.execute(
            "UPDATE notes
             SET storage_kind = 'db', mount_id = NULL, ext_rel_path = NULL,
                 ext_missing = 0, ext_mtime = NULL, ext_size = NULL, ext_hash = NULL
             WHERE mount_id = ?1",
            params![id],
        )?;
        tx.execute("DELETE FROM external_mounts WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(())
    }

    // ─── 文件夹镜像 ─────────────────────────────

    /// 确保 mount 内某个相对目录存在，返回最深一层的 folder_id
    pub fn ensure_external_folder(
        &self,
        mount_id: i64,
        root_folder_id: Option<i64>,
        rel_dir: &str,
    ) -> Result<Option<i64>, AppError> {
        if rel_dir.trim().is_empty() {
            return Ok(root_folder_id);
        }

        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;

        let mut current_parent = root_folder_id;
        let mut accumulated = String::new();

        for part in rel_dir.split('/').filter(|s| !s.is_empty()) {
            if !accumulated.is_empty() {
                accumulated.push('/');
            }
            accumulated.push_str(part);

            let existing: Option<i64> = conn
                .query_row(
                    "SELECT id FROM folders WHERE mount_id = ?1 AND ext_rel_path = ?2",
                    params![mount_id, accumulated],
                    |row| row.get(0),
                )
                .optional()?;

            let folder_id = match existing {
                Some(id) => id,
                None => {
                    conn.execute(
                        "INSERT INTO folders (name, parent_id, mount_id, ext_rel_path)
                         VALUES (?1, ?2, ?3, ?4)",
                        params![part, current_parent, mount_id, accumulated],
                    )?;
                    conn.last_insert_rowid()
                }
            };
            current_parent = Some(folder_id);
        }

        Ok(current_parent)
    }

    /// 扫描前读取该挂载点的影子文档路径快照。
    ///
    /// Service 层用它识别"外部把文件移动/归档到别的目录"：
    /// 同一份文件在新路径出现时，应沿用原 note id，而不是新建后把旧文档标记缺失。
    pub fn list_external_path_index(
        &self,
        mount_id: i64,
    ) -> Result<Vec<ExternalPathRow>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let mut stmt = conn.prepare(
            "SELECT id, ext_rel_path, folder_id, ext_mtime, ext_size, source_file_type,
                    ext_hash, COALESCE(title_normalized, ''), ext_missing
             FROM notes
             WHERE mount_id = ?1 AND is_deleted = 0 AND ext_rel_path IS NOT NULL",
        )?;
        let rows = stmt.query_map(params![mount_id], |row| {
            Ok(ExternalPathRow {
                id: row.get(0)?,
                rel_path: row.get(1)?,
                folder_id: row.get(2)?,
                mtime: row.get(3)?,
                size: row.get(4)?,
                source_type: row.get(5)?,
                source_hash: row.get(6)?,
                title_normalized: row.get(7)?,
                missing: row.get::<_, i32>(8)? != 0,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(AppError::from)
    }

    /// 外部文件移动/改名后，把影子文档挂到新路径与新镜像文件夹。
    ///
    /// 只改定位信息，不动正文，因此标签、双链、历史版本都跟着原 note id 保留。
    pub fn relocate_external_note(
        &self,
        note_id: i64,
        rel_path: &str,
        folder_id: Option<i64>,
    ) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        conn.execute(
            "UPDATE notes
             SET ext_rel_path = ?1, folder_id = ?2, ext_missing = 0,
                 updated_at = datetime('now', 'localtime')
             WHERE id = ?3",
            params![rel_path, folder_id, note_id],
        )?;
        Ok(())
    }

    /// 清理归档/移动后残留的重复缺失影子文档。
    ///
    /// 若同一挂载内存在活跃影子文档，其内容指纹（`ext_hash`）或
    /// （源文件类型 + 文件名 + 标题）与某条缺失行一致，说明缺失行只是旧路径残留，
    /// 直接删除，避免库里长期保留重复文档。
    ///
    /// 返回删除的缺失文档数量。
    pub fn purge_replaced_missing_external_notes(
        &self,
        mount_id: i64,
    ) -> Result<usize, AppError> {
        let rows = self.list_external_path_index(mount_id)?;
        let mut active_hashes: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut active_keys: std::collections::HashSet<(String, String, String)> =
            std::collections::HashSet::new();

        let file_name_lower = |rel: &str| -> String {
            rel.rsplit('/')
                .next()
                .unwrap_or(rel)
                .trim()
                .to_lowercase()
        };
        let key_of = |row: &ExternalPathRow| -> (String, String, String) {
            (
                row.source_type.clone().unwrap_or_default().to_lowercase(),
                file_name_lower(&row.rel_path),
                row.title_normalized.clone(),
            )
        };

        for row in &rows {
            if row.missing {
                continue;
            }
            if let Some(h) = row.source_hash.as_deref().filter(|h| !h.is_empty()) {
                active_hashes.insert(h.to_string());
            }
            active_keys.insert(key_of(row));
        }

        let stale_ids: Vec<i64> = rows
            .iter()
            .filter(|row| {
                if !row.missing {
                    return false;
                }
                let hash_matched = row
                    .source_hash
                    .as_deref()
                    .filter(|h| !h.is_empty())
                    .is_some_and(|h| active_hashes.contains(h));
                hash_matched || active_keys.contains(&key_of(row))
            })
            .map(|row| row.id)
            .collect();

        if stale_ids.is_empty() {
            return Ok(0);
        }
        self.delete_notes_by_ids(&stale_ids)
    }

    /// 查询文件夹的挂载归属（删除判断用）。
    /// 返回 `None` 表示不是镜像文件夹，或挂载点已被删除（孤儿行）。
    pub fn get_folder_mount_info(
        &self,
        folder_id: i64,
    ) -> Result<Option<FolderMountInfo>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let row = conn
            .query_row(
                "SELECT f.mount_id, f.ext_rel_path, m.root_path
                 FROM folders f
                 JOIN external_mounts m ON m.id = f.mount_id
                 WHERE f.id = ?1",
                params![folder_id],
                |row| {
                    Ok(FolderMountInfo {
                        mount_id: row.get(0)?,
                        ext_rel_path: row.get(1)?,
                        root_path: row.get(2)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    /// 列出挂载点下所有非根镜像文件夹（id + 相对路径）。
    ///
    /// 挂载根（`ext_rel_path = ''`）不在结果里：它代表挂载点本身，
    /// 只能通过「外部目录」页移除挂载来处理。
    pub fn list_external_mirror_folders(
        &self,
        mount_id: i64,
    ) -> Result<Vec<(i64, String)>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let mut stmt = conn.prepare(
            "SELECT id, ext_rel_path FROM folders
             WHERE mount_id = ?1 AND ext_rel_path IS NOT NULL AND ext_rel_path <> ''",
        )?;
        let rows = stmt.query_map(params![mount_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(AppError::from)
    }

    /// 永久删除镜像文件夹（含所有子孙）及其中的影子文档。
    ///
    /// 只用于"磁盘目录已被删除"的场景：源文件已经不在了，镜像没有保留价值。
    /// 非挂载文档（用户拖进来的本地文档）不删除，删除文件夹后由
    /// `folders.parent_id ON DELETE SET NULL` 语义把它们留作未分类。
    pub fn purge_external_folders(
        &self,
        mount_id: i64,
        folder_ids: &[i64],
    ) -> Result<(usize, usize), AppError> {
        if folder_ids.is_empty() {
            return Ok((0, 0));
        }
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let tx = conn.transaction()?;

        let mut all_ids: Vec<i64> = Vec::new();
        for id in folder_ids {
            all_ids.extend(super::folders::bfs_descendant_ids(&tx, *id)?);
        }
        all_ids.sort_unstable();
        all_ids.dedup();

        let mut notes_deleted = 0usize;
        for chunk in all_ids.chunks(400) {
            let placeholders = (2..=chunk.len() + 1)
                .map(|i| format!("?{}", i))
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "DELETE FROM notes WHERE mount_id = ?1 AND folder_id IN ({})",
                placeholders
            );
            let mut values: Vec<&dyn rusqlite::types::ToSql> = Vec::with_capacity(chunk.len() + 1);
            values.push(&mount_id);
            for id in chunk {
                values.push(id);
            }
            notes_deleted += tx.execute(&sql, values.as_slice())?;
        }

        let mut folders_deleted = 0usize;
        for chunk in all_ids.chunks(400) {
            let placeholders = (2..=chunk.len() + 1)
                .map(|i| format!("?{}", i))
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "DELETE FROM folders WHERE mount_id = ?1 AND id IN ({})",
                placeholders
            );
            let mut values: Vec<&dyn rusqlite::types::ToSql> = Vec::with_capacity(chunk.len() + 1);
            values.push(&mount_id);
            for id in chunk {
                values.push(id);
            }
            folders_deleted += tx.execute(&sql, values.as_slice())?;
        }

        tx.commit()?;
        Ok((notes_deleted, folders_deleted))
    }

    /// 清理挂载点下已经没有文档、也没有子文件夹的镜像文件夹（自底向上）。
    ///
    /// 外部归档/改名后，旧目录会变成空壳；不清掉的话文档目录树会一直保留
    /// 磁盘上已经不存在的层级。挂载根文件夹（`ext_rel_path = ''`）始终保留。
    /// 返回删除的文件夹数量。
    pub fn prune_empty_external_folders(&self, mount_id: i64) -> Result<usize, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let mut deleted = 0usize;
        loop {
            let affected = conn.execute(
                "DELETE FROM folders
                 WHERE id IN (
                     SELECT f.id FROM folders f
                     WHERE f.mount_id = ?1
                       AND COALESCE(f.ext_rel_path, '') <> ''
                       AND NOT EXISTS (SELECT 1 FROM folders c WHERE c.parent_id = f.id)
                       AND NOT EXISTS (SELECT 1 FROM notes n WHERE n.folder_id = f.id)
                 )",
                params![mount_id],
            )?;
            if affected == 0 {
                break;
            }
            deleted += affected;
        }
        Ok(deleted)
    }

    // ─── 影子文档 ───────────────────────────────

    /// 查找挂载内某个相对路径对应的活跃影子文档
    pub fn find_external_note(
        &self,
        mount_id: i64,
        rel_path: &str,
    ) -> Result<Option<ExternalNoteRow>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let row = conn
            .query_row(
                "SELECT id, ext_hash, ext_mtime, ext_size, content_hash,
                        ext_indexed_hash, ext_indexed_at, ext_stale,
                        ext_index_status, ext_index_error, source_file_type
                 FROM notes
                 WHERE mount_id = ?1 AND ext_rel_path = ?2 AND is_deleted = 0",
                params![mount_id, rel_path],
                |row| {
                    Ok(ExternalNoteRow {
                        id: row.get(0)?,
                        source_hash: row.get(1)?,
                        source_mtime: row.get(2)?,
                        source_size: row.get(3)?,
                        content_hash: row.get(4)?,
                        indexed_hash: row.get(5)?,
                        indexed_at: row.get(6)?,
                        stale: row.get::<_, i32>(7)? != 0,
                        status: row.get(8)?,
                        error: row.get(9)?,
                        source_type: row.get(10)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    /// 批量解析挂载影子文档的原文件路径（「导入为原生文档」用）。
    ///
    /// 只返回真正的挂载影子行（`storage_kind='external'` + `ext_rel_path` 非空），
    /// 普通本地文档或已删除的行不会出现在结果里。
    pub fn resolve_mounted_sources(
        &self,
        note_ids: &[i64],
    ) -> Result<Vec<crate::models::MountedSourceRef>, AppError> {
        if note_ids.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let placeholders = (1..=note_ids.len())
            .map(|i| format!("?{}", i))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT n.id, n.source_file_type, n.ext_rel_path,
                    m.id, m.name, m.root_path, m.read_only
             FROM notes n
             JOIN external_mounts m ON n.mount_id = m.id
             WHERE n.id IN ({}) AND n.is_deleted = 0
               AND n.storage_kind = 'external' AND n.ext_rel_path IS NOT NULL",
            placeholders
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(note_ids.iter()), |row| {
            let rel: String = row.get(2)?;
            let root_path: String = row.get(5)?;
            Ok(crate::models::MountedSourceRef {
                note_id: row.get(0)?,
                source_type: row.get(1)?,
                abs_path: Path::new(&root_path)
                    .join(native_rel_path(&rel))
                    .to_string_lossy()
                    .to_string(),
                mount_id: row.get(3)?,
                mount_name: row.get(4)?,
                read_only: row.get::<_, i32>(6)? != 0,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// 查找挂载内某个相对路径对应的影子文档（导入前重复预检用）
    ///
    /// 返回命中项的展示信息；`input_path` 原样回填给前端，便于提示哪个导入文件重复。
    pub fn find_mounted_entry_by_rel_path(
        &self,
        mount_id: i64,
        rel_path: &str,
        input_path: &str,
    ) -> Result<Option<crate::models::MountedDuplicate>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let row = conn
            .query_row(
                "SELECT n.id, n.title, n.ext_rel_path, n.source_file_type, n.ext_index_only,
                        m.id, m.name, m.root_path, m.read_only
                 FROM notes n
                 JOIN external_mounts m ON n.mount_id = m.id
                 WHERE n.mount_id = ?1 AND n.ext_rel_path = ?2
                   AND n.is_deleted = 0 AND n.storage_kind = 'external'
                 LIMIT 1",
                params![mount_id, rel_path],
                |row| {
                    let source_type: Option<String> = row.get(3)?;
                    let root_path: String = row.get(7)?;
                    let rel: String = row.get(2)?;
                    let abs_path = Path::new(&root_path)
                        .join(native_rel_path(&rel))
                        .to_string_lossy()
                        .to_string();
                    let category = source_type
                        .as_deref()
                        .map(|s| s.to_ascii_lowercase())
                        .and_then(|s| category_for_ext(&s))
                        .map(|c| c.to_string());
                    Ok(crate::models::MountedDuplicate {
                        input_path: input_path.to_string(),
                        note_id: row.get(0)?,
                        title: row.get(1)?,
                        mount_id: row.get(5)?,
                        mount_name: row.get(6)?,
                        rel_path: rel,
                        abs_path,
                        source_type,
                        type_category: category,
                        index_only: row.get::<_, i32>(4)? != 0,
                        read_only: row.get::<_, i32>(8)? != 0,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    /// 插入或更新影子文档；返回 (note_id, 是否新建)
    ///
    /// - `source_hash`：原文件指纹（二进制文件是二进制哈希，文本是内容哈希）
    /// - `content_hash`：本次抽取出的影子正文哈希
    /// - `indexed_hash`：抽取基线，用于判断用户是否编辑过影子文档
    #[allow(clippy::too_many_arguments)]
    pub fn upsert_external_note(
        &self,
        mount_id: i64,
        rel_path: &str,
        folder_id: Option<i64>,
        title: &str,
        content: &str,
        source_hash: &str,
        content_hash: &str,
        indexed_hash: &str,
        mtime: i64,
        size: i64,
        source_path: Option<&str>,
        source_type: Option<&str>,
        status: Option<&str>,
        error: Option<&str>,
        index_only: bool,
    ) -> Result<(i64, bool), AppError> {
        let existing = self.find_external_note(mount_id, rel_path)?.map(|r| r.id);
        let normalized = crate::database::links::normalize_title(title);

        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;

        if let Some(id) = existing {
            conn.execute(
                "UPDATE notes
                 SET title = ?1, content = ?2, folder_id = ?3, title_normalized = ?4,
                     content_hash = ?5, ext_mtime = ?6, ext_size = ?7, ext_hash = ?8,
                     ext_indexed_hash = ?9,
                     ext_indexed_at = datetime('now', 'localtime'),
                     ext_stale = 0, ext_index_status = ?10, ext_index_error = ?11,
                     ext_missing = 0, source_file_path = ?12, source_file_type = ?13,
                     ext_index_only = ?14,
                     updated_at = datetime('now', 'localtime')
                 WHERE id = ?15",
                params![
                    title,
                    content,
                    folder_id,
                    normalized,
                    content_hash,
                    mtime,
                    size,
                    source_hash,
                    indexed_hash,
                    status,
                    error,
                    source_path,
                    source_type,
                    index_only,
                    id
                ],
            )?;
            Ok((id, false))
        } else {
            let stable_uuid = uuid::Uuid::new_v4().to_string();
            conn.execute(
                "INSERT INTO notes
                    (title, content, folder_id, title_normalized, content_hash, stable_uuid,
                     storage_kind, mount_id, ext_rel_path, ext_mtime, ext_size, ext_hash,
                     ext_indexed_hash, ext_indexed_at, ext_stale,
                     ext_index_status, ext_index_error,
                     ext_missing, is_scratch, source_file_path, source_file_type,
                     ext_index_only, sort_order)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6,
                         'external', ?7, ?8, ?9, ?10, ?11,
                         ?12, datetime('now', 'localtime'), 0,
                         ?13, ?14,
                         0, 0, ?15, ?16, ?17,
                         COALESCE(
                             (SELECT MAX(sort_order) FROM notes
                              WHERE COALESCE(folder_id, -1) = COALESCE(?3, -1) AND is_deleted = 0),
                             -1000
                         ) + 1000)",
                params![
                    title,
                    content,
                    folder_id,
                    normalized,
                    content_hash,
                    stable_uuid,
                    mount_id,
                    rel_path,
                    mtime,
                    size,
                    source_hash,
                    indexed_hash,
                    status,
                    error,
                    source_path,
                    source_type,
                    index_only
                ],
            )?;
            Ok((conn.last_insert_rowid(), true))
        }
    }

    /// 原文件已更新，但影子文档有本地编辑：只标记 stale，不覆盖正文
    pub fn mark_external_stale(&self, note_id: i64, error: Option<&str>) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        conn.execute(
            "UPDATE notes
             SET ext_stale = 1, ext_index_status = 'stale', ext_index_error = ?1
             WHERE id = ?2",
            params![error, note_id],
        )?;
        Ok(())
    }

    /// 记录源文件指纹（抽取失败时用，避免每轮轮询都重试昂贵解析）
    pub fn set_external_source_fingerprint(
        &self,
        note_id: i64,
        source_hash: &str,
        mtime: i64,
        size: i64,
    ) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        conn.execute(
            "UPDATE notes SET ext_hash = ?1, ext_mtime = ?2, ext_size = ?3 WHERE id = ?4",
            params![source_hash, mtime, size, note_id],
        )?;
        Ok(())
    }

    /// 抽取失败：保留已有正文，记录错误状态
    pub fn set_external_index_status(
        &self,
        note_id: i64,
        status: &str,
        error: Option<&str>,
        stale: bool,
    ) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        conn.execute(
            "UPDATE notes
             SET ext_index_status = ?1, ext_index_error = ?2, ext_stale = ?3
             WHERE id = ?4",
            params![status, error, stale as i32, note_id],
        )?;
        Ok(())
    }

    /// 把本轮未见到的文件标记为缺失（不删除影子行，保留标签/反链）
    ///
    /// 实现注意：不能把几千个 seen id 拼进一条 `NOT IN (...)`（SQLite 变量数有上限），
    /// 先全量标记缺失，再分批把本轮见到的 id 恢复为 0。
    /// 返回操作后该挂载点的缺失总数。
    pub fn mark_external_missing_except(
        &self,
        mount_id: i64,
        seen_note_ids: &[i64],
    ) -> Result<usize, AppError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let tx = conn.transaction()?;

        tx.execute(
            "UPDATE notes SET ext_missing = 1
             WHERE mount_id = ?1 AND is_deleted = 0 AND ext_missing = 0
               AND COALESCE(ext_index_status, '') <> 'paused'",
            params![mount_id],
        )?;

        for chunk in seen_note_ids.chunks(500) {
            let placeholders: String = (1..=chunk.len())
                .map(|i| format!("?{}", i))
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "UPDATE notes SET ext_missing = 0 WHERE id IN ({})",
                placeholders
            );
            let refs: Vec<&dyn rusqlite::types::ToSql> = chunk
                .iter()
                .map(|id| id as &dyn rusqlite::types::ToSql)
                .collect();
            tx.execute(&sql, refs.as_slice())?;
        }

        let missing: i64 = tx.query_row(
            "SELECT COUNT(*) FROM notes
             WHERE mount_id = ?1 AND is_deleted = 0 AND ext_missing = 1",
            params![mount_id],
            |r| r.get(0),
        )?;
        tx.commit()?;
        Ok(missing as usize)
    }

    /// 列出挂载内的文件条目（前端构建树用）
    pub fn list_external_entries(&self, mount_id: i64) -> Result<Vec<ExternalEntry>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let mut stmt = conn.prepare(
            "SELECT n.id, n.ext_rel_path, n.title, n.ext_missing, COALESCE(n.ext_mtime, 0),
                    n.ext_stale, n.ext_index_status, n.ext_index_error, n.source_file_type,
                    COALESCE(n.ext_size, 0), n.ext_indexed_at, n.content_hash, n.ext_indexed_hash,
                    m.root_path
             FROM notes n
             JOIN external_mounts m ON m.id = n.mount_id
             WHERE n.mount_id = ?1 AND n.is_deleted = 0 AND n.ext_rel_path IS NOT NULL
             ORDER BY n.ext_rel_path",
        )?;
        let rows = stmt.query_map(params![mount_id], |row| {
            let rel_path: String = row.get(1)?;
            let missing = row.get::<_, i32>(3)? != 0;
            let stale = row.get::<_, i32>(5)? != 0;
            let status: Option<String> = row.get(6)?;
            let source_type: Option<String> = row.get(8)?;
            let content_hash: Option<String> = row.get(11)?;
            let indexed_hash: Option<String> = row.get(12)?;
            let root_path: String = row.get(13)?;
            let abs_path = Path::new(&root_path)
                .join(native_rel_path(&rel_path))
                .to_string_lossy()
                .into_owned();
            let user_edited = match (&content_hash, &indexed_hash) {
                (Some(cur), Some(base)) => cur != base,
                _ => false,
            };
            let ext_for_category = source_type
                .clone()
                .unwrap_or_else(|| {
                    Path::new(&rel_path)
                        .extension()
                        .and_then(|s| s.to_str())
                        .map(|s| s.to_ascii_lowercase())
                        .unwrap_or_default()
                });
            let type_category =
                category_for_ext(&ext_for_category).map(|s| s.to_string());
            let sync_state = if status.as_deref() == Some("paused") {
                "paused"
            } else if missing {
                "missing"
            } else if status.as_deref() == Some("failed") {
                "failed"
            } else if stale {
                "stale"
            } else {
                "synced"
            };
            Ok(ExternalEntry {
                note_id: row.get(0)?,
                rel_path,
                title: row.get(2)?,
                missing,
                mtime: row.get(4)?,
                stale,
                status,
                error: row.get(7)?,
                source_type,
                size: row.get(9)?,
                user_edited,
                last_synced_at: row.get(10)?,
                sync_state: sync_state.to_string(),
                type_category,
                abs_path,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(AppError::from)
    }

    /// 读取影子文档的挂载定位信息
    pub fn get_external_note_meta(
        &self,
        note_id: i64,
    ) -> Result<Option<ExternalNoteMeta>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let row = conn
            .query_row(
                "SELECT n.id, n.ext_rel_path, n.ext_mtime, n.ext_missing,
                        m.id, m.name, m.root_path, m.read_only,
                        n.source_file_type, n.content_hash, n.ext_indexed_hash,
                        n.ext_indexed_at, n.ext_stale, n.ext_index_status, n.ext_index_error,
                        n.ext_size
                 FROM notes n
                 JOIN external_mounts m ON m.id = n.mount_id
                 WHERE n.id = ?1 AND n.is_deleted = 0 AND n.storage_kind = 'external'",
                params![note_id],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<i64>>(2)?,
                        row.get::<_, i32>(3)? != 0,
                        row.get::<_, i64>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, i32>(7)? != 0,
                        row.get::<_, Option<String>>(8)?,
                        row.get::<_, Option<String>>(9)?,
                        row.get::<_, Option<String>>(10)?,
                        row.get::<_, Option<String>>(11)?,
                        row.get::<_, i32>(12)? != 0,
                        row.get::<_, Option<String>>(13)?,
                        row.get::<_, Option<String>>(14)?,
                        row.get::<_, Option<i64>>(15)?,
                    ))
                },
            )
            .optional()?;

        Ok(row.and_then(
            |(id, rel, mtime, missing, mount_id, mount_name, root_path, read_only,
              source_type, content_hash, indexed_hash, indexed_at, stale, status, error, size)| {
                let rel_path = rel?;
                // 防御 DB 被篡改：只允许挂载根内的相对路径
                if Path::new(&rel_path).is_absolute()
                    || rel_path
                        .split('/')
                        .any(|p| p == ".." || p == ".")
                {
                    log::warn!(
                        "[mount] 拒绝可疑的外部相对路径: note={} rel={}",
                        id,
                        rel_path
                    );
                    return None;
                }
                let abs_path = Path::new(&root_path)
                    .join(native_rel_path(&rel_path))
                    .to_string_lossy()
                    .to_string();
                Some(ExternalNoteMeta {
                    note_id: id,
                    mount_id,
                    mount_name,
                    root_path,
                    rel_path,
                    abs_path,
                    read_only,
                    missing,
                    mtime: mtime.unwrap_or(0),
                    size: size.unwrap_or(0),
                    source_type,
                    content_hash,
                    indexed_hash,
                    indexed_at,
                    stale,
                    status,
                    error,
                })
            },
        ))
    }

    /// 写回/外部变更后更新影子文档缓存
    #[allow(clippy::too_many_arguments)]
    pub fn update_external_note_cache(
        &self,
        note_id: i64,
        content: &str,
        source_hash: &str,
        content_hash: &str,
        indexed_hash: &str,
        mtime: i64,
        size: i64,
        status: Option<&str>,
        error: Option<&str>,
    ) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        conn.execute(
            "UPDATE notes
             SET content = ?1, content_hash = ?2, ext_mtime = ?3, ext_size = ?4,
                 ext_hash = ?5, ext_indexed_hash = ?6,
                 ext_indexed_at = datetime('now', 'localtime'),
                 ext_stale = 0, ext_index_status = ?7, ext_index_error = ?8,
                 ext_missing = 0,
                 updated_at = datetime('now', 'localtime')
             WHERE id = ?9",
            params![
                content, content_hash, mtime, size, source_hash, indexed_hash,
                status, error, note_id
            ],
        )?;
        Ok(())
    }

    /// 扫描统计（供 Service 汇总）
    pub fn external_mount_stats(&self, mount_id: i64) -> Result<(usize, usize), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let total: i64 = conn.query_row(
            "SELECT COUNT(*) FROM notes
             WHERE mount_id = ?1 AND is_deleted = 0 AND ext_missing = 0",
            params![mount_id],
            |r| r.get(0),
        )?;
        let missing: i64 = conn.query_row(
            "SELECT COUNT(*) FROM notes
             WHERE mount_id = ?1 AND is_deleted = 0 AND ext_missing = 1",
            params![mount_id],
            |r| r.get(0),
        )?;
        Ok((total as usize, missing as usize))
    }
}

/// 供 Service 层复用的空扫描结果
pub fn empty_scan_result(mount_id: i64) -> MountScanResult {
    MountScanResult {
        mount_id,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_input() -> ExternalMountInput {
        ExternalMountInput {
            name: "测试挂载".into(),
            root_path: "C:\\tmp\\kb-mount-test".into(),
            read_only: false,
            index_enabled: true,
            daily_mode: false,
            scan_interval: 10,
            sync_types: SyncTypeSettings::default(),
            sync_scope: MountSyncScope::default(),
        }
    }

    #[test]
    fn create_mount_and_upsert_shadow_note() {
        let db = Database::init(":memory:").unwrap();
        let mount = db.create_external_mount(&test_input()).unwrap();
        assert!(mount.root_folder_id.is_some());

        let folder = db
            .ensure_external_folder(mount.id, mount.root_folder_id, "sub")
            .unwrap();
        let (note_id, is_new) = db
            .upsert_external_note(
                mount.id,
                "sub/a.md",
                folder,
                "A",
                "# A\n\nhello #tag",
                "hash-a",
                "hash-a",
                "hash-a",
                100,
                12,
                Some("C:\\tmp\\kb-mount-test\\sub\\a.md"),
                Some("md"),
                Some("ok"),
                None,
                false,
            )
            .unwrap();
        assert!(is_new);

        let entries = db.list_external_entries(mount.id).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].rel_path, "sub/a.md");
        assert!(!entries[0].missing);

        // 同路径再次 upsert → 复用同一 note id
        let (same_id, was_new) = db
            .upsert_external_note(
                mount.id,
                "sub/a.md",
                folder,
                "A",
                "# A v2\n\nhello again",
                "hash-b",
                "hash-b",
                "hash-b",
                101,
                8,
                Some("C:\\tmp\\kb-mount-test\\sub\\a.md"),
                Some("md"),
                Some("ok"),
                None,
                false,
            )
            .unwrap();
        assert_eq!(same_id, note_id);
        assert!(!was_new);

        // 影子文档必须能被全文搜索命中（FTS 触发器自动同步）
        let hits = db
            .search_notes_filtered("hello", 10, &Default::default())
            .unwrap();
        assert!(
            hits.iter().any(|r| r.id == note_id),
            "外部影子文档应参与全文搜索"
        );

        // 标记缺失后再出现
        let missing = db.mark_external_missing_except(mount.id, &[]).unwrap();
        assert_eq!(missing, 1);
        let meta = db.get_external_note_meta(note_id).unwrap().unwrap();
        assert!(meta.missing);

        let missing = db
            .mark_external_missing_except(mount.id, &[note_id])
            .unwrap();
        assert_eq!(missing, 0);
    }

    #[test]
    fn index_only_docs_hidden_from_list_but_searchable() {
        let db = Database::init(":memory:").unwrap();
        let mount = db.create_external_mount(&test_input()).unwrap();

        let (md_id, _) = db
            .upsert_external_note(
                mount.id,
                "notes/a.md",
                mount.root_folder_id,
                "A",
                "hello markdown",
                "h-md",
                "h-md",
                "h-md",
                1,
                10,
                Some("C:\\tmp\\kb-mount-test\\notes\\a.md"),
                Some("md"),
                Some("ok"),
                None,
                false,
            )
            .unwrap();
        let (pdf_id, _) = db
            .upsert_external_note(
                mount.id,
                "docs/b.pdf",
                mount.root_folder_id,
                "B",
                "hello pdf",
                "h-pdf",
                "h-pdf",
                "h-pdf",
                2,
                20,
                Some("C:\\tmp\\kb-mount-test\\docs\\b.pdf"),
                Some("pdf"),
                Some("ok"),
                None,
                true,
            )
            .unwrap();

        // 文档列表只保留文本类外部文档
        let (notes, total) = db
            .list_notes(None, None, 1, 100, false, true, None, None, false, false, None, true)
            .unwrap();
        assert_eq!(total, 1, "索引-only 文档不应计入文档总数");
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].id, md_id);

        // 文档树模式：显式 include_external_docs 时包含二进制文档
        let (with_docs, total_with_docs) = db
            .list_notes(None, None, 1, 100, false, true, None, None, true, false, None, true)
            .unwrap();
        assert_eq!(total_with_docs, 2, "文档树应包含 PDF 影子文档");
        assert!(
            with_docs.iter().any(|n| n.id == pdf_id),
            "PDF 影子文档应出现在文档树数据里"
        );

        // 全文搜索仍能命中二进制文档
        let hits = db
            .search_notes_filtered("hello", 10, &Default::default())
            .unwrap();
        let pdf_hit = hits
            .iter()
            .find(|r| r.id == pdf_id)
            .expect("索引-only 文档仍应参与全文搜索");
        assert!(pdf_hit.ext_index_only, "搜索结果应带 index-only 标记");
        assert!(
            pdf_hit
                .abs_path
                .as_deref()
                .unwrap_or_default()
                .replace('\\', "/")
                .ends_with("docs/b.pdf"),
            "搜索结果应带原文件绝对路径; got = {:?}",
            pdf_hit.abs_path
        );
        assert!(!pdf_hit.read_only, "默认可写挂载不应标记只读");
        let md_hit = hits.iter().find(|r| r.id == md_id).expect("md 也应命中");
        assert!(!md_hit.ext_index_only, "文本类外部文档不应标记 index-only");

        // 挂载文件树仍展示全部条目，并带原文件绝对路径
        let entries = db.list_external_entries(mount.id).unwrap();
        assert_eq!(entries.len(), 2);
        let pdf = entries
            .iter()
            .find(|e| e.rel_path == "docs/b.pdf")
            .expect("pdf 应出现在挂载文件树");
        assert!(
            pdf.abs_path.replace('\\', "/").ends_with("docs/b.pdf"),
            "abs_path 应拼出原文件路径; got = {}",
            pdf.abs_path
        );
    }

    #[test]
    fn user_edited_detection_uses_indexed_baseline() {
        let row = |content: &str, indexed: Option<&str>| ExternalNoteRow {
            id: 1,
            source_hash: Some("src".into()),
            source_mtime: Some(1),
            source_size: Some(1),
            content_hash: Some(content.into()),
            indexed_hash: indexed.map(|s| s.to_string()),
            indexed_at: None,
            stale: false,
            status: None,
            error: None,
            source_type: Some("pdf".into()),
        };
        assert!(!row("same", Some("same")).user_edited());
        assert!(row("edited", Some("same")).user_edited());
        // 老数据没有基线：保守按未编辑处理
        assert!(!row("anything", None).user_edited());
    }

    #[test]
    fn stale_and_status_roundtrip() {
        let db = Database::init(":memory:").unwrap();
        let mount = db.create_external_mount(&test_input()).unwrap();
        let (note_id, _) = db
            .upsert_external_note(
                mount.id,
                "a.pdf",
                mount.root_folder_id,
                "A",
                "<p>text</p>",
                "source-hash",
                "content-hash",
                "content-hash",
                1,
                7,
                Some("C:\\tmp\\kb-mount-test\\a.pdf"),
                Some("pdf"),
                Some("ok"),
                None,
                true,
            )
            .unwrap();

        db.set_external_index_status(note_id, "failed", Some("boom"), true)
            .unwrap();
        let meta = db.get_external_note_meta(note_id).unwrap().unwrap();
        assert!(meta.stale);
        assert_eq!(meta.status.as_deref(), Some("failed"));
        assert_eq!(meta.error.as_deref(), Some("boom"));
        assert_eq!(meta.source_type.as_deref(), Some("pdf"));

        db.mark_external_stale(note_id, Some("changed")).unwrap();
        let meta = db.get_external_note_meta(note_id).unwrap().unwrap();
        assert!(meta.stale);
    }

    #[test]
    fn detach_keeps_note_as_local() {
        let db = Database::init(":memory:").unwrap();
        let mount = db.create_external_mount(&test_input()).unwrap();
        let (note_id, _) = db
            .upsert_external_note(
                mount.id,
                "a.md",
                mount.root_folder_id,
                "A",
                "content",
                "hash",
                "hash",
                "hash",
                1,
                7,
                Some("C:\\tmp\\kb-mount-test\\a.md"),
                Some("md"),
                Some("ok"),
                None,
                false,
            )
            .unwrap();

        db.detach_external_mount(mount.id).unwrap();
        assert!(db.get_external_mount_by_id(mount.id).unwrap().is_none());
        let note = db.get_note(note_id).unwrap().unwrap();
        assert_eq!(note.title, "A");
        assert!(db.get_external_note_meta(note_id).unwrap().is_none());
    }

    #[test]
    fn relocate_note_and_prune_old_mirror_folders() {
        let db = Database::init(":memory:").unwrap();
        let mount = db.create_external_mount(&test_input()).unwrap();
        let old_folder = db
            .ensure_external_folder(mount.id, mount.root_folder_id, "merge")
            .unwrap();
        let (note_id, _) = db
            .upsert_external_note(
                mount.id,
                "merge/inventory.md",
                old_folder,
                "Inventory",
                "body",
                "hash",
                "hash",
                "hash",
                100,
                10,
                Some("C:\\tmp\\kb-mount-test\\merge\\inventory.md"),
                Some("md"),
                Some("ok"),
                None,
                false,
            )
            .unwrap();

        // 外部归档：merge/ → archive/merge/
        let new_folder = db
            .ensure_external_folder(mount.id, mount.root_folder_id, "archive/merge")
            .unwrap();
        db.relocate_external_note(note_id, "archive/merge/inventory.md", new_folder)
            .unwrap();

        let meta = db.get_external_note_meta(note_id).unwrap().unwrap();
        assert_eq!(meta.rel_path, "archive/merge/inventory.md");
        assert!(!meta.missing);
        let note = db.get_note(note_id).unwrap().unwrap();
        assert_eq!(note.folder_id, new_folder);

        // 旧目录空壳被清掉；新目录保留
        let pruned = db.prune_empty_external_folders(mount.id).unwrap();
        assert_eq!(pruned, 1);
        let root_id = mount.root_folder_id.unwrap();
        let tree = db.list_folders_tree().unwrap();
        let root = tree.into_iter().find(|f| f.id == root_id).unwrap();
        assert!(root.children.iter().all(|c| c.name != "merge"));
        assert!(root.children.iter().any(|c| c.name == "archive"));
    }

    /// Windows 混用 `/` 时，`\\?\` 扩展路径会被 File::open 拒绝（os error 123）。
    #[test]
    fn purge_replaced_missing_notes_removes_archive_duplicates() {
        let db = Database::init(":memory:").unwrap();
        let mount = db.create_external_mount(&test_input()).unwrap();

        // 旧路径（已缺失，与归档后内容相同）
        let (old_same, _) = db
            .upsert_external_note(
                mount.id, "active/a.md", mount.root_folder_id, "A", "body",
                "hash-a", "hash-a", "hash-a", 1, 4,
                Some("C:\\tmp\\kb-mount-test\\active\\a.md"), Some("md"),
                Some("ok"), None, false,
            )
            .unwrap();
        // 旧路径（已缺失，归档后内容有改动，但文件名+标题+类型一致）
        let (old_edited, _) = db
            .upsert_external_note(
                mount.id, "active/b.md", mount.root_folder_id, "B", "old body",
                "hash-b-old", "hash-b-old", "hash-b-old", 1, 8,
                Some("C:\\tmp\\kb-mount-test\\active\\b.md"), Some("md"),
                Some("ok"), None, false,
            )
            .unwrap();
        // 仍存在且未被替代的缺失文档（应保留）
        let (old_only, _) = db
            .upsert_external_note(
                mount.id, "active/c.md", mount.root_folder_id, "C", "only",
                "hash-c", "hash-c", "hash-c", 1, 4,
                Some("C:\\tmp\\kb-mount-test\\active\\c.md"), Some("md"),
                Some("ok"), None, false,
            )
            .unwrap();
        db.mark_external_missing_except(mount.id, &[]).unwrap();

        // 新归档路径（活跃）
        let (new_same, _) = db
            .upsert_external_note(
                mount.id, "archive/a.md", mount.root_folder_id, "A", "body",
                "hash-a", "hash-a", "hash-a", 1, 4,
                Some("C:\\tmp\\kb-mount-test\\archive\\a.md"), Some("md"),
                Some("ok"), None, false,
            )
            .unwrap();
        let (new_edited, _) = db
            .upsert_external_note(
                mount.id, "archive/b.md", mount.root_folder_id, "B", "new body!",
                "hash-b-new", "hash-b-new", "hash-b-new", 2, 9,
                Some("C:\\tmp\\kb-mount-test\\archive\\b.md"), Some("md"),
                Some("ok"), None, false,
            )
            .unwrap();

        let removed = db.purge_replaced_missing_external_notes(mount.id).unwrap();
        assert_eq!(removed, 2);
        assert!(db.get_note(old_same).unwrap().is_none());
        assert!(db.get_note(old_edited).unwrap().is_none());
        assert!(db.get_note(old_only).unwrap().is_some());
        assert!(db.get_note(new_same).unwrap().is_some());
        assert!(db.get_note(new_edited).unwrap().is_some());
    }

    /// Windows 混用 `/` 时，`\\?\` 扩展路径会被 File::open 拒绝（os error 123）。
    #[test]
    fn native_rel_path_uses_platform_separator() {
        #[cfg(windows)]
        assert_eq!(native_rel_path("参考文献/a/b.pdf"), r"参考文献\a\b.pdf");
        #[cfg(not(windows))]
        assert_eq!(native_rel_path("参考文献/a/b.pdf"), "参考文献/a/b.pdf");
    }
}
