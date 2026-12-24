//! GitHub：公开 REST API（不再依赖 gh CLI）。

use std::time::Duration;

use serde_json::{json, Map, Value};

use super::super::http::{self, APP_UA};
use super::super::model::{
    arg_str, arg_usize, p_opt_int, p_str, ActionSpec, ChannelSpec, ErrorCode, ReachError, ReachItem,
};
use super::super::util::{field_str, truncate_chars};

const API_HOSTS: [&str; 1] = ["api.github.com"];
const API_BASE: &str = "https://api.github.com";
const README_MAX_CHARS: usize = 50_000;
const MAX_BYTES: usize = 2 * 1024 * 1024;

pub fn spec() -> ChannelSpec {
    ChannelSpec {
        name: "github",
        description: "GitHub 仓库、Issue 与 PR（公开 REST API）",
        level: "default",
        note: "无需安装 gh。未配置 Token 时匿名限流 60 次/小时；环境变量 GH_TOKEN 或 GITHUB_TOKEN 会自动使用（不落库、不显示）。",
        actions: vec![
            ActionSpec {
                name: "search",
                help: "搜索 GitHub 仓库",
                params: vec![
                    p_str("query", "搜索关键词"),
                    p_opt_int("limit", "最多返回几条，默认 5", 5),
                ],
                backends: vec!["github-api"],
                live_test: Some(json!({"query": "yt-dlp", "limit": 2})),
            },
            ActionSpec {
                name: "read",
                help: "读取仓库（含 README）或 Issue / PR（含评论）",
                params: vec![p_str("target", "owner/repo，或仓库 / Issue / PR 链接")],
                backends: vec!["github-api"],
                live_test: Some(json!({"target": "yt-dlp/yt-dlp"})),
            },
        ],
    }
}

fn github_token() -> Option<String> {
    ["GH_TOKEN", "GITHUB_TOKEN"]
        .iter()
        .find_map(|key| std::env::var(key).ok())
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

fn build_headers<'a>(
    accept: &'a str,
    auth: &'a Option<String>,
) -> Vec<(&'a str, &'a str)> {
    let mut header_list: Vec<(&str, &str)> = vec![
        ("Accept", accept),
        ("User-Agent", APP_UA),
        ("X-GitHub-Api-Version", "2022-11-28"),
    ];
    if let Some(auth) = auth {
        header_list.push(("Authorization", auth.as_str()));
    }
    header_list
}

async fn get_json(
    path: &str,
    timeout: Duration,
    accept: &str,
    token: Option<&String>,
) -> Result<Value, ReachError> {
    let auth = token.map(|t| format!("Bearer {t}"));
    let headers = build_headers(accept, &auth);
    http::fetch_json(
        &format!("{API_BASE}{path}"),
        timeout,
        &headers,
        &API_HOSTS,
        MAX_BYTES,
    )
    .await
}

async fn get_text(
    path: &str,
    timeout: Duration,
    accept: &str,
    token: Option<&String>,
) -> Result<String, ReachError> {
    let auth = token.map(|t| format!("Bearer {t}"));
    let headers = build_headers(accept, &auth);
    let bytes = http::fetch_bytes(
        &format!("{API_BASE}{path}"),
        timeout,
        &headers,
        &API_HOSTS,
        MAX_BYTES,
    )
    .await?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn repo_item(repo: &Value, readme: Option<String>) -> ReachItem {
    let description = field_str(repo, "description");
    let full_name = field_str(repo, "full_name");
    let html_url = field_str(repo, "html_url").or_else(|| {
        full_name
            .as_deref()
            .map(|name| format!("https://github.com/{name}"))
    });
    let author = repo
        .get("owner")
        .and_then(|owner| owner.get("login"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let license = repo
        .get("license")
        .and_then(|license| license.get("spdx_id"))
        .cloned()
        .unwrap_or(Value::Null);
    let raw = json!({
        "description": description,
        "stargazers_count": repo.get("stargazers_count").cloned().unwrap_or(Value::Null),
        "forks_count": repo.get("forks_count").cloned().unwrap_or(Value::Null),
        "language": repo.get("language").cloned().unwrap_or(Value::Null),
        "topics": repo.get("topics").cloned().unwrap_or(Value::Null),
        "pushed_at": repo.get("pushed_at").cloned().unwrap_or(Value::Null),
        "open_issues_count": repo.get("open_issues_count").cloned().unwrap_or(Value::Null),
        "archived": repo.get("archived").cloned().unwrap_or(Value::Null),
        "license": license,
    });
    ReachItem::new()
        .opt_title(full_name)
        .opt_url(html_url)
        .opt_author(author)
        .opt_published_at(field_str(repo, "created_at"))
        .opt_text(readme.or(description))
        .raw(raw)
}

/// 解析 `owner/repo`、仓库链接或 issue/PR 链接 → (owner, repo, number)。
pub(crate) fn parse_target(raw: &str) -> Result<(String, String, Option<u64>), ReachError> {
    let mut text = raw.trim();
    for prefix in [
        "https://github.com/",
        "http://github.com/",
        "https://www.github.com/",
        "http://www.github.com/",
    ] {
        if let Some(rest) = text.strip_prefix(prefix) {
            text = rest;
            break;
        }
    }
    let text = text.split(['?', '#']).next().unwrap_or(text);
    let mut parts = text.split('/').filter(|p| !p.is_empty());
    let owner = parts
        .next()
        .ok_or_else(|| ReachError::bad_input("target 必须是 owner/repo 或 github.com 链接"))?;
    let repo_raw = parts
        .next()
        .ok_or_else(|| ReachError::bad_input("target 必须是 owner/repo 或 github.com 链接"))?;
    let repo = repo_raw.strip_suffix(".git").unwrap_or(repo_raw);
    let valid = |s: &str| {
        !s.is_empty()
            && s.chars().any(|c| c.is_ascii_alphanumeric())
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    };
    if !valid(owner) || !valid(repo) {
        return Err(ReachError::bad_input(
            "target 中的 owner/repo 含非法字符",
        ));
    }
    let third = parts.next();
    let fourth = parts.next();
    let number = match (third, fourth) {
        (Some("issues") | Some("pull"), Some(n)) => Some(
            n.parse::<u64>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or_else(|| ReachError::bad_input("Issue / PR 编号必须是正整数"))?,
        ),
        _ => None,
    };
    Ok((owner.to_string(), repo.to_string(), number))
}

pub async fn run(
    action: &str,
    args: &Map<String, Value>,
    timeout: Duration,
) -> Result<Vec<ReachItem>, ReachError> {
    let token = github_token();
    match action {
        "search" => {
            let query = arg_str(args, "query")?;
            let limit = arg_usize(args, "limit", 5).clamp(1, 20);
            let path = format!(
                "/search/repositories?q={}&per_page={}",
                urlencoding::encode(&query),
                limit
            );
            let data = get_json(&path, timeout, "application/vnd.github+json", token.as_ref()).await?;
            let repo_item_list = map_items(&data);
            Ok(repo_item_list.into_iter().take(limit).collect())
        }
        "read" => {
            let target = arg_str(args, "target")?;
            let (owner, repo, number) = parse_target(&target)?;
            match number {
                None => {
                    let info = get_json(
                        &format!("/repos/{owner}/{repo}"),
                        timeout / 2,
                        "application/vnd.github+json",
                        token.as_ref(),
                    )
                    .await?;
                    let readme = match get_text(
                        &format!("/repos/{owner}/{repo}/readme"),
                        timeout / 2,
                        "application/vnd.github.raw",
                        token.as_ref(),
                    )
                    .await
                    {
                        Ok(text) => Some(truncate_chars(&text, README_MAX_CHARS)),
                        Err(err) if err.code == ErrorCode::NotFound => None,
                        Err(err) => return Err(err),
                    };
                    Ok(vec![repo_item(&info, readme)])
                }
                Some(number) => {
                    let issue = get_json(
                        &format!("/repos/{owner}/{repo}/issues/{number}"),
                        timeout / 2,
                        "application/vnd.github+json",
                        token.as_ref(),
                    )
                    .await?;
                    let comments = get_json(
                        &format!("/repos/{owner}/{repo}/issues/{number}/comments?per_page=50"),
                        timeout / 2,
                        "application/vnd.github+json",
                        token.as_ref(),
                    )
                    .await
                    .unwrap_or_else(|_| json!([]));
                    let mut parts: Vec<String> = Vec::new();
                    if let Some(body) = issue.get("body").and_then(Value::as_str) {
                        parts.push(body.to_string());
                    }
                    if let Some(list) = comments.as_array() {
                        for c in list {
                            let who = c
                                .get("user")
                                .and_then(|u| u.get("login"))
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            let body = c.get("body").and_then(Value::as_str).unwrap_or("");
                            parts.push(format!("\n@{who}: {body}"));
                        }
                    }
                    let labels: Vec<Value> = issue
                        .get("labels")
                        .and_then(Value::as_array)
                        .map(|list| {
                            list.iter()
                                .filter_map(|lb| lb.get("name").cloned())
                                .collect()
                        })
                        .unwrap_or_default();
                    let raw = json!({
                        "state": issue.get("state").cloned().unwrap_or(Value::Null),
                        "labels": labels,
                        "comments": issue.get("comments").cloned().unwrap_or(Value::Null),
                        "is_pull_request": issue.get("pull_request").is_some(),
                    });
                    Ok(vec![ReachItem::new()
                        .opt_title(field_str(&issue, "title"))
                        .opt_url(field_str(&issue, "html_url"))
                        .opt_author(
                            issue
                                .get("user")
                                .and_then(|u| u.get("login"))
                                .and_then(Value::as_str)
                                .map(str::to_string),
                        )
                        .opt_published_at(field_str(&issue, "created_at"))
                        .opt_text(Some(parts.join("\n").trim().to_string()))
                        .raw(raw)])
                }
            }
        }
        other => Err(ReachError::new(
            ErrorCode::BadInput,
            format!("github 不支持动作：{other}"),
        )),
    }
}

fn map_items(data: &Value) -> Vec<ReachItem> {
    data.get("items")
        .and_then(Value::as_array)
        .map(|list| list.iter().map(|repo| repo_item(repo, None)).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_repo_and_issue_targets() {
        assert_eq!(
            parse_target("yt-dlp/yt-dlp").unwrap(),
            ("yt-dlp".into(), "yt-dlp".into(), None)
        );
        assert_eq!(
            parse_target("https://github.com/owner/repo.git").unwrap(),
            ("owner".into(), "repo".into(), None)
        );
        assert_eq!(
            parse_target("https://github.com/owner/repo/issues/42?foo=bar").unwrap(),
            ("owner".into(), "repo".into(), Some(42))
        );
        assert_eq!(
            parse_target("owner/repo/pull/7").unwrap(),
            ("owner".into(), "repo".into(), Some(7))
        );
        assert!(parse_target("not-valid").is_err());
        assert!(parse_target("owner/repo/issues/abc").is_err());
        assert!(parse_target("owner/repo/issues/0").is_err());
        assert!(parse_target("../etc/passwd").is_err());
    }
}
