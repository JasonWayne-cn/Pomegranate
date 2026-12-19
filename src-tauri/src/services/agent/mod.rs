//! Agent 运行时子模块（方案 A）。
//!
//! - `types`：工具元数据 / 检查结果 / 风险与外发类型
//! - `state`：TurnState 状态机 + 单写者回合锁
//! - `registry`：ToolRegistry（统一工具描述与分类）
//! - `inspect`：Security / Egress / Permission 检查器链
//! - `permission`：参数哈希与授权粒度
//! - `steer`：回合中消息注入 inbox
//! - `compaction`：手动压缩与持久化摘要

pub mod automations;
pub mod compaction;
pub mod control;
pub mod hooks;
pub mod inspect;
pub mod permission;
pub mod registry;
pub mod skills_disclosure;
pub mod state;
pub mod subagent;
pub mod turn_loop;
pub mod steer;
pub mod types;
