use std::collections::HashMap;

use rusqlite::{params, params_from_iter, types::Value, OptionalExtension};

use crate::error::AppError;
use crate::models::{EmptyFolderInfo, Folder};

use super::Database;

/// 文件夹是否属于外部挂载（挂载镜像目录不允许在普通文件夹 UI 里改名/移动/删除）
fn folder_mount_id(
    conn: &rusqlite::Connection,
    id: i64,
) -> Result<Option<i64>, AppError> {
    let value: Option<Option<i64>> = conn
        .query_row("SELECT mount_id FROM folders WHERE id = ?1", params![id], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(value.flatten())
}

/// BFS 收集某文件夹及其所有子孙文件夹 id。
pub(crate) fn bfs_descendant_ids(
    conn: &rusqlite::Connection,
    root_id: i64,
) -> Result<Vec<i64>, AppError> {
    let mut all_ids: Vec<i64> = vec![root_id];
    let mut frontier: Vec<i64> = vec![root_id];
    while !frontier.is_empty() {
        let placeholders: String = (1..=frontier.len())
            .map(|i| format!("?{}", i))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!("SELECT id FROM folders WHERE parent_id IN ({})", placeholders);
        let mut stmt = conn.prepare(&sql)?;
        let params_ref: Vec<&dyn rusqlite::types::ToSql> = frontier
            .iter()
            .map(|x| x as &dyn rusqlite::types::ToSql)
            .collect();
        let next: Vec<i64> = stmt
            .query_map(params_ref.as_slice(), |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        if next.is_empty() {
            break;
        }
        all_ids.extend(&next);
        frontier = next;
        if all_ids.len() > 5000 {
            log::warn!("[folders] 子树 ID 超过 5000，root={}，截断防止失控", root_id);
            break;
        }
    }
    Ok(all_ids)
}

/// 数据库中的平铺文件夹行
struct FolderRow {
    id: i64,
    name: String,
    parent_id: Option<i64>,
    sort_order: i32,
    note_count: usize,
    office_count: usize,
    pdf_count: usize,
    mount_id: Option<i64>,
    is_encrypted: bool,
    color: Option<String>,
}

impl Database {
    // ─── 文件夹 DAO ───────────────────────────────

    /// 创建文件夹
    pub fn create_folder(&self, name: &str, parent_id: Option<i64>) -> Result<Folder, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;

        conn.execute(
            "INSERT INTO folders (name, parent_id) VALUES (?1, ?2)",
            params![name, parent_id],
        )?;

        let id = conn.last_insert_rowid();

        Ok(Folder {
            id,
            name: name.to_string(),
            parent_id,
            sort_order: 0,
            children: vec![],
            note_count: 0,
            office_count: 0,
            pdf_count: 0,
            mount_id: None,
            is_encrypted: false,
            color: None,
        })
    }

    /// 设置 / 取消文件夹加密标记（只改标记，批量加解密由 Service 层负责）。
    pub fn set_folder_encrypted(&self, id: i64, encrypted: bool) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let affected = conn.execute(
            "UPDATE folders
             SET is_encrypted = ?1, updated_at = datetime('now', 'localtime')
             WHERE id = ?2",
            params![encrypted as i32, id],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound(format!("文件夹 {} 不存在", id)));
        }
        Ok(())
    }

    /// 文件夹子树（含自身）里未回收的文档 id。`encrypted` 按加密状态筛；
    /// 白板等非文本文档不在内（白板 content 是画布 JSON，加密后编辑器读不了）。
    pub fn list_folder_subtree_note_ids(
        &self,
        folder_id: i64,
        encrypted: bool,
    ) -> Result<Vec<i64>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let folder_ids = bfs_descendant_ids(&conn, folder_id)?;
        if folder_ids.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = (1..=folder_ids.len())
            .map(|i| format!("?{}", i))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT id FROM notes
             WHERE folder_id IN ({}) AND is_deleted = 0 AND is_encrypted = {}
               AND COALESCE(note_type, 'markdown') NOT IN ('whiteboard')",
            placeholders,
            encrypted as i32
        );
        let mut stmt = conn.prepare(&sql)?;
        let ids = stmt
            .query_map(params_from_iter(folder_ids.iter()), |r| r.get::<_, i64>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    /// 这个文件夹或它的任一祖先是否标了加密（加密文件夹的子文件夹也算加密区）。
    pub fn is_folder_in_encrypted_tree(&self, folder_id: i64) -> Result<bool, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let mut cur = Some(folder_id);
        let mut guard = 0;
        while let Some(id) = cur {
            let row: Option<(i32, Option<i64>)> = conn
                .query_row(
                    "SELECT is_encrypted, parent_id FROM folders WHERE id = ?1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .ok();
            match row {
                Some((enc, parent)) => {
                    if enc != 0 {
                        return Ok(true);
                    }
                    cur = parent;
                }
                None => return Ok(false),
            }
            guard += 1;
            if guard > 256 {
                break; // 防脏数据成环
            }
        }
        Ok(false)
    }

    /// 所有加密文件夹子树里还是明文的文档（保险库锁着时新建 / 同步来的 / MCP 写入的），
    /// 解锁后补加密用。
    pub fn list_plain_notes_in_encrypted_folders(&self) -> Result<Vec<i64>, AppError> {
        let roots: Vec<i64> = {
            let conn = self
                .conn
                .lock()
                .map_err(|e| AppError::Custom(e.to_string()))?;
            let mut stmt = conn.prepare("SELECT id FROM folders WHERE is_encrypted = 1")?;
            let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let mut out = Vec::new();
        for root in roots {
            for id in self.list_folder_subtree_note_ids(root, false)? {
                if !out.contains(&id) {
                    out.push(id);
                }
            }
        }
        Ok(out)
    }

    /// 按 (parent_id, name) 查找文件夹：用于导入时同名合并/复用，避免重复创建。
    ///
    /// 注意：SQLite 的 NULL 比较不走普通 `=`，所以根层（parent_id IS NULL）要单独分支。
    pub fn find_folder_by_name(
        &self,
        parent_id: Option<i64>,
        name: &str,
    ) -> Result<Option<i64>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;

        let result = match parent_id {
            Some(pid) => conn
                .query_row(
                    "SELECT id FROM folders WHERE parent_id = ?1 AND name = ?2 LIMIT 1",
                    params![pid, name],
                    |row| row.get::<_, i64>(0),
                )
                .ok(),
            None => conn
                .query_row(
                    "SELECT id FROM folders WHERE parent_id IS NULL AND name = ?1 LIMIT 1",
                    params![name],
                    |row| row.get::<_, i64>(0),
                )
                .ok(),
        };
        Ok(result)
    }

    /// 重命名文件夹
    pub fn rename_folder(&self, id: i64, name: &str) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;

        if folder_mount_id(&conn, id)?.is_some() {
            return Err(AppError::InvalidInput(
                "外部目录的镜像文件夹不能在这里重命名，请直接修改磁盘目录".into(),
            ));
        }

        let affected = conn.execute(
            "UPDATE folders SET name = ?1 WHERE id = ?2",
            params![name, id],
        )?;

        if affected == 0 {
            return Err(AppError::NotFound(format!("文件夹 {} 不存在", id)));
        }

        Ok(())
    }

    /// 删除文件夹（文档的 folder_id 由 ON DELETE SET NULL 自动置空）
    pub fn delete_folder(&self, id: i64) -> Result<bool, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        if folder_mount_id(&conn, id)?.is_some() {
            // 挂载点自身已被删除时可能留下孤儿镜像文件夹，这种行允许直接删掉；
            // 挂载点仍存在时由 Service 层判断磁盘目录是否已消失再决定。
            let mount_exists: i64 = conn.query_row(
                "SELECT EXISTS(
                     SELECT 1 FROM external_mounts m
                     JOIN folders f ON f.mount_id = m.id
                     WHERE f.id = ?1
                 )",
                params![id],
                |row| row.get(0),
            )?;
            if mount_exists != 0 {
                return Err(AppError::InvalidInput(
                    "外部目录的镜像文件夹不能直接删除，请在「外部目录」页移除挂载".into(),
                ));
            }
        }
        let affected = conn.execute("DELETE FROM folders WHERE id = ?1", params![id])?;
        Ok(affected > 0)
    }

    /// 检查文件夹是否含有子内容（子文件夹 或 未回收的文档）
    /// 回收站中的文档（is_deleted = 1）不计入阻止条件
    /// 收集 root 文件夹自身 + 所有子孙文件夹的 ID（用于"递归列出子树文档"场景）
    ///
    /// 实现：用 BFS 一路扫 parent_id，避免递归 SQL CTE。folder 表通常 < 1000 条，
    /// 嵌套深度也很浅，BFS 一两次 SELECT 就跑完。
    /// 返回包含 root 自身的 ID 列表（顺序：BFS 层序）。
    pub fn collect_descendant_folder_ids(&self, root_id: i64) -> Result<Vec<i64>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;

        let mut all_ids: Vec<i64> = vec![root_id];
        let mut frontier: Vec<i64> = vec![root_id];

        while !frontier.is_empty() {
            // 一次拿一层的所有子文件夹（IN 子句动态拼 placeholder）
            let placeholders: String = (1..=frontier.len())
                .map(|i| format!("?{}", i))
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "SELECT id FROM folders WHERE parent_id IN ({})",
                placeholders
            );
            let mut stmt = conn.prepare(&sql)?;
            let params_ref: Vec<&dyn rusqlite::types::ToSql> = frontier
                .iter()
                .map(|x| x as &dyn rusqlite::types::ToSql)
                .collect();
            let next: Vec<i64> = stmt
                .query_map(params_ref.as_slice(), |row| row.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
            if next.is_empty() {
                break;
            }
            all_ids.extend(&next);
            frontier = next;
            // 防御性上限：超过 5000 个文件夹的子树几乎不可能，遇到就停
            if all_ids.len() > 5000 {
                log::warn!(
                    "[folders] 子树 ID 超过 5000，root={}，截断防止失控",
                    root_id
                );
                break;
            }
        }

        Ok(all_ids)
    }

    /// 详细版：返回 `(子文件夹数, 未在回收站的文档数)`，
    /// 让 service 层给具体错误（"还有 2 个子文件夹"/"还有 3 篇文档（含隐藏 / 加密 / 仍存在数据库的）"）。
    /// 隐藏文档 / 加密文档在 UI 默认看不到，但 is_deleted=0 仍算"占用"——这里完整计数避免用户困惑。
    pub fn folder_children_count(&self, id: i64) -> Result<(i64, i64), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let sub_folders: i64 = conn.query_row(
            "SELECT COUNT(*) FROM folders WHERE parent_id = ?1",
            params![id],
            |row| row.get(0),
        )?;
        let active_sql = format!(
            "SELECT COUNT(*) FROM notes WHERE folder_id = ?1 AND is_deleted = 0 AND NOT {}",
            super::external_index_only_sql("notes.id")
        );
        let active_notes: i64 = conn.query_row(&active_sql, params![id], |row| row.get(0))?;
        Ok((sub_folders, active_notes))
    }

    /// 批量设置文件夹 sort_order（按给定顺序赋值 0..N-1）
    pub fn set_folder_sort_orders(&self, ordered_ids: &[i64]) -> Result<(), AppError> {
        if ordered_ids.is_empty() {
            return Ok(());
        }
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let tx = conn.transaction()?;
        for (idx, id) in ordered_ids.iter().enumerate() {
            tx.execute(
                "UPDATE folders SET sort_order = ?1 WHERE id = ?2",
                params![idx as i64, id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// 修改文件夹父节点（拖拽移动）
    /// new_parent_id == None 表示移到根节点
    pub fn move_folder(&self, id: i64, new_parent_id: Option<i64>) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;

        if folder_mount_id(&conn, id)?.is_some() {
            return Err(AppError::InvalidInput(
                "外部目录的镜像文件夹不能拖拽移动，请直接调整磁盘目录".into(),
            ));
        }
        if let Some(pid) = new_parent_id {
            if folder_mount_id(&conn, pid)?.is_some() {
                return Err(AppError::InvalidInput(
                    "不能把文件夹移动到外部挂载目录中".into(),
                ));
            }
        }

        // 防循环：new_parent_id 不能是自己，也不能是自己的后代
        if let Some(pid) = new_parent_id {
            if pid == id {
                return Err(AppError::InvalidInput("不能把文件夹移到自身".into()));
            }
            // 沿父链向上走，若遇到 id 则说明目标是当前文件夹的后代
            let mut cursor: Option<i64> = Some(pid);
            while let Some(current) = cursor {
                if current == id {
                    return Err(AppError::InvalidInput(
                        "不能把文件夹移到自己的子孙中".into(),
                    ));
                }
                cursor = conn
                    .query_row(
                        "SELECT parent_id FROM folders WHERE id = ?1",
                        params![current],
                        |row| row.get::<_, Option<i64>>(0),
                    )
                    .ok()
                    .flatten();
            }
        }

        let affected = conn.execute(
            "UPDATE folders SET parent_id = ?1 WHERE id = ?2",
            params![new_parent_id, id],
        )?;

        if affected == 0 {
            return Err(AppError::NotFound(format!("文件夹 {} 不存在", id)));
        }

        Ok(())
    }

    /// 删除候选中的空文件夹（无子文件夹且无文档），返回删除数。
    pub fn prune_empty_folders(&self, candidate_ids: &[i64]) -> Result<usize, AppError> {
        if candidate_ids.is_empty() {
            return Ok(0);
        }
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let tx = conn.transaction()?;
        let mut deleted = 0usize;
        for id in candidate_ids {
            let has_child: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM folders WHERE parent_id = ?1)",
                params![id],
                |row| row.get::<_, i64>(0),
            )? != 0;
            if has_child {
                continue;
            }
            let has_note: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM notes WHERE folder_id = ?1 AND is_deleted = 0)",
                params![id],
                |row| row.get::<_, i64>(0),
            )? != 0;
            if has_note {
                continue;
            }
            deleted += tx.execute("DELETE FROM folders WHERE id = ?1", params![id])?;
        }
        tx.commit()?;
        Ok(deleted)
    }

    /// 设置文件夹颜色（hex `#RRGGBB`，传 None 清除）；格式校验由 Service 层负责
    pub fn set_folder_color(&self, id: i64, color: Option<&str>) -> Result<(), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let affected = conn.execute(
            "UPDATE folders SET color = ?1 WHERE id = ?2",
            params![color, id],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound(format!("文件夹 {} 不存在", id)));
        }
        Ok(())
    }

    /// 整棵子树统计：返回 `(子孙文件夹数（不含 root）, 子树内未回收的普通笔记数, 子树内未回收的日记数)`
    pub fn folder_subtree_stats(&self, root_id: i64) -> Result<(i64, i64, i64), AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let ids = bfs_descendant_ids(&conn, root_id)?;
        let descendant_folders = (ids.len() as i64 - 1).max(0);
        let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let args: Vec<Value> = ids.iter().map(|id| Value::Integer(*id)).collect();
        let note_sql = format!(
            "SELECT COUNT(*) FROM notes
             WHERE folder_id IN ({}) AND is_deleted = 0 AND is_daily = 0 AND NOT {}",
            placeholders,
            super::external_index_only_sql("notes.id")
        );
        let active_notes: i64 =
            conn.query_row(&note_sql, params_from_iter(args.iter()), |row| row.get(0))?;
        let daily_sql = format!(
            "SELECT COUNT(*) FROM notes
             WHERE folder_id IN ({}) AND is_deleted = 0 AND is_daily = 1",
            placeholders
        );
        let dailies: i64 =
            conn.query_row(&daily_sql, params_from_iter(args.iter()), |row| row.get(0))?;
        Ok((descendant_folders, active_notes, dailies))
    }

    /// 级联删除文件夹子树：子树内普通笔记软删进回收站（可恢复）+ 物理删除子树文件夹。
    /// 日记不软删，仅因文件夹消失被 ON DELETE SET NULL 置为未分类。
    /// 返回 `(软删笔记数, 删除文件夹数, 脱离文件夹的日记数)`。
    pub fn delete_folder_cascade(&self, root_id: i64) -> Result<(usize, usize, usize), AppError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let tx = conn.transaction()?;
        let ids = bfs_descendant_ids(&*tx, root_id)?;
        let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let args: Vec<Value> = ids.iter().map(|id| Value::Integer(*id)).collect();

        // 0) 先数日记（删完文件夹 folder_id 已被 SET NULL）
        let daily_sql = format!(
            "SELECT COUNT(*) FROM notes
             WHERE folder_id IN ({}) AND is_deleted = 0 AND is_daily = 1",
            placeholders
        );
        let dailies_detached: usize =
            tx.query_row(&daily_sql, params_from_iter(args.iter()), |row| {
                row.get::<_, i64>(0)
            })? as usize;

        // 1) 软删子树内未回收的普通笔记（日记不动）
        let note_sql = format!(
            "UPDATE notes SET is_deleted = 1, deleted_at = datetime('now', 'localtime') \
             WHERE folder_id IN ({}) AND is_deleted = 0 AND is_daily = 0 AND NOT {}",
            placeholders,
            super::external_index_only_sql("notes.id")
        );
        let notes_trashed = tx.execute(&note_sql, params_from_iter(args.iter()))?;

        // 2) 物理删除整棵子树的文件夹
        let folder_sql = format!("DELETE FROM folders WHERE id IN ({})", placeholders);
        let folders_deleted = tx.execute(&folder_sql, params_from_iter(args.iter()))?;

        tx.commit()?;
        Ok((notes_trashed, folders_deleted, dailies_detached))
    }

    /// 把某父节点下的直接子文件夹按时间排一次，结果写回 sort_order，返回排好的 id 列表。
    /// - by_updated = true：按子树内最近一篇未删笔记的 updated_at 降序
    /// - by_updated = false：按文件夹 created_at 降序
    pub fn sort_child_folders_by_time(
        &self,
        parent_id: Option<i64>,
        by_updated: bool,
    ) -> Result<Vec<i64>, AppError> {
        let order = if by_updated {
            "t.last_updated IS NULL, t.last_updated DESC, f.name"
        } else {
            "f.created_at DESC, f.id DESC"
        };
        let sql = format!(
            "WITH RECURSIVE sub(root, id) AS (
                 SELECT id, id FROM folders WHERE parent_id IS ?1
                 UNION ALL
                 SELECT sub.root, f.id FROM folders f JOIN sub ON f.parent_id = sub.id
             )
             SELECT f.id FROM folders f
             LEFT JOIN (
                 SELECT sub.root AS root, MAX(n.updated_at) AS last_updated
                 FROM sub JOIN notes n ON n.folder_id = sub.id AND n.is_deleted = 0
                 GROUP BY sub.root
             ) t ON t.root = f.id
             WHERE f.parent_id IS ?1
             ORDER BY {order}"
        );
        let ids: Vec<i64> = {
            let conn = self
                .conn
                .lock()
                .map_err(|e| AppError::Custom(e.to_string()))?;
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params![parent_id], |row| row.get(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        self.set_folder_sort_orders(&ids)?;
        Ok(ids)
    }

    /// 扫描全库「空文件夹」：子树内（含自身）没有任何未回收笔记（日记 / 隐藏 / 加密都算有内容）
    pub fn list_empty_folders(&self) -> Result<Vec<EmptyFolderInfo>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;

        let mut stmt = conn.prepare("SELECT id, name, parent_id FROM folders")?;
        let rows: Vec<(i64, String, Option<i64>)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        if rows.is_empty() {
            return Ok(Vec::new());
        }

        let mut own: HashMap<i64, i64> = HashMap::new();
        let mut stmt = conn.prepare(
            "SELECT folder_id, COUNT(*) FROM notes
             WHERE is_deleted = 0 AND folder_id IS NOT NULL
             GROUP BY folder_id",
        )?;
        for r in stmt.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))? {
            let (fid, n) = r?;
            own.insert(fid, n);
        }
        drop(stmt);

        let mut parent_of: HashMap<i64, Option<i64>> = HashMap::new();
        let mut name_of: HashMap<i64, String> = HashMap::new();
        let mut children: HashMap<i64, Vec<i64>> = HashMap::new();
        for (id, name, parent) in &rows {
            parent_of.insert(*id, *parent);
            name_of.insert(*id, name.clone());
            if let Some(p) = parent {
                children.entry(*p).or_default().push(*id);
            }
        }

        // 自底向上累加子树笔记数，按父链深度倒序处理避免递归爆栈
        let mut depth: HashMap<i64, usize> = HashMap::new();
        for (id, _, _) in &rows {
            let mut d = 0usize;
            let mut cursor = parent_of.get(id).copied().flatten();
            while let Some(p) = cursor {
                d += 1;
                if d > rows.len() {
                    log::warn!("[folders] 文件夹 {} 的父链疑似成环，深度计算截断", id);
                    break;
                }
                cursor = parent_of.get(&p).copied().flatten();
            }
            depth.insert(*id, d);
        }
        let mut order: Vec<i64> = rows.iter().map(|(id, _, _)| *id).collect();
        order.sort_by_key(|id| std::cmp::Reverse(depth.get(id).copied().unwrap_or(0)));

        let mut subtree: HashMap<i64, i64> = HashMap::new();
        for id in &order {
            let mut total = own.get(id).copied().unwrap_or(0);
            if let Some(kids) = children.get(id) {
                for k in kids {
                    total += subtree.get(k).copied().unwrap_or(0);
                }
            }
            subtree.insert(*id, total);
        }

        let mut result: Vec<EmptyFolderInfo> = rows
            .iter()
            .filter(|(id, _, _)| subtree.get(id).copied().unwrap_or(0) == 0)
            .map(|(id, _, _)| EmptyFolderInfo {
                id: *id,
                path: folder_full_path(*id, &name_of, &parent_of),
            })
            .collect();
        result.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(result)
    }

    /// 批量物理删除文件夹（调用方负责确认它们是空的）。按 500 一批分块，返回实际删除条数。
    pub fn delete_folders_batch(&self, ids: &[i64]) -> Result<usize, AppError> {
        if ids.is_empty() {
            return Ok(0);
        }
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;
        let tx = conn.transaction()?;
        let mut deleted = 0usize;
        for chunk in ids.chunks(500) {
            let placeholders = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(",");
            let sql = format!("DELETE FROM folders WHERE id IN ({})", placeholders);
            let args: Vec<Value> = chunk.iter().map(|id| Value::Integer(*id)).collect();
            deleted += tx.execute(&sql, params_from_iter(args.iter()))?;
        }
        tx.commit()?;
        Ok(deleted)
    }

    /// 获取所有文件夹（平铺查询，含每个文件夹的文档数），构建为树形结构
    pub fn list_folders_tree(&self) -> Result<Vec<Folder>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| AppError::Custom(e.to_string()))?;

        let ext_only = super::external_index_only_sql("n.id");
        let tree_sql = format!(
            "SELECT f.id, f.name, f.parent_id, f.sort_order,
                    (SELECT COUNT(*) FROM notes n
                       WHERE n.folder_id = f.id AND n.is_deleted = 0 AND NOT {ext_only}) AS note_count,
                    (SELECT COUNT(*) FROM notes n
                       WHERE n.folder_id = f.id AND n.is_deleted = 0 AND {ext_only}
                         AND lower(COALESCE(n.source_file_type, '')) IN
                             ('docx','docm','doc','pptx','pptm','xlsx','xls','xlsm','xlsb','ods','csv','tsv')) AS office_count,
                    (SELECT COUNT(*) FROM notes n
                       WHERE n.folder_id = f.id AND n.is_deleted = 0 AND {ext_only}
                         AND lower(COALESCE(n.source_file_type, '')) = 'pdf') AS pdf_count,
                    f.mount_id, f.is_encrypted, f.color
             FROM folders f ORDER BY f.sort_order, f.name"
        );
        let mut stmt = conn.prepare(&tree_sql)?;

        let rows: Vec<FolderRow> = stmt
            .query_map([], |row| {
                Ok(FolderRow {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    parent_id: row.get(2)?,
                    sort_order: row.get(3)?,
                    note_count: row.get(4)?,
                    office_count: row.get(5)?,
                    pdf_count: row.get(6)?,
                    mount_id: row.get(7)?,
                    is_encrypted: row.get::<_, i32>(8)? != 0,
                    color: row.get(9)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(build_folder_tree(&rows))
    }
}

/// 将平铺的文件夹列表构建为树形结构。
///
/// 计数在这里做一次自底向上汇总：SQL 只统计直属文档，父文件夹的
/// note_count / office_count / pdf_count 再加上所有子文件夹的汇总值。
/// 单次查询 + O(n) 遍历，避免对每个文件夹各发一条递归 SQL（N+1）。
fn build_folder_tree(rows: &[FolderRow]) -> Vec<Folder> {
    // 递归构建：找到所有 parent_id == target 的节点
    fn build_children(rows: &[FolderRow], parent_id: Option<i64>) -> Vec<Folder> {
        rows.iter()
            .filter(|r| r.parent_id == parent_id)
            .map(|r| {
                let children = build_children(rows, Some(r.id));
                let mut note_count = r.note_count;
                let mut office_count = r.office_count;
                let mut pdf_count = r.pdf_count;
                for c in &children {
                    note_count += c.note_count;
                    office_count += c.office_count;
                    pdf_count += c.pdf_count;
                }
                Folder {
                    id: r.id,
                    name: r.name.clone(),
                    parent_id: r.parent_id,
                    sort_order: r.sort_order,
                    children,
                    note_count,
                    office_count,
                    pdf_count,
                    mount_id: r.mount_id,
                    is_encrypted: r.is_encrypted,
                    color: r.color.clone(),
                }
            })
            .collect()
    }

    build_children(rows, None)
}

/// 从根到目标文件夹的完整路径（`日记/2020/2020-05-26`）
fn folder_full_path(
    id: i64,
    name_of: &HashMap<i64, String>,
    parent_of: &HashMap<i64, Option<i64>>,
) -> String {
    let mut segs: Vec<&str> = Vec::new();
    let mut cursor = Some(id);
    let limit = name_of.len() + 1;
    while let Some(cur) = cursor {
        match name_of.get(&cur) {
            Some(name) => segs.push(name.as_str()),
            None => break,
        }
        if segs.len() > limit {
            break;
        }
        cursor = parent_of.get(&cur).copied().flatten();
    }
    segs.reverse();
    segs.join("/")
}
