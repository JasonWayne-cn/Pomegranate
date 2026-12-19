//! 授权粒度辅助：参数规范化哈希与权限查询。

use sha2::{Digest, Sha256};

use crate::database::Database;
use crate::error::AppError;

/// 递归按键排序的规范化 JSON，保证相同参数不同键顺序得到同一哈希。
fn canonicalize(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .into_iter()
                .map(|k| format!("{}:{}", serde_json::to_string(k).unwrap_or_default(), canonicalize(&map[k])))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        serde_json::Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(canonicalize).collect();
            format!("[{}]", parts.join(","))
        }
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

/// 参数哈希（shape 级授权的身份标识）：规范化 JSON 后取 SHA-256 hex。
pub fn canonical_args_hash(args_json: &str) -> String {
    let canonical = match serde_json::from_str::<serde_json::Value>(args_json) {
        Ok(v) => canonicalize(&v),
        Err(_) => args_json.trim().to_string(),
    };
    let mut hasher = Sha256::new();
    hasher.update(canonical.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// 检查是否已有持久化授权（session / shape / project / global）。
pub fn is_granted(
    db: &Database,
    tool_name: &str,
    conversation_id: i64,
    args_json: &str,
) -> Result<bool, AppError> {
    let hash = canonical_args_hash(args_json);
    db.has_ai_tool_permission(tool_name, conversation_id, &hash)
}

/// 按授权范围持久化授权：
/// - `session`：本会话此类工具
/// - `shape`：本会话此工具 + 相同参数
/// - `project` / `global`：始终允许（tool_name 维度，无条件哈希与过期）
pub fn record_grant(
    db: &Database,
    tool_name: &str,
    conversation_id: i64,
    args_json: &str,
    scope: &str,
) -> Result<(), AppError> {
    let (context_hash, expires_at) = match scope {
        "session" => (None, None),
        "shape" => (Some(canonical_args_hash(args_json)), None),
        "project" | "global" => (None, None),
        other => {
            return Err(AppError::InvalidInput(format!(
                "未知授权范围: {other}（应为 session / shape / project / global）"
            )))
        }
    };
    let conv = if matches!(scope, "session" | "shape") {
        Some(conversation_id)
    } else {
        None
    };
    db.record_ai_tool_permission(tool_name, scope, conv, context_hash.as_deref(), expires_at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_stable_across_key_order() {
        let a = canonical_args_hash(r#"{"id":1,"content":"abc"}"#);
        let b = canonical_args_hash(r#"{"content":"abc","id":1}"#);
        assert_eq!(a, b);
        assert_eq!(a.len(), 64);
    }

    #[test]
    fn hash_differs_for_different_args() {
        let a = canonical_args_hash(r#"{"id":1,"content":"abc"}"#);
        let b = canonical_args_hash(r#"{"id":2,"content":"abc"}"#);
        assert_ne!(a, b);
    }

    #[test]
    fn invalid_json_falls_back_to_trimmed_raw() {
        let a = canonical_args_hash("  not-json  ");
        let b = canonical_args_hash("not-json");
        assert_eq!(a, b);
    }
}
