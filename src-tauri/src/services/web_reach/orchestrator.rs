//! 渠道动作编排：参数校验 → 冷却/健康检查 → 有序后端回退 → 统一信封。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::channels;
use super::model::{
    validate_args, Attempt, Envelope, ErrorCode, ReachError, ReachItem,
};
use super::public_web;
use crate::database::Database;
use crate::services::web_search;

const RATE_LIMIT_COOLDOWN_SECS: u64 = 3600;

#[derive(Debug, Clone, Copy)]
pub struct ExecuteOptions {
    /// 显式用户「检测」可绕过冷却；Agent 调用不可绕过。
    pub bypass_cooldown: bool,
    /// 仅检测命令可忽略总开关（设置页允许先探测再开启）。
    pub ignore_enabled: bool,
}

impl ExecuteOptions {
    pub fn normal() -> Self {
        Self {
            bypass_cooldown: false,
            ignore_enabled: false,
        }
    }

    pub fn probe() -> Self {
        Self {
            bypass_cooldown: true,
            ignore_enabled: true,
        }
    }
}

#[derive(Default)]
struct HealthState {
    /// channel → (到期时间, 总秒数)
    cooldowns: HashMap<String, (Instant, u64)>,
    /// (channel, action, backend) → (到期时间, 错误码, 消息, 总秒数)
    paused: HashMap<(String, String, String), (Instant, ErrorCode, String, u64)>,
}

fn health() -> &'static Mutex<HealthState> {
    static HEALTH: OnceLock<Mutex<HealthState>> = OnceLock::new();
    HEALTH.get_or_init(|| Mutex::new(HealthState::default()))
}

fn cooldown_remaining(channel: &str) -> Option<u64> {
    let Ok(mut guard) = health().lock() else {
        return None;
    };
    let now = Instant::now();
    if let Some((until, _)) = guard.cooldowns.get(channel).copied() {
        if until > now {
            return Some(until.duration_since(now).as_secs().max(1));
        }
        guard.cooldowns.remove(channel);
    }
    None
}

fn set_cooldown(channel: &str, seconds: u64) {
    if let Ok(mut guard) = health().lock() {
        guard.cooldowns.insert(
            channel.to_string(),
            (Instant::now() + Duration::from_secs(seconds), seconds),
        );
    }
}

fn pause_backend(channel: &str, action: &str, backend: &str, err: &ReachError) {
    let Some(ttl) = err.code.backend_pause_ttl() else {
        return;
    };
    let secs = ttl.as_secs();
    if let Ok(mut guard) = health().lock() {
        guard.paused.insert(
            (
                channel.to_string(),
                action.to_string(),
                backend.to_string(),
            ),
            (
                Instant::now() + ttl,
                err.code,
                err.message.clone(),
                secs,
            ),
        );
    }
}

fn paused_info(channel: &str, action: &str, backend: &str) -> Option<(u64, ErrorCode, String)> {
    let Ok(mut guard) = health().lock() else {
        return None;
    };
    let key = (
        channel.to_string(),
        action.to_string(),
        backend.to_string(),
    );
    let now = Instant::now();
    if let Some((until, code, message, _)) = guard.paused.get(&key) {
        if *until > now {
            return Some((
                until.duration_since(now).as_secs().max(1),
                *code,
                message.clone(),
            ));
        }
        guard.paused.remove(&key);
    }
    None
}

fn mark_backend_healthy(channel: &str, action: &str, backend: &str) {
    if let Ok(mut guard) = health().lock() {
        guard
            .paused
            .remove(&(channel.to_string(), action.to_string(), backend.to_string()));
    }
}

pub(crate) fn channel_cooldown_remaining(channel: &str) -> Option<u64> {
    cooldown_remaining(channel)
}

async fn call_backend(
    db: &Database,
    backend: &str,
    channel: &str,
    action: &str,
    args: &serde_json::Map<String, Value>,
    timeout: Duration,
) -> Result<Vec<ReachItem>, ReachError> {
    if backend == "public-web" {
        return public_web::attempt(db, channel, action, args, timeout).await;
    }
    channels::run(db, channel, backend, action, args, timeout).await
}

fn choose_error(errors: Vec<ReachError>, cached: Vec<ReachError>) -> ReachError {
    let mut all = errors;
    if all.is_empty() {
        all = cached;
    }
    if all.is_empty() {
        return ReachError::new(ErrorCode::NeedSetup, "没有可用的渠道后端");
    }
    if let Some(final_err) = all.iter().find(|e| e.code.is_final()) {
        return final_err.clone();
    }
    if let Some(real) = all.iter().find(|e| e.code != ErrorCode::NeedSetup) {
        return real.clone();
    }
    all.into_iter().next().unwrap_or_else(|| {
        ReachError::new(ErrorCode::UpstreamBroken, "渠道请求失败")
    })
}

pub async fn execute(
    db: &Database,
    channel: &str,
    action: &str,
    args: &Value,
    opts: &ExecuteOptions,
) -> Envelope {
    let started = Instant::now();
    let elapsed = |start: Instant| start.elapsed().as_millis() as u64;
    let channel_name = channel.trim().to_ascii_lowercase();
    let action_name = action.trim().to_ascii_lowercase();

    if !opts.ignore_enabled && !super::is_enabled(db) {
        let err = ReachError::new(ErrorCode::NeedSetup, "互联网渠道未启用").with_hint(
            "请先在「设置 → AI 助手 → 互联网渠道」打开总开关，再调用 web_reach。",
        );
        return Envelope::err(
            Some(&channel_name),
            Some(&action_name),
            elapsed(started),
            Vec::new(),
            &err,
        );
    }

    let Some(spec) = channels::find_spec(&channel_name) else {
        let valid = channels::all_specs()
            .iter()
            .map(|s| s.name)
            .collect::<Vec<_>>()
            .join(", ");
        let err = ReachError::bad_input(format!(
            "未知渠道：{channel_name}；可用渠道：{valid}"
        ));
        return Envelope::err(
            Some(&channel_name),
            None,
            elapsed(started),
            Vec::new(),
            &err,
        );
    };

    let Some(action_spec) = spec.action(&action_name) else {
        let valid = spec
            .actions
            .iter()
            .map(|a| a.name)
            .collect::<Vec<_>>()
            .join(", ");
        let err = ReachError::bad_input(format!(
            "渠道 {} 不支持动作：{action_name}；可用动作：{valid}",
            spec.name
        ));
        return Envelope::err(
            Some(&spec.name),
            Some(&action_name),
            elapsed(started),
            Vec::new(),
            &err,
        );
    };

    let clean = match validate_args(action_spec, args) {
        Ok(clean) => clean,
        Err(err) => {
            return Envelope::err(
                Some(&spec.name),
                Some(&action_name),
                elapsed(started),
                Vec::new(),
                &err,
            )
        }
    };

    if !opts.bypass_cooldown {
        if let Some(secs) = cooldown_remaining(&spec.name) {
            let err = ReachError::new(ErrorCode::RateLimited, "该渠道处于限流冷却中")
                .with_retry_after(secs);
            return Envelope::err(
                Some(&spec.name),
                Some(&action_name),
                elapsed(started),
                Vec::new(),
                &err,
            );
        }
    }

    let deadline = started + action_spec.timeout();
    let mut attempts: Vec<Attempt> = Vec::new();
    let mut errors: Vec<ReachError> = Vec::new();
    let mut cached_errors: Vec<ReachError> = Vec::new();

    for &backend in &action_spec.backends {
        if !opts.bypass_cooldown {
            if let Some((secs, code, message)) =
                paused_info(&spec.name, &action_name, backend)
            {
                let cached = ReachError::new(
                    code,
                    format!("{backend} 暂时不可用：{message}"),
                )
                .with_retry_after(secs);
                attempts.push(Attempt::skipped(
                    backend,
                    code.as_str(),
                    message,
                    Some(secs),
                ));
                cached_errors.push(cached);
                continue;
            }
        }

        if backend == "public-web" && !web_search::is_enabled(db) {
            attempts.push(Attempt::skipped(
                backend,
                "SKIPPED",
                "网络检索未启用，跳过公开网页回退",
                None,
            ));
            continue;
        }

        let now = Instant::now();
        if now >= deadline {
            let err = ReachError::new(ErrorCode::Timeout, "渠道动作超时");
            attempts.push(Attempt::failed(backend, &err));
            errors.push(err);
            break;
        }
        let remaining = deadline.saturating_duration_since(now);
        let outcome = match tokio::time::timeout(
            remaining,
            call_backend(db, backend, &spec.name, &action_name, &clean, remaining),
        )
        .await
        {
            Ok(result) => result,
            Err(_) => Err(ReachError::new(ErrorCode::Timeout, "渠道动作超时")),
        };

        match outcome {
            Ok(items) => {
                attempts.push(Attempt::done(backend, "ok"));
                mark_backend_healthy(&spec.name, &action_name, backend);
                return Envelope::ok(
                    &spec.name,
                    &action_name,
                    backend,
                    items,
                    elapsed(started),
                    attempts,
                );
            }
            Err(err) => {
                attempts.push(Attempt::failed(backend, &err));
                if err.code == ErrorCode::RateLimited {
                    set_cooldown(&spec.name, RATE_LIMIT_COOLDOWN_SECS);
                }
                pause_backend(&spec.name, &action_name, backend, &err);
                let is_final = err.code.is_final();
                errors.push(err);
                if is_final {
                    break;
                }
            }
        }
    }

    let chosen = choose_error(errors, cached_errors);
    Envelope::err(
        Some(&spec.name),
        Some(&action_name),
        elapsed(started),
        attempts,
        &chosen,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choose_error_prefers_final_then_non_setup() {
        let final_err = ReachError::new(ErrorCode::RateLimited, "limited");
        let broken = ReachError::new(ErrorCode::UpstreamBroken, "broken");
        let setup = ReachError::new(ErrorCode::NeedSetup, "setup");
        let chosen = choose_error(
            vec![setup.clone(), broken.clone(), final_err.clone()],
            Vec::new(),
        );
        assert_eq!(chosen.code, ErrorCode::RateLimited);
        let chosen = choose_error(vec![setup.clone(), broken.clone()], Vec::new());
        assert_eq!(chosen.code, ErrorCode::UpstreamBroken);
        let chosen = choose_error(Vec::new(), vec![broken.clone()]);
        assert_eq!(chosen.code, ErrorCode::UpstreamBroken);
        let chosen = choose_error(vec![setup], Vec::new());
        assert_eq!(chosen.code, ErrorCode::NeedSetup);
    }

    #[test]
    fn cooldown_and_pause_state_roundtrip() {
        let channel = "__web_reach_test_channel__";
        assert!(cooldown_remaining(channel).is_none());
        set_cooldown(channel, 60);
        assert!(cooldown_remaining(channel).is_some());

        let err = ReachError::new(ErrorCode::Timeout, "timeout");
        pause_backend(channel, "search", "backend-a", &err);
        assert!(paused_info(channel, "search", "backend-a").is_some());
        mark_backend_healthy(channel, "search", "backend-a");
        assert!(paused_info(channel, "search", "backend-a").is_none());
    }
}
