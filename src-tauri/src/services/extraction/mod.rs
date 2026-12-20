//! LLM 图谱分层抽取：本地轻量快路径 + LLM 兜底。
//!
//! - `config`：抽取模式与并发/阈值配置（app_config 持久化）
//! - `local`：确定性规则本地抽取器（可替换为 ONNX GLiNER/GLiREL 后端）
//! - `confidence`：置信度评分与采纳门槛

pub mod confidence;
pub mod config;
pub mod local;
