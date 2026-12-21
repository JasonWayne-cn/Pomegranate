//! 固定主机白名单的受控 HTTP 辅助。
//!
//! 所有渠道只访问各自公开 API 的固定域名；用户输入只作为经过校验的 ID / 查询参数，
//! 或被解析后作为 query 值。任意网页内容抓取一律走 `web_clip::fetch_page`。
//! 这里复用 `http_client::shared_guarded()`（禁用自动重定向）并逐跳做
//! `url_safety` 校验，避免跳转绕过 SSRF 防护；响应体有体积上限。

use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::StatusCode;
use serde_json::Value;

use super::model::{ErrorCode, ReachError};
use crate::error::AppError;
use crate::services::{http_client, url_safety};

pub const BROWSER_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";
pub const APP_UA: &str = "Pomegranate-WebReach/1.0 (+read-only)";

const MAX_REDIRECTS: usize = 5;

/// 主机是否命中白名单（精确匹配，或为其子域名）。
pub fn host_matches_url(url: &str, domains: &[&str]) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed.host_str().map(|h| h.to_ascii_lowercase()) else {
        return false;
    };
    domains.iter().any(|domain| {
        let domain = domain.to_ascii_lowercase();
        host == domain || host.ends_with(&format!(".{domain}"))
    })
}

fn validate_target(
    url: reqwest::Url,
    allowed_hosts: &[&str],
) -> Result<reqwest::Url, ReachError> {
    let host = url
        .host_str()
        .ok_or_else(|| ReachError::new(ErrorCode::BadInput, "URL 缺少主机名"))?;
    if !host_matches_url(url.as_str(), allowed_hosts) {
        return Err(ReachError::new(
            ErrorCode::BadInput,
            format!("目标主机不在渠道白名单内：{host}"),
        ));
    }
    Ok(url)
}

async fn validate_with_dns(
    url: reqwest::Url,
    allowed_hosts: &[&str],
) -> Result<reqwest::Url, ReachError> {
    let url = validate_target(url, allowed_hosts)?;
    match url_safety::validate_url_with_dns(url.as_str()).await {
        Ok(_) => Ok(url),
        Err(AppError::InvalidInput(msg)) => Err(ReachError::new(ErrorCode::BadInput, msg)),
        Err(AppError::Timeout(msg)) => Err(ReachError::new(ErrorCode::Timeout, msg)),
        Err(other) => Err(ReachError::new(ErrorCode::UpstreamBroken, other.to_string())),
    }
}

fn classify_reqwest(err: &reqwest::Error) -> ReachError {
    if err.is_timeout() {
        ReachError::new(ErrorCode::Timeout, "请求超时")
    } else if err.is_connect() {
        ReachError::new(ErrorCode::UpstreamBroken, "无法连接目标服务")
    } else {
        ReachError::new(ErrorCode::UpstreamBroken, format!("网络请求失败：{err}"))
    }
}

fn apply_headers(
    mut req: reqwest::RequestBuilder,
    headers: &[(&str, &str)],
) -> reqwest::RequestBuilder {
    for (name, value) in headers {
        if let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(value),
        ) {
            req = req.header(name, value);
        }
    }
    req
}

/// HTTP 状态码 → 统一错误码。403 仅在出现限流证据时归类 RATE_LIMITED。
fn map_status(status: StatusCode, headers: &HeaderMap) -> ReachError {
    if status == StatusCode::NOT_FOUND {
        return ReachError::new(ErrorCode::NotFound, "HTTP 404");
    }
    if status == StatusCode::TOO_MANY_REQUESTS {
        return ReachError::new(ErrorCode::RateLimited, "HTTP 429（请求过于频繁）");
    }
    if status == StatusCode::FORBIDDEN {
        let remaining_zero = headers
            .get("x-ratelimit-remaining")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim() == "0")
            .unwrap_or(false);
        let has_retry_after = headers.contains_key("retry-after");
        if remaining_zero || has_retry_after {
            return ReachError::new(ErrorCode::RateLimited, "HTTP 403（触发平台限流）");
        }
    }
    let reason = status.canonical_reason().unwrap_or("请求失败");
    ReachError::new(
        ErrorCode::UpstreamBroken,
        format!("HTTP {}（{}）", status.as_u16(), reason),
    )
}

async fn read_limited(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, ReachError> {
    if let Some(len) = resp.content_length() {
        if len > max_bytes as u64 {
            return Err(ReachError::new(
                ErrorCode::UpstreamBroken,
                format!("响应体超过 {} 字节上限", max_bytes),
            ));
        }
    }
    let mut out = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| classify_reqwest(&e))? {
        if out.len() + chunk.len() > max_bytes {
            return Err(ReachError::new(
                ErrorCode::UpstreamBroken,
                format!("响应体超过 {} 字节上限", max_bytes),
            ));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// GET 固定白名单主机并返回原始字节（逐跳重定向校验，限制体积）。
pub async fn fetch_bytes(
    url: &str,
    timeout: Duration,
    headers: &[(&str, &str)],
    allowed_hosts: &[&str],
    max_bytes: usize,
) -> Result<Vec<u8>, ReachError> {
    let mut current = reqwest::Url::parse(url)
        .map_err(|e| ReachError::new(ErrorCode::BadInput, format!("URL 无效：{e}")))?;
    let mut visited: Vec<String> = Vec::new();

    for _ in 0..=MAX_REDIRECTS {
        current = validate_with_dns(current, allowed_hosts).await?;
        let normalized = current.to_string();
        if visited.iter().any(|v| v == &normalized) {
            return Err(ReachError::new(
                ErrorCode::UpstreamBroken,
                "目标地址在重定向中循环",
            ));
        }
        visited.push(normalized.clone());

        let req = apply_headers(
            http_client::shared_guarded()
                .get(current.clone())
                .timeout(timeout),
            headers,
        );
        let resp = req.send().await.map_err(|e| classify_reqwest(&e))?;
        let status = resp.status();
        if status.is_redirection() {
            let location = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|v| !v.is_empty());
            let Some(location) = location else {
                return Err(ReachError::new(
                    ErrorCode::UpstreamBroken,
                    "重定向响应缺少 Location",
                ));
            };
            let next = current
                .join(location)
                .map_err(|e| ReachError::new(ErrorCode::UpstreamBroken, format!("重定向地址无效：{e}")))?;
            current = validate_target(next, allowed_hosts)?;
            continue;
        }
        if !status.is_success() {
            return Err(map_status(status, resp.headers()));
        }
        return read_limited(resp, max_bytes).await;
    }
    Err(ReachError::new(
        ErrorCode::UpstreamBroken,
        format!("重定向次数过多（超过 {} 次）", MAX_REDIRECTS),
    ))
}

/// GET 固定白名单主机并解析 JSON。
pub async fn fetch_json(
    url: &str,
    timeout: Duration,
    headers: &[(&str, &str)],
    allowed_hosts: &[&str],
    max_bytes: usize,
) -> Result<Value, ReachError> {
    let bytes = fetch_bytes(url, timeout, headers, allowed_hosts, max_bytes).await?;
    serde_json::from_slice::<Value>(&bytes).map_err(|e| {
        ReachError::new(
            ErrorCode::UpstreamBroken,
            format!("响应不是合法 JSON：{e}"),
        )
    })
}

/// 解析重定向后的最终 URL（b23.tv 短链等）。
pub async fn resolve_url(
    url: &str,
    timeout: Duration,
    allowed_hosts: &[&str],
) -> Result<String, ReachError> {
    let mut current = reqwest::Url::parse(url)
        .map_err(|e| ReachError::new(ErrorCode::BadInput, format!("URL 无效：{e}")))?;
    for _ in 0..=MAX_REDIRECTS {
        current = validate_with_dns(current, allowed_hosts).await?;
        let req = http_client::shared_guarded()
            .request(reqwest::Method::HEAD, current.clone())
            .header(reqwest::header::USER_AGENT, BROWSER_UA)
            .timeout(timeout);
        let resp = req.send().await.map_err(|e| classify_reqwest(&e))?;
        if resp.status().is_redirection() {
            let location = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|v| !v.is_empty());
            let Some(location) = location else {
                return Ok(current.to_string());
            };
            let next = current
                .join(location)
                .map_err(|e| ReachError::new(ErrorCode::UpstreamBroken, format!("重定向地址无效：{e}")))?;
            current = validate_target(next, allowed_hosts)?;
            continue;
        }
        return Ok(current.to_string());
    }
    Err(ReachError::new(
        ErrorCode::UpstreamBroken,
        "重定向次数过多",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_allowlist_matches_subdomain_and_rejects_lookalike() {
        let allowed = ["youtube.com", "api.github.com"];
        assert!(host_matches_url("https://www.youtube.com/watch?v=x", &allowed));
        assert!(host_matches_url("https://youtube.com/", &allowed));
        assert!(host_matches_url("https://api.github.com/repos/a/b", &allowed));
        assert!(!host_matches_url("https://evil-youtube.com/", &allowed));
        assert!(!host_matches_url("https://youtube.com.evil.com/", &allowed));
        assert!(!host_matches_url("not a url", &allowed));
    }

    #[test]
    fn maps_status_codes_and_rate_limit_headers() {
        let empty = HeaderMap::new();
        assert_eq!(map_status(StatusCode::NOT_FOUND, &empty).code, ErrorCode::NotFound);
        assert_eq!(
            map_status(StatusCode::TOO_MANY_REQUESTS, &empty).code,
            ErrorCode::RateLimited
        );
        assert_eq!(
            map_status(StatusCode::FORBIDDEN, &empty).code,
            ErrorCode::UpstreamBroken
        );
        let mut headers = HeaderMap::new();
        headers.insert("x-ratelimit-remaining", HeaderValue::from_static("0"));
        assert_eq!(
            map_status(StatusCode::FORBIDDEN, &headers).code,
            ErrorCode::RateLimited
        );
        assert_eq!(
            map_status(StatusCode::BAD_GATEWAY, &empty).code,
            ErrorCode::UpstreamBroken
        );
    }
}
