//! YouTube：原生解析公开页面（不依赖 yt-dlp / Python / ffmpeg）。
//!
//! - `read` / `search`：解析 watch / results 页面中的 `ytInitialPlayerResponse` / `ytInitialData`，
//!   失败时由编排层回退到 public-web（需已启用网络检索）。
//! - `subtitle`：从播放器响应取字幕轨道，拉取 `timedtext` JSON3 并去重滚动重复片段。
//! - 语音转写（transcribe）首期不做。

use std::time::Duration;

use serde_json::{json, Map, Value};

use super::super::http::{self, host_matches_url, BROWSER_UA};
use super::super::model::{
    arg_str, arg_usize, p_opt_int, p_opt_str, p_str, ActionSpec, ChannelSpec, ErrorCode, ReachError,
    ReachItem,
};
use super::super::util::{extract_balanced_json, field_str, truncate_chars};

const SITE_HOSTS: [&str; 2] = ["youtube.com", "youtu.be"];
const PAGE_HOSTS: [&str; 2] = ["www.youtube.com", "youtube.com"];
const CAPTION_HOSTS: [&str; 3] = ["youtube.com", "video.google.com", "googlevideo.com"];
const MAX_HTML_BYTES: usize = 10 * 1024 * 1024;
const MAX_CAPTION_CHARS: usize = 200_000;

pub fn spec() -> ChannelSpec {
    ChannelSpec {
        name: "youtube",
        description: "YouTube 视频信息、搜索与字幕（原生网页解析）",
        level: "default",
        note: "无需安装 yt-dlp；页面改版或触发风控时可能失败，read/search 会回退到公开网页搜索/读取。语音转写首期不提供。",
        actions: vec![
            ActionSpec {
                name: "read",
                help: "读取视频标题、频道、日期与简介",
                params: vec![p_str("target", "视频链接或 11 位视频 ID")],
                backends: vec!["youtube-native", "public-web"],
                live_test: Some(json!({"target": "https://www.youtube.com/watch?v=jNQXAC9IVRw"})),
            },
            ActionSpec {
                name: "search",
                help: "搜索视频",
                params: vec![
                    p_str("query", "搜索关键词"),
                    p_opt_int("limit", "最多返回几条，默认 5", 5),
                ],
                backends: vec!["youtube-native", "public-web"],
                live_test: Some(json!({"query": "python tutorial", "limit": 2})),
            },
            ActionSpec {
                name: "subtitle",
                help: "读取视频完整字幕（人工或自动字幕）",
                params: vec![
                    p_str("target", "视频链接或 11 位视频 ID"),
                    p_opt_str("lang", "首选语言，逗号分隔", "zh-Hans,zh,en,en-orig"),
                ],
                backends: vec!["youtube-native"],
                live_test: Some(json!({"target": "https://www.youtube.com/watch?v=jNQXAC9IVRw"})),
            },
        ],
    }
}

fn is_video_id(s: &str) -> bool {
    s.len() == 11
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

pub(crate) fn video_url(target: &str) -> Result<String, ReachError> {
    let t = target.trim();
    if is_video_id(t) {
        return Ok(format!("https://www.youtube.com/watch?v={t}"));
    }
    let candidate = if t.contains("://") {
        t.to_string()
    } else {
        format!("https://{t}")
    };
    let parsed = reqwest::Url::parse(&candidate)
        .map_err(|_| ReachError::bad_input("target 必须是 YouTube 链接或 11 位视频 ID"))?;
    if !host_matches_url(parsed.as_str(), &SITE_HOSTS) {
        return Err(ReachError::bad_input(
            "target 必须是 YouTube 链接或 11 位视频 ID",
        ));
    }
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    let id = if host == "youtu.be" {
        parsed
            .path_segments()
            .and_then(|mut segs| segs.next())
            .map(str::to_string)
            .filter(|s| is_video_id(s))
    } else {
        parsed
            .query_pairs()
            .find(|(k, _)| k == "v")
            .map(|(_, v)| v.to_string())
            .filter(|s| is_video_id(s))
    };
    id.map(|id| format!("https://www.youtube.com/watch?v={id}"))
        .ok_or_else(|| ReachError::bad_input("target 必须是 YouTube 链接或 11 位视频 ID"))
}

async fn fetch_html_async(url: &str, timeout: Duration) -> Result<String, ReachError> {
    let bytes = http::fetch_bytes(
        url,
        timeout,
        &[
            ("User-Agent", BROWSER_UA),
            (
                "Accept",
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            ),
            ("Accept-Language", "zh-CN,zh;q=0.9,en;q=0.8"),
            ("Cookie", "CONSENT=YES+cb.20210328-17-p0.en+FX+678; SOCS=CAI"),
        ],
        &PAGE_HOSTS,
        MAX_HTML_BYTES,
    )
    .await?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn playability_error(player: &Value) -> Option<ReachError> {
    let status = player
        .pointer("/playabilityStatus/status")
        .and_then(Value::as_str)
        .unwrap_or("OK");
    if status.eq_ignore_ascii_case("OK") {
        return None;
    }
    let reason = player
        .pointer("/playabilityStatus/reason")
        .and_then(Value::as_str)
        .unwrap_or("");
    let low_reason = reason.to_ascii_lowercase();
    if status.contains("LOGIN_REQUIRED")
        || low_reason.contains("sign in")
        || low_reason.contains("sign in to confirm")
        || low_reason.contains("not a bot")
        || low_reason.contains("captcha")
    {
        return Some(
            ReachError::new(
                ErrorCode::PlatformBlocked,
                format!("YouTube 要求验证或登录：{reason}"),
            )
            .with_hint("YouTube 返回了验证挑战：停止本次请求，不要循环重试。"),
        );
    }
    if low_reason.contains("private")
        || low_reason.contains("unavailable")
        || low_reason.contains("removed")
        || low_reason.contains("not available")
    {
        return Some(ReachError::new(
            ErrorCode::NotFound,
            format!("视频不存在或不可用：{reason}"),
        ));
    }
    Some(ReachError::new(
        ErrorCode::UpstreamBroken,
        format!("YouTube 视频不可播放（{status}）：{reason}"),
    ))
}

fn parse_player_item(player: &Value, url: &str) -> Result<ReachItem, ReachError> {
    if let Some(err) = playability_error(player) {
        return Err(err);
    }
    let details = player
        .get("videoDetails")
        .ok_or_else(|| ReachError::new(ErrorCode::UpstreamBroken, "YouTube 页面解析失败（缺少 videoDetails）"))?;
    let micro = player
        .pointer("/microformat/playerMicroformatRenderer")
        .cloned()
        .unwrap_or(Value::Null);
    let id = field_str(details, "videoId");
    let raw = json!({
        "id": id,
        "duration": details.get("lengthSeconds").cloned().unwrap_or(Value::Null),
        "view_count": details.get("viewCount").cloned().unwrap_or(Value::Null),
        "channel_id": details.get("channelId").cloned().unwrap_or(Value::Null),
        "keywords": details.get("keywords").cloned().unwrap_or(Value::Null),
        "category": micro.get("category").cloned().unwrap_or(Value::Null),
    });
    Ok(ReachItem::new()
        .opt_title(field_str(details, "title"))
        .opt_url(Some(url.to_string()))
        .opt_author(field_str(details, "author"))
        .opt_published_at(
            field_str(&micro, "publishDate").or_else(|| field_str(&micro, "uploadDate")),
        )
        .opt_text(field_str(details, "shortDescription"))
        .raw(raw))
}

fn text_from_renderer(value: Option<&Value>) -> Option<String> {
    let value = value?;
    if let Some(simple) = value.get("simpleText").and_then(Value::as_str) {
        if !simple.is_empty() {
            return Some(simple.to_string());
        }
    }
    let runs = value.get("runs").and_then(Value::as_array)?;
    let joined: String = runs
        .iter()
        .filter_map(|r| r.get("text").and_then(Value::as_str))
        .collect();
    if joined.is_empty() {
        None
    } else {
        Some(joined)
    }
}

fn collect_video_renderers<'a>(value: &'a Value, out: &mut Vec<&'a Value>) {
    match value {
        Value::Object(map) => {
            if let Some(renderer) = map.get("videoRenderer") {
                out.push(renderer);
                return;
            }
            for child in map.values() {
                collect_video_renderers(child, out);
            }
        }
        Value::Array(list) => {
            for child in list {
                collect_video_renderers(child, out);
            }
        }
        _ => {}
    }
}

fn search_item(renderer: &Value) -> Option<ReachItem> {
    let video_id = field_str(renderer, "videoId")?;
    let title = text_from_renderer(renderer.get("title"))?;
    let channel = text_from_renderer(renderer.get("ownerText"))
        .or_else(|| text_from_renderer(renderer.get("longBylineText")))
        .or_else(|| text_from_renderer(renderer.get("shortBylineText")));
    let published = renderer
        .pointer("/publishedTimeText/simpleText")
        .and_then(Value::as_str)
        .map(str::to_string);
    let snippet = renderer
        .pointer("/detailedMetadataSnippets/0/snippetText")
        .and_then(|v| text_from_renderer(Some(v)))
        .or_else(|| text_from_renderer(renderer.get("descriptionSnippet")));
    let length = renderer
        .pointer("/lengthText/simpleText")
        .and_then(Value::as_str)
        .map(str::to_string);
    let views = renderer
        .pointer("/viewCountText/simpleText")
        .and_then(Value::as_str)
        .map(str::to_string);
    let raw = json!({
        "id": video_id,
        "duration": length,
        "view_count": views,
        "published_time": published,
        "channel": channel,
    });
    Some(
        ReachItem::new()
            .opt_title(Some(title))
            .opt_url(Some(format!("https://www.youtube.com/watch?v={video_id}")))
            .opt_author(channel)
            .opt_published_at(published)
            .opt_text(snippet.or_else(|| views.clone()))
            .raw(raw),
    )
}

/// 解析 JSON3 字幕，按事件去重连续重复片段。
fn json3_to_text(body: &Value) -> String {
    let mut lines: Vec<String> = Vec::new();
    let Some(events) = body.get("events").and_then(Value::as_array) else {
        return String::new();
    };
    for event in events {
        let Some(segs) = event.get("segs").and_then(Value::as_array) else {
            continue;
        };
        let mut line = String::new();
        for seg in segs {
            if let Some(text) = seg.get("utf8").and_then(Value::as_str) {
                line.push_str(text);
            }
        }
        let line = line.trim().replace('\n', " ");
        if line.is_empty() {
            continue;
        }
        if lines.last().map(|last| last == &line).unwrap_or(false) {
            continue;
        }
        lines.push(line);
    }
    lines.join("\n")
}

fn pick_caption_track<'a>(player: &'a Value, lang: &str) -> Option<(String, &'a Value)> {
    let tracks = player
        .pointer("/captions/playerCaptionsTracklistRenderer/captionTracks")
        .and_then(Value::as_array)?;
    let wanted: Vec<String> = lang
        .split(',')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let mut best: Option<(usize, String, &Value)> = None;
    for track in tracks {
        let code = field_str(track, "languageCode").unwrap_or_default();
        let code_low = code.to_ascii_lowercase();
        let lang_rank = wanted
            .iter()
            .position(|w| {
                *w == code_low
                    || code_low.starts_with(&format!("{w}-"))
                    || w.starts_with(&format!("{code_low}-"))
            })
            .unwrap_or(wanted.len());
        let is_auto = field_str(track, "kind").as_deref() == Some("asr");
        let rank = lang_rank * 2 + if is_auto { 1 } else { 0 };
        if best.as_ref().map(|(r, _, _)| rank < *r).unwrap_or(true) {
            best = Some((rank, code, track));
        }
    }
    best.map(|(_, code, track)| (code, track))
}

pub async fn run(
    action: &str,
    args: &Map<String, Value>,
    timeout: Duration,
) -> Result<Vec<ReachItem>, ReachError> {
    match action {
        "read" => {
            let target = arg_str(args, "target")?;
            let url = video_url(&target)?;
            let html = fetch_html_async(&url, timeout).await?;
            let player = extract_balanced_json(&html, "ytInitialPlayerResponse").ok_or_else(|| {
                ReachError::new(
                    ErrorCode::UpstreamBroken,
                    "YouTube 页面解析失败（未找到 ytInitialPlayerResponse）",
                )
            })?;
            Ok(vec![parse_player_item(&player, &url)?])
        }
        "search" => {
            let query = arg_str(args, "query")?;
            let limit = arg_usize(args, "limit", 5).clamp(1, 10);
            let url = format!(
                "https://www.youtube.com/results?search_query={}&hl=zh-CN",
                urlencoding::encode(&query)
            );
            let html = fetch_html_async(&url, timeout).await?;
            let data = extract_balanced_json(&html, "ytInitialData").ok_or_else(|| {
                ReachError::new(
                    ErrorCode::UpstreamBroken,
                    "YouTube 搜索结果解析失败（未找到 ytInitialData）",
                )
            })?;
            let mut renderers = Vec::new();
            collect_video_renderers(&data, &mut renderers);
            let items: Vec<ReachItem> = renderers
                .into_iter()
                .filter_map(search_item)
                .take(limit)
                .collect();
            if items.is_empty() {
                return Err(ReachError::new(
                    ErrorCode::UpstreamBroken,
                    "YouTube 搜索结果为空或解析失败",
                ));
            }
            Ok(items)
        }
        "subtitle" => {
            let target = arg_str(args, "target")?;
            let lang = args
                .get("lang")
                .and_then(Value::as_str)
                .unwrap_or("zh-Hans,zh,en,en-orig");
            let url = video_url(&target)?;
            let html = fetch_html_async(&url, timeout).await?;
            let player = extract_balanced_json(&html, "ytInitialPlayerResponse").ok_or_else(|| {
                ReachError::new(
                    ErrorCode::UpstreamBroken,
                    "YouTube 页面解析失败（未找到 ytInitialPlayerResponse）",
                )
            })?;
            if let Some(err) = playability_error(&player) {
                return Err(err);
            }
            let (code, track) = pick_caption_track(&player, lang).ok_or_else(|| {
                ReachError::new(ErrorCode::NotFound, "该视频没有可用字幕")
            })?;
            let base_url = field_str(track, "baseUrl").ok_or_else(|| {
                ReachError::new(ErrorCode::UpstreamBroken, "字幕轨道缺少下载地址")
            })?;
            let sep = if base_url.contains('?') { '&' } else { '?' };
            let caption_url = format!("{base_url}{sep}fmt=json3");
            let body = http::fetch_json(
                &caption_url,
                timeout,
                &[("User-Agent", BROWSER_UA), ("Accept-Language", "zh-CN,zh;q=0.9,en;q=0.8")],
                &CAPTION_HOSTS,
                10 * 1024 * 1024,
            )
            .await?;
            let text = json3_to_text(&body);
            if text.trim().is_empty() {
                return Err(ReachError::new(
                    ErrorCode::UpstreamBroken,
                    "字幕轨道内容为空",
                ));
            }
            let title = player
                .pointer("/videoDetails/title")
                .and_then(Value::as_str)
                .map(str::to_string);
            Ok(vec![ReachItem::new()
                .opt_title(title)
                .opt_url(Some(url))
                .opt_text(Some(truncate_chars(&text, MAX_CAPTION_CHARS)))
                .raw(json!({"lang": code}))])
        }
        other => Err(ReachError::new(
            ErrorCode::BadInput,
            format!("youtube 不支持动作：{other}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_youtube_urls_and_ids() {
        assert_eq!(
            video_url("jNQXAC9IVRw").unwrap(),
            "https://www.youtube.com/watch?v=jNQXAC9IVRw"
        );
        assert_eq!(
            video_url("https://youtu.be/jNQXAC9IVRw").unwrap(),
            "https://www.youtube.com/watch?v=jNQXAC9IVRw"
        );
        assert_eq!(
            video_url("https://www.youtube.com/watch?v=jNQXAC9IVRw&t=10").unwrap(),
            "https://www.youtube.com/watch?v=jNQXAC9IVRw"
        );
        assert!(video_url("https://evil.com/watch?v=jNQXAC9IVRw").is_err());
        assert!(video_url("too-short").is_err());
    }

    #[test]
    fn parses_search_page_renderers() {
        let html = r#"<script>var ytInitialData = {"contents":{"twoColumnSearchResultsRenderer":{"primaryContents":{"sectionListRenderer":{"contents":[{"itemSectionRenderer":{"contents":[{"videoRenderer":{"videoId":"jNQXAC9IVRw","title":{"runs":[{"text":"Me at the zoo"}]},"ownerText":{"runs":[{"text":"jawed"}]},"publishedTimeText":{"simpleText":"20 years ago"},"detailedMetadataSnippets":[{"snippetText":{"runs":[{"text":"The first video"}]}}],"lengthText":{"simpleText":"0:19"},"viewCountText":{"simpleText":"300M views"}}}]}}]}}}}};</script>"#;
        let data = extract_balanced_json(html, "ytInitialData").unwrap();
        let mut renderers = Vec::new();
        collect_video_renderers(&data, &mut renderers);
        assert_eq!(renderers.len(), 1);
        let item = search_item(renderers[0]).unwrap();
        assert_eq!(item.title.as_deref(), Some("Me at the zoo"));
        assert_eq!(item.author.as_deref(), Some("jawed"));
        assert_eq!(
            item.url.as_deref(),
            Some("https://www.youtube.com/watch?v=jNQXAC9IVRw")
        );
    }

    #[test]
    fn parses_player_response() {
        let html = r#"<script>var ytInitialPlayerResponse = {"playabilityStatus":{"status":"OK"},"videoDetails":{"videoId":"jNQXAC9IVRw","title":"Me at the zoo","author":"jawed","lengthSeconds":"19","viewCount":"300000000","shortDescription":"desc"},"microformat":{"playerMicroformatRenderer":{"publishDate":"2005-04-24"}}};</script>"#;
        let player = extract_balanced_json(html, "ytInitialPlayerResponse").unwrap();
        let item = parse_player_item(&player, "https://www.youtube.com/watch?v=jNQXAC9IVRw").unwrap();
        assert_eq!(item.title.as_deref(), Some("Me at the zoo"));
        assert_eq!(item.published_at.as_deref(), Some("2005-04-24"));
        assert_eq!(item.text.as_deref(), Some("desc"));
    }

    #[test]
    fn maps_playability_errors() {
        let blocked = json!({"playabilityStatus":{"status":"LOGIN_REQUIRED","reason":"Sign in to confirm you are not a bot"}});
        assert_eq!(
            playability_error(&blocked).unwrap().code,
            ErrorCode::PlatformBlocked
        );
        let missing = json!({"playabilityStatus":{"status":"ERROR","reason":"Private video"}});
        assert_eq!(
            playability_error(&missing).unwrap().code,
            ErrorCode::NotFound
        );
        let ok = json!({"playabilityStatus":{"status":"OK"}});
        assert!(playability_error(&ok).is_none());
    }

    #[test]
    fn parses_json3_captions_and_dedupes() {
        let body = json!({"events":[
            {"segs":[{"utf8":"hello"},{"utf8":" world"}]},
            {"segs":[{"utf8":"hello world"}]},
            {"segs":[{"utf8":"next line"}]}
        ]});
        assert_eq!(json3_to_text(&body), "hello world\nnext line");
    }

    #[test]
    fn picks_preferred_caption_track() {
        let player = json!({"captions":{"playerCaptionsTracklistRenderer":{"captionTracks":[
            {"languageCode":"en","baseUrl":"https://www.youtube.com/api/timedtext?v=x"},
            {"languageCode":"zh-Hans","kind":"asr","baseUrl":"https://www.youtube.com/api/timedtext?v=x"}
        ]}}});
        let (code, _) = pick_caption_track(&player, "zh-Hans,zh,en").unwrap();
        assert_eq!(code, "zh-Hans");
    }
}
