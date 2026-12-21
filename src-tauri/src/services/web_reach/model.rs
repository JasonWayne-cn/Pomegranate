//! Agent-Reach 风格渠道层的统一数据模型。
//!
//! 对外输出与上游 Agent-Reach 保持相同形状：
//! `{schema_version, ok, channel, action, backend, items, meta, error}`。
//! 所有渠道/动作/参数以静态 `ChannelSpec` 描述，供 AI 工具 schema、
//! 设置页 UI 与参数校验共用，避免三处漂移。

use std::collections::HashSet;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

pub const SCHEMA_VERSION: u32 = 1;

/// 统一错误码。序列化为 SCREAMING_SNAKE_CASE，与 Agent-Reach 对齐。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    NeedSetup,
    NeedLogin,
    UpstreamBroken,
    Timeout,
    RateLimited,
    PlatformBlocked,
    NotFound,
    BadInput,
}

impl ErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NeedSetup => "NEED_SETUP",
            Self::NeedLogin => "NEED_LOGIN",
            Self::UpstreamBroken => "UPSTREAM_BROKEN",
            Self::Timeout => "TIMEOUT",
            Self::RateLimited => "RATE_LIMITED",
            Self::PlatformBlocked => "PLATFORM_BLOCKED",
            Self::NotFound => "NOT_FOUND",
            Self::BadInput => "BAD_INPUT",
        }
    }

    /// 给模型的默认处理建议（渠道可以覆盖）。
    pub fn default_hint(self) -> &'static str {
        match self {
            Self::NeedSetup => "该渠道当前未启用或前置配置不完整，请按 hint 提示用户处理。",
            Self::NeedLogin => "该内容需要登录，首期零依赖版本不支持登录态渠道，请向用户说明并保留已拿到的公开结果。",
            Self::UpstreamBroken => "该平台暂时不可用或接口已变更；请用平台名告诉用户原因，不要循环重试。",
            Self::Timeout => "请求超时。可以稍后再试一次；不要反复重试或并发重放。",
            Self::RateLimited => "平台限流，该渠道已暂停。请等冷却结束再试，不要换渠道反复请求。",
            Self::PlatformBlocked => "平台要求验证或触发风控。请停止本次请求，由用户在官方页面处理。",
            Self::NotFound => "请求的内容不存在，请核对链接或 ID。",
            Self::BadInput => "参数不正确。可以先调用 list_web_channels 查看渠道、动作与参数说明。",
        }
    }

    /// 不能再尝试其他后端的错误码（与 Agent-Reach FINAL_CODES 对齐）。
    pub fn is_final(self) -> bool {
        matches!(
            self,
            Self::NotFound
                | Self::BadInput
                | Self::PlatformBlocked
                | Self::RateLimited
                | Self::NeedLogin
        )
    }

    /// 失败后临时暂停该后端的时长；None 表示不暂停。
    pub fn backend_pause_ttl(self) -> Option<Duration> {
        match self {
            Self::Timeout => Some(Duration::from_secs(60)),
            Self::UpstreamBroken => Some(Duration::from_secs(120)),
            Self::NeedSetup | Self::NeedLogin => Some(Duration::from_secs(60)),
            _ => None,
        }
    }
}

/// 渠道执行错误，携带统一错误码、可读消息、建议与可选重试等待秒数。
#[derive(Debug, Clone)]
pub struct ReachError {
    pub code: ErrorCode,
    pub message: String,
    pub hint: Option<String>,
    pub retry_after_seconds: Option<u64>,
}

impl ReachError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            hint: None,
            retry_after_seconds: None,
        }
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn with_retry_after(mut self, seconds: u64) -> Self {
        self.retry_after_seconds = Some(seconds);
        self
    }

    pub fn bad_input(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::BadInput, message)
    }

    pub fn to_info(&self) -> ErrorInfo {
        let mut hint = self
            .hint
            .clone()
            .unwrap_or_else(|| self.code.default_hint().to_string());
        if let Some(secs) = self.retry_after_seconds {
            hint = format!("{} 请在约 {} 秒后重试。", hint, secs);
        }
        ErrorInfo {
            code: self.code,
            message: self.message.clone(),
            hint,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ErrorInfo {
    pub code: ErrorCode,
    pub message: String,
    pub hint: String,
}

/// 单条规范化结果。缺失字段序列化为 null（与 Agent-Reach 一致）。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ReachItem {
    pub title: Option<String>,
    pub url: Option<String>,
    pub author: Option<String>,
    pub published_at: Option<String>,
    pub text: Option<String>,
    pub raw: Option<Value>,
}

impl ReachItem {
    pub fn new() -> Self {
        Self::default()
    }

    fn clean(value: Option<String>) -> Option<String> {
        value.and_then(|s| {
            let t = s.trim();
            if t.is_empty() {
                None
            } else {
                Some(t.to_string())
            }
        })
    }

    pub fn opt_title(mut self, value: Option<String>) -> Self {
        self.title = Self::clean(value);
        self
    }

    pub fn opt_url(mut self, value: Option<String>) -> Self {
        self.url = Self::clean(value);
        self
    }

    pub fn opt_author(mut self, value: Option<String>) -> Self {
        self.author = Self::clean(value);
        self
    }

    pub fn opt_published_at(mut self, value: Option<String>) -> Self {
        self.published_at = Self::clean(value);
        self
    }

    pub fn opt_text(mut self, value: Option<String>) -> Self {
        self.text = value.filter(|s| !s.trim().is_empty());
        self
    }

    pub fn opt_raw(mut self, value: Option<Value>) -> Self {
        self.raw = value;
        self
    }

    pub fn raw(mut self, value: Value) -> Self {
        self.raw = Some(value);
        self
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Attempt {
    pub backend: String,
    pub result: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub skipped: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_seconds: Option<u64>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl Attempt {
    pub fn done(backend: &str, result: impl Into<String>) -> Self {
        Self {
            backend: backend.to_string(),
            result: result.into(),
            message: None,
            skipped: false,
            retry_after_seconds: None,
        }
    }

    pub fn failed(backend: &str, err: &ReachError) -> Self {
        Self {
            backend: backend.to_string(),
            result: err.code.as_str().to_string(),
            message: Some(err.message.clone()),
            skipped: false,
            retry_after_seconds: err.retry_after_seconds,
        }
    }

    pub fn skipped(backend: &str, result: impl Into<String>, message: impl Into<String>, retry_after_seconds: Option<u64>) -> Self {
        Self {
            backend: backend.to_string(),
            result: result.into(),
            message: Some(message.into()),
            skipped: true,
            retry_after_seconds,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Meta {
    pub elapsed_ms: u64,
    pub attempts: Vec<Attempt>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Envelope {
    pub schema_version: u32,
    pub ok: bool,
    pub channel: Option<String>,
    pub action: Option<String>,
    pub backend: Option<String>,
    pub items: Vec<ReachItem>,
    pub meta: Meta,
    pub error: Option<ErrorInfo>,
}

impl Envelope {
    pub fn ok(
        channel: &str,
        action: &str,
        backend: &str,
        items: Vec<ReachItem>,
        elapsed_ms: u64,
        attempts: Vec<Attempt>,
    ) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            ok: true,
            channel: Some(channel.to_string()),
            action: Some(action.to_string()),
            backend: Some(backend.to_string()),
            items,
            meta: Meta {
                elapsed_ms,
                attempts,
            },
            error: None,
        }
    }

    pub fn err(
        channel: Option<&str>,
        action: Option<&str>,
        elapsed_ms: u64,
        attempts: Vec<Attempt>,
        error: &ReachError,
    ) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            ok: false,
            channel: channel.map(str::to_string),
            action: action.map(str::to_string),
            backend: None,
            items: Vec::new(),
            meta: Meta {
                elapsed_ms,
                attempts,
            },
            error: Some(error.to_info()),
        }
    }
}

// ─── 静态规格 ──────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct ParamSpec {
    pub name: &'static str,
    pub help: &'static str,
    pub required: bool,
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub default: Value,
}

pub fn p_str(name: &'static str, help: &'static str) -> ParamSpec {
    ParamSpec {
        name,
        help,
        required: true,
        kind: "string",
        default: Value::Null,
    }
}

pub fn p_opt_str(name: &'static str, help: &'static str, default: &str) -> ParamSpec {
    ParamSpec {
        name,
        help,
        required: false,
        kind: "string",
        default: Value::String(default.to_string()),
    }
}

pub fn p_opt_int(name: &'static str, help: &'static str, default: i64) -> ParamSpec {
    ParamSpec {
        name,
        help,
        required: false,
        kind: "integer",
        default: json!(default),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ActionSpec {
    pub name: &'static str,
    pub help: &'static str,
    pub params: Vec<ParamSpec>,
    /// 有序后端列表；失败时按顺序回退。
    pub backends: Vec<&'static str>,
    /// 设置页「检测」使用的参数（None 表示该动作不支持实测）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live_test: Option<Value>,
}

impl ActionSpec {
    pub fn timeout(&self) -> Duration {
        Duration::from_secs(30)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ChannelSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub level: &'static str,
    /// 能力边界/限制说明（展示给用户与模型）。
    pub note: &'static str,
    pub actions: Vec<ActionSpec>,
}

impl ChannelSpec {
    pub fn action(&self, name: &str) -> Option<&ActionSpec> {
        self.actions.iter().find(|a| a.name == name)
    }
}

// ─── 参数校验 ──────────────────────────────────────────────

/// 按 `ActionSpec` 校验并补全默认参数。未知参数直接拒绝，避免模型传错字段被静默忽略。
pub fn validate_args(
    action: &ActionSpec,
    args: &Value,
) -> Result<Map<String, Value>, ReachError> {
    let obj = match args {
        Value::Null => Map::new(),
        Value::Object(map) => map.clone(),
        _ => {
            return Err(ReachError::bad_input(
                "args 必须是 JSON 对象，例如 {\"query\":\"...\"}",
            ))
        }
    };

    let allowed: HashSet<&str> = action.params.iter().map(|p| p.name).collect();
    let unknown: Vec<&String> = obj
        .keys()
        .filter(|k| !allowed.contains(k.as_str()))
        .collect();
    if !unknown.is_empty() {
        let mut names: Vec<&str> = unknown.iter().map(|s| s.as_str()).collect();
        names.sort_unstable();
        return Err(ReachError::bad_input(format!(
            "未知参数：{}；{} 支持的参数：{}",
            names.join(", "),
            action.name,
            if allowed.is_empty() {
                "无".to_string()
            } else {
                let mut all: Vec<&str> = allowed.iter().copied().collect();
                all.sort_unstable();
                all.join(", ")
            }
        )));
    }

    let mut clean = Map::new();
    for p in &action.params {
        let raw = match obj.get(p.name) {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => {
                let t = s.trim();
                if t.is_empty() {
                    None
                } else {
                    Some(Value::String(t.to_string()))
                }
            }
            Some(v) => Some(v.clone()),
        };

        let value = match raw {
            None => {
                if p.required {
                    return Err(ReachError::bad_input(format!(
                        "缺少必填参数：{}",
                        p.name
                    )));
                }
                if p.default.is_null() {
                    continue;
                }
                p.default.clone()
            }
            Some(v) => match p.kind {
                "string" => match v {
                    Value::String(s) => Value::String(s),
                    _ => {
                        return Err(ReachError::bad_input(format!(
                            "{} 必须是字符串",
                            p.name
                        )))
                    }
                },
                "integer" => {
                    let n = match v {
                        Value::Number(n) => n.as_i64().ok_or_else(|| {
                            ReachError::bad_input(format!("{} 必须是整数", p.name))
                        })?,
                        Value::String(s) => s.parse::<i64>().map_err(|_| {
                            ReachError::bad_input(format!("{} 必须是整数", p.name))
                        })?,
                        _ => {
                            return Err(ReachError::bad_input(format!(
                                "{} 必须是整数",
                                p.name
                            )))
                        }
                    };
                    if (p.name == "limit" || p.name == "page") && n < 1 {
                        return Err(ReachError::bad_input(format!(
                            "{} 必须是正整数",
                            p.name
                        )));
                    }
                    json!(n)
                }
                _ => v,
            },
        };
        clean.insert(p.name.to_string(), value);
    }
    Ok(clean)
}

pub fn arg_str(args: &Map<String, Value>, key: &str) -> Result<String, ReachError> {
    args.get(key)
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ReachError::bad_input(format!("缺少参数：{key}")))
}

pub fn arg_usize(args: &Map<String, Value>, key: &str, default: usize) -> usize {
    args.get(key)
        .and_then(|v| v.as_i64())
        .map(|n| n.max(0) as usize)
        .unwrap_or(default)
}
