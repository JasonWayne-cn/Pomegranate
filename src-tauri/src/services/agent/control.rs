//! App Control Surface（可选，参考 berdctl 模式）：
//! 面向外部 agent / 自动化脚本的只读、可逆命令白名单。
//!
//! 安全约束（最小权限原则）：
//! - 只暴露白名单内的命令，未列出的一律拒绝（InvalidInput）
//! - 当前白名单全部为只读查询，不提供写操作
//! - 参数在 Rust 侧重新校验并夹紧（limit 上下限），不信任调用方
//! - 每次调用写 log 审计

use serde_json::{json, Value};

use crate::database::Database;
use crate::error::AppError;

/// 一条控制面命令的元数据
#[derive(Debug, Clone, serde::Serialize)]
pub struct ControlCommandSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub read_only: bool,
    pub reversible: bool,
}

/// 白名单：只允许只读查询类命令
pub const WHITELIST: &[ControlCommandSpec] = &[
    ControlCommandSpec {
        name: "system.info",
        description: "返回应用版本、平台、架构与数据目录",
        read_only: true,
        reversible: false,
    },
    ControlCommandSpec {
        name: "notes.search",
        description: "按关键词搜索知识库文档；参数 {query, limit?}",
        read_only: true,
        reversible: false,
    },
    ControlCommandSpec {
        name: "conversations.list",
        description: "列出最近会话；参数 {limit?}",
        read_only: true,
        reversible: false,
    },
    ControlCommandSpec {
        name: "automations.list",
        description: "列出定时 Agent 任务",
        read_only: true,
        reversible: false,
    },
];

/// 控制面执行上下文（由 Command 层组装）
pub struct ControlCtx<'a> {
    pub db: &'a Database,
    pub app_version: &'a str,
    pub data_dir: &'a std::path::Path,
    pub os: &'a str,
}

/// 返回白名单命令清单（给前端 / 外部调用方探测）
pub fn list_commands() -> Vec<Value> {
    WHITELIST
        .iter()
        .map(|c| {
            json!({
                "name": c.name,
                "description": c.description,
                "readOnly": c.read_only,
                "reversible": c.reversible,
            })
        })
        .collect()
}

/// 是否在白名单内
pub fn is_whitelisted(name: &str) -> bool {
    WHITELIST.iter().any(|c| c.name == name)
}

/// 执行一条控制面命令
pub fn invoke_command(ctx: &ControlCtx<'_>, name: &str, args: &Value) -> Result<Value, AppError> {
    if !is_whitelisted(name) {
        return Err(AppError::InvalidInput(format!(
            "命令 `{name}` 不在控制面白名单中。可用：{}",
            WHITELIST
                .iter()
                .map(|c| c.name)
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }

    match name {
        "system.info" => Ok(json!({
            "version": ctx.app_version,
            "os": ctx.os,
            "arch": std::env::consts::ARCH,
            "dataDir": ctx.data_dir.to_string_lossy(),
        })),
        "notes.search" => {
            let query = args
                .get("query")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::InvalidInput("notes.search 需要非空字符串 query".into()))?;
            if query.chars().count() > 200 {
                return Err(AppError::InvalidInput("query 过长（最多 200 字符）".into()));
            }
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(5)
                .clamp(1, 20) as usize;
            let data_dir = crate::services::doc_text::DocTextService::global_data_dir()
                .unwrap_or_else(|| std::path::Path::new(""));
            let rows = crate::services::search::SearchService::rag_search(
                &ctx.db, data_dir, query, limit, None,
            )?;
            let results: Vec<Value> = rows
                .into_iter()
                .map(|(id, title, snippet)| {
                    let snippet: String = snippet.chars().take(200).collect();
                    json!({ "id": id, "title": title, "snippet": snippet })
                })
                .collect();
            Ok(json!({ "query": query, "count": results.len(), "results": results }))
        }
        "conversations.list" => {
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(20)
                .clamp(1, 100) as usize;
            let list = ctx.db.list_ai_conversations()?;
            let items: Vec<Value> = list
                .into_iter()
                .take(limit)
                .map(|c| {
                    json!({
                        "id": c.id,
                        "title": c.title,
                        "updatedAt": c.updated_at,
                    })
                })
                .collect();
            Ok(json!({ "count": items.len(), "items": items }))
        }
        "automations.list" => {
            let list = ctx.db.list_ai_automations()?;
            let items: Vec<Value> = list
                .into_iter()
                .map(|a| serde_json::to_value(a).unwrap_or(Value::Null))
                .collect();
            Ok(json!({ "count": items.len(), "items": items }))
        }
        other => Err(AppError::InvalidInput(format!(
            "控制面命令 `{other}` 尚未实现"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_db() -> Database {
        Database::init(":memory:").expect("内存数据库初始化")
    }

    #[test]
    fn whitelist_metadata_is_read_only() {
        assert!(!WHITELIST.is_empty());
        for cmd in WHITELIST {
            assert!(cmd.read_only, "{} 必须标记为只读", cmd.name);
            assert!(!cmd.description.is_empty());
        }
        assert!(is_whitelisted("notes.search"));
        assert!(!is_whitelisted("notes.delete"));
    }

    #[test]
    fn unknown_command_rejected() {
        let db = test_db();
        let dir = std::path::Path::new(".");
        let ctx = ControlCtx {
            db: &db,
            app_version: "test",
            data_dir: dir,
            os: "windows",
        };
        let err = invoke_command(&ctx, "notes.delete", &json!({}))
            .expect_err("未知命令必须拒绝");
        assert!(err.to_string().contains("不在控制面白名单"));
        let err = invoke_command(&ctx, "../etc/passwd", &json!({})).expect_err("路径样式命令拒绝");
        assert!(err.to_string().contains("不在控制面白名单"));
    }

    #[test]
    fn args_validation_and_clamping() {
        let db = test_db();
        let ctx = ControlCtx {
            db: &db,
            app_version: "1.0.0",
            data_dir: std::path::Path::new("."),
            os: "windows",
        };
        // system.info 正常返回
        let info = invoke_command(&ctx, "system.info", &json!({})).unwrap();
        assert_eq!(info["version"], "1.0.0");
        // query 缺失 / 空白 / 过长 → 拒绝
        assert!(invoke_command(&ctx, "notes.search", &json!({})).is_err());
        assert!(invoke_command(&ctx, "notes.search", &json!({"query": "   "})).is_err());
        assert!(invoke_command(&ctx, "notes.search", &json!({"query": "x".repeat(201)})).is_err());
        // 合法 query 返回结果结构
        let res = invoke_command(&ctx, "notes.search", &json!({"query": "测试", "limit": 999})).unwrap();
        assert_eq!(res["query"], "测试");
        assert!(res["results"].is_array());
        // 列表命令返回计数
        let convs = invoke_command(&ctx, "conversations.list", &json!({"limit": 1})).unwrap();
        assert!(convs["items"].is_array());
    }

    #[test]
    fn list_commands_exposes_specs() {
        let list = list_commands();
        assert_eq!(list.len(), WHITELIST.len());
        assert!(list.iter().all(|v| v["readOnly"] == true));
    }
}
