//! Office 写回前自动留底。
//!
//! 每次进程内首次写某个文件前，把磁盘上的原文件拷贝到
//! `<data_dir>/office_backups/<文件名>-<路径哈希>/<毫秒时间戳>.<扩展名>`，
//! 每个文件最多保留 [`MAX_BACKUPS_PER_FILE`] 份。重复写回（如 xlsx 逐格保存、
//! 撤销/重做）不再重复备份，避免刷屏式拷贝。

use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::AppError;

pub const MAX_BACKUPS_PER_FILE: usize = 5;

fn backed_up_paths() -> &'static Mutex<HashSet<String>> {
    static PATHS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    PATHS.get_or_init(|| Mutex::new(HashSet::new()))
}

fn timestamp_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn backup_group_name(path: &Path) -> String {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let mut hasher = DefaultHasher::new();
    path.to_string_lossy().hash(&mut hasher);
    format!("{}-{:08x}", sanitize_file_name(stem), hasher.finish() as u32)
}

fn sanitize_file_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ' | '\u{4e00}'..='\u{9fff}') {
                c
            } else {
                '_'
            }
        })
        .take(60)
        .collect()
}

fn prune_oldest(group_dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(group_dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect();
    files.sort();
    let remove_count = files.len().saturating_sub(keep);
    for path in files.into_iter().take(remove_count) {
        let _ = fs::remove_file(path);
    }
}

fn copy_backup(path: &Path, data_dir: &Path) -> Result<(), AppError> {
    let group_dir = data_dir.join("office_backups").join(backup_group_name(path));
    fs::create_dir_all(&group_dir)?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("bak");
    let mut filename = format!("{}.{}", timestamp_millis(), ext);
    if group_dir.join(&filename).exists() {
        filename = format!("{}-{}.{}", timestamp_millis(), uuid::Uuid::new_v4(), ext);
    }
    fs::copy(path, group_dir.join(&filename))?;
    prune_oldest(&group_dir, MAX_BACKUPS_PER_FILE);
    Ok(())
}

/// 写回前留底；同一文件在同一进程内只备份一次。
pub fn backup_before_write(path: &Path, data_dir: &Path) -> Result<(), AppError> {
    if !path.is_file() {
        return Ok(());
    }
    let key = path.to_string_lossy().to_string();
    {
        let mut seen = backed_up_paths()
            .lock()
            .map_err(|e| AppError::Custom(format!("office 备份锁被毒化: {e}")))?;
        if seen.contains(&key) {
            return Ok(());
        }
        seen.insert(key.clone());
    }
    if let Err(err) = copy_backup(path, data_dir) {
        if let Ok(mut seen) = backed_up_paths().lock() {
            seen.remove(&key);
        }
        return Err(AppError::Custom(format!("保存前备份原文件失败: {err}")));
    }
    Ok(())
}

/// 备份条目（供前端“备份历史”展示）。
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficeBackupInfo {
    pub path: String,
    pub timestamp_ms: u64,
    pub size: u64,
}

fn parse_timestamp(path: &Path) -> u64 {
    path.file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| s.split('-').next())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0)
}

/// 列出某个原文件的全部备份（最新在前）。
pub fn list_backups(path: &Path, data_dir: &Path) -> Result<Vec<OfficeBackupInfo>, AppError> {
    let group_dir = data_dir.join("office_backups").join(backup_group_name(path));
    if !group_dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut items = Vec::new();
    for entry in fs::read_dir(&group_dir)? {
        let entry = entry?;
        let backup_path = entry.path();
        if !backup_path.is_file() {
            continue;
        }
        let meta = entry.metadata()?;
        items.push(OfficeBackupInfo {
            timestamp_ms: parse_timestamp(&backup_path),
            size: meta.len(),
            path: backup_path.to_string_lossy().to_string(),
        });
    }
    items.sort_by(|a, b| {
        b.timestamp_ms
            .cmp(&a.timestamp_ms)
            .then_with(|| b.path.cmp(&a.path))
    });
    Ok(items)
}

/// 用指定备份恢复原文件；恢复前先给当前文件留底。
pub fn restore_backup(path: &Path, backup_path: &str, data_dir: &Path) -> Result<(), AppError> {
    let root = data_dir.join("office_backups");
    let root_canon = fs::canonicalize(&root)
        .map_err(|e| AppError::InvalidInput(format!("备份目录不存在: {e}")))?;
    let backup = PathBuf::from(backup_path);
    let backup_canon = fs::canonicalize(&backup)
        .map_err(|e| AppError::InvalidInput(format!("备份文件不存在: {e}")))?;
    if !backup_canon.starts_with(&root_canon) {
        return Err(AppError::InvalidInput("备份路径不在允许目录内".into()));
    }
    let bytes = fs::read(&backup_canon)?;
    if bytes.len() as u64 > crate::services::pptx_spike::MAX_PPTX_BYTES {
        return Err(AppError::InvalidInput("备份文件过大".into()));
    }
    if path.is_file() {
        // 恢复动作本身不可逆，绕过进程内去重始终给当前文件留底
        let _ = copy_backup(path, data_dir);
    }
    crate::services::pptx_spike::write_atomic(&path.to_string_lossy(), &bytes)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_creates_single_copy_per_process_and_prunes() {
        let root = std::env::temp_dir().join(format!("pom-backup-test-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        let docs = root.join("docs");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&docs).unwrap();
        let target = docs.join("报表.xlsx");
        fs::write(&target, b"original-bytes").unwrap();

        backup_before_write(&target, &data_dir).unwrap();
        // 同一进程内再次调用不重复备份
        backup_before_write(&target, &data_dir).unwrap();

        let group = data_dir.join("office_backups").join(backup_group_name(&target));
        let files: Vec<PathBuf> = fs::read_dir(&group)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        assert_eq!(files.len(), 1, "同进程只应备份一次");
        assert_eq!(fs::read(&files[0]).unwrap(), b"original-bytes");

        // 预置旧备份并触发裁剪逻辑：最多保留 MAX_BACKUPS_PER_FILE 份
        for i in 0..(MAX_BACKUPS_PER_FILE + 2) {
            fs::write(group.join(format!("{:020}-{}.xlsx", i, i)), b"old").unwrap();
        }
        prune_oldest(&group, MAX_BACKUPS_PER_FILE);
        let remaining = fs::read_dir(&group).unwrap().count();
        assert_eq!(remaining, MAX_BACKUPS_PER_FILE);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn list_and_restore_backup() {
        let root = std::env::temp_dir().join(format!("pom-backup-list-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        let docs = root.join("docs");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&docs).unwrap();
        let target = docs.join("清单.xlsx");
        fs::write(&target, b"v1").unwrap();

        backup_before_write(&target, &data_dir).unwrap();
        fs::write(&target, b"v2").unwrap();

        let backups = list_backups(&target, &data_dir).unwrap();
        assert_eq!(backups.len(), 1);
        assert_eq!(backups[0].size, 2);

        restore_backup(&target, &backups[0].path, &data_dir).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"v1");
        // 恢复前自动为 v2 留底
        let after = list_backups(&target, &data_dir).unwrap();
        assert_eq!(after.len(), 2);

        let _ = fs::remove_dir_all(&root);
    }
}
