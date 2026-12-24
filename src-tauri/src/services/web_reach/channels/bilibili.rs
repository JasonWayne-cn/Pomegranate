//! B 站：公开 API（热门 / 视频信息 / WBI 签名搜索），无需 bili-cli。
//!
//! 字幕动作需要登录（SESSDATA），首期零依赖版本不提供。

use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use md5::{Digest, Md5};
use regex::Regex;
use serde_json::{json, Map, Value};
use tokio::sync::Mutex as AsyncMutex;

use super::super::http::{self, host_matches_url, BROWSER_UA};
use super::super::model::{
    arg_str, arg_usize, p_opt_int, p_str, ActionSpec, ChannelSpec, ErrorCode, ReachError, ReachItem,
};
use super::super::util::{field_str, strip_html, unix_to_iso};

const API_HOSTS: [&str; 1] = ["api.bilibili.com"];
const ALL_HOSTS: [&str; 5] = [
    "api.bilibili.com",
    "www.bilibili.com",
    "bilibili.com",
    "m.bilibili.com",
    "b23.tv",
];
const MAX_BYTES: usize = 2 * 1024 * 1024;
const SESSION_TTL: Duration = Duration::from_secs(30 * 60);
const BV_RE_PATTERN: &str = r"BV[0-9A-Za-z]{10}";

/// WBI 混淆表（公开算法常量）。
const MIXIN_KEY_ENC_TAB: [usize; 64] = [
    46, 47, 18, 2, 53, 8, 23, 32, 5, 50, 10, 31, 58, 3, 45, 35, 27, 43, 5, 49, 33, 9, 42, 19, 29,
    28, 14, 39, 12, 38, 41, 13, 37, 48, 7, 16, 24, 55, 40, 61, 26, 17, 0, 1, 60, 51, 30, 4, 22,
    25, 54, 21, 56, 59, 6, 63, 57, 62, 11, 36, 20, 34, 44, 52,
];

pub fn spec() -> ChannelSpec {
    ChannelSpec {
        name: "bilibili",
        description: "B 站视频搜索、视频信息与热门（公开 API）",
        level: "default",
        note: "无需安装 bili-cli；搜索使用公开 WBI 签名接口，可能触发平台风控。字幕需要登录，首期不提供。",
        actions: vec![
            ActionSpec {
                name: "search",
                help: "搜索 B 站视频",
                params: vec![
                    p_str("query", "搜索关键词"),
                    p_opt_int("limit", "最多返回几条，默认 5", 5),
                ],
                backends: vec!["bilibili-api", "public-web"],
                live_test: Some(json!({"query": "Python", "limit": 2})),
            },
            ActionSpec {
                name: "read",
                help: "读取视频标题、UP 主、简介与数据",
                params: vec![p_str("target", "BV 号或视频链接")],
                backends: vec!["bilibili-api", "public-web"],
                live_test: Some(json!({"target": "BV1GJ411x7h7"})),
            },
            ActionSpec {
                name: "hot",
                help: "热门视频",
                params: vec![p_opt_int("limit", "最多返回几条，默认 10", 10)],
                backends: vec!["bilibili-api"],
                live_test: Some(json!({"limit": 2})),
            },
        ],
    }
}

fn bv_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(BV_RE_PATTERN).expect("valid bv regex"))
}

/// 从 BV 号 / 视频链接得到规范视频页 URL（同步；短链由调用方直接走网页抓取）。
pub(crate) fn video_url(target: &str) -> Result<String, ReachError> {
    let t = target.trim();
    let is_url = t.starts_with("http://") || t.starts_with("https://");
    if is_url {
        if !host_matches_url(t, &ALL_HOSTS) {
            return Err(ReachError::bad_input(
                "target 必须是 BV 号或 bilibili.com / b23.tv 视频链接",
            ));
        }
        if let Some(m) = bv_regex().find(t) {
            return Ok(format!("https://www.bilibili.com/video/{}", m.as_str()));
        }
        return Ok(t.to_string());
    }
    if let Some(m) = bv_regex().find(t) {
        return Ok(format!("https://www.bilibili.com/video/{}", m.as_str()));
    }
    Err(ReachError::bad_input(
        "target 必须是 BV 号或 bilibili.com / b23.tv 视频链接",
    ))
}

async fn resolve_bvid(target: &str, timeout: Duration) -> Result<String, ReachError> {
    let t = target.trim();
    let is_url = t.starts_with("http://") || t.starts_with("https://");
    if is_url {
        if !host_matches_url(t, &ALL_HOSTS) {
            return Err(ReachError::bad_input(
                "target 必须是 BV 号或 bilibili.com / b23.tv 视频链接",
            ));
        }
        let final_url = if host_matches_url(t, &["b23.tv"]) {
            http::resolve_url(t, timeout, &ALL_HOSTS).await?
        } else {
            t.to_string()
        };
        if let Some(m) = bv_regex().find(&final_url) {
            return Ok(m.as_str().to_string());
        }
        return Err(ReachError::bad_input(
            "target 必须是 BV 号或 bilibili.com / b23.tv 视频链接",
        ));
    }
    if let Some(m) = bv_regex().find(t) {
        return Ok(m.as_str().to_string());
    }
    Err(ReachError::bad_input(
        "target 必须是 BV 号或 bilibili.com / b23.tv 视频链接",
    ))
}

fn classify_api_error(code: i64, message: &str) -> ReachError {
    let text = format!("Bilibili API 错误 {code}: {}", message.trim());
    match code {
        -404 => ReachError::new(ErrorCode::NotFound, text),
        -412 | -352 => ReachError::new(ErrorCode::PlatformBlocked, text)
            .with_hint("B 站触发风控/验证，请停止本次请求，稍后再试或改用公开网页搜索。"),
        -509 | -799 => ReachError::new(ErrorCode::RateLimited, text),
        -101 => ReachError::new(ErrorCode::NeedLogin, text),
        _ => ReachError::new(ErrorCode::UpstreamBroken, text),
    }
}

fn check_api_data(value: Value) -> Result<Value, ReachError> {
    let code = value.get("code").and_then(Value::as_i64).unwrap_or(0);
    if code != 0 {
        let message = value
            .get("message")
            .or_else(|| value.get("msg"))
            .and_then(Value::as_str)
            .unwrap_or("");
        return Err(classify_api_error(code, message));
    }
    Ok(value.get("data").cloned().unwrap_or(Value::Null))
}

#[derive(Clone)]
struct BiliSession {
    img_key: String,
    sub_key: String,
    buvid_cookie: String,
    fetched_at: Instant,
}

fn session_cell() -> &'static AsyncMutex<Option<BiliSession>> {
    static CELL: OnceLock<AsyncMutex<Option<BiliSession>>> = OnceLock::new();
    CELL.get_or_init(|| AsyncMutex::new(None))
}

fn key_from_url(url: &str) -> Result<String, ReachError> {
    let stem = url
        .rsplit('/')
        .next()
        .unwrap_or("")
        .split('.')
        .next()
        .unwrap_or("");
    if stem.chars().count() < 32 {
        return Err(ReachError::new(
            ErrorCode::UpstreamBroken,
            "B 站 WBI 密钥格式异常",
        ));
    }
    Ok(stem.chars().take(32).collect())
}

async fn fetch_session(timeout: Duration) -> Result<BiliSession, ReachError> {
    let each = (timeout / 2).max(Duration::from_millis(500));
    let headers = [
        ("User-Agent", BROWSER_UA),
        ("Referer", "https://www.bilibili.com/"),
        ("Accept", "application/json"),
    ];
    let nav = http::fetch_json(
        "https://api.bilibili.com/x/web-interface/nav",
        each,
        &headers,
        &API_HOSTS,
        512 * 1024,
    )
    .await?;
    let img_url = nav
        .pointer("/data/wbi_img/img_url")
        .and_then(Value::as_str)
        .unwrap_or("");
    let sub_url = nav
        .pointer("/data/wbi_img/sub_url")
        .and_then(Value::as_str)
        .unwrap_or("");
    let img_key = key_from_url(img_url)?;
    let sub_key = key_from_url(sub_url)?;

    let mut buvid_cookie = String::new();
    if let Ok(spi) = http::fetch_json(
        "https://api.bilibili.com/x/frontend/finger/spi",
        each,
        &headers,
        &API_HOSTS,
        256 * 1024,
    )
    .await
    {
        let b3 = spi.pointer("/data/b_3").and_then(Value::as_str).unwrap_or("");
        let b4 = spi.pointer("/data/b_4").and_then(Value::as_str).unwrap_or("");
        if !b3.is_empty() {
            buvid_cookie = format!("buvid3={b3}");
            if !b4.is_empty() {
                buvid_cookie.push_str(&format!("; buvid4={b4}"));
            }
        }
    }

    Ok(BiliSession {
        img_key,
        sub_key,
        buvid_cookie,
        fetched_at: Instant::now(),
    })
}

async fn get_session(timeout: Duration) -> Result<BiliSession, ReachError> {
    let cell = session_cell();
    let mut guard = cell.lock().await;
    if let Some(existing) = guard.as_ref() {
        if existing.fetched_at.elapsed() < SESSION_TTL {
            return Ok(existing.clone());
        }
    }
    let fresh = fetch_session(timeout).await?;
    *guard = Some(fresh.clone());
    Ok(fresh)
}

fn mixin_key(raw_key: &str) -> String {
    let chars: Vec<char> = raw_key.chars().collect();
    MIXIN_KEY_ENC_TAB
        .iter()
        .filter_map(|&idx| chars.get(idx).copied())
        .take(32)
        .collect()
}

fn clean_value(value: &str) -> String {
    value
        .chars()
        .filter(|c| !matches!(c, '!' | '\'' | '(' | ')' | '*'))
        .collect()
}

/// 生成 WBI 签名后的 query string（包含 w_rid）。
pub(crate) fn sign_query(
    params: &[(&str, String)],
    img_key: &str,
    sub_key: &str,
    wts: u64,
) -> String {
    let raw_key = format!("{img_key}{sub_key}");
    let key = mixin_key(&raw_key);
    let mut all: Vec<(String, String)> = params
        .iter()
        .map(|(k, v)| (k.to_string(), clean_value(v)))
        .collect();
    all.push(("wts".to_string(), wts.to_string()));
    all.sort_by(|a, b| a.0.cmp(&b.0));
    let query = all
        .iter()
        .map(|(k, v)| format!("{}={}", urlencoding::encode(k), urlencoding::encode(v)))
        .collect::<Vec<_>>()
        .join("&");
    let mut hasher = Md5::new();
    hasher.update(query.as_bytes());
    hasher.update(key.as_bytes());
    let w_rid = format!("{:x}", hasher.finalize());
    format!("{query}&w_rid={w_rid}")
}

async fn api_get_json(
    url: &str,
    timeout: Duration,
    cookie: Option<&str>,
) -> Result<Value, ReachError> {
    let mut headers: Vec<(&str, &str)> = vec![
        ("User-Agent", BROWSER_UA),
        ("Referer", "https://www.bilibili.com/"),
        ("Accept", "application/json"),
    ];
    if let Some(cookie) = cookie {
        if !cookie.is_empty() {
            headers.push(("Cookie", cookie));
        }
    }
    http::fetch_json(url, timeout, &headers, &API_HOSTS, MAX_BYTES).await
}

fn api_video_item(v: &Value, text_override: Option<String>) -> ReachItem {
    let bvid = field_str(v, "bvid");
    let url = bvid
        .as_ref()
        .map(|id| format!("https://www.bilibili.com/video/{id}"))
        .or_else(|| field_str(v, "url"));
    let author = v
        .get("owner")
        .and_then(|o| o.get("name"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| field_str(v, "author"));
    let raw = json!({
        "bvid": bvid,
        "aid": v.get("aid").cloned().unwrap_or(Value::Null),
        "duration": v.get("duration").cloned().unwrap_or(Value::Null),
        "stat": v.get("stat").cloned().unwrap_or(Value::Null),
        "tname": v.get("tname").cloned().unwrap_or(Value::Null),
    });
    ReachItem::new()
        .opt_title(field_str(v, "title").map(|t| strip_html(&t)))
        .opt_url(url)
        .opt_author(author)
        .opt_published_at(unix_to_iso(v.get("pubdate").and_then(Value::as_i64)))
        .opt_text(text_override.or_else(|| {
            field_str(v, "desc").or_else(|| field_str(v, "description"))
        }))
        .raw(raw)
}

fn search_video_item(v: &Value) -> ReachItem {
    let text = field_str(v, "description")
        .or_else(|| field_str(v, "desc"))
        .map(|s| strip_html(&s));
    api_video_item(v, text)
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub async fn run(
    action: &str,
    args: &Map<String, Value>,
    timeout: Duration,
) -> Result<Vec<ReachItem>, ReachError> {
    match action {
        "search" => {
            let query = arg_str(args, "query")?;
            let limit = arg_usize(args, "limit", 5).clamp(1, 20);
            let session = get_session(timeout).await?;
            let params = vec![
                ("search_type", "video".to_string()),
                ("keyword", query),
                ("page", "1".to_string()),
                ("page_size", limit.to_string()),
            ];
            let signed = sign_query(&params, &session.img_key, &session.sub_key, now_unix());
            let url = format!("https://api.bilibili.com/x/web-interface/search/type?{signed}");
            let data = api_get_json(&url, timeout, Some(&session.buvid_cookie)).await?;
            let payload = check_api_data(data)?;
            let list = payload
                .get("result")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            Ok(list
                .iter()
                .filter(|item| {
                    item.get("bvid").and_then(Value::as_str).is_some()
                        || item.get("type").and_then(Value::as_str) == Some("video")
                })
                .take(limit)
                .map(search_video_item)
                .collect())
        }
        "read" => {
            let target = arg_str(args, "target")?;
            let bvid = resolve_bvid(&target, timeout).await?;
            let url = format!("https://api.bilibili.com/x/web-interface/view?bvid={bvid}");
            let data = api_get_json(&url, timeout, None).await?;
            let payload = check_api_data(data)?;
            Ok(vec![api_video_item(&payload, None)])
        }
        "hot" => {
            let limit = arg_usize(args, "limit", 10).clamp(1, 50);
            let url = format!(
                "https://api.bilibili.com/x/web-interface/popular?ps={limit}&pn=1"
            );
            let data = api_get_json(&url, timeout, None).await?;
            let payload = check_api_data(data)?;
            let list = payload
                .get("list")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            Ok(list.iter().take(limit).map(|v| api_video_item(v, None)).collect())
        }
        other => Err(ReachError::new(
            ErrorCode::BadInput,
            format!("bilibili 不支持动作：{other}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wbi_mixin_key_follows_reorder_table() {
        let raw = "abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ_-";
        let chars: Vec<char> = raw.chars().collect();
        let key = mixin_key(raw);
        assert_eq!(key.chars().count(), 32);
        for (pos, idx) in MIXIN_KEY_ENC_TAB.iter().take(32).enumerate() {
            assert_eq!(key.chars().nth(pos), chars.get(*idx).copied());
        }
    }

    #[test]
    fn wbi_sign_sorts_params_filters_chars_and_adds_rid() {
        let img = "7cd084941338484aae1ad9425b84077c";
        let sub = "4932caff0ff746eab6f01bf08b70ac45";
        let signed = sign_query(
            &[
                ("keyword", "Python 教程!*".to_string()),
                ("search_type", "video".to_string()),
                ("page", "1".to_string()),
            ],
            img,
            sub,
            1700000000,
        );
        assert!(signed.contains("keyword=Python%20%E6%95%99%E7%A8%8B&"));
        assert!(!signed.contains("!*"));
        assert!(signed.contains("page=1"));
        assert!(signed.contains("search_type=video"));
        assert!(signed.contains("wts=1700000000"));
        let rid = signed.split("&w_rid=").nth(1).unwrap();
        assert_eq!(rid.len(), 32);
        assert!(rid.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn maps_bv_targets() {
        assert_eq!(
            video_url("BV1GJ411x7h7").unwrap(),
            "https://www.bilibili.com/video/BV1GJ411x7h7"
        );
        assert_eq!(
            video_url("https://www.bilibili.com/video/BV1GJ411x7h7?p=1").unwrap(),
            "https://www.bilibili.com/video/BV1GJ411x7h7"
        );
        assert!(video_url("https://evil.com/BV1GJ411x7h7").is_err());
    }

    #[test]
    fn classifies_api_business_codes() {
        assert_eq!(
            classify_api_error(-412, "risk").code,
            ErrorCode::PlatformBlocked
        );
        assert_eq!(
            classify_api_error(-799, "frequent").code,
            ErrorCode::RateLimited
        );
        assert_eq!(classify_api_error(-404, "x").code, ErrorCode::NotFound);
        assert_eq!(
            classify_api_error(-1, "x").code,
            ErrorCode::UpstreamBroken
        );
    }

    #[test]
    fn strips_search_title_markup() {
        let v = json!({
            "bvid": "BV1GJ411x7h7",
            "title": "<em class=\"keyword\">Python</em> 入门",
            "author": "UP",
            "description": "简介 <em>x</em>",
            "pubdate": 1700000000
        });
        let item = search_video_item(&v);
        assert_eq!(item.title.as_deref(), Some("Python 入门"));
        assert_eq!(item.text.as_deref(), Some("简介 x"));
        assert_eq!(item.url.as_deref(), Some("https://www.bilibili.com/video/BV1GJ411x7h7"));
    }
}
