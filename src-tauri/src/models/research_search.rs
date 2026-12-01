//! 学术文献检索与题录导入的数据模型。
//!
//! 检索结果统一成 `ReferenceItem`，无论来自 OpenAlex / Crossref / arXiv /
//! Semantic Scholar，还是从知网 / 百度学术导出的题录文件。

use serde::{Deserialize, Serialize};

/// 一条文献题录（检索结果或导入结果的统一形态）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceItem {
    /// openalex / crossref / arxiv / semantic_scholar / cnki / baidu_scholar / import
    pub source: String,
    /// 源内唯一标识（DOI 优先）
    pub external_id: String,
    pub title: String,
    /// 逗号分隔的作者
    pub authors: String,
    pub year: Option<i64>,
    /// 期刊 / 会议 / 出版方
    pub venue: String,
    pub abstract_text: String,
    pub doi: Option<String>,
    pub url: Option<String>,
    pub cited_by: Option<i64>,
    pub open_access_url: Option<String>,
}

/// 一次检索的分页结果。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceSearchPage {
    pub source: String,
    pub query: String,
    pub page: u32,
    pub page_size: u32,
    pub total: Option<u32>,
    pub items: Vec<ReferenceItem>,
    /// 是否命中本地缓存
    pub cached: bool,
}

/// 检索来源能力说明（前端据此渲染「检索」或「跳转」）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceSourceInfo {
    pub id: String,
    pub name: String,
    /// 是否支持应用内检索
    pub searchable: bool,
    /// 是否支持题录导入
    pub importable: bool,
    pub note: String,
}

/// 单条题录导入的结果。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportItemResult {
    pub title: String,
    /// imported / skipped / failed
    pub status: String,
    pub message: String,
    pub literature_id: Option<i64>,
}

/// 题录导入汇总。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CitationImportOutcome {
    pub imported: u32,
    pub skipped: u32,
    pub failed: u32,
    /// ris / endnote / refworks / bibtex / endnote_xml / empty
    pub format: String,
    pub items: Vec<ImportItemResult>,
}

/// 「加入文献库」的结果：新建或命中已有文献。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddReferenceResult {
    pub literature: crate::models::research::ResearchLiterature,
    /// true 表示新建；false 表示命中已有文献（未重复写入）
    pub created: bool,
}
