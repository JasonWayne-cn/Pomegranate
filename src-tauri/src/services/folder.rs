use std::path::Path;

use crate::database::Database;
use crate::error::AppError;
use crate::models::{EmptyFolderInfo, Folder};

/// 文件夹服务
pub struct FolderService;

impl FolderService {
    /// 创建文件夹
    pub fn create(db: &Database, name: &str, parent_id: Option<i64>) -> Result<Folder, AppError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(AppError::InvalidInput("文件夹名称不能为空".into()));
        }
        db.create_folder(name, parent_id)
    }

    /// 重命名文件夹
    pub fn rename(db: &Database, id: i64, name: &str) -> Result<(), AppError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(AppError::InvalidInput("文件夹名称不能为空".into()));
        }
        db.rename_folder(id, name)
    }

    /// 删除文件夹
    /// 当文件夹含有子文件夹或未回收的文档时拒绝删除。
    /// 注：隐藏文档 / 加密文档 UI 默认不显示，但 is_deleted=0 仍占用文件夹 ——
    /// 错误信息显式给出数量，方便用户判断是不是有"看不见的"文档拦着。
    pub fn delete(db: &Database, id: i64) -> Result<(), AppError> {
        // 外部挂载的镜像文件夹：根节点只能移除挂载；子目录要看磁盘上是否还存在。
        // 磁盘目录已被删除时，允许直接清理镜像（含影子文档），否则用户会卡在
        // "文件夹删不掉、磁盘上又没有"的死角里。
        if let Some(info) = db.get_folder_mount_info(id)? {
            let rel = info.ext_rel_path.as_deref().unwrap_or("");
            if rel.is_empty() {
                return Err(AppError::InvalidInput(
                    "这是外部挂载的根文件夹，不能直接删除；请到「外部目录」页移除挂载".into(),
                ));
            }
            let disk_path = rel
                .split('/')
                .filter(|part| !part.is_empty())
                .fold(Path::new(&info.root_path).to_path_buf(), |p, part| p.join(part));
            if disk_path.is_dir() {
                return Err(AppError::InvalidInput(
                    "该文件夹仍存在于外部目录中；请直接在磁盘上删除或移动它，程序会自动同步".into(),
                ));
            }
            let (notes, folders) = db.purge_external_folders(info.mount_id, &[id])?;
            log::info!(
                "[folder] 清理磁盘已删除的镜像目录: folder={}，影子文档 {} 篇，子文件夹 {} 个",
                id,
                notes,
                folders.saturating_sub(1)
            );
            return Ok(());
        }

        let (sub_folders, active_notes) = db.folder_children_count(id)?;
        if sub_folders > 0 || active_notes > 0 {
            let mut parts = Vec::new();
            if sub_folders > 0 {
                parts.push(format!("{} 个子文件夹", sub_folders));
            }
            if active_notes > 0 {
                parts.push(format!(
                    "{} 篇文档（含隐藏 / 加密 / 已打开但未保存的）",
                    active_notes
                ));
            }
            return Err(AppError::InvalidInput(format!(
                "该文件夹下还有 {}，请先清空后再删除",
                parts.join(" 和 ")
            )));
        }
        let deleted = db.delete_folder(id)?;
        if !deleted {
            return Err(AppError::NotFound(format!("文件夹 {} 不存在", id)));
        }
        Ok(())
    }

    /// 子树统计：返回 `(子孙文件夹数, 子树内未回收文档数, 子树内日记数)`，供级联删除确认弹窗用
    pub fn subtree_stats(db: &Database, id: i64) -> Result<(i64, i64, i64), AppError> {
        db.folder_subtree_stats(id)
    }

    /// 级联删除：子树普通文档软删进回收站（可恢复）+ 物理删除子树文件夹。
    /// 外部挂载的镜像文件夹不允许走级联删除（应到「外部目录」页处理）。
    pub fn delete_cascade(db: &Database, id: i64) -> Result<(usize, usize, usize), AppError> {
        if db.get_folder_mount_info(id)?.is_some() {
            return Err(AppError::InvalidInput(
                "这是外部挂载的镜像文件夹，不能级联删除；请到「外部目录」页移除挂载".into(),
            ));
        }
        db.delete_folder_cascade(id)
    }

    /// 扫描全库空文件夹（子树内无任何未回收文档）
    pub fn list_empty(db: &Database) -> Result<Vec<EmptyFolderInfo>, AppError> {
        db.list_empty_folders()
    }

    /// 清理空文件夹：删除 `ids` 中此刻仍然为空的那些（防止预览到确认之间又被写入）
    pub fn cleanup_empty(db: &Database, ids: &[i64]) -> Result<usize, AppError> {
        let still_empty: std::collections::HashSet<i64> = db
            .list_empty_folders()?
            .into_iter()
            .map(|f| f.id)
            .collect();
        let targets: Vec<i64> = ids
            .iter()
            .copied()
            .filter(|id| still_empty.contains(id))
            .collect();
        db.delete_folders_batch(&targets)
    }

    /// 按时间给某父节点下的直接子文件夹排一次序（`mode`: "updated" / "created"）
    pub fn sort_children_by_time(
        db: &Database,
        parent_id: Option<i64>,
        mode: &str,
    ) -> Result<Vec<i64>, AppError> {
        let by_updated = match mode {
            "updated" => true,
            "created" => false,
            other => return Err(AppError::InvalidInput(format!("未知的排序方式: {other}"))),
        };
        db.sort_child_folders_by_time(parent_id, by_updated)
    }

    /// 设置文件夹颜色（hex `#RRGGBB`，传空字符串/None 清除）
    pub fn set_color(db: &Database, id: i64, color: Option<&str>) -> Result<(), AppError> {
        let normalized = color.map(str::trim).filter(|s| !s.is_empty());
        if let Some(c) = normalized {
            let hex = c.strip_prefix('#').unwrap_or(c);
            let hex_ok = (hex.len() == 3 || hex.len() == 6)
                && hex.chars().all(|ch| ch.is_ascii_hexdigit());
            if !c.starts_with('#') || !hex_ok {
                return Err(AppError::InvalidInput(format!(
                    "无效的颜色值: {} (期望 #RGB 或 #RRGGBB)",
                    c
                )));
            }
        }
        db.set_folder_color(id, normalized)
    }

    /// 移动文件夹（改父节点，不处理同级排序）
    pub fn move_to(db: &Database, id: i64, new_parent_id: Option<i64>) -> Result<(), AppError> {
        db.move_folder(id, new_parent_id)
    }

    /// 批量重排同级文件夹顺序
    /// ordered_ids 应为同一父节点下的所有子节点，按期望顺序排列
    pub fn reorder(db: &Database, ordered_ids: &[i64]) -> Result<(), AppError> {
        db.set_folder_sort_orders(ordered_ids)
    }

    /// 获取文件夹树
    pub fn list_tree(db: &Database) -> Result<Vec<Folder>, AppError> {
        db.list_folders_tree()
    }

    /// T-006: 把 "工作/周报" 这样的路径字符串解析成 folder_id，不存在则一路递归创建
    ///
    /// - 路径分隔符用 "/"（跨平台友好，避免 Windows `\`）
    /// - 空串或纯空白 → 返回 None（即根目录）
    /// - 段内的前后空白会被 trim；空段跳过（容忍 `"a//b"`）
    /// - 每一段先 `find_folder_by_name` 命中则复用，否则 `create_folder` 新建
    pub fn ensure_path(db: &Database, path: &str) -> Result<Option<i64>, AppError> {
        let segments: Vec<&str> = path
            .split('/')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if segments.is_empty() {
            return Ok(None);
        }

        let mut parent: Option<i64> = None;
        for name in segments {
            let existing = db.find_folder_by_name(parent, name)?;
            parent = match existing {
                Some(id) => Some(id),
                None => {
                    let f = db.create_folder(name, parent)?;
                    Some(f.id)
                }
            };
        }
        Ok(parent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ExternalMountInput, MountSyncScope, SyncTypeSettings};

    fn setup_mount() -> (Database, std::path::PathBuf, crate::models::ExternalMount) {
        let root = std::env::temp_dir().join(format!(
            "kb_folder_delete_test_{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(root.join("txt")).unwrap();
        std::fs::write(root.join("txt").join("a.md"), "# A").unwrap();

        let db = Database::init(":memory:").unwrap();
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
        (db, root, mount)
    }

    fn add_shadow(db: &Database, mount: &crate::models::ExternalMount) -> (i64, i64) {
        let folder = db
            .ensure_external_folder(mount.id, mount.root_folder_id, "txt")
            .unwrap()
            .unwrap();
        db.upsert_external_note(
            mount.id,
            "txt/a.md",
            Some(folder),
            "A",
            "# A",
            "hash",
            "hash",
            "hash",
            1,
            3,
            None,
            Some("md"),
            Some("ok"),
            None,
            false,
        )
        .unwrap();
        (folder, mount.id)
    }

    /// 磁盘目录已删除时，允许删除镜像文件夹，并连同影子文档一起清理。
    #[test]
    fn delete_vanished_mirror_folder_cleans_subtree() {
        let (db, root, mount) = setup_mount();
        let (folder, _) = add_shadow(&db, &mount);

        std::fs::remove_dir_all(root.join("txt")).unwrap();
        FolderService::delete(&db, folder).unwrap();
        let _ = std::fs::remove_dir_all(&root);

        assert!(db.get_folder_mount_info(folder).unwrap().is_none());
        assert!(db.list_external_mirror_folders(mount.id).unwrap().is_empty());
        assert!(db.list_external_entries(mount.id).unwrap().is_empty());
    }

    /// 磁盘目录仍存在时，镜像文件夹继续拒绝删除（避免 UI 与磁盘分叉）。
    #[test]
    fn delete_live_mirror_folder_is_rejected() {
        let (db, root, mount) = setup_mount();
        let (folder, _) = add_shadow(&db, &mount);

        let result = FolderService::delete(&db, folder);
        assert!(result.is_err(), "磁盘目录仍存在时不应允许删除镜像文件夹");

        let _ = std::fs::remove_dir_all(&root);
    }

    /// 挂载根文件夹只能通过「外部目录」页移除挂载，不能当普通文件夹删。
    #[test]
    fn delete_mount_root_folder_is_rejected() {
        let (db, root, mount) = setup_mount();
        let root_folder = mount.root_folder_id.unwrap();

        let result = FolderService::delete(&db, root_folder);
        assert!(result.is_err(), "挂载根文件夹不应允许直接删除");

        let _ = std::fs::remove_dir_all(&root);
    }
}
