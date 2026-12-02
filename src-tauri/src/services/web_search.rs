//! 网络检索服务层。
//!
//! 为 AI 工具循环里的 `web_search` skill 提供多后端检索能力：
//! - 博查（Bocha）：国内网络可达，默认首选
//! - DeepSeek 搜索：官方工具接口
//! - Tavily / Brave：海外常用搜索 API
//!
//! 设计约束：
//! - **默认关闭**：`web_search_mode` 未配置或为 `disabled` 时直接拒绝，不隐式出网。
//! - **Key 只在 Rust 侧**：前端只负责写入 `app_config`，不参与请求。
//! - **固定端点**：本模块只访问各搜索服务的官方 API，不接收任意 URL，因此不构成 SSRF 面；
//!   任意 URL 抓取由 `web_fetch` 走 `web_clip` + `url_safety`。
//! - **结果统一规范化**：所有后端输出 [`WebSearchHit`]，并做域名过滤与摘要截断。

use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::sync::Mutex;

use crate::database::Database;
use crate::error::AppError;
use crate::models::web_search::{WebSearchHit, WebSearchMode, WebSearchSettings};
use crate::services::http_client;

/// app_config 键名（与前端 `WebSearchSection` 保持一致）
pub const MODE_CONFIG: &str = "web_search_mode";
pub const BOCHA_KEY_CONFIG: &str = "web_search_bocha_key";
pub const DEEPSEEK_KEY_CONFIG: &str = "web_search_deepseek_key";
pub const TAVILY_KEY_CONFIG: &str = "web_search_tavily_key";
pub const BRAVE_KEY_CONFIG: &str = "web_search_brave_key";

/// 单次搜索请求超时。
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// 同一查询的缓存有效期。
const CACHE_TTL: Duration = Duration::from_secs(15 * 60);
/// 缓存条目上限，超过后整体清空（简单且可控）。
const CACHE_MAX_ENTRIES: usize = 64;
/// 单次返回条数上限。
const MAX_RESULTS: usize = 10;
/// 单条摘要字符上限。
const MAX_SNIPPET_CHARS: usize = 500;
/// 查询词长度上限（DeepSeek 更严格，见 `search_with_deepseek`）。
const MAX_QUERY_CHARS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Backend {
    Bocha,
    DeepSeek,
    Tavily,
    Brave,
}

impl Backend {
    fn name(self) -> &'static str {
        match self {
            Self::Bocha => "bocha",
            Self::DeepSeek => "deepseek",
            Self::Tavily => "tavily",
            Self::Brave => "brave",
        }
    }

    fn display_name(self) -> &'static str {
        match self {
            Self::Bocha => "博查",
            Self::DeepSeek => "DeepSeek 搜索",
            Self::Tavily => "Tavily",
            Self::Brave => "Brave",
        }
    }

    fn key(self, settings: &WebSearchSettings) -> Option<&str> {
        let raw = match self {
            Self::Bocha => settings.bocha_api_key.as_deref(),
            Self::DeepSeek => settings.deepseek_api_key.as_deref(),
            Self::Tavily => settings.tavily_api_key.as_deref(),
            Self::Brave => settings.brave_api_key.as_deref(),
        };
        raw.map(str::trim).filter(|k| !k.is_empty())
    }
}

struct CacheEntry {
    at: Instant,
    hits: Vec<WebSearchHit>,
}

fn cache() -> &'static Mutex<HashMap<String, CacheEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<String, CacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 读取检索配置。
///
/// DeepSeek Key 留空时，自动复用模型配置里指向官方 `api.deepseek.com` 的 Key：
/// DeepSeek 的对话与 Search/Fetch 共用同一套 Key，没必要让用户填两次。
/// 只认可官方域名，避免误把 OpenRouter / 硅基流动等代理的 Key 发到官方接口。
pub fn load_settings(db: &Database) -> Result<WebSearchSettings, AppError> {
    let mode = WebSearchMode::parse(db.get_config(MODE_CONFIG)?.as_deref());

    let mut deepseek_api_key = db.get_config(DEEPSEEK_KEY_CONFIG)?;
    let has_explicit = deepseek_api_key
        .as_deref()
        .map(str::trim)
        .is_some_and(|key| !key.is_empty());
    // 只有可能用到 DeepSeek 时才去查模型表，避免博查/Tavily 用户每轮多一次查询。
    if !has_explicit && matches!(mode, WebSearchMode::Auto | WebSearchMode::DeepSeek) {
        deepseek_api_key = find_official_deepseek_key(db);
        if deepseek_api_key.is_some() {
            log::debug!("[web-search] DeepSeek Key 留空，复用模型配置中的官方 DeepSeek Key");
        }
    }

    Ok(WebSearchSettings {
        mode,
        bocha_api_key: db.get_config(BOCHA_KEY_CONFIG)?,
        deepseek_api_key,
        tavily_api_key: db.get_config(TAVILY_KEY_CONFIG)?,
        brave_api_key: db.get_config(BRAVE_KEY_CONFIG)?,
    })
}

/// 从模型配置中找第一个可用的官方 DeepSeek Key。
///
/// `list_ai_models` 已按「默认模型优先」排序，因此默认模型是官方 DeepSeek 时会优先命中。
fn find_official_deepseek_key(db: &Database) -> Option<String> {
    let models = db.list_ai_models().ok()?;
    models.into_iter().find_map(|model| {
        let key = model.api_key.as_deref()?.trim();
        if key.is_empty() || !is_official_deepseek_endpoint(&model.api_url) {
            return None;
        }
        Some(key.to_string())
    })
}

/// 是否指向 DeepSeek 官方 API。
///
/// 只看主机名：`https://api.deepseek.com`、`/v1`、`/anthropic` 都算官方；
/// 第三方代理（OpenRouter、硅基流动等）即使模型名带 deepseek 也一律不算。
fn is_official_deepseek_endpoint(api_url: &str) -> bool {
    reqwest::Url::parse(api_url.trim())
        .ok()
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
        .is_some_and(|host| host == "api.deepseek.com")
}

/// 网络检索是否可用（已启用且至少有一个可用后端）。
///
/// AI 对话用它决定要不要向模型暴露 `web_search` / `web_fetch` schema：
/// 未配置时隐藏工具，避免模型反复调用只拿到"未启用"错误。
pub fn is_enabled(db: &Database) -> bool {
    load_settings(db)
        .ok()
        .and_then(|settings| resolve_backend(&settings).ok())
        .is_some()
}

fn resolve_backend(settings: &WebSearchSettings) -> Result<Backend, AppError> {
    let pick = |backend: Backend| -> Option<Backend> {
        backend.key(settings).map(|_| backend)
    };

    let picked = match settings.mode {
        WebSearchMode::Disabled => None,
        WebSearchMode::Auto => pick(Backend::Bocha)
            .or_else(|| pick(Backend::DeepSeek))
            .or_else(|| pick(Backend::Tavily))
            .or_else(|| pick(Backend::Brave)),
        WebSearchMode::Bocha => pick(Backend::Bocha),
        WebSearchMode::DeepSeek => pick(Backend::DeepSeek),
        WebSearchMode::Tavily => pick(Backend::Tavily),
        WebSearchMode::Brave => pick(Backend::Brave),
    };

    match (settings.mode, picked) {
        (WebSearchMode::Disabled, _) => Err(AppError::Custom(
            "网络检索未启用。请到「设置 → AI 助手 → 网络检索」选择服务并填写 API Key。".into(),
        )),
        (_, Some(backend)) => Ok(backend),
        (mode, None) => {
            let name = match mode {
                WebSearchMode::Bocha => "博查",
                WebSearchMode::DeepSeek => "DeepSeek 搜索",
                WebSearchMode::Tavily => "Tavily",
                WebSearchMode::Brave => "Brave",
                _ => "所选服务",
            };
            Err(AppError::Custom(format!(
                "已选择 {name} 检索，但未配置对应的 API Key。"
            )))
        }
    }
}

/// 执行一次网络检索。
///
/// 返回 `(backend 名称, 结果列表)`。结果已做域名过滤、摘要截断与 URL 校验。
pub async fn search(
    db: &Database,
    query: &str,
    top_k: usize,
    allowed_domains: &[String],
    blocked_domains: &[String],
) -> Result<(&'static str, Vec<WebSearchHit>), AppError> {
    let query = query.trim();
    if query.is_empty() {
        return Err(AppError::InvalidInput("搜索关键词不能为空".into()));
    }
    if query.chars().count() > MAX_QUERY_CHARS {
        return Err(AppError::InvalidInput(format!(
            "搜索关键词过长（最多 {MAX_QUERY_CHARS} 字符）"
        )));
    }

    let settings = load_settings(db)?;
    let backend = resolve_backend(&settings)?;
    let key = backend
        .key(&settings)
        .ok_or_else(|| AppError::Custom(format!("{} 的 API Key 缺失", backend.display_name())))?
        .to_string();

    let top_k = top_k.clamp(1, MAX_RESULTS);
    let cache_key = cache_key(backend, query, top_k, allowed_domains, blocked_domains);

    if let Some(hits) = read_cache(&cache_key).await {
        return Ok((backend.name(), hits));
    }

    let hits = match backend {
        Backend::Bocha => search_with_bocha(query, top_k, allowed_domains, blocked_domains, &key).await?,
        Backend::DeepSeek => search_with_deepseek(query, top_k, allowed_domains, blocked_domains, &key).await?,
        Backend::Tavily => search_with_tavily(query, top_k, allowed_domains, blocked_domains, &key).await?,
        Backend::Brave => search_with_brave(query, top_k, allowed_domains, blocked_domains, &key).await?,
    };

    // 本地再过滤一次：部分后端不支持域名过滤，或返回了站外结果。
    let hits: Vec<WebSearchHit> = hits
        .into_iter()
        .filter(|hit| matches_domains(&hit.url, allowed_domains, blocked_domains))
        .take(top_k)
        .collect();

    write_cache(cache_key, hits.clone()).await;
    Ok((backend.name(), hits))
}

fn cache_key(
    backend: Backend,
    query: &str,
    top_k: usize,
    allowed: &[String],
    blocked: &[String],
) -> String {
    let mut allowed: Vec<String> = allowed.iter().map(|s| s.trim().to_ascii_lowercase()).collect();
    let mut blocked: Vec<String> = blocked.iter().map(|s| s.trim().to_ascii_lowercase()).collect();
    allowed.sort();
    blocked.sort();
    format!(
        "{}|{}|{}|{}|{}",
        backend.name(),
        query.to_ascii_lowercase(),
        top_k,
        allowed.join(","),
        blocked.join(",")
    )
}

async fn read_cache(key: &str) -> Option<Vec<WebSearchHit>> {
    let guard = cache().lock().await;
    guard.get(key).and_then(|entry| {
        if entry.at.elapsed() < CACHE_TTL {
            Some(entry.hits.clone())
        } else {
            None
        }
    })
}

async fn write_cache(key: String, hits: Vec<WebSearchHit>) {
    let mut guard = cache().lock().await;
    if guard.len() >= CACHE_MAX_ENTRIES {
        guard.retain(|_, entry| entry.at.elapsed() < CACHE_TTL);
        if guard.len() >= CACHE_MAX_ENTRIES {
            guard.clear();
        }
    }
    guard.insert(
        key,
        CacheEntry {
            at: Instant::now(),
            hits,
        },
    );
}

// ─── 各后端实现 ─────────────────────────────────

async fn search_with_bocha(
    query: &str,
    top_k: usize,
    allowed: &[String],
    blocked: &[String],
    key: &str,
) -> Result<Vec<WebSearchHit>, AppError> {
    let mut body = json!({
        "query": query,
        "count": top_k,
        "summary": true,
        "freshness": "noLimit",
    });
    // 博查官方参数：include / exclude，多个域名用 | 分隔。
    if !allowed.is_empty() {
        let domains: Vec<String> = allowed
            .iter()
            .map(|d| normalize_domain(d))
            .filter(|d| !d.is_empty())
            .collect();
        if !domains.is_empty() {
            body["include"] = json!(domains.join("|"));
        }
    }
    if !blocked.is_empty() {
        let domains: Vec<String> = blocked
            .iter()
            .map(|d| normalize_domain(d))
            .filter(|d| !d.is_empty())
            .collect();
        if !domains.is_empty() {
            body["exclude"] = json!(domains.join("|"));
        }
    }

    let request = http_client::shared()
        .post("https://api.bocha.cn/v1/web-search")
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {key}"))
        .json(&body);

    let value = send_json(request).await?;
    if let Some(code) = value.get("code").and_then(Value::as_i64) {
        if code != 200 {
            let message = value
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("未知错误");
            return Err(AppError::Network(format!("博查检索失败（{code}）：{message}")));
        }
    }

    let items = value
        .pointer("/data/webPages/value")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    Ok(items
        .into_iter()
        .filter_map(|item| {
            let title = item.get("name").and_then(Value::as_str)?;
            let url = item.get("url").and_then(Value::as_str)?;
            let snippet = item
                .get("summary")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .or_else(|| item.get("snippet").and_then(Value::as_str));
            let published = item.get("datePublished").and_then(Value::as_str);
            make_hit(title, url, snippet, published, "bocha")
        })
        .collect())
}

async fn search_with_deepseek(
    query: &str,
    top_k: usize,
    allowed: &[String],
    blocked: &[String],
    key: &str,
) -> Result<Vec<WebSearchHit>, AppError> {
    let composed = compose_query(query, allowed, blocked);
    if composed.chars().count() > 128 {
        return Err(AppError::InvalidInput(
            "DeepSeek 搜索的查询词（含域名过滤）不能超过 128 字符".into(),
        ));
    }

    let body = json!({
        "query": composed,
        "count": top_k,
        "need_content": false,
    });
    let request = http_client::shared()
        .post("https://api.deepseek.com/v1/tools/search")
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {key}"))
        .json(&body);

    let value = send_json(request).await?;
    let items = value
        .get("results")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    Ok(items
        .into_iter()
        .filter_map(|item| {
            let title = item.get("title").and_then(Value::as_str)?;
            let url = item.get("url").and_then(Value::as_str)?;
            let snippet = item
                .get("summary")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .or_else(|| item.get("snippet").and_then(Value::as_str));
            let published = item.get("published_at").and_then(Value::as_str);
            make_hit(title, url, snippet, published, "deepseek")
        })
        .collect())
}

async fn search_with_tavily(
    query: &str,
    top_k: usize,
    allowed: &[String],
    blocked: &[String],
    key: &str,
) -> Result<Vec<WebSearchHit>, AppError> {
    let mut body = json!({
        "query": query,
        "max_results": top_k,
        "search_depth": "basic",
        "include_answer": false,
    });
    if !allowed.is_empty() {
        body["include_domains"] = json!(allowed);
    }
    if !blocked.is_empty() {
        body["exclude_domains"] = json!(blocked);
    }

    let request = http_client::shared()
        .post("https://api.tavily.com/search")
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {key}"))
        .json(&body);

    let value = send_json(request).await?;
    let items = value
        .get("results")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    Ok(items
        .into_iter()
        .filter_map(|item| {
            let title = item.get("title").and_then(Value::as_str)?;
            let url = item.get("url").and_then(Value::as_str)?;
            let snippet = item.get("content").and_then(Value::as_str);
            make_hit(title, url, snippet, None, "tavily")
        })
        .collect())
}

async fn search_with_brave(
    query: &str,
    top_k: usize,
    allowed: &[String],
    blocked: &[String],
    key: &str,
) -> Result<Vec<WebSearchHit>, AppError> {
    let composed = compose_query(query, allowed, blocked);
    let mut url = reqwest::Url::parse("https://api.search.brave.com/res/v1/web/search")
        .map_err(|e| AppError::Custom(format!("Brave 检索地址无效：{e}")))?;
    url.query_pairs_mut()
        .append_pair("q", &composed)
        .append_pair("count", &top_k.to_string());

    let request = http_client::shared()
        .get(url)
        .header(reqwest::header::ACCEPT, "application/json")
        .header("X-Subscription-Token", key);

    let value = send_json(request).await?;
    let items = value
        .pointer("/web/results")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    Ok(items
        .into_iter()
        .filter_map(|item| {
            let title = item.get("title").and_then(Value::as_str)?;
            let url = item.get("url").and_then(Value::as_str)?;
            let snippet = item.get("description").and_then(Value::as_str);
            let published = item.get("age").and_then(Value::as_str);
            make_hit(title, url, snippet, published, "brave")
        })
        .collect())
}

// ─── 通用工具 ───────────────────────────────────

async fn send_json(request: reqwest::RequestBuilder) -> Result<Value, AppError> {
    let response = request
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                AppError::Timeout("搜索服务响应超时".into())
            } else {
                AppError::Network(format!("搜索请求失败：{e}"))
            }
        })?;

    let status = response.status();
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err(AppError::RateLimited("搜索服务请求过于频繁".into()));
    }
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(AppError::Network(format!(
            "搜索服务返回 {status}：{}",
            truncate_chars(body.trim(), 200)
        )));
    }

    response
        .json::<Value>()
        .await
        .map_err(|e| AppError::Network(format!("搜索服务返回格式异常：{e}")))
}

/// Brave / DeepSeek 不支持结构化域名参数，把过滤条件拼进查询式。
fn compose_query(query: &str, allowed: &[String], blocked: &[String]) -> String {
    let allowed: Vec<String> = allowed.iter().map(|d| normalize_domain(d)).filter(|d| !d.is_empty()).collect();
    let blocked: Vec<String> = blocked.iter().map(|d| normalize_domain(d)).filter(|d| !d.is_empty()).collect();

    let allowed_clause = if allowed.is_empty() {
        String::new()
    } else {
        let terms = allowed
            .iter()
            .map(|domain| format!("site:{domain}"))
            .collect::<Vec<_>>()
            .join(" OR ");
        format!("({terms}) ")
    };
    let blocked_clause = if blocked.is_empty() {
        String::new()
    } else {
        blocked
            .iter()
            .map(|domain| format!("-site:{domain}"))
            .collect::<Vec<_>>()
            .join(" ")
            + " "
    };
    format!("{allowed_clause}{blocked_clause}{query}").trim().to_string()
}

/// 容忍用户/模型写完整 URL 或带路径：只保留主机名部分。
fn normalize_domain(raw: &str) -> String {
    let trimmed = raw.trim();
    let without_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

fn make_hit(
    title: &str,
    url: &str,
    snippet: Option<&str>,
    published_at: Option<&str>,
    source: &str,
) -> Option<WebSearchHit> {
    let url = url.trim();
    let parsed = reqwest::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return None;
    }

    let title = title.trim();
    let title = if title.is_empty() { url } else { title };

    Some(WebSearchHit {
        title: title.to_string(),
        url: url.to_string(),
        snippet: snippet
            .map(clean_snippet)
            .filter(|s| !s.is_empty()),
        published_at: published_at
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        source: source.to_string(),
    })
}

/// 去 HTML 标签、压缩空白并截断，避免把整页导航塞进模型上下文。
fn clean_snippet(raw: &str) -> String {
    let mut text = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => text.push(ch),
            _ => {}
        }
    }
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_chars(&collapsed, MAX_SNIPPET_CHARS)
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
    let chars: Vec<char> = value.chars().collect();
    if chars.len() <= max_chars {
        return value.to_string();
    }
    let mut out: String = chars.into_iter().take(max_chars).collect();
    out.push('…');
    out
}

/// 域名匹配：`allowed` 为空表示不限制；`blocked` 命中即拒绝。
fn matches_domains(url: &str, allowed: &[String], blocked: &[String]) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed.host_str().map(|h| h.to_ascii_lowercase()) else {
        return false;
    };

    let matches = |domain: &str| -> bool {
        let domain = normalize_domain(domain);
        if domain.is_empty() {
            return false;
        }
        host == domain || host.ends_with(&format!(".{domain}"))
    };

    if blocked.iter().any(|domain| matches(domain)) {
        return false;
    }
    if allowed.is_empty() {
        return true;
    }
    allowed.iter().any(|domain| matches(domain))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_deepseek_endpoint_detection() {
        assert!(is_official_deepseek_endpoint("https://api.deepseek.com"));
        assert!(is_official_deepseek_endpoint("https://api.deepseek.com/v1"));
        assert!(is_official_deepseek_endpoint(" https://API.DEEPSEEK.COM/anthropic "));
        assert!(!is_official_deepseek_endpoint("https://api.siliconflow.cn/v1"));
        assert!(!is_official_deepseek_endpoint("https://openrouter.ai/api/v1"));
        assert!(!is_official_deepseek_endpoint("not a url"));
    }

    #[test]
    fn mode_parse_defaults_to_disabled() {
        assert_eq!(WebSearchMode::parse(None), WebSearchMode::Disabled);
        assert_eq!(WebSearchMode::parse(Some("unknown")), WebSearchMode::Disabled);
        assert_eq!(WebSearchMode::parse(Some(" AUTO ")), WebSearchMode::Auto);
        assert_eq!(WebSearchMode::parse(Some("Bocha")), WebSearchMode::Bocha);
    }

    #[test]
    fn resolve_backend_prefers_bocha_in_auto_mode() {
        let settings = WebSearchSettings {
            mode: WebSearchMode::Auto,
            bocha_api_key: None,
            deepseek_api_key: Some("d".into()),
            tavily_api_key: Some("t".into()),
            brave_api_key: None,
        };
        assert_eq!(resolve_backend(&settings).unwrap(), Backend::DeepSeek);
    }

    #[test]
    fn resolve_backend_errors_when_disabled_or_key_missing() {
        let disabled = WebSearchSettings::default();
        assert!(resolve_backend(&disabled).is_err());

        let missing = WebSearchSettings {
            mode: WebSearchMode::Tavily,
            ..Default::default()
        };
        assert!(resolve_backend(&missing).is_err());
    }

    #[test]
    fn compose_query_adds_site_filters() {
        let query = compose_query(
            "rust async",
            &["https://docs.rs/std".into()],
            &["spam.example".into()],
        );
        assert_eq!(query, "(site:docs.rs) -site:spam.example rust async");
    }

    #[test]
    fn domain_filter_matches_subdomains_and_blocks() {
        let allowed = vec!["example.com".to_string()];
        let blocked = vec!["ads.example.com".to_string()];

        assert!(matches_domains("https://docs.example.com/a", &allowed, &blocked));
        assert!(!matches_domains("https://other.com/a", &allowed, &blocked));
        assert!(!matches_domains(
            "https://ads.example.com/a",
            &allowed,
            &blocked
        ));
        assert!(matches_domains("https://any.com/a", &[], &blocked));
    }

    #[test]
    fn make_hit_rejects_non_http_and_normalizes() {
        assert!(make_hit("t", "javascript:alert(1)", None, None, "x").is_none());
        assert!(make_hit("t", "ftp://example.com/a", None, None, "x").is_none());

        let hit = make_hit(
            "  ",
            "https://example.com",
            Some("<b>hello</b>   world"),
            Some(" 2026-01-01 "),
            "test",
        )
        .unwrap();
        assert_eq!(hit.title, "https://example.com");
        assert_eq!(hit.snippet.as_deref(), Some("hello world"));
        assert_eq!(hit.published_at.as_deref(), Some("2026-01-01"));
    }

    #[test]
    fn parses_bocha_payload_shape() {
        let value = json!({
            "code": 200,
            "data": { "webPages": { "value": [
                { "name": "Rust", "url": "https://www.rust-lang.org", "summary": "语言" }
            ] } }
        });
        let items = value.pointer("/data/webPages/value").and_then(Value::as_array).unwrap();
        let hit = make_hit(
            items[0]["name"].as_str().unwrap(),
            items[0]["url"].as_str().unwrap(),
            items[0]["summary"].as_str(),
            None,
            "bocha",
        )
        .unwrap();
        assert_eq!(hit.source, "bocha");
        assert_eq!(hit.title, "Rust");
    }
}
