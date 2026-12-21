//! 模型服务 —— 本项目与 ai-profile crate 的接缝。
//!
//! | ai-profile crate | 本项目（这里 + `services/ai.rs` + provider_registry） |
//! |---|---|
//! | 预置（服务商、地址、模型候选、静态限额） | `ai_models` 表的存储、密钥加密 |
//! | 端点拼接、模型清单清洗、零成本验证 | 对话（OpenAI 兼容 / Anthropic / Ollama 原生） |
//! | ai.profile 解析与生成（单条 + 打包） | 本项目配置信封 |
//!
//! 加服务商、加模型、改默认 model → 去 ai-profile 仓库改，这里只升依赖。

use std::sync::OnceLock;

use ai_profile::client::{ServiceConfig, Verifier, VerifyOk};
use ai_profile::{Protocol, ProviderPreset, VerifyError};
use serde::Serialize;

use crate::error::AppError;

// ─────────────────────────── 预置 ───────────────────────────

/// 界面可选的服务商预置：crate 全量，顺序保持 crate 的（同组连续）。
///
/// 唯一的改动：Anthropic 官方档在 crate 里不带地址（「调用方据此隐藏输入框」），
/// 而本项目的 `ai_models.api_url` 是必填列、表单也一直显示地址 —— 补上官方默认地址。
pub fn presets() -> Vec<ProviderPreset> {
    ai_profile::presets()
        .iter()
        .map(|p| {
            let mut p = *p;
            if p.protocol == Protocol::Anthropic && p.base_url.is_none() && !p.match_hosts.is_empty() {
                p.base_url = Some(Protocol::Anthropic.default_base_url());
            }
            p
        })
        .collect()
}

/// 按 key 取预置；key 不认识时返回 None（界面按「自定义」处理）。
fn preset(key: &str) -> Option<&'static ProviderPreset> {
    ai_profile::preset_by_key(key)
}

/// 这条配置走哪种协议。key 不认识（旧数据 / 手改过）按 OpenAI 兼容。
pub fn protocol_of(provider_key: &str) -> Protocol {
    preset(provider_key).map_or(Protocol::OpenAiCompatible, |p| p.protocol)
}

/// 是否本机推理服务（Ollama / LM Studio / vLLM）：请求绕开系统代理 —— Clash 等会劫持本地包。
pub fn is_local(provider_key: &str) -> bool {
    preset(provider_key).is_some_and(|p| p.is_local)
}

// ─────────────────────────── 零成本验证（「获取」） ───────────────────────────

/// 验证结果。`ok: false` 不是 Command 失败 —— 端点连不上本身就是验证的结果，
/// 结构化原因交给界面给出动作（一键改用建议地址、载入可用清单……），而不是一行红字。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifyOutcome {
    pub ok: bool,
    /// 成功时：往返耗时 / 已清洗的模型清单 / 端点上报的限额
    pub result: Option<VerifyOk>,
    /// 失败时的结构化原因（`code` 判别）
    pub error: Option<VerifyError>,
    /// 失败能否靠改配置解决；`false` 只在网络不通时 —— 该给「重试」而不是「去修改」
    pub actionable: bool,
}

/// 两个进程级共享的验证器：走系统代理的（云端）与不走代理的（本机服务）。
fn verifier(local: bool) -> Result<&'static Verifier, AppError> {
    static PROXIED: OnceLock<Verifier> = OnceLock::new();
    static DIRECT: OnceLock<Verifier> = OnceLock::new();
    let cell = if local { &DIRECT } else { &PROXIED };
    if let Some(v) = cell.get() {
        return Ok(v);
    }
    let mut builder = ai_profile::reqwest::Client::builder();
    if local {
        builder = builder.no_proxy();
    }
    let v = Verifier::from_builder(builder)
        .map_err(|e| AppError::Custom(format!("初始化验证客户端失败: {e}")))?;
    Ok(cell.get_or_init(|| v))
}

/// 用 `/models` 零成本验证地址与密钥，顺带拿回已清洗的模型清单与端点上报的限额。
pub async fn verify(
    provider_key: &str,
    api_url: &str,
    api_key: Option<&str>,
    model: &str,
) -> Result<VerifyOutcome, AppError> {
    let base = api_url.trim();
    if base.is_empty() {
        return Err(AppError::InvalidInput("API 地址不能为空".into()));
    }
    let cfg = ServiceConfig::new(protocol_of(provider_key), base)
        .with_api_key(api_key.map(str::trim).unwrap_or(""))
        .with_model(model.trim());
    Ok(match verifier(is_local(provider_key))?.verify(cfg).await {
        Ok(ok) => VerifyOutcome {
            ok: true,
            result: Some(ok),
            error: None,
            actionable: true,
        },
        Err(e) => VerifyOutcome {
            ok: false,
            result: None,
            actionable: e.is_actionable(),
            error: Some(e),
        },
    })
}

// ─────────────────────────── ai.profile ───────────────────────────

/// 解析出的一条配置，已换成本项目 `ai_models` 的字段口径。
///
/// 🔴 含明文密钥：只经 IPC 回给「导入配置」弹窗，别写日志。
#[derive(Debug, Clone, Serialize)]
pub struct ImportedAiModel {
    pub name: String,
    /// crate 预置 key（按地址反推，认不出是「OpenAI 兼容自定义」）
    pub provider: String,
    pub api_url: String,
    pub api_key: Option<String>,
    pub model_id: String,
}

/// [`parse_ai_profile`] 的结果。
#[derive(Debug, Clone, Serialize)]
pub struct ImportedAiModels {
    pub models: Vec<ImportedAiModel>,
    /// 跳过的条数：设备绑定的 OAuth 档案，以及来源没给模型名、也推断不出的
    pub skipped: usize,
    pub bundle: bool,
}

/// 解析 ai.profile（单条或打包）并换成本项目字段。解析失败返回 crate 的中文原因。
///
/// 协议照来源保留：Anthropic 协议的反推成 `anthropic_official`（官方地址 / 没给地址）或
/// `claude_code`（其它地址，即中转）。
pub fn parse_ai_profile(text: &str) -> Result<ImportedAiModels, AppError> {
    // 来源没给 model 时先留空，下面按反推出的预置补
    let parsed = ai_profile::parse_profiles(text, "")
        .map_err(|e| AppError::InvalidInput(e.to_string()))?;

    let mut models = Vec::with_capacity(parsed.profiles.len());
    let mut skipped = parsed.skipped;
    for p in parsed.profiles {
        let base = p.base_url.clone();
        let key = ai_profile::preset::infer_preset_key(
            p.protocol,
            Some(base.as_str()).filter(|b| !b.is_empty()),
        );
        let pre = presets().into_iter().find(|x| x.key == key);
        let model = if p.model.is_empty() {
            pre.as_ref().map(|x| x.model.to_string()).unwrap_or_default()
        } else {
            p.model.clone()
        };
        if model.is_empty() {
            // ai_models.model_id 必填，自定义端点没有可推断的默认
            skipped += 1;
            continue;
        }
        let api_url = if base.is_empty() {
            pre.as_ref().and_then(|x| x.base_url).unwrap_or_default().to_string()
        } else {
            base
        };
        let name = if p.name.is_empty() {
            pre.as_ref().map(|x| x.label.to_string()).unwrap_or_else(|| model.clone())
        } else {
            p.name.clone()
        };
        models.push(ImportedAiModel {
            name,
            provider: key.to_string(),
            api_url,
            api_key: Some(p.api_key.clone()).filter(|k| !k.is_empty()),
            model_id: model,
        });
    }
    if models.is_empty() {
        return Err(AppError::InvalidInput(
            "没有可导入的模型配置（来源没给模型名，或都是设备绑定的 OAuth 档案）".into(),
        ));
    }
    Ok(ImportedAiModels {
        models,
        skipped,
        bundle: parsed.bundle,
    })
}

/// 生成 ai.profile 文本（规范写法），协议按这条配置的预置 key 写。
///
/// 🔴 产物含明文密钥，由用户点「分享」触发，去向由调用方决定。
pub fn to_ai_profile(
    provider: &str,
    name: &str,
    api_url: &str,
    api_key: &str,
    model_id: &str,
) -> String {
    ai_profile::to_profile(name, protocol_of(provider), api_url, api_key, model_id)
}

// ─────────────────────────── 旧配置导入 ───────────────────────────

/// 旧版本导出的模型配置 → 本版本口径（地址按旧规则补齐、厂商 id 换成 crate key、
/// 历史默认窗口当作未设置）。
#[derive(Debug, Clone, Serialize)]
pub struct LegacyAiModelFix {
    pub provider: String,
    pub api_url: String,
    /// None = 未设置（回落端点上报 / 预置）
    pub max_context: Option<i64>,
}

pub fn fix_legacy_ai_model(
    provider: &str,
    api_url: &str,
    max_context: Option<i64>,
) -> LegacyAiModelFix {
    use crate::database::schema::LEGACY_DEFAULT_MAX_CONTEXT;
    use crate::services::legacy_api_url::{legacy_provider_key, normalize_legacy_api_url};
    LegacyAiModelFix {
        provider: legacy_provider_key(provider).to_string(),
        api_url: normalize_legacy_api_url(api_url),
        max_context: max_context.filter(|v| *v > 0 && *v != LEGACY_DEFAULT_MAX_CONTEXT),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_cover_both_protocols() {
        let all = presets();
        assert_eq!(all.len(), ai_profile::presets().len());
        assert!(all.iter().any(|p| p.key == "ollama"));
        let official = all.iter().find(|p| p.key == "anthropic_official").unwrap();
        assert_eq!(official.base_url, Some("https://api.anthropic.com/v1"));
        assert_eq!(protocol_of("claude_code"), Protocol::Anthropic);
        assert_eq!(protocol_of("deepseek"), Protocol::OpenAiCompatible);
        assert_eq!(protocol_of("旧数据里的怪 key"), Protocol::OpenAiCompatible);
    }

    #[test]
    fn parses_single_and_bundle() {
        let single = r#"{"kind":"ai.profile","v":1,"data":{"name":"DS","provider":"deepseek",
            "baseURL":"https://api.deepseek.com/v1","apiKey":"sk-1","model":"deepseek-flash"}}"#;
        let r = parse_ai_profile(single).unwrap();
        assert!(!r.bundle);
        assert_eq!(r.models[0].provider, "deepseek");
        assert_eq!(r.models[0].api_key.as_deref(), Some("sk-1"));
    }

    #[test]
    fn export_keeps_protocol() {
        let back = |text: String| parse_ai_profile(&text).unwrap().models.remove(0).provider;
        let a = to_ai_profile("claude_code", "中转", "https://relay.example.com/v1", "k", "claude-opus-5");
        assert_eq!(back(a), "claude_code");
        let o = to_ai_profile("deepseek", "DS", "https://api.deepseek.com/v1", "k", "deepseek-flash");
        assert_eq!(back(o), "deepseek");
    }

    #[test]
    fn legacy_import_fix_matches_migration() {
        let f = fix_legacy_ai_model("kimi", "https://api.moonshot.cn", Some(128_000));
        assert_eq!(f.provider, "moonshot");
        assert_eq!(f.api_url, "https://api.moonshot.cn/v1");
        assert_eq!(f.max_context, None);
        assert_eq!(fix_legacy_ai_model("ollama", "http://localhost:11434", Some(4096)).max_context, Some(4096));
    }
}
