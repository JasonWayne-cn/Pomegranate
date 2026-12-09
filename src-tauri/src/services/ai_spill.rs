//! 工具结果溢写（Harness spill 的轻量实现）。
//!
//! 当单个工具结果超过上下文可承受的 inline 上限时，把全文落到会话私有目录，
//! 只把预览 + `spill_id` 回注给模型；模型可调用 `read_spill` 按偏移继续读取。
//!
//! 目录：`<data_dir>/ai-spill/<conversation_id>/<sanitized tool_call_id>.txt`
//! 只允许 ASCII 字母数字、`-`、`_` 作为文件名，避免路径穿越。

use std::path::{Path, PathBuf};

use crate::error::AppError;

/// 单个 spill 文件的最大写入字节数；超出部分不落盘（避免恶意大结果撑爆磁盘）。
const MAX_SPILL_BYTES: usize = 4 * 1024 * 1024;

fn spill_root(data_dir: &Path) -> PathBuf {
    data_dir.join("ai-spill")
}

fn sanitize_id(id: &str) -> String {
    let cleaned: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "spill".to_string()
    } else {
        cleaned.chars().take(80).collect()
    }
}

fn spill_path(data_dir: &Path, conversation_id: i64, spill_id: &str) -> PathBuf {
    spill_root(data_dir)
        .join(conversation_id.to_string())
        .join(format!("{}.txt", sanitize_id(spill_id)))
}

/// 结果超限时落盘并返回「预览 + 读取指引」；未超限或写盘失败时原样返回。
pub fn maybe_spill(
    data_dir: &Path,
    conversation_id: i64,
    tool_call_id: &str,
    full_result: &str,
    inline_limit: usize,
) -> String {
    let total_chars = full_result.chars().count();
    if total_chars <= inline_limit {
        return full_result.to_string();
    }

    let spill_id = sanitize_id(tool_call_id);
    let path = spill_path(data_dir, conversation_id, &spill_id);
    if let Some(parent) = path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            log::warn!("[ai-spill] 创建目录失败，保留原始结果: {}", e);
            return full_result.to_string();
        }
    }

    let bytes = full_result.as_bytes();
    let (to_write, write_truncated) = if bytes.len() > MAX_SPILL_BYTES {
        // 只在字符边界截断：先按字节切，再回退到合法 UTF-8 边界
        let mut end = MAX_SPILL_BYTES;
        while end > 0 && !full_result.is_char_boundary(end) {
            end -= 1;
        }
        (&full_result[..end], true)
    } else {
        (full_result, false)
    };

    if let Err(e) = std::fs::write(&path, to_write) {
        log::warn!("[ai-spill] 写入失败，保留原始结果: {}", e);
        return full_result.to_string();
    }

    let preview_chars = (inline_limit / 3).clamp(4000, 12000).min(total_chars);
    let preview: String = full_result.chars().take(preview_chars).collect();
    let note = format!(
        "\n\n…（工具结果共 {total_chars} 字符，已溢写到 spill_id=`{spill_id}`。\
         上面只是前 {preview_chars} 字符的预览；如需后续内容，请调用 \
         read_spill(spill_id=\"{spill_id}\", offset={preview_chars}, max_chars=8000)。{}）",
        if write_truncated {
            format!("文件本身超过 {} MB，只保存了前 {} MB。", MAX_SPILL_BYTES / 1024 / 1024, MAX_SPILL_BYTES / 1024 / 1024)
        } else {
            String::new()
        }
    );
    format!("{preview}{note}")
}

/// 读取溢写正文；`offset` / `max_chars` 都按字符计。
pub fn read_spill(
    data_dir: &Path,
    conversation_id: i64,
    spill_id: &str,
    offset: usize,
    max_chars: usize,
) -> Result<String, AppError> {
    let path = spill_path(data_dir, conversation_id, spill_id);
    let canonical_root = spill_root(data_dir)
        .join(conversation_id.to_string())
        .canonicalize()
        .map_err(|e| AppError::Custom(format!("spill 目录不可用: {e}")))?;
    let canonical = path
        .canonicalize()
        .map_err(|e| AppError::NotFound(format!("spill 内容不存在或已被清理: {e}")))?;
    if !canonical.starts_with(&canonical_root) {
        return Err(AppError::InvalidInput("非法的 spill_id".into()));
    }

    let content = std::fs::read_to_string(&canonical)?;
    let total = content.chars().count();
    let max = max_chars.clamp(1000, 30_000);
    let body: String = content.chars().skip(offset).take(max).collect();
    let next = offset.saturating_add(body.chars().count());
    let tail = if next < total {
        format!("\n…（还有 {} 字符，可继续调用 read_spill，offset={next}）", total - next)
    } else {
        "\n（已到 spill 末尾）".to_string()
    };
    Ok(format!(
        "spill_id=`{spill_id}` 共 {total} 字符，本次返回 [{offset}, {next})：\n{body}{tail}"
    ))
}

/// 删除某个会话的全部溢写文件（会话删除/清理时调用，失败只记日志）。
pub fn cleanup_conversation(data_dir: &Path, conversation_id: i64) {
    let dir = spill_root(data_dir).join(conversation_id.to_string());
    if let Err(e) = std::fs::remove_dir_all(&dir) {
        if e.kind() != std::io::ErrorKind::NotFound {
            log::warn!("[ai-spill] 清理会话 {} 溢写目录失败: {}", conversation_id, e);
        }
    }
}

/// 清理已不存在的会话留下的溢写目录（批量删除后调用）。
pub fn cleanup_orphans(data_dir: &Path, valid_conversation_ids: &[i64]) {
    let root = spill_root(data_dir);
    let entries = match std::fs::read_dir(&root) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Ok(id) = name.parse::<i64>() else { continue };
        if !valid_conversation_ids.contains(&id) {
            let path = entry.path();
            if let Err(e) = std::fs::remove_dir_all(&path) {
                log::warn!("[ai-spill] 清理孤儿目录 {} 失败: {}", path.display(), e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("kb_spill_test_{}_{}", std::process::id(), n));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn small_result_is_not_spilled() {
        let dir = temp_dir();
        let out = maybe_spill(&dir, 1, "call-1", "hello", 100);
        assert_eq!(out, "hello");
    }

    #[test]
    fn large_result_spills_and_can_be_read() {
        let dir = temp_dir();
        let content = "字".repeat(10_000);
        let out = maybe_spill(&dir, 1, "call-1", &content, 1_000);
        assert!(out.contains("spill_id=`call-1`"));
        assert!(out.contains("预览"));

        let chunk = read_spill(&dir, 1, "call-1", 0, 2_000).unwrap();
        assert!(chunk.contains(&"字".repeat(2_000)));
        assert!(chunk.contains("还有"));

        let tail = read_spill(&dir, 1, "call-1", 9_000, 2_000).unwrap();
        assert!(tail.contains("已到 spill 末尾"));
    }

    #[test]
    fn rejects_path_traversal_and_cleans_up() {
        let dir = temp_dir();
        maybe_spill(&dir, 2, "call-2", &"x".repeat(5_000), 100);
        assert!(read_spill(&dir, 2, "../call-2", 0, 1000).is_err());
        cleanup_conversation(&dir, 2);
        assert!(!spill_root(&dir).join("2").exists());
    }
}
