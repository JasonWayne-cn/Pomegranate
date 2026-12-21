//! Agent-Reach 零依赖原生实现：按「渠道 × 动作」只读访问公开互联网渠道。
//!
//! 设计目标：
//! - 用户零额外安装（不需要 Python / Node / Chrome / ffmpeg / 外部 CLI）；
//! - 复用本工程已有 `reqwest`(rustls)、`url_safety`、`web_clip`、`web_search`；
//! - 统一输出 JSON 信封与错误码，供 AI 工具 `web_reach` / `list_web_channels` 与设置页共用；
//! - 首期只做免登录渠道：github / v2ex / bilibili / youtube / xueqiu / web。
//!
//! 架构灵感来自 MIT 许可的 Agent-Reach（https://github.com/Panniantong/Agent-Reach），
//! 本模块为独立 Rust 重写，不包含其代码。

pub mod channels;
pub mod http;
pub mod model;
pub mod orchestrator;
pub mod public_web;
pub mod util;

use serde_json::{json, Value};

use crate::database::Database;
use crate::error::AppError;

pub const ENABLED_KEY: &str = "web_reach_enabled";

/// 总开关（默认关闭，与网络检索默认关闭一致，不隐式出网）。
pub fn is_enabled(db: &Database) -> bool {
    db.get_config(ENABLED_KEY)
        .ok()
        .flatten()
        .map(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "on" | "yes"
            )
        })
        .unwrap_or(false)
}

/// AI 工具入口：未启用时也返回统一错误信封（调用方已做 schema 隐藏与二次校验）。
pub async fn execute(db: &Database, channel: &str, action: &str, args: &Value) -> model::Envelope {
    orchestrator::execute(
        db,
        channel,
        action,
        args,
        &orchestrator::ExecuteOptions::normal(),
    )
    .await
}

/// 渠道/动作/参数能力清单与可用状态（不发起网络请求）。
pub fn list_channels(db: &Database) -> Value {
    let enabled = is_enabled(db);
    let web_search_enabled = crate::services::web_search::is_enabled(db);
    let channels: Vec<Value> = channels::all_specs()
        .into_iter()
        .map(|spec| {
            let (prerequisites_met, unavailable_reason) = if spec.name == "web" && !web_search_enabled {
                (
                    false,
                    Some("需先在「设置 → AI 助手 → 网络检索」选择检索服务并填写 API Key"),
                )
            } else {
                (true, None)
            };
            let cooldown_remaining_seconds =
                orchestrator::channel_cooldown_remaining(spec.name);
            let actions: Vec<Value> = spec
                .actions
                .iter()
                .map(|action| {
                    json!({
                        "name": action.name,
                        "help": action.help,
                        "backends": action.backends,
                        "has_live_test": action.live_test.is_some(),
                        "params": &action.params,
                    })
                })
                .collect();
            json!({
                "name": spec.name,
                "description": spec.description,
                "level": spec.level,
                "note": spec.note,
                "prerequisites_met": prerequisites_met,
                "unavailable_reason": unavailable_reason,
                "cooldown_remaining_seconds": cooldown_remaining_seconds,
                "actions": actions,
            })
        })
        .collect();
    json!({
        "schema_version": model::SCHEMA_VERSION,
        "enabled": enabled,
        "web_search_enabled": web_search_enabled,
        "channels": channels,
    })
}

/// 设置页「检测」：按内置 live_test 参数实测（绕过冷却与总开关）。
pub async fn probe(
    db: &Database,
    channel: &str,
    action: Option<&str>,
) -> Result<Value, AppError> {
    let channel_name = channel.trim().to_ascii_lowercase();
    let spec = channels::find_spec(&channel_name).ok_or_else(|| {
        AppError::InvalidInput(format!("未知渠道：{channel_name}"))
    })?;
    let targets: Vec<&model::ActionSpec> = match action {
        Some(name) => {
            let action_name = name.trim().to_ascii_lowercase();
            vec![spec.action(&action_name).ok_or_else(|| {
                AppError::InvalidInput(format!(
                    "渠道 {} 不支持动作：{action_name}",
                    spec.name
                ))
            })?]
        }
        None => spec
            .actions
            .iter()
            .filter(|a| a.live_test.is_some())
            .collect(),
    };

    let mut results: Vec<Value> = Vec::new();
    for action_spec in targets {
        let Some(test_args) = action_spec.live_test.clone() else {
            results.push(json!({
                "action": action_spec.name,
                "ok": false,
                "error": {
                    "code": "BAD_INPUT",
                    "message": "该动作不支持实测",
                    "hint": "请直接调用动作验证",
                }
            }));
            continue;
        };
        let envelope = orchestrator::execute(
            db,
            &spec.name,
            action_spec.name,
            &test_args,
            &orchestrator::ExecuteOptions::probe(),
        )
        .await;
        results.push(json!({
            "action": action_spec.name,
            "ok": envelope.ok,
            "backend": envelope.backend,
            "elapsed_ms": envelope.meta.elapsed_ms,
            "item_count": envelope.items.len(),
            "attempts": envelope.meta.attempts,
            "error": envelope.error,
        }));
    }
    let all_ok = results
        .iter()
        .all(|row| row.get("ok").and_then(Value::as_bool).unwrap_or(false));
    Ok(json!({
        "schema_version": model::SCHEMA_VERSION,
        "ok": all_ok,
        "channel": spec.name,
        "results": results,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::Database;

    fn test_db() -> Database {
        let dir = std::env::temp_dir().join(format!(
            "kb_web_reach_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Database::init(dir.join("t.db").to_str().unwrap()).unwrap()
    }

    #[test]
    fn enabled_flag_defaults_off_and_reads_values() {
        let db = test_db();
        assert!(!is_enabled(&db));
        db.set_config(ENABLED_KEY, "1").unwrap();
        assert!(is_enabled(&db));
        db.set_config(ENABLED_KEY, "true").unwrap();
        assert!(is_enabled(&db));
        db.set_config(ENABLED_KEY, "0").unwrap();
        assert!(!is_enabled(&db));
    }

    #[tokio::test]
    async fn execute_returns_need_setup_when_disabled() {
        let db = test_db();
        let env = execute(&db, "github", "search", &json!({"query": "x"})).await;
        assert!(!env.ok);
        assert_eq!(env.error.unwrap().code, model::ErrorCode::NeedSetup);
    }

    #[tokio::test]
    async fn unknown_channel_and_bad_args_are_bad_input() {
        let db = test_db();
        db.set_config(ENABLED_KEY, "1").unwrap();
        let unknown = execute(&db, "nope", "search", &json!({})).await;
        assert_eq!(unknown.error.unwrap().code, model::ErrorCode::BadInput);
        let missing = execute(&db, "github", "search", &json!({})).await;
        assert_eq!(missing.error.unwrap().code, model::ErrorCode::BadInput);
        let unknown_arg = execute(
            &db,
            "github",
            "search",
            &json!({"query": "x", "bad": 1}),
        )
        .await;
        assert_eq!(unknown_arg.error.unwrap().code, model::ErrorCode::BadInput);
    }

    #[test]
    fn list_channels_includes_all_specs_and_web_prereq() {
        let db = test_db();
        let list = list_channels(&db);
        assert_eq!(list["enabled"], false);
        let names: Vec<&str> = list["channels"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c["name"].as_str())
            .collect();
        assert_eq!(names, vec!["github", "v2ex", "bilibili", "youtube", "xueqiu", "web"]);
        let web = list["channels"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == "web")
            .unwrap();
        // 测试库未配置网络检索，web 渠道应标记前置未满足
        assert_eq!(web["prerequisites_met"], false);
    }
}
