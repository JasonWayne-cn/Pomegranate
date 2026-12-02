//! 问题反馈：把用户填写的内容通过 Gitee OpenAPI 提交为 Issue。
//!
//! 为什么走 Rust 代理而不是前端直接请求：
//! - WebView 内 fetch 会受 CORS / 系统代理 / TLS 差异影响，桌面端与移动端行为不一致；
//! - Gitee `access_token` 属于敏感凭据，不应出现在前端网络面板、URL 或日志中。
//!
//! 令牌用 `crate::crypto` 的 `enc:v1:` 方案加密后存 `app_config`
//! （与 AI Key / WebDAV 密码同一套，换机器后无法解密，需用户重新填写）。
//!
//! 仓库地址固定为 [`OWNER`] / [`REPO`]，**不接受前端传入**，
//! 避免用户的令牌被引导到任意仓库建 Issue。

use std::time::Duration;

use base64::Engine as _;
use chrono::Utc;
use hmac::{Hmac, Mac};
use serde_json::Value;
use sha2::Sha256;

use crate::database::Database;
use crate::error::AppError;
use crate::models::{
    DingTalkConfig, FeedbackChannels, FeedbackConfig, FeedbackInput, FeedbackSubmitResult,
};
use crate::services::http_client;

/// 令牌在 `app_config` 中的键
const TOKEN_KEY: &str = "feedback.gitee_token";
/// 上次成功提交时间戳（Unix 秒）的键
const LAST_SUBMIT_KEY: &str = "feedback.last_submit_at";

/// 钉钉 Webhook / 加签密钥 / 节流时间戳在 `app_config` 中的键
const DINGTALK_WEBHOOK_KEY: &str = "feedback.dingtalk_webhook";
const DINGTALK_SECRET_KEY: &str = "feedback.dingtalk_secret";
const DINGTALK_LAST_SUBMIT_KEY: &str = "feedback.dingtalk_last_submit_at";

/// 钉钉机器人「自定义关键词」安全设置里配置的词。
///
/// 消息必须原样包含它，否则钉钉返回 errcode 310000。改关键词时两处都要改：
/// 钉钉后台与本常量。
const DINGTALK_KEYWORD: &str = "PomeFB";

/// 构建时注入（避免把真实 Webhook 写进源码 / Git）。
///
/// 构建前设置 `POMEGRANATE_DINGTALK_WEBHOOK` / `POMEGRANATE_DINGTALK_SECRET`，
/// 未注入时回退到本地 `app_config`。
const DINGTALK_WEBHOOK_ENV: Option<&str> = option_env!("POMEGRANATE_DINGTALK_WEBHOOK");
const DINGTALK_SECRET_ENV: Option<&str> = option_env!("POMEGRANATE_DINGTALK_SECRET");

/// 反馈目标仓库（固定，不从前端接收）
const OWNER: &str = "kadywen";
const REPO: &str = "Pomegranate-release";
const API_BASE: &str = "https://gitee.com/api/v5";

/// 两次提交之间的最小间隔，避免误触 / 脚本刷屏
const MIN_INTERVAL_SECS: i64 = 60;

const MAX_TOKEN_LEN: usize = 512;
const MAX_TITLE_CHARS: usize = 100;
const MAX_BODY_CHARS: usize = 8000;
const MAX_CONTACT_CHARS: usize = 200;
const MAX_ENV_CHARS: usize = 2000;
const MAX_WEBHOOK_LEN: usize = 2048;
const MAX_SECRET_LEN: usize = 256;
/// Gitee 返回的原始响应最多保留多少字符用于错误提示
const MAX_ERR_BODY_CHARS: usize = 300;

/// 提交请求超时
const REQUEST_TIMEOUT: Duration = Duration::from_secs(25);

pub struct FeedbackService;

impl FeedbackService {
    /// 读取反馈配置。只返回掩码，明文永不出 Rust 进程。
    pub fn config(db: &Database) -> Result<FeedbackConfig, AppError> {
        let token = read_token(db)?;
        let configured = token.as_deref().map(|t| !t.is_empty()).unwrap_or(false);
        Ok(FeedbackConfig {
            configured,
            token_masked: token.as_deref().map(mask_token),
            owner: OWNER.to_string(),
            repo: REPO.to_string(),
            min_interval_secs: MIN_INTERVAL_SECS,
        })
    }

    /// 保存 Gitee 个人访问令牌（加密落库）
    pub fn save_token(db: &Database, token: &str) -> Result<(), AppError> {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            return Err(AppError::InvalidInput("Gitee 令牌不能为空".into()));
        }
        if trimmed.chars().count() > MAX_TOKEN_LEN {
            return Err(AppError::InvalidInput("Gitee 令牌长度异常".into()));
        }
        // 令牌里出现空白通常是从聊天工具复制时带进了换行 / 空格
        if trimmed.chars().any(|c| c.is_whitespace()) {
            return Err(AppError::InvalidInput(
                "Gitee 令牌不能包含空格或换行，请重新复制".into(),
            ));
        }
        let sealed = crate::crypto::encrypt_field(trimmed)?;
        db.set_config(TOKEN_KEY, &sealed)
    }

    /// 清除令牌
    pub fn clear_token(db: &Database) -> Result<(), AppError> {
        let _ = db.delete_config(TOKEN_KEY)?;
        Ok(())
    }

    /// 提交反馈为 Gitee Issue。
    pub async fn submit(
        db: &Database,
        input: FeedbackInput,
    ) -> Result<FeedbackSubmitResult, AppError> {
        let v = validate_input(&input)?;

        let token = read_token(db)?.ok_or_else(|| {
            AppError::InvalidInput(
                "尚未配置 Gitee 令牌，请先在本页面填写后再提交".into(),
            )
        })?;

        // 本地节流：只看「上一次成功提交」，失败重试不受限制
        ensure_not_throttled(db, LAST_SUBMIT_KEY, MIN_INTERVAL_SECS)?;

        let issue_title = format!("{} {}", v.kind.prefix(), v.title);
        let issue_body = compose_body(v.body, v.contact, v.env_info);

        let resp = http_client::shared()
            .post(format!("{}/repos/{}/{}/issues", API_BASE, OWNER, REPO))
            .timeout(REQUEST_TIMEOUT)
            // Gitee 对缺少 UA 的请求较敏感，显式带上应用标识
            .header(reqwest::header::USER_AGENT, "Pomegranate-Feedback/1.0")
            .header(reqwest::header::ACCEPT, "application/json")
            .form(&[
                ("access_token", token.as_str()),
                ("title", issue_title.as_str()),
                ("body", issue_body.as_str()),
            ])
            .send()
            .await
            .map_err(|e| AppError::Network(format!("连接 Gitee 失败：{}", e)))?;

        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();

        if !status.is_success() {
            return Err(map_gitee_error(status.as_u16(), &text));
        }

        let value: Value = serde_json::from_str(&text).map_err(|e| {
            AppError::Network(format!("Gitee 返回内容无法解析：{}", e))
        })?;
        let number = value
            .get("number")
            .and_then(|v| {
                v.as_i64()
                    .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
            })
            .unwrap_or(0);
        let html_url = value
            .get("html_url")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                format!("https://gitee.com/{}/{}/issues/{}", OWNER, REPO, number)
            });

        // 只有成功才写节流时间戳
        mark_submitted(db, LAST_SUBMIT_KEY);

        log::info!("[feedback] 已提交 Gitee Issue #{}", number);

        Ok(FeedbackSubmitResult {
            issue_number: number,
            html_url,
        })
    }

    /// 当前可用的反馈渠道
    pub fn channels(db: &Database) -> Result<FeedbackChannels, AppError> {
        let gitee = read_token(db)?.map(|t| !t.is_empty()).unwrap_or(false);
        let dingtalk = match resolve_dingtalk_config(db) {
            Ok(v) => v.is_some(),
            Err(e) => {
                log::warn!("[feedback] 钉钉通道配置无效：{}", e);
                false
            }
        };
        Ok(FeedbackChannels { gitee, dingtalk })
    }

    /// 读取钉钉通道配置（Webhook 只返回掩码）
    pub fn dingtalk_config(db: &Database) -> Result<DingTalkConfig, AppError> {
        match resolve_dingtalk_config(db)? {
            Some((webhook, secret)) => Ok(DingTalkConfig {
                configured: true,
                webhook_masked: Some(mask_webhook(&webhook)),
                has_secret: secret.is_some(),
            }),
            None => Ok(DingTalkConfig {
                configured: false,
                webhook_masked: None,
                has_secret: false,
            }),
        }
    }

    /// 保存钉钉 Webhook / 加签密钥（加密落库）
    pub fn save_dingtalk(db: &Database, webhook: &str, secret: &str) -> Result<(), AppError> {
        let url = webhook.trim();
        validate_dingtalk_webhook(url)?;
        let sealed = crate::crypto::encrypt_field(url)?;
        db.set_config(DINGTALK_WEBHOOK_KEY, &sealed)?;

        let secret = secret.trim();
        if secret.is_empty() {
            let _ = db.delete_config(DINGTALK_SECRET_KEY)?;
        } else {
            if secret.chars().count() > MAX_SECRET_LEN {
                return Err(AppError::InvalidInput("钉钉加签密钥长度异常".into()));
            }
            if secret.chars().any(|c| c.is_whitespace()) {
                return Err(AppError::InvalidInput(
                    "钉钉加签密钥不能包含空格或换行，请重新复制".into(),
                ));
            }
            let sealed = crate::crypto::encrypt_field(secret)?;
            db.set_config(DINGTALK_SECRET_KEY, &sealed)?;
        }
        Ok(())
    }

    /// 清除钉钉通道配置
    pub fn clear_dingtalk(db: &Database) -> Result<(), AppError> {
        let _ = db.delete_config(DINGTALK_WEBHOOK_KEY)?;
        let _ = db.delete_config(DINGTALK_SECRET_KEY)?;
        Ok(())
    }

    /// 把反馈发送到钉钉群。
    ///
    /// 普通用户无需配置：Webhook 由构建注入或本地配置，前端只看到「可用 / 不可用」。
    pub async fn submit_dingtalk(db: &Database, input: FeedbackInput) -> Result<(), AppError> {
        let v = validate_input(&input)?;
        let (webhook, secret) = resolve_dingtalk_config(db)?
            .ok_or_else(|| AppError::InvalidInput("钉钉反馈通道尚未配置".into()))?;
        ensure_not_throttled(db, DINGTALK_LAST_SUBMIT_KEY, MIN_INTERVAL_SECS)?;

        // 钉钉 markdown 消息上限约 20KB；用户描述 + 诊断摘要可能超限，这里按字节兜底截断
        let text = truncate_utf8_bytes(&compose_dingtalk_markdown(&v), 18_000);
        let url = build_dingtalk_url(&webhook, secret.as_deref())?;
        let payload = serde_json::json!({
            "msgtype": "markdown",
            "markdown": {
                "title": "Pomegranate 反馈",
                "text": text,
            },
            "at": { "isAtAll": false },
        });

        let resp = http_client::shared()
            .post(url)
            .timeout(REQUEST_TIMEOUT)
            .header(reqwest::header::USER_AGENT, "Pomegranate-Feedback/1.0")
            .json(&payload)
            .send()
            .await
            .map_err(|e| AppError::Network(format!("连接钉钉失败：{}", e)))?;

        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(AppError::Network(format!(
                "钉钉接口 HTTP {}：{}",
                status,
                truncate_error(&body)
            )));
        }

        let value: Value = serde_json::from_str(&body)
            .map_err(|e| AppError::Network(format!("钉钉返回内容无法解析：{}", e)))?;
        let errcode = value.get("errcode").and_then(|x| x.as_i64()).unwrap_or(-1);
        if errcode != 0 {
            let msg = value
                .get("errmsg")
                .and_then(|x| x.as_str())
                .unwrap_or("未知错误");
            return Err(AppError::Network(map_dingtalk_error(errcode, msg)));
        }

        mark_submitted(db, DINGTALK_LAST_SUBMIT_KEY);
        log::info!("[feedback] 已发送到钉钉群");
        Ok(())
    }
}

/// 反馈类型 → 标题前缀
struct KindInfo {
    prefix: &'static str,
}

impl KindInfo {
    fn prefix(&self) -> &'static str {
        self.prefix
    }
}

fn normalize_kind(raw: &str) -> Result<KindInfo, AppError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "bug" => Ok(KindInfo { prefix: "[Bug]" }),
        "feature" => Ok(KindInfo {
            prefix: "[Feature]",
        }),
        "other" => Ok(KindInfo {
            prefix: "[Feedback]",
        }),
        _ => Err(AppError::InvalidInput("未知的反馈类型".into())),
    }
}

fn compose_body(body: &str, contact: &str, env_info: &str) -> String {
    let mut out = String::new();
    out.push_str("### 问题描述\n");
    out.push_str(body);
    out.push_str("\n\n### 联系方式\n");
    if contact.is_empty() {
        out.push_str("未填写（可在本 Issue 下回帖联系）\n");
    } else {
        out.push_str(contact);
        out.push('\n');
    }
    if !env_info.is_empty() {
        out.push_str("\n---\n\n### 运行环境\n```\n");
        out.push_str(env_info);
        out.push_str("\n```\n");
    }
    out.push_str("\n---\n> 由 Pomegranate 内置反馈功能自动提交。\n");
    out
}

/// 只保留前 4 后 4 字符，中间打码
fn mask_token(token: &str) -> String {
    let chars: Vec<char> = token.chars().collect();
    if chars.len() <= 8 {
        return "****".to_string();
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{}****{}", head, tail)
}

fn read_token(db: &Database) -> Result<Option<String>, AppError> {
    read_secret(db, TOKEN_KEY, "Gitee 反馈令牌")
}

/// 读取加密配置；换机器 / 改主机名后解不开时降级为「未配置」
fn read_secret(db: &Database, key: &str, label: &str) -> Result<Option<String>, AppError> {
    let raw = match db.get_config(key)? {
        Some(v) if !v.trim().is_empty() => v,
        _ => return Ok(None),
    };
    Ok(crate::crypto::decrypt_field_or_none(&raw, label))
}

// ─── 输入校验 / 节流 ───────────────────────────────

struct ValidatedInput<'a> {
    kind: KindInfo,
    title: &'a str,
    body: &'a str,
    contact: &'a str,
    env_info: &'a str,
}

fn validate_input(input: &FeedbackInput) -> Result<ValidatedInput<'_>, AppError> {
    let kind = normalize_kind(&input.kind)?;
    let title = input.title.trim();
    if title.is_empty() {
        return Err(AppError::InvalidInput("请填写问题标题".into()));
    }
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err(AppError::InvalidInput(format!(
            "标题过长（最多 {} 字）",
            MAX_TITLE_CHARS
        )));
    }
    let body = input.body.trim();
    if body.is_empty() {
        return Err(AppError::InvalidInput("请填写问题描述".into()));
    }
    if body.chars().count() > MAX_BODY_CHARS {
        return Err(AppError::InvalidInput(format!(
            "描述过长（最多 {} 字）",
            MAX_BODY_CHARS
        )));
    }
    let contact = input.contact.as_deref().unwrap_or("").trim();
    if contact.chars().count() > MAX_CONTACT_CHARS {
        return Err(AppError::InvalidInput("联系方式过长".into()));
    }
    let env_info = input.env_info.as_deref().unwrap_or("").trim();
    if env_info.chars().count() > MAX_ENV_CHARS {
        return Err(AppError::InvalidInput("环境信息过长".into()));
    }
    Ok(ValidatedInput {
        kind,
        title,
        body,
        contact,
        env_info,
    })
}

fn ensure_not_throttled(
    db: &Database,
    key: &str,
    interval_secs: i64,
) -> Result<(), AppError> {
    if let Some(last) = db.get_config(key)? {
        if let Ok(ts) = last.trim().parse::<i64>() {
            let elapsed = Utc::now().timestamp() - ts;
            if elapsed >= 0 && elapsed < interval_secs {
                return Err(AppError::RateLimited(format!(
                    "提交过于频繁，请 {} 秒后再试",
                    interval_secs - elapsed
                )));
            }
        }
    }
    Ok(())
}

fn mark_submitted(db: &Database, key: &str) {
    let _ = db.set_config(key, &Utc::now().timestamp().to_string());
}

// ─── 钉钉通道 ───────────────────────────────────

/// 解析钉钉配置：本地 `app_config` 优先，其次构建期环境变量。
///
/// 本地配置与构建期配置**不混用**（避免本地 URL 配构建期 secret 造成签名错误）。
fn resolve_dingtalk_config(
    db: &Database,
) -> Result<Option<(String, Option<String>)>, AppError> {
    if let Some(webhook) = read_secret(db, DINGTALK_WEBHOOK_KEY, "钉钉 Webhook")? {
        validate_dingtalk_webhook(&webhook)?;
        let secret = read_secret(db, DINGTALK_SECRET_KEY, "钉钉加签密钥")?;
        return Ok(Some((webhook, secret)));
    }
    if let Some(webhook) = DINGTALK_WEBHOOK_ENV
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        validate_dingtalk_webhook(webhook)?;
        let secret = DINGTALK_SECRET_ENV
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        return Ok(Some((webhook.to_string(), secret)));
    }
    Ok(None)
}

fn validate_dingtalk_webhook(url: &str) -> Result<(), AppError> {
    if url.chars().count() > MAX_WEBHOOK_LEN {
        return Err(AppError::InvalidInput("钉钉 Webhook 地址过长".into()));
    }
    if url.chars().any(|c| c.is_whitespace()) {
        return Err(AppError::InvalidInput(
            "钉钉 Webhook 地址不能包含空格或换行，请重新复制".into(),
        ));
    }
    // 固定官方域名，避免把请求打到内网或其他主机（SSRF）
    if !url.starts_with("https://oapi.dingtalk.com/robot/send") {
        return Err(AppError::InvalidInput(
            "钉钉 Webhook 地址格式不正确（应以 https://oapi.dingtalk.com/robot/send 开头）"
                .into(),
        ));
    }
    Ok(())
}

/// 按钉钉加签规范构造带 timestamp/sign 的请求地址
fn build_dingtalk_url(webhook: &str, secret: Option<&str>) -> Result<String, AppError> {
    let Some(secret) = secret.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(webhook.to_string());
    };
    let timestamp = Utc::now().timestamp_millis();
    let string_to_sign = format!("{}\n{}", timestamp, secret);
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes())
        .map_err(|e| AppError::Custom(format!("钉钉加签初始化失败：{}", e)))?;
    mac.update(string_to_sign.as_bytes());
    let sign = base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes());
    let encoded = urlencoding::encode(&sign);
    let sep = if webhook.contains('?') { '&' } else { '?' };
    Ok(format!(
        "{}{}timestamp={}&sign={}",
        webhook, sep, timestamp, encoded
    ))
}

fn compose_dingtalk_markdown(v: &ValidatedInput<'_>) -> String {
    let contact = if v.contact.is_empty() {
        "未填写".to_string()
    } else {
        sanitize_dingtalk(v.contact)
    };
    let env = if v.env_info.is_empty() {
        "未附加".to_string()
    } else {
        sanitize_dingtalk(v.env_info).replace('\n', " / ")
    };
    format!(
        "### {}｜Pomegranate 反馈｜{}\n\n\
         **标题**：{}\n\n\
         **描述**：{}\n\n\
         **联系方式**：{}\n\n\
         **运行环境**：{}\n\n\
         ---\n来自 Pomegranate 内置反馈",
        DINGTALK_KEYWORD,
        v.kind.prefix(),
        sanitize_dingtalk(v.title),
        sanitize_dingtalk(v.body),
        contact,
        env
    )
}

/// 防止用户内容触发群内 @ 人，也避免尖括号被当作 HTML 解析
fn sanitize_dingtalk(s: &str) -> String {
    s.replace('@', "＠")
        .replace('<', "＜")
        .replace('>', "＞")
}

fn mask_webhook(url: &str) -> String {
    const MARK: &str = "access_token=";
    if let Some(pos) = url.find(MARK) {
        let prefix = &url[..pos + MARK.len()];
        let token = &url[pos + MARK.len()..];
        format!("{}{}", prefix, mask_token(token))
    } else {
        mask_token(url)
    }
}

/// 按 UTF-8 字节上限截断（钉钉 markdown 约 20KB 上限），不会切碎多字节字符。
fn truncate_utf8_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n\n…（内容过长，已截断）", &text[..end])
}

fn truncate_error(body: &str) -> String {
    body.chars()
        .take(MAX_ERR_BODY_CHARS)
        .collect::<String>()
        .replace(['\n', '\r'], " ")
}

fn map_dingtalk_error(errcode: i64, msg: &str) -> String {
    let hint = match errcode {
        300001 => "钉钉 Webhook 地址无效或机器人已删除",
        310000 => "加签校验失败或消息未包含安全关键词",
        130101 => "钉钉限流：发送过于频繁",
        400101 => "钉钉机器人已被停用",
        _ => "钉钉接口返回错误",
    };
    format!("{}（errcode {}）：{}", hint, errcode, truncate_error(msg))
}

fn map_gitee_error(status: u16, body: &str) -> AppError {
    let detail = body
        .chars()
        .take(MAX_ERR_BODY_CHARS)
        .collect::<String>()
        .replace(['\n', '\r'], " ");
    let hint = match status {
        401 => "Gitee 令牌无效或已过期，请重新生成并填写",
        403 => "Gitee 令牌权限不足（需勾选 issues 权限）或提交频率受限",
        404 => "反馈仓库不存在或当前令牌无权访问",
        422 => "提交内容未通过 Gitee 校验（标题或描述格式异常）",
        429 => "Gitee 接口调用过于频繁，请稍后再试",
        _ => "Gitee 接口返回异常",
    };
    if detail.is_empty() {
        AppError::Network(format!("{}（HTTP {}）", hint, status))
    } else {
        AppError::Network(format!("{}（HTTP {}）：{}", hint, status, detail))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_keeps_head_tail() {
        assert_eq!(mask_token("abcdefgh12345678"), "abcd****5678");
    }

    #[test]
    fn mask_short_token_fully_hidden() {
        assert_eq!(mask_token("short"), "****");
    }

    #[test]
    fn kind_normalization() {
        assert_eq!(normalize_kind("BUG").unwrap().prefix, "[Bug]");
        assert_eq!(normalize_kind("feature").unwrap().prefix, "[Feature]");
        assert!(normalize_kind("spam").is_err());
    }

    #[test]
    fn body_includes_sections() {
        let body = compose_body("描述内容", "qq: 123", "v2.2.1 / windows / x86_64");
        assert!(body.contains("### 问题描述"));
        assert!(body.contains("描述内容"));
        assert!(body.contains("qq: 123"));
        assert!(body.contains("v2.2.1"));
    }

    #[test]
    fn dingtalk_webhook_requires_official_host() {
        assert!(validate_dingtalk_webhook(
            "https://oapi.dingtalk.com/robot/send?access_token=abc"
        )
        .is_ok());
        assert!(validate_dingtalk_webhook("https://evil.example.com/robot/send").is_err());
        assert!(validate_dingtalk_webhook("http://oapi.dingtalk.com/robot/send").is_err());
    }

    #[test]
    fn dingtalk_sanitize_escapes_at_and_angle() {
        assert_eq!(sanitize_dingtalk("@所有人 <b>"), "＠所有人 ＜b＞");
    }

    #[test]
    fn mask_webhook_hides_access_token() {
        let masked =
            mask_webhook("https://oapi.dingtalk.com/robot/send?access_token=abcdefgh12345678");
        assert!(masked.contains("access_token=abcd****5678"));
        assert!(!masked.contains("abcdefgh12345678"));
    }

    #[test]
    fn dingtalk_url_contains_timestamp_and_sign() {
        let url = build_dingtalk_url(
            "https://oapi.dingtalk.com/robot/send?access_token=abc",
            Some("SEC123"),
        )
        .unwrap();
        assert!(url.contains("&timestamp="));
        assert!(url.contains("&sign="));
    }
}
