//! 雪球（公开部分）：腾讯行情接口的实时行情与代码搜索（无需登录）。
//!
//! 需要雪球登录态的社区动作（hot_posts / hot_stocks）首期不实现。

use std::time::Duration;

use serde_json::{json, Map, Value};

use super::super::http::{self, BROWSER_UA};
use super::super::model::{
    arg_str, arg_usize, p_opt_int, p_str, ActionSpec, ChannelSpec, ErrorCode, ReachError, ReachItem,
};
use super::super::util::decode_gbk;

const QUOTE_HOSTS: [&str; 1] = ["qt.gtimg.cn"];
const SEARCH_HOSTS: [&str; 1] = ["smartbox.gtimg.cn"];
const MAX_BYTES: usize = 256 * 1024;

pub fn spec() -> ChannelSpec {
    ChannelSpec {
        name: "xueqiu",
        description: "雪球股票行情与代码搜索（公开行情接口）",
        level: "optional",
        note: "行情与股票搜索走腾讯公开接口，无需登录；雪球社区热帖/热股需要登录，首期不提供。",
        actions: vec![
            ActionSpec {
                name: "quote",
                help: "实时行情（A 股 / 港股 / 美股）",
                params: vec![p_str("symbol", "例如 SH600519、600519、00700、AAPL")],
                backends: vec!["tencent"],
                live_test: Some(json!({"symbol": "SH600519"})),
            },
            ActionSpec {
                name: "search",
                help: "按名称或代码查找股票",
                params: vec![
                    p_str("query", "名称或代码，例如 茅台"),
                    p_opt_int("limit", "最多返回几条，默认 5", 5),
                ],
                backends: vec!["tencent"],
                live_test: Some(json!({"query": "茅台", "limit": 3})),
            },
        ],
    }
}

fn all_ascii_digits(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

/// SH600519 / 600519 / HK00700 / 00700 / AAPL → 腾讯行情代码。
pub(crate) fn tencent_code(symbol: &str) -> Result<String, ReachError> {
    let s = symbol.trim().to_ascii_uppercase();
    if s.len() == 8
        && (s.starts_with("SH") || s.starts_with("SZ") || s.starts_with("BJ"))
        && all_ascii_digits(&s[2..])
    {
        return Ok(s.to_ascii_lowercase());
    }
    if s.len() == 6 && all_ascii_digits(&s) {
        let prefix = if s.starts_with("920") {
            "bj"
        } else if s.starts_with('6') || s.starts_with('9') {
            "sh"
        } else if s.starts_with('4') || s.starts_with('8') {
            "bj"
        } else {
            "sz"
        };
        return Ok(format!("{prefix}{s}"));
    }
    if let Some(rest) = s.strip_prefix("HK") {
        if (1..=5).contains(&rest.len()) && all_ascii_digits(rest) {
            return Ok(format!("hk{:0>5}", rest));
        }
    }
    if (1..=5).contains(&s.len()) && all_ascii_digits(&s) {
        return Ok(format!("hk{:0>5}", s));
    }
    if (1..=10).contains(&s.len())
        && s.starts_with(|c: char| c.is_ascii_uppercase())
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || matches!(c, '.' | '-'))
    {
        return Ok(format!("us{s}"));
    }
    Err(ReachError::bad_input(
        "symbol 需形如 SH600519、600519、00700 或 AAPL",
    ))
}

/// 腾讯 `market + code` → 雪球 URL / API 使用的代码。
pub(crate) fn xueqiu_symbol(market: &str, code: &str) -> String {
    match market.to_ascii_lowercase().as_str() {
        "sh" | "sz" | "bj" => format!("{}{}", market.to_ascii_uppercase(), code),
        "hk" => code.to_string(),
        _ => code
            .split('.')
            .next()
            .unwrap_or(code)
            .to_ascii_uppercase(),
    }
}

fn extract_quoted(body: &str) -> Option<&str> {
    let start = body.find("=\"")? + 2;
    let rest = &body[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

fn parse_quote_body(body: &str, tencent_code_str: &str) -> Result<Vec<ReachItem>, ReachError> {
    let inner = extract_quoted(body)
        .ok_or_else(|| ReachError::new(ErrorCode::NotFound, "未找到该股票行情"))?;
    if inner.matches('~').count() < 34 {
        return Err(ReachError::new(
            ErrorCode::NotFound,
            "未找到该股票行情",
        ));
    }
    let f: Vec<&str> = inner.split('~').collect();
    let get = |idx: usize| f.get(idx).copied().unwrap_or("");
    let code = get(2);
    let market: String = tencent_code_str.chars().take(2).collect();
    let xq = xueqiu_symbol(&market, code);
    let name = get(1);
    let current = get(3);
    let percent = get(32);
    let raw = json!({
        "symbol": xq,
        "name": name,
        "current": current,
        "last_close": get(4),
        "open": get(5),
        "chg": get(31),
        "percent": percent,
        "high": get(33),
        "low": get(34),
        "time": get(30),
    });
    Ok(vec![ReachItem::new()
        .opt_title(Some(format!("{name} ({xq})")))
        .opt_url(Some(format!("https://xueqiu.com/S/{xq}")))
        .opt_text(Some(format!("{name} {current} ({percent}%)")))
        .raw(raw)])
}

async fn get_quote_bytes(path: &str, timeout: Duration) -> Result<Vec<u8>, ReachError> {
    let headers = [
        ("User-Agent", BROWSER_UA),
        ("Referer", "https://xueqiu.com/"),
    ];
    let https_url = format!("https://qt.gtimg.cn{path}");
    match http::fetch_bytes(&https_url, timeout, &headers, &QUOTE_HOSTS, MAX_BYTES).await {
        Ok(bytes) => Ok(bytes),
        // 个别网络环境下该行情端点只稳定支持 http，固定主机回退一次
        Err(err)
            if matches!(
                err.code,
                ErrorCode::UpstreamBroken | ErrorCode::Timeout
            ) =>
        {
            let http_url = format!("http://qt.gtimg.cn{path}");
            http::fetch_bytes(&http_url, timeout, &headers, &QUOTE_HOSTS, MAX_BYTES).await
        }
        Err(err) => Err(err),
    }
}

fn parse_search_body(body: &str, limit: usize) -> Vec<ReachItem> {
    let Some(inner) = extract_quoted(body) else {
        return Vec::new();
    };
    if inner.is_empty() || inner == "N" {
        return Vec::new();
    }
    // 上游是带反斜杠转义的 JSON 字符串，先按 JSON 字符串解码一次
    let decoded = serde_json::from_str::<String>(&format!("\"{inner}\""))
        .unwrap_or_else(|_| inner.to_string());
    let mut items = Vec::new();
    for entry in decoded.split('^').take(limit) {
        let parts: Vec<&str> = entry.split('~').collect();
        if parts.len() < 3 {
            continue;
        }
        let market = parts[0];
        let code = parts[1];
        let name = parts[2];
        if market.is_empty() || code.is_empty() || name.is_empty() {
            continue;
        }
        let xq = xueqiu_symbol(market, code);
        let kind = parts.get(4).copied().unwrap_or("");
        items.push(
            ReachItem::new()
                .opt_title(Some(format!("{name} ({xq})")))
                .opt_url(Some(format!("https://xueqiu.com/S/{xq}")))
                .raw(json!({
                    "symbol": xq,
                    "name": name,
                    "market": market,
                    "type": kind,
                })),
        );
    }
    items
}

pub async fn run(
    action: &str,
    args: &Map<String, Value>,
    timeout: Duration,
) -> Result<Vec<ReachItem>, ReachError> {
    match action {
        "quote" => {
            let symbol = arg_str(args, "symbol")?;
            let code = tencent_code(&symbol)?;
            let bytes = get_quote_bytes(&format!("/q={code}"), timeout).await?;
            let body = decode_gbk(&bytes);
            parse_quote_body(&body, &code)
        }
        "search" => {
            let query = arg_str(args, "query")?;
            let limit = arg_usize(args, "limit", 5).clamp(1, 20);
            let url = format!(
                "https://smartbox.gtimg.cn/s3/?v=2&q={}&t=all",
                urlencoding::encode(&query)
            );
            let bytes = http::fetch_bytes(
                &url,
                timeout,
                &[
                    ("User-Agent", BROWSER_UA),
                    ("Referer", "https://xueqiu.com/"),
                ],
                &SEARCH_HOSTS,
                MAX_BYTES,
            )
            .await?;
            let body = match String::from_utf8(bytes) {
                Ok(text) => text,
                Err(err) => decode_gbk(err.as_bytes()),
            };
            Ok(parse_search_body(&body, limit))
        }
        other => Err(ReachError::new(
            ErrorCode::BadInput,
            format!("xueqiu 不支持动作：{other}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_symbols_to_tencent_codes() {
        assert_eq!(tencent_code("SH600519").unwrap(), "sh600519");
        assert_eq!(tencent_code("600519").unwrap(), "sh600519");
        assert_eq!(tencent_code("000001").unwrap(), "sz000001");
        assert_eq!(tencent_code("920001").unwrap(), "bj920001");
        assert_eq!(tencent_code("00700").unwrap(), "hk00700");
        assert_eq!(tencent_code("HK700").unwrap(), "hk00700");
        assert_eq!(tencent_code("AAPL").unwrap(), "usAAPL");
        assert!(tencent_code("???").is_err());
        assert_eq!(xueqiu_symbol("sh", "600519"), "SH600519");
        assert_eq!(xueqiu_symbol("hk", "00700"), "00700");
        assert_eq!(xueqiu_symbol("us", "AAPL.OQ"), "AAPL");
    }

    #[test]
    fn parses_gbk_quote_body() {
        let mut fields = vec![""; 40];
        fields[1] = "贵州茅台";
        fields[2] = "600519";
        fields[3] = "1500.00";
        fields[4] = "1490.00";
        fields[5] = "1495.00";
        fields[30] = "20261221150000";
        fields[31] = "10.00";
        fields[32] = "0.67";
        fields[33] = "1510.00";
        fields[34] = "1480.00";
        let body = format!("v_sh600519=\"{}\";", fields.join("~"));
        let items = parse_quote_body(&body, "sh600519").unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title.as_deref(), Some("贵州茅台 (SH600519)"));
        assert_eq!(items[0].url.as_deref(), Some("https://xueqiu.com/S/SH600519"));
        assert!(items[0].text.as_deref().unwrap().contains("1500.00"));
    }

    #[test]
    fn parses_tencent_search_payload() {
        let body = r#"v_hint="sh~600519~贵州茅台~GP-A~11~123^sz~000001~平安银行~GP-A~11~456";"#;
        let items = parse_search_body(body, 5);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title.as_deref(), Some("贵州茅台 (SH600519)"));
        assert_eq!(items[1].title.as_deref(), Some("平安银行 (SZ000001)"));
        assert!(parse_search_body(r#"v_hint="N";"#, 5).is_empty());
    }
}
