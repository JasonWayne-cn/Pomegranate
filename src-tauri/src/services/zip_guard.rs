//! Office（docx/xlsx/pptx）压缩包安全校验。
//!
//! 只读取 ZIP 中央目录里的条目数量与压缩/解压大小，不真正解压内容，
//! 用于在把文件送进解析器之前拦住 zip 炸弹。

use std::fs::File;
use std::io::Cursor;
use std::path::Path;

use crate::error::AppError;

/// 单个 Office 压缩包允许的最大条目数。
pub const MAX_ZIP_ENTRIES: usize = 20_000;
/// 解压后总大小上限（2 GiB）。
pub const MAX_UNCOMPRESSED_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// 解压后总大小超过该阈值时才启用压缩比限制，避免误伤小文件。
pub const RATIO_MIN_BYTES: u64 = 64 * 1024 * 1024;
/// 解压 / 压缩总大小比例上限。
pub const MAX_COMPRESSION_RATIO: u64 = 200;

fn check_metrics(entries: usize, compressed: u64, uncompressed: u64) -> Result<(), AppError> {
    if entries > MAX_ZIP_ENTRIES {
        return Err(AppError::InvalidInput(format!(
            "Office 文件条目过多（{entries}），疑似异常压缩包"
        )));
    }
    if uncompressed > MAX_UNCOMPRESSED_BYTES {
        return Err(AppError::InvalidInput(format!(
            "Office 文件解压后过大（{} MB），超过 {} MB 上限",
            uncompressed / 1024 / 1024,
            MAX_UNCOMPRESSED_BYTES / 1024 / 1024
        )));
    }
    if uncompressed >= RATIO_MIN_BYTES {
        let too_high_ratio = if compressed == 0 {
            true
        } else {
            uncompressed / compressed.max(1) > MAX_COMPRESSION_RATIO
        };
        if too_high_ratio {
            return Err(AppError::InvalidInput(
                "Office 文件压缩比异常，疑似 zip 炸弹，已拒绝打开".into(),
            ));
        }
    }
    Ok(())
}

fn inspect_archive<R: std::io::Read + std::io::Seek>(
    archive: &mut zip::ZipArchive<R>,
) -> Result<(), AppError> {
    let entries = archive.len();
    let mut compressed = 0u64;
    let mut uncompressed = 0u64;
    for index in 0..entries {
        let file = archive
            .by_index(index)
            .map_err(|e| AppError::InvalidInput(format!("Office 文件结构损坏: {e}")))?;
        compressed = compressed.saturating_add(file.compressed_size());
        uncompressed = uncompressed.saturating_add(file.size());
    }
    check_metrics(entries, compressed, uncompressed)
}

/// 校验磁盘上的 Office 压缩包（docx/xlsx/pptx 等）。
pub fn check_zip_file(path: &Path) -> Result<(), AppError> {
    let meta = std::fs::metadata(path)?;
    if meta.len() > crate::services::pptx_spike::MAX_PPTX_BYTES {
        return Err(AppError::InvalidInput("Office 文件过大".into()));
    }
    let file = File::open(path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| AppError::InvalidInput(format!("Office 文件不是有效的压缩包（可能已加密或损坏）: {e}")))?;
    inspect_archive(&mut archive)
}

/// 校验内存中的 Office 压缩包字节。
pub fn check_zip_bytes(bytes: &[u8]) -> Result<(), AppError> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| AppError::InvalidInput(format!("Office 文件不是有效的压缩包（可能已加密或损坏）: {e}")))?;
    inspect_archive(&mut archive)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_normal_metrics() {
        assert!(check_metrics(50, 1_000_000, 10_000_000).is_ok());
    }

    #[test]
    fn rejects_too_many_entries() {
        assert!(check_metrics(MAX_ZIP_ENTRIES + 1, 1, 1).is_err());
    }

    #[test]
    fn rejects_huge_uncompressed_size() {
        assert!(check_metrics(10, 1_000_000, MAX_UNCOMPRESSED_BYTES + 1).is_err());
    }

    #[test]
    fn rejects_extreme_ratio() {
        // 64MB+ 解压内容仅来自 100KB 压缩数据：超过 200 倍
        assert!(check_metrics(10, 100_000, RATIO_MIN_BYTES * 2).is_err());
    }

    #[test]
    fn small_high_ratio_file_is_allowed() {
        // 小于比例阈值的迷你 docx/xml 压缩比很高，不应误伤
        assert!(check_metrics(10, 100, RATIO_MIN_BYTES - 1).is_ok());
    }

    #[test]
    fn invalid_bytes_are_rejected() {
        assert!(check_zip_bytes(b"not a zip").is_err());
    }
}
