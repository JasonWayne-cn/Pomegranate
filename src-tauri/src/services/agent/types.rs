//! Agent 运行时公共类型：工具注册元数据、检查结果、风险与外发信息。

use serde::{Deserialize, Serialize};

/// 工具类别：只读 / 写 / 危险
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    Read,
    Write,
    Danger,
}

/// 工具来源
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolSource {
    Builtin,
    Mcp,
    Skill,
}

/// 统一的工具描述（由 tool schema 派生，dispatch 与提示词共用）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,
    pub kind: ToolKind,
    pub source: ToolSource,
}

/// 风险等级
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Low,
    Medium,
    High,
}

/// 数据外发描述（审批提示用）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Egress {
    pub kind: String,
    pub host: String,
    pub direction: String,
}

/// 检查器给出的动作
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum InspectionAction {
    Allow,
    Ask { reason: String },
    Deny { reason: String },
}

/// 单个检查器的检查结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Inspection {
    pub inspector: String,
    pub action: InspectionAction,
    pub risk_level: RiskLevel,
    pub risk_note: Option<String>,
    pub egress: Vec<Egress>,
}

/// 汇总后的检查结论
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InspectionSummary {
    /// 任一检查器给出 Deny 时的原因
    pub deny_reason: Option<String>,
    /// 是否需要用户审批
    pub needs_approval: bool,
    pub risk_level: RiskLevel,
    pub risk_note: Option<String>,
    pub egress: Vec<Egress>,
}

impl Default for InspectionSummary {
    fn default() -> Self {
        Self {
            deny_reason: None,
            needs_approval: false,
            risk_level: RiskLevel::Low,
            risk_note: None,
            egress: Vec::new(),
        }
    }
}
