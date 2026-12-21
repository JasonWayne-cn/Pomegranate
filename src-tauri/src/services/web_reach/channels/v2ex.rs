//! V2EX：公开 JSON API（热门 / 节点 / 主题与回复 / 用户）。

use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{json, Map, Value};

use super::super::http::{self, APP_UA};
use super::super::model::{
    arg_str, arg_usize, p_opt_int, p_str, ActionSpec, ChannelSpec, ErrorCode, ReachError, ReachItem,
};
use super::super::util::{field_str, unix_to_iso};

const HOSTS: [&str; 1] = ["www.v2ex.com"];
const BASE: &str = "https://www.v2ex.com";
const MAX_BYTES: usize = 1024 * 1024;

pub fn spec() -> ChannelSpec {
    ChannelSpec {
        name: "v2ex",
        description: "V2EX 节点、主题与回复（公开 API）",
        level: "default",
        note: "纯公开 JSON API，无需登录或 Key。",
        actions: vec![
            ActionSpec {
                name: "hot",
                help: "今日热门主题",
                params: vec![p_opt_int("limit", "最多返回几条，默认 10", 10)],
                backends: vec!["v2ex-api"],
                live_test: Some(json!({"limit": 3})),
            },
            ActionSpec {
                name: "node",
                help: "某个节点的最新主题",
                params: vec![
                    p_str("node_name", "节点名，例如 python / programmer / jobs"),
                    p_opt_int("limit", "最多返回几条，默认 10", 10),
                ],
                backends: vec!["v2ex-api"],
                live_test: Some(json!({"node_name": "python", "limit": 3})),
            },
            ActionSpec {
                name: "read",
                help: "读取主题与回复",
                params: vec![p_str("target", "主题链接或数字 ID")],
                backends: vec!["v2ex-api"],
                live_test: Some(json!({"target": "https://www.v2ex.com/t/1000"})),
            },
            ActionSpec {
                name: "user",
                help: "读取成员资料",
                params: vec![p_str("username", "V2EX 用户名")],
                backends: vec!["v2ex-api"],
                live_test: Some(json!({"username": "Livid"})),
            },
        ],
    }
}

async fn get_json(url: &str, timeout: Duration) -> Result<Value, ReachError> {
    http::fetch_json(
        url,
        timeout,
        &[("User-Agent", APP_UA), ("Accept", "application/json")],
        &HOSTS,
        MAX_BYTES,
    )
    .await
}

fn topic_item(topic: &Value, text: Option<String>, raw: Option<Value>) -> ReachItem {
    let author = topic
        .get("member")
        .and_then(|m| m.get("username"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let published_at = unix_to_iso(topic.get("created").and_then(Value::as_i64));
    ReachItem::new()
        .opt_title(field_str(topic, "title"))
        .opt_url(field_str(topic, "url"))
        .opt_author(author)
        .opt_published_at(published_at)
        .opt_text(text.or_else(|| field_str(topic, "content")))
        .opt_raw(Some(raw.unwrap_or_else(|| topic.clone())))
}

pub(crate) fn parse_topic_id(target: &str) -> Result<i64, ReachError> {
    static TOPIC_RE: OnceLock<Regex> = OnceLock::new();
    let t = target.trim();
    if t.chars().all(|c| c.is_ascii_digit()) && !t.is_empty() {
        return t
            .parse::<i64>()
            .map_err(|_| ReachError::bad_input("主题 ID 无效"));
    }
    let re = TOPIC_RE.get_or_init(|| {
        Regex::new(r"^(?:https?://)?(?:www\.)?v2ex\.com/t/(\d+)").expect("valid v2ex regex")
    });
    re.captures(t)
        .and_then(|caps| caps.get(1))
        .and_then(|m| m.as_str().parse::<i64>().ok())
        .ok_or_else(|| {
            ReachError::bad_input("target 必须是 V2EX 主题链接（https://www.v2ex.com/t/<id>）或数字 ID")
        })
}

pub async fn run(
    action: &str,
    args: &Map<String, Value>,
    timeout: Duration,
) -> Result<Vec<ReachItem>, ReachError> {
    match action {
        "hot" => {
            let limit = arg_usize(args, "limit", 10).clamp(1, 50);
            let data = get_json(&format!("{BASE}/api/topics/hot.json"), timeout).await?;
            let list = data
                .as_array()
                .ok_or_else(|| ReachError::new(ErrorCode::UpstreamBroken, "V2EX 热门接口返回格式异常"))?;
            Ok(list.iter().take(limit).map(|t| topic_item(t, None, None)).collect())
        }
        "node" => {
            let node_name = arg_str(args, "node_name")?;
            let limit = arg_usize(args, "limit", 10).clamp(1, 50);
            let url = format!(
                "{BASE}/api/topics/show.json?node_name={}&page=1",
                urlencoding::encode(&node_name)
            );
            let data = get_json(&url, timeout).await?;
            let list = data.as_array().ok_or_else(|| {
                ReachError::new(ErrorCode::NotFound, format!("V2EX 节点不存在：{node_name}"))
            })?;
            Ok(list.iter().take(limit).map(|t| topic_item(t, None, None)).collect())
        }
        "read" => {
            let target = arg_str(args, "target")?;
            let topic_id = parse_topic_id(&target)?;
            let topic_data = get_json(
                &format!("{BASE}/api/topics/show.json?id={topic_id}"),
                timeout,
            )
            .await?;
            let topic = match &topic_data {
                Value::Array(list) if !list.is_empty() => list[0].clone(),
                Value::Object(_) => topic_data.clone(),
                _ => {
                    return Err(ReachError::new(
                        ErrorCode::NotFound,
                        format!("V2EX 主题不存在：{topic_id}"),
                    ))
                }
            };
            if topic.get("id").and_then(Value::as_i64).is_none() {
                return Err(ReachError::new(
                    ErrorCode::NotFound,
                    format!("V2EX 主题不存在：{topic_id}"),
                ));
            }
            let replies_data = get_json(
                &format!("{BASE}/api/replies/show.json?topic_id={topic_id}&page=1"),
                timeout,
            )
            .await
            .unwrap_or_else(|_| json!([]));
            let replies = replies_data.as_array().cloned().unwrap_or_default();
            let mut lines = vec![field_str(&topic, "content").unwrap_or_default()];
            for reply in &replies {
                let who = reply
                    .get("member")
                    .and_then(|m| m.get("username"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let content = reply.get("content").and_then(Value::as_str).unwrap_or("");
                lines.push(format!("\n@{who}: {content}"));
            }
            let raw = json!({"topic": topic, "replies": replies});
            Ok(vec![topic_item(
                &topic,
                Some(lines.join("\n").trim().to_string()),
                Some(raw),
            )])
        }
        "user" => {
            let username = arg_str(args, "username")?;
            let url = format!(
                "{BASE}/api/members/show.json?username={}",
                urlencoding::encode(&username)
            );
            let data = get_json(&url, timeout).await?;
            if data.get("id").is_none() {
                return Err(ReachError::new(
                    ErrorCode::NotFound,
                    format!("V2EX 用户不存在：{username}"),
                ));
            }
            Ok(vec![ReachItem::new()
                .opt_title(field_str(&data, "username"))
                .opt_url(field_str(&data, "url"))
                .opt_author(field_str(&data, "username"))
                .opt_published_at(unix_to_iso(data.get("created").and_then(Value::as_i64)))
                .opt_text(field_str(&data, "bio"))
                .opt_raw(Some(data))])
        }
        other => Err(ReachError::new(
            ErrorCode::BadInput,
            format!("v2ex 不支持动作：{other}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_topic_ids_and_links() {
        assert_eq!(parse_topic_id("123").unwrap(), 123);
        assert_eq!(
            parse_topic_id("https://www.v2ex.com/t/123456#reply3").unwrap(),
            123456
        );
        assert_eq!(parse_topic_id("v2ex.com/t/42").unwrap(), 42);
        assert!(parse_topic_id("https://evil.com/t/42").is_err());
        assert!(parse_topic_id("abc").is_err());
    }
}
