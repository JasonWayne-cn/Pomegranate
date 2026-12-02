//! 多端同步范围（全部 / 白名单 / 黑名单）。
//!
//! 规则：
//! - 三种模式互斥，由 `sync_v1_scope_mode` 决定；
//! - 白名单 / 黑名单只存**最顶层**的节点 stable_uuid，保存时归一化；
//! - 未分类文档用哨兵 [`UNCATEGORIZED`] 表示；
//! - 文件夹分两层判定：
//!   - **结构允许**：为了保持层级，白名单选中子文件夹时，其祖先文件夹仍会同步；
//!   - **内容允许**：只有选中子树内的笔记/文件夹内容参与同步。
//! - 外部挂载文件夹（`mount_id` 非空）永远不参与多端同步。

use std::collections::{HashMap, HashSet};

use crate::database::Database;
use crate::error::AppError;
use crate::models::sync_scope::{SyncScopeMode, SyncScopeNode, SyncScopeView};
use crate::models::SyncManifestV1;

pub const MODE_CONFIG: &str = "sync_v1_scope_mode";
pub const ROOTS_CONFIG: &str = "sync_v1_scope_folder_uuids";
/// 未分类文档的虚拟节点 key（stable_uuid 不会是这种形式）
pub const UNCATEGORIZED: &str = "__uncategorized__";

/// `(id, stable_uuid, parent_id, name, mount_id, sort_order)`
pub type FolderScopeRow = (i64, Option<String>, Option<i64>, String, Option<i64>, i32);
/// `(id, stable_uuid, folder_id, is_deleted)`
pub type NoteScopeRow = (i64, String, Option<i64>, bool);

/// 一次同步使用的范围快照。
pub struct SyncScope {
    pub mode: SyncScopeMode,
    pub roots: HashSet<String>,
    pub uncategorized_allowed: bool,
    parent_uuid: HashMap<String, Option<String>>,
    /// 外部挂载镜像文件夹的 uuid：永远不参与同步
    non_syncable_uuids: HashSet<String>,
    /// 白名单中作为"结构祖先"的文件夹 uuid
    structural_uuids: HashSet<String>,
    /// 本地落在不同步区域的笔记（含软删除），用于抑制远端拉回
    excluded_note_uuids: HashSet<String>,
    excluded_note_ids: HashSet<i64>,
}

impl SyncScope {
    /// 读取配置并构建范围快照。
    pub fn load(db: &Database) -> Result<Self, AppError> {
        Ok(load_inner(db)?.0)
    }

    /// 同步范围设置页视图。
    pub fn view(db: &Database) -> Result<SyncScopeView, AppError> {
        let (scope, folders, notes) = load_inner(db)?;
        let mount_ids: HashSet<i64> = folders
            .iter()
            .filter(|row| row.4.is_some())
            .map(|row| row.0)
            .collect();
        let total_note_count = notes
            .iter()
            .filter(|(_, _, folder_id, deleted)| {
                !*deleted && folder_id.map_or(true, |id| !mount_ids.contains(&id))
            })
            .count();
        let uncategorized_note_count = notes
            .iter()
            .filter(|(_, _, folder_id, deleted)| !*deleted && folder_id.is_none())
            .count();
        let mut roots: Vec<String> = scope.roots.iter().cloned().collect();
        roots.sort();

        Ok(SyncScopeView {
            mode: scope.mode,
            roots,
            uncategorized_allowed: scope.uncategorized_allowed,
            uncategorized_note_count,
            total_note_count,
            tree: build_tree(&folders, &notes),
        })
    }

    /// 笔记是否允许同步（内容维度 + 本地移动覆盖）。
    pub fn note_allowed(&self, note_uuid: &str, folder_uuid: Option<&str>) -> bool {
        if self.excluded_note_uuids.contains(note_uuid) {
            return false;
        }
        match folder_uuid {
            Some(uuid) => self.folder_content_allowed(uuid),
            None => self.uncategorized_allowed,
        }
    }

    /// 文件夹条目是否允许同步（结构维度）。
    pub fn folder_structure_allowed(&self, uuid: &str) -> bool {
        self.folder_structure_allowed_with(uuid, &self.parent_uuid)
    }

    /// 文件夹内容是否允许同步（笔记/子内容维度）。
    pub fn folder_content_allowed(&self, uuid: &str) -> bool {
        self.folder_content_allowed_with(uuid, &self.parent_uuid)
    }

    /// 过滤本地 manifest：笔记、文件夹、附件。
    pub fn apply_to_local_manifest(
        &self,
        db: &Database,
        manifest: &mut SyncManifestV1,
    ) -> Result<(), AppError> {
        manifest
            .entries
            .retain(|entry| self.note_allowed(&entry.stable_id, entry.folder_uuid.as_deref()));
        manifest
            .folders
            .retain(|folder| self.folder_structure_allowed(&folder.stable_id));

        if !self.excluded_note_ids.is_empty() {
            let pairs = db.list_note_attachment_hash_pairs()?;
            let allowed_hashes: HashSet<String> = pairs
                .into_iter()
                .filter(|(note_id, _)| !self.excluded_note_ids.contains(note_id))
                .map(|(_, hash)| hash)
                .collect();
            manifest
                .attachments
                .retain(|attachment| allowed_hashes.contains(&attachment.hash));
        }
        Ok(())
    }

    /// 过滤远端 manifest 的副本：被排除的文件夹/笔记不参与 diff。
    ///
    /// **只用于 pull 的计算副本**；push 写远端时仍应使用完整远端 manifest 合并，
    /// 避免把其他设备的数据从同步清单里抹掉。
    pub fn apply_to_remote_manifest(&self, remote: &mut SyncManifestV1) {
        let remote_parent: HashMap<String, Option<String>> = remote
            .folders
            .iter()
            .map(|folder| (folder.stable_id.clone(), folder.parent_stable_id.clone()))
            .collect();

        remote.folders.retain(|folder| {
            self.folder_structure_allowed_with(&folder.stable_id, &remote_parent)
        });
        remote.entries.retain(|entry| {
            if self.excluded_note_uuids.contains(&entry.stable_id) {
                return false;
            }
            match entry.folder_uuid.as_deref() {
                Some(uuid) => self.folder_content_allowed_with(uuid, &remote_parent),
                None => self.uncategorized_allowed,
            }
        });
    }

    fn folder_structure_allowed_with(
        &self,
        uuid: &str,
        parent_of: &HashMap<String, Option<String>>,
    ) -> bool {
        if self.non_syncable_uuids.contains(uuid) {
            return false;
        }
        match self.mode {
            SyncScopeMode::All => true,
            SyncScopeMode::Include => {
                self.ancestor_in_roots(uuid, parent_of) || self.structural_uuids.contains(uuid)
            }
            SyncScopeMode::Exclude => !self.ancestor_in_roots(uuid, parent_of),
        }
    }

    fn folder_content_allowed_with(
        &self,
        uuid: &str,
        parent_of: &HashMap<String, Option<String>>,
    ) -> bool {
        if self.non_syncable_uuids.contains(uuid) {
            return false;
        }
        match self.mode {
            SyncScopeMode::All => true,
            SyncScopeMode::Include => self.ancestor_in_roots(uuid, parent_of),
            SyncScopeMode::Exclude => !self.ancestor_in_roots(uuid, parent_of),
        }
    }

    fn ancestor_in_roots(
        &self,
        uuid: &str,
        parent_of: &HashMap<String, Option<String>>,
    ) -> bool {
        let mut current = Some(uuid.to_string());
        let mut hops = 0usize;
        while let Some(node) = current {
            if self.roots.contains(&node) {
                return true;
            }
            hops += 1;
            if hops > 512 {
                return false;
            }
            current = parent_of.get(&node).cloned().flatten();
        }
        false
    }
}

fn load_inner(
    db: &Database,
) -> Result<(SyncScope, Vec<FolderScopeRow>, Vec<NoteScopeRow>), AppError> {
    let mode = SyncScopeMode::parse(db.get_config(MODE_CONFIG)?.as_deref());
    let raw_roots: Vec<String> = db
        .get_config(ROOTS_CONFIG)?
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    let folders = db.list_folder_scope_rows()?;
    let notes = db.list_note_scope_rows()?;
    let scope = SyncScope::build(mode, &raw_roots, &folders, &notes);
    Ok((scope, folders, notes))
}

/// 保存同步范围。返回保存后的归一化视图。
pub fn set_scope(
    db: &Database,
    mode: SyncScopeMode,
    raw_roots: &[String],
) -> Result<SyncScopeView, AppError> {
    let folders = db.list_folder_scope_rows()?;
    let mut roots = normalize_roots(raw_roots, &folders);

    if mode == SyncScopeMode::Include && roots.is_empty() {
        return Err(AppError::InvalidInput(
            "白名单模式至少选择一个文件夹或「未分类文档」；如果不想同步任何内容，请关闭同步源。"
                .into(),
        ));
    }
    if mode == SyncScopeMode::All {
        roots.clear();
    }

    db.set_config(MODE_CONFIG, mode.as_str())?;
    db.set_config(
        ROOTS_CONFIG,
        &serde_json::to_string(&roots)
            .map_err(|e| AppError::Custom(format!("保存同步范围失败: {e}")))?,
    )?;
    SyncScope::view(db)
}

/// 归一化：只保留存在的 uuid + 未分类哨兵，并去掉被祖先覆盖的后代。
pub fn normalize_roots(raw: &[String], folders: &[FolderScopeRow]) -> Vec<String> {
    let id_to_uuid: HashMap<i64, String> = folders
        .iter()
        .filter(|row| row.4.is_none())
        .filter_map(|row| row.1.clone().map(|uuid| (row.0, uuid)))
        .collect();
    let parent_uuid: HashMap<String, Option<String>> = folders
        .iter()
        .filter(|row| row.4.is_none())
        .filter_map(|row| {
            row.1.clone().map(|uuid| {
                let parent = row.2.and_then(|id| id_to_uuid.get(&id).cloned());
                (uuid, parent)
            })
        })
        .collect();

    let selected: HashSet<String> = raw
        .iter()
        .map(|item| item.trim().to_string())
        .filter(|item| item == UNCATEGORIZED || parent_uuid.contains_key(item))
        .collect();

    let mut out = Vec::new();
    for uuid in &selected {
        if uuid == UNCATEGORIZED {
            out.push(uuid.clone());
            continue;
        }
        let mut covered = false;
        let mut current = parent_uuid.get(uuid).cloned().flatten();
        let mut hops = 0usize;
        while let Some(parent) = current {
            if selected.contains(&parent) {
                covered = true;
                break;
            }
            hops += 1;
            if hops > 512 {
                break;
            }
            current = parent_uuid.get(&parent).cloned().flatten();
        }
        if !covered {
            out.push(uuid.clone());
        }
    }
    out.sort();
    out.dedup();
    out
}

impl SyncScope {
    fn build(
        mode: SyncScopeMode,
        raw_roots: &[String],
        folders: &[FolderScopeRow],
        notes: &[NoteScopeRow],
    ) -> Self {
        let mut mode = mode;
        let mut roots: HashSet<String> = normalize_roots(raw_roots, folders).into_iter().collect();
        // 白名单被清空时退回「全部同步」，避免一次配置损坏导致同步静默停摆。
        if mode == SyncScopeMode::Include && roots.is_empty() {
            log::warn!("[sync_v1] 白名单为空，按全部同步处理");
            mode = SyncScopeMode::All;
        }
        if mode == SyncScopeMode::All {
            roots.clear();
        }

        let parent_uuid = build_parent_uuid(folders);
        let non_syncable_uuids: HashSet<String> = folders
            .iter()
            .filter(|row| row.4.is_some())
            .filter_map(|row| row.1.clone())
            .collect();
        let uncategorized_allowed = match mode {
            SyncScopeMode::All => true,
            SyncScopeMode::Include => roots.contains(UNCATEGORIZED),
            SyncScopeMode::Exclude => !roots.contains(UNCATEGORIZED),
        };

        let structural_uuids = if mode == SyncScopeMode::Include {
            build_structural_uuids(&roots, &parent_uuid)
        } else {
            HashSet::new()
        };

        let rows_by_id: HashMap<i64, (Option<String>, Option<i64>, Option<i64>)> = folders
            .iter()
            .map(|row| (row.0, (row.1.clone(), row.2, row.4)))
            .collect();

        // 只需要内容维度：笔记归属按"是否在选中子树内"判定。
        let mut content_cache = HashMap::new();
        for row in folders {
            let id = row.0;
            let content = resolve_local_allowed(
                id,
                &rows_by_id,
                &parent_uuid,
                mode,
                &roots,
                uncategorized_allowed,
                &mut content_cache,
                0,
            );
            content_cache.insert(id, content);
        }

        let mut excluded_note_uuids = HashSet::new();
        let mut excluded_note_ids = HashSet::new();
        for (id, stable_uuid, folder_id, _deleted) in notes {
            let allowed = match folder_id {
                Some(folder_id) => content_cache
                    .get(folder_id)
                    .copied()
                    .unwrap_or(uncategorized_allowed),
                None => uncategorized_allowed,
            };
            if !allowed {
                excluded_note_ids.insert(*id);
                excluded_note_uuids.insert(stable_uuid.clone());
            }
        }

        Self {
            mode,
            roots,
            uncategorized_allowed,
            parent_uuid,
            non_syncable_uuids,
            structural_uuids,
            excluded_note_uuids,
            excluded_note_ids,
        }
    }
}

fn build_parent_uuid(folders: &[FolderScopeRow]) -> HashMap<String, Option<String>> {
    let id_to_uuid: HashMap<i64, String> = folders
        .iter()
        .filter(|row| row.4.is_none())
        .filter_map(|row| row.1.clone().map(|uuid| (row.0, uuid)))
        .collect();
    folders
        .iter()
        .filter(|row| row.4.is_none())
        .filter_map(|row| {
            row.1.clone().map(|uuid| {
                let parent = row.2.and_then(|id| id_to_uuid.get(&id).cloned());
                (uuid, parent)
            })
        })
        .collect()
}

fn build_structural_uuids(
    roots: &HashSet<String>,
    parent_uuid: &HashMap<String, Option<String>>,
) -> HashSet<String> {
    let mut out = HashSet::new();
    for root in roots {
        if root == UNCATEGORIZED {
            continue;
        }
        let mut current = parent_uuid.get(root).cloned().flatten();
        let mut hops = 0usize;
        while let Some(parent) = current {
            out.insert(parent.clone());
            hops += 1;
            if hops > 512 {
                break;
            }
            current = parent_uuid.get(&parent).cloned().flatten();
        }
    }
    out
}

fn resolve_local_allowed(
    id: i64,
    rows_by_id: &HashMap<i64, (Option<String>, Option<i64>, Option<i64>)>,
    parent_uuid: &HashMap<String, Option<String>>,
    mode: SyncScopeMode,
    roots: &HashSet<String>,
    uncategorized_allowed: bool,
    memo: &mut HashMap<i64, bool>,
    depth: usize,
) -> bool {
    if let Some(value) = memo.get(&id) {
        return *value;
    }
    if depth > 512 {
        return false;
    }
    let value = match rows_by_id.get(&id) {
        Some((uuid, parent_id, mount_id)) => {
            if mount_id.is_some() {
                false
            } else if let Some(uuid) = uuid {
                folder_content_allowed_static(mode, roots, uuid, parent_uuid)
            } else if let Some(parent_id) = parent_id {
                resolve_local_allowed(
                    *parent_id,
                    rows_by_id,
                    parent_uuid,
                    mode,
                    roots,
                    uncategorized_allowed,
                    memo,
                    depth + 1,
                )
            } else {
                uncategorized_allowed
            }
        }
        None => uncategorized_allowed,
    };
    memo.insert(id, value);
    value
}

fn folder_content_allowed_static(
    mode: SyncScopeMode,
    roots: &HashSet<String>,
    uuid: &str,
    parent_of: &HashMap<String, Option<String>>,
) -> bool {
    match mode {
        SyncScopeMode::All => true,
        SyncScopeMode::Include => ancestor_in_roots_static(uuid, parent_of, roots),
        SyncScopeMode::Exclude => !ancestor_in_roots_static(uuid, parent_of, roots),
    }
}

fn ancestor_in_roots_static(
    uuid: &str,
    parent_of: &HashMap<String, Option<String>>,
    roots: &HashSet<String>,
) -> bool {
    let mut current = Some(uuid.to_string());
    let mut hops = 0usize;
    while let Some(node) = current {
        if roots.contains(&node) {
            return true;
        }
        hops += 1;
        if hops > 512 {
            return false;
        }
        current = parent_of.get(&node).cloned().flatten();
    }
    false
}

fn build_tree(folders: &[FolderScopeRow], notes: &[NoteScopeRow]) -> Vec<SyncScopeNode> {
    let mut direct_counts: HashMap<i64, usize> = HashMap::new();
    for (_, _, folder_id, deleted) in notes {
        if !*deleted {
            if let Some(folder_id) = folder_id {
                *direct_counts.entry(*folder_id).or_default() += 1;
            }
        }
    }

    let by_id: HashMap<i64, &FolderScopeRow> =
        folders.iter().map(|row| (row.0, row)).collect();
    let mut children: HashMap<i64, Vec<i64>> = HashMap::new();
    for row in folders {
        if let Some(parent) = row.2 {
            if by_id.contains_key(&parent) {
                children.entry(parent).or_default().push(row.0);
            }
        }
    }

    fn build_node(
        id: i64,
        by_id: &HashMap<i64, &FolderScopeRow>,
        children: &HashMap<i64, Vec<i64>>,
        direct_counts: &HashMap<i64, usize>,
        depth: usize,
    ) -> SyncScopeNode {
        let row = by_id[&id];
        let mut node = SyncScopeNode {
            id,
            stable_uuid: row.1.clone(),
            name: row.3.clone(),
            parent_id: row.2,
            note_count: direct_counts.get(&id).copied().unwrap_or(0),
            syncable: row.4.is_none() && row.1.is_some(),
            mount_id: row.4,
            children: Vec::new(),
        };
        if depth < 512 {
            if let Some(child_ids) = children.get(&id) {
                for child_id in child_ids {
                    let child = build_node(
                        *child_id,
                        by_id,
                        children,
                        direct_counts,
                        depth + 1,
                    );
                    node.note_count += child.note_count;
                    node.children.push(child);
                }
            }
        }
        node
    }

    folders
        .iter()
        .filter(|row| row.2.map_or(true, |parent| !by_id.contains_key(&parent)))
        .map(|row| build_node(row.0, &by_id, &children, &direct_counts, 0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(
        id: i64,
        uuid: &str,
        parent: Option<i64>,
        name: &str,
    ) -> FolderScopeRow {
        (id, Some(uuid.to_string()), parent, name.to_string(), None, 0)
    }

    fn note(id: i64, uuid: &str, folder_id: Option<i64>) -> NoteScopeRow {
        (id, uuid.to_string(), folder_id, false)
    }

    fn sample_folders() -> Vec<FolderScopeRow> {
        vec![
            folder(1, "work", None, "工作"),
            folder(2, "weekly", Some(1), "周报"),
            folder(3, "draft", Some(1), "草稿"),
            folder(4, "life", None, "生活"),
        ]
    }

    #[test]
    fn normalize_drops_unknown_and_descendants() {
        let folders = sample_folders();
        let roots = normalize_roots(
            &[
                "work".into(),
                "weekly".into(),
                "ghost".into(),
                UNCATEGORIZED.into(),
            ],
            &folders,
        );
        assert_eq!(roots, vec![UNCATEGORIZED.to_string(), "work".to_string()]);
    }

    #[test]
    fn include_child_keeps_ancestor_structure_but_not_its_content() {
        let folders = sample_folders();
        let notes = vec![note(1, "n1", Some(1)), note(2, "n2", Some(2))];
        let scope = SyncScope::build(
            SyncScopeMode::Include,
            &["weekly".into()],
            &folders,
            &notes,
        );
        assert!(scope.folder_structure_allowed("work"));
        assert!(scope.folder_structure_allowed("weekly"));
        assert!(!scope.folder_structure_allowed("draft"));
        assert!(scope.folder_content_allowed("weekly"));
        assert!(!scope.folder_content_allowed("work"));
        assert!(scope.note_allowed("n2", Some("weekly")));
        assert!(!scope.note_allowed("n1", Some("work")));
    }

    #[test]
    fn include_uncategorized() {
        let folders = sample_folders();
        let notes = vec![note(1, "root-note", None)];
        let scope = SyncScope::build(
            SyncScopeMode::Include,
            &[UNCATEGORIZED.into()],
            &folders,
            &notes,
        );
        assert!(scope.uncategorized_allowed);
        assert!(scope.note_allowed("root-note", None));
        assert!(!scope.folder_content_allowed("work"));
    }

    #[test]
    fn exclude_subtree_blocks_structure_and_content() {
        let folders = sample_folders();
        let notes = vec![note(1, "n1", Some(2)), note(2, "n2", Some(4))];
        let scope = SyncScope::build(
            SyncScopeMode::Exclude,
            &["work".into()],
            &folders,
            &notes,
        );
        assert!(!scope.folder_structure_allowed("work"));
        assert!(!scope.folder_content_allowed("weekly"));
        assert!(scope.folder_content_allowed("life"));
        assert!(!scope.note_allowed("n1", Some("weekly")));
        assert!(scope.note_allowed("n2", Some("life")));
    }

    #[test]
    fn empty_include_falls_back_to_all() {
        let folders = sample_folders();
        let notes = vec![note(1, "n1", Some(1))];
        let scope = SyncScope::build(SyncScopeMode::Include, &[], &folders, &notes);
        assert_eq!(scope.mode, SyncScopeMode::All);
        assert!(scope.note_allowed("n1", Some("work")));
    }

    #[test]
    fn mount_folder_is_never_allowed() {
        let mut folders = sample_folders();
        folders.push((5, Some("mounted".into()), None, "挂载".into(), Some(9), 0));
        let notes = vec![note(1, "n1", Some(5))];
        let scope = SyncScope::build(SyncScopeMode::All, &[], &folders, &notes);
        assert!(!scope.folder_structure_allowed("mounted"));
        assert!(!scope.note_allowed("n1", Some("mounted")));
    }

    #[test]
    fn view_and_set_roundtrip_with_database() {
        let dir = std::env::temp_dir().join(format!(
            "kb_scope_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::init(dir.join("t.db").to_str().unwrap()).unwrap();
        let work = db.create_folder("工作", None).unwrap();
        let weekly = db.create_folder("周报", Some(work.id)).unwrap();

        let rows = db.list_folder_scope_rows().unwrap();
        let work_uuid = rows
            .iter()
            .find(|row| row.0 == work.id)
            .and_then(|row| row.1.clone())
            .expect("新建文件夹应由触发器补齐 stable_uuid");
        let weekly_uuid = rows
            .iter()
            .find(|row| row.0 == weekly.id)
            .and_then(|row| row.1.clone())
            .expect("子文件夹应有 stable_uuid");

        let all_view = SyncScope::view(&db).unwrap();
        assert_eq!(all_view.mode, SyncScopeMode::All);
        assert_eq!(all_view.total_note_count, 0);

        let saved = set_scope(&db, SyncScopeMode::Include, &[weekly_uuid.clone()]).unwrap();
        assert_eq!(saved.mode, SyncScopeMode::Include);
        assert_eq!(saved.roots, vec![weekly_uuid.clone()]);

        let scope = SyncScope::load(&db).unwrap();
        assert!(scope.folder_content_allowed(&weekly_uuid));
        assert!(!scope.folder_content_allowed(&work_uuid));
        // 白名单下祖先仅作为结构保留
        assert!(scope.folder_structure_allowed(&work_uuid));

        assert!(set_scope(&db, SyncScopeMode::Include, &[]).is_err());

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tree_counts_include_descendants() {
        let folders = sample_folders();
        let notes = vec![
            note(1, "n1", Some(1)),
            note(2, "n2", Some(2)),
            note(3, "n3", Some(2)),
            note(4, "n4", None),
        ];
        let tree = build_tree(&folders, &notes);
        let work = tree.iter().find(|node| node.stable_uuid.as_deref() == Some("work")).unwrap();
        assert_eq!(work.note_count, 3);
        let weekly = work
            .children
            .iter()
            .find(|node| node.stable_uuid.as_deref() == Some("weekly"))
            .unwrap();
        assert_eq!(weekly.note_count, 2);
    }
}
