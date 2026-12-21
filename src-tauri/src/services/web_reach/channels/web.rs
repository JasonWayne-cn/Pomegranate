//! Web 渠道：复用本工程已有网络检索与网页正文提取（不新增出网路径）。

use std::time::Duration;

use serde_json::{json, Map, Value};

use super::super::model::{
    arg_str, arg_usize, p_opt_int, p_str, ActionSpec, ChannelSpec, ErrorCode, ReachError, ReachItem,
};
use crate::database::Database;
use crate::error::AppError;
use crate::services::{web_clip, web_search};

pub fn spec() -> ChannelSpec {
    ChannelSpec {
        name: "web",
        description: "网页搜索与阅读（复用应用内已有的网络检索 + 网页剪藏）",
        level: "default",
        note: "需先在「设置 → AI 助手 → 网络检索」启用检索服务；读取网页复用直连抓取与 Readability 正文提取。",
        actions: vec![
            ActionSpec {
                name: "search",
                help: "搜索网页（使用设置里已启用的检索服务）",
                params: vec![
                    p_str("query", "搜索关键词"),
                    p_opt_int("limit", "最多返回几条，默认 5", 5),
                ],
                backends: vec!["web-search"],
                live_test: Some(json!({"query": "yt-dlp github repository", "limit": 2})),
            },
            ActionSpec {
                name: "read",
                help: "抓取一个网页并提取正文 Markdown",
                params: vec![p_str("target", "完整 http/https URL")],
                backends: vec!["web-clip"],
                live_test: Some(json!({"target": "https://example.com"})),
            },
        ],
    }
}

fn map_app_error(err: AppError) -> ReachError {
    match err {
        AppError::InvalidInput(msg) => ReachError::new(ErrorCode::BadInput, msg),
        AppError::RateLimited(msg) => ReachError::new(ErrorCode::RateLimited, msg),
        AppError::Timeout(msg) => ReachError::new(ErrorCode::Timeout, msg),
        other => ReachError::new(ErrorCode::UpstreamBroken, other.to_string()),
    }
}

fn ensure_enabled(db: &Database) -> Result<(), ReachError> {
    if web_search::is_enabled(db) {
        Ok(())
    } else {
        Err(ReachError::new(
            ErrorCode::NeedSetup,
            "网络检索未启用",
        )
        .with_hint("请先在「设置 → AI 助手 → 网络检索」选择检索服务并填写 API Key，再使用 web 渠道。"))
    }
}

pub async fn run(
    db: &Database,
    action: &str,
    args: &Map<String, Value>,
    _timeout: Duration,
) -> Result<Vec<ReachItem>, ReachError> {
    ensure_enabled(db)?;
    match action {
        "search" => {
            let query = arg_str(args, "query")?;
            let limit = arg_usize(args, "limit", 5).clamp(1, 10);
            let (provider, hits) = web_search::search(db, &query, limit, &[], &[])
                .await
                .map_err(map_app_error)?;
            Ok(hits
                .into_iter()
                .map(|hit| {
                    ReachItem::new()
                        .opt_title(Some(hit.title))
                        .opt_url(Some(hit.url))
                        .opt_published_at(hit.published_at)
                        .opt_text(hit.snippet)
                        .raw(json!({"source": provider}))
                })
                .collect())
        }
        "read" => {
            let url = arg_str(args, "target")?;
            let page = web_clip::fetch_page(&url, None)
                .await
                .map_err(map_app_error)?;
            Ok(vec![ReachItem::new()
                .opt_title(Some(page.title))
                .opt_url(Some(page.source_url))
                .opt_text(Some(page.markdown))
                .raw(json!({"source": "web-clip"}))])
        }
        other => Err(ReachError::new(
            ErrorCode::BadInput,
            format!("web 不支持动作：{other}"),
        )),
    }
}
