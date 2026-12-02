//! 网络检索相关模型。
//!
//! 只服务于 AI 工具循环里的 `web_search` skill：后端把各搜索服务的结果统一
//! 规范成 [`WebSearchHit`]，再由 `skills` 层序列化回注给模型。

use serde::{Deserialize, Serialize};

/// 用户在设置里选择的检索模式。
///
/// `Auto` 按「博查 → DeepSeek → Tavily → Brave」的顺序挑选第一个已配置 Key 的后端，
/// 与设置页的展示顺序保持一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebSearchMode {
    Disabled,
    Auto,
    Bocha,
    DeepSeek,
    Tavily,
    Brave,
}

impl WebSearchMode {
    /// 从 app_config 里的字符串解析；未知值按 `Disabled` 处理（安全默认）。
    pub fn parse(raw: Option<&str>) -> Self {
        match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("auto") => Self::Auto,
            Some("bocha") => Self::Bocha,
            Some("deepseek") => Self::DeepSeek,
            Some("tavily") => Self::Tavily,
            Some("brave") => Self::Brave,
            _ => Self::Disabled,
        }
    }

}

/// 检索配置（Key 只存在 Rust 侧，前端只负责写入）。
#[derive(Debug, Clone, Default)]
pub struct WebSearchSettings {
    pub mode: WebSearchMode,
    pub bocha_api_key: Option<String>,
    pub deepseek_api_key: Option<String>,
    pub tavily_api_key: Option<String>,
    pub brave_api_key: Option<String>,
}

impl Default for WebSearchMode {
    fn default() -> Self {
        Self::Disabled
    }
}

/// 单条检索结果。
///
/// 字段刻意精简：模型最终只需要标题、链接与短摘要；正文抓取由 `web_fetch` 单独完成。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WebSearchHit {
    pub title: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
    /// 结果来源（搜索服务名）
    pub source: String,
}
