//! ToolRegistry：从 tool schema 派生统一的工具元数据。
//!
//! 工具说明、参数 schema、风险级别与来源以单一来源维护：
//! - 内置工具 + skill 工具（`skills::tool_schemas`）
//! - 外部 MCP 工具（`mcp__` 前缀）
//! dispatch 与审批分类都基于同一份 `ToolKind` 判定。

use std::collections::HashSet;

use serde_json::Value;

use super::types::{ToolKind, ToolSource, ToolSpec};

/// 写工具名单判定（兼容 `kb__` 前缀），与 `ai_approval` 保持一致。
pub fn is_write_name(name: &str) -> bool {
    let bare = name.strip_prefix("kb__").unwrap_or(name);
    crate::commands::mcp::is_kb_write_tool(bare)
}

/// 工具名来源判定
pub fn source_of(name: &str) -> ToolSource {
    if name.starts_with("mcp__") {
        ToolSource::Mcp
    } else {
        ToolSource::Builtin
    }
}

/// 工具类别判定：写工具 → Write；其余 → Read。
pub fn kind_of(name: &str) -> ToolKind {
    if is_write_name(name) {
        ToolKind::Write
    } else {
        ToolKind::Read
    }
}

/// 从 OpenAI function-calling schema 数组构建 `ToolSpec` 列表。
/// 无法解析出名字的条目会被忽略（不阻断整轮）。
pub fn tool_specs_from_schemas(schemas: &[Value]) -> Vec<ToolSpec> {
    let mut out = Vec::new();
    for schema in schemas {
        let func = schema.get("function").unwrap_or(schema);
        let Some(name) = func.get("name").and_then(|n| n.as_str()) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        let description = func
            .get("description")
            .and_then(|d| d.as_str())
            .unwrap_or("")
            .to_string();
        let parameters = func
            .get("parameters")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({"type": "object", "properties": {}}));
        let kind = kind_of(name);
        let source = source_of(name);
        out.push(ToolSpec {
            name: name.to_string(),
            description,
            parameters,
            kind,
            source,
        });
    }
    out
}

/// 已注册工具名集合（用于 dispatch 前校验未知工具）。
pub fn registered_names(specs: &[ToolSpec]) -> HashSet<String> {
    specs.iter().map(|s| s.name.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn builds_specs_and_classifies_kinds() {
        let schemas = vec![
            json!({"type":"function","function":{"name":"search_notes","description":"搜索","parameters":{"type":"object","properties":{"query":{"type":"string"}}}}}),
            json!({"type":"function","function":{"name":"update_note","description":"更新"}}),
            json!({"type":"function","function":{"name":"kb__delete_note","description":"删除"}}),
            json!({"type":"function","function":{"name":"mcp__1__list_prs","description":"PR"}}),
        ];
        let specs = tool_specs_from_schemas(&schemas);
        assert_eq!(specs.len(), 4);
        assert_eq!(specs[0].kind, ToolKind::Read);
        assert_eq!(specs[0].source, ToolSource::Builtin);
        assert_eq!(specs[1].kind, ToolKind::Write);
        assert_eq!(specs[2].kind, ToolKind::Write);
        assert_eq!(specs[3].source, ToolSource::Mcp);
        assert_eq!(specs[3].kind, ToolKind::Read);
        let names = registered_names(&specs);
        assert!(names.contains("update_note"));
        assert!(!names.contains("unknown_tool"));
    }
}
