//! public-web 回退：复用本工程已有的网络检索与网页正文提取。
//!
//! 仅当「网络检索」已启用时才尝试，避免绕过用户在设置里的出网同意。
//! 返回内容明确标注 `access: "public"` 与 `completeness_verified: false`。

use std::time::Duration;

use serde_json::{json, Map, Value};

use super::channels;
use super::http::host_matches_url;
use super::model::{arg_str, arg_usize, ErrorCode, ReachError, ReachItem};
use crate::database::Database;
use crate::error::AppError;
use crate::services::{web_clip, web_search};

fn map_app_error(err: AppError) -> ReachError {
    match err {
        AppError::InvalidInput(msg) => ReachError::new(ErrorCode::BadInput, msg),
        AppError::RateLimited(msg) => ReachError::new(ErrorCode::RateLimited, msg),
        AppError::Timeout(msg) => ReachError::new(ErrorCode::Timeout, msg),
        other => ReachError::new(ErrorCode::UpstreamBroken, other.to_string()),
    }
}

pub(crate) fn scope_domains(channel: &str) -> &'static [&'static str] {
    match channel {
        "youtube" => &["youtube.com", "youtu.be"],
        "bilibili" => &["bilibili.com", "b23.tv"],
        _ => &[],
    }
}

fn readable(title: &str, text: &str) -> bool {
    let text = text.trim();
    if text.is_empty() {
        return false;
    }
    if text.chars().count() < 80 && text.eq_ignore_ascii_case(title.trim()) {
        return false;
    }
    let title_low = title.trim().to_ascii_lowercase();
    const WALL_TITLES: [&str; 11] = [
        "log in",
        "sign in",
        "登录",
        "登入",
        "注册",
        "just a moment",
        "access denied",
        "security verification",
        "安全验证",
        "验证码",
        "prove your humanity",
    ];
    if WALL_TITLES.iter().any(|wall| {
        if !title_low.starts_with(wall) {
            return false;
        }
        let rest = title_low[wall.len()..].trim_start();
        rest.is_empty()
            || rest
                .chars()
                .next()
                .map(|c| matches!(c, '.' | '-' | '|' | '·' | ':' | '…'))
                .unwrap_or(true)
    }) {
        return false;
    }
    let text_low = text.to_ascii_lowercase();
    let trimmed = text_low
        .trim()
        .trim_matches(|c: char| c.is_whitespace() || "。.!！".contains(c));
    const WALL_TEXTS: [&str; 6] = [
        "请登录",
        "登录后继续",
        "请先登录",
        "please log in",
        "please sign in",
        "log in to continue",
    ];
    !WALL_TEXTS.contains(&trimmed)
}

fn target_url(channel: &str, target: &str) -> Option<String> {
    let trimmed = target.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Some(trimmed.to_string());
    }
    match channel {
        "youtube" => channels::youtube::video_url(trimmed).ok(),
        "bilibili" => channels::bilibili::video_url(trimmed).ok(),
        _ => None,
    }
}

/// 尝试按公开网页路径执行一个动作；失败时返回 `Err`，由编排层决定最终错误。
pub async fn attempt(
    db: &Database,
    channel: &str,
    action: &str,
    args: &Map<String, Value>,
    _timeout: Duration,
) -> Result<Vec<ReachItem>, ReachError> {
    if !web_search::is_enabled(db) {
        return Err(ReachError::new(
            ErrorCode::NeedSetup,
            "网络检索未启用，无法使用公开网页回退",
        ));
    }
    let scope = scope_domains(channel);
    if scope.is_empty() {
        return Err(ReachError::new(
            ErrorCode::UpstreamBroken,
            "该渠道没有公开网页回退路径",
        ));
    }

    match action {
        "search" => {
            let query = arg_str(args, "query")?;
            let limit = arg_usize(args, "limit", 5).clamp(1, 10);
            let allowed: Vec<String> = scope.iter().map(|d| d.to_string()).collect();
            let (provider, hits) = web_search::search(db, &query, limit, &allowed, &[])
                .await
                .map_err(map_app_error)?;
            let items: Vec<ReachItem> = hits
                .into_iter()
                .map(|hit| {
                    ReachItem::new()
                        .opt_title(Some(hit.title))
                        .opt_url(Some(hit.url))
                        .opt_published_at(hit.published_at)
                        .opt_text(hit.snippet)
                        .raw(json!({
                            "source": provider,
                            "content_scope": "search_results",
                            "access": "public",
                            "completeness_verified": false
                        }))
                })
                .collect();
            if items.is_empty() {
                return Err(ReachError::new(
                    ErrorCode::UpstreamBroken,
                    "公开网页搜索没有返回可用结果",
                ));
            }
            Ok(items)
        }
        "read" => {
            let target = arg_str(args, "target")?;
            let url = target_url(channel, &target).ok_or_else(|| {
                ReachError::new(ErrorCode::UpstreamBroken, "该输入没有可用的公开网页路径")
            })?;
            if !host_matches_url(&url, scope) {
                return Err(ReachError::new(
                    ErrorCode::UpstreamBroken,
                    "该链接不在渠道公开网页范围内",
                ));
            }
            let page = web_clip::fetch_page(&url, None)
                .await
                .map_err(map_app_error)?;
            if !readable(&page.title, &page.markdown) {
                return Err(ReachError::new(
                    ErrorCode::UpstreamBroken,
                    "公开网页未返回可用正文（可能需要登录或由 JS 渲染）",
                ));
            }
            Ok(vec![ReachItem::new()
                .opt_title(Some(page.title))
                .opt_url(Some(page.source_url))
                .opt_text(Some(page.markdown))
                .raw(json!({
                    "content_scope": "page_text",
                    "access": "public",
                    "completeness_verified": false
                }))])
        }
        other => Err(ReachError::new(
            ErrorCode::UpstreamBroken,
            format!("公开网页回退不支持动作：{other}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_login_walls_and_empty_shells() {
        assert!(!readable("登录", "请登录"));
        assert!(!readable("Just a moment...", "x".repeat(100).as_str()));
        assert!(!readable("Short", "Short"));
        assert!(readable("示例文章", "这是一段足够长的正文内容，用来确认识别逻辑不会误伤正常页面文本。".repeat(3).as_str()));
    }
}
