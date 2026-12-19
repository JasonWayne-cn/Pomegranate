//! Automations：定时 Agent 任务。
//!
//! 调度表达式三种：
//! - `once:YYYY-MM-DD HH:MM`（也接受 `YYYY-MM-DDTHH:MM`）
//! - `every:N`：每 N 分钟
//! - 标准 5 字段 cron：`分 时 日 月 周`，支持 `*`、`*/n`、`a-b`、`a-b/n`、逗号列表
//!
//! 任务只负责“到点入队执行”：调度循环 `run_scheduler` 每 30s 查到期任务，
//! 先更新 last/next run 再异步执行 `chat_stream_with_skills`（写入会话）。

use chrono::{DateTime, Datelike, Duration, Local, NaiveDateTime, TimeZone, Timelike};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::database::automations::AiAutomation;
use crate::error::AppError;
use crate::services::ai::AiService;
use crate::state::AppState;

const TS_FMT: &str = "%Y-%m-%d %H:%M:%S";

fn fmt_ts(dt: DateTime<Local>) -> String {
    dt.format(TS_FMT).to_string()
}

fn parse_once(value: &str) -> Option<DateTime<Local>> {
    let v = value.trim();
    for fmt in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M", "%Y-%m-%dT%H:%M"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(v, fmt) {
            return Local.from_local_datetime(&naive).single();
        }
    }
    None
}

/// 解析 cron 字段为允许值列表
fn parse_cron_field(expr: &str, min: u32, max: u32) -> Result<Vec<u32>, AppError> {
    let mut values = Vec::new();
    for part in expr.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return Err(AppError::InvalidInput(format!("cron 字段为空: {expr}")));
        }
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => {
                let step: u32 = s
                    .parse()
                    .map_err(|_| AppError::InvalidInput(format!("cron 步长非法: {part}")))?;
                if step == 0 {
                    return Err(AppError::InvalidInput(format!("cron 步长不能为 0: {part}")));
                }
                (r, step)
            }
            None => (part, 1),
        };
        let (start, end) = if range == "*" {
            (min, max)
        } else if let Some((a, b)) = range.split_once('-') {
            let a: u32 = a
                .parse()
                .map_err(|_| AppError::InvalidInput(format!("cron 范围非法: {part}")))?;
            let b: u32 = b
                .parse()
                .map_err(|_| AppError::InvalidInput(format!("cron 范围非法: {part}")))?;
            (a, b)
        } else {
            let v: u32 = range
                .parse()
                .map_err(|_| AppError::InvalidInput(format!("cron 数值非法: {part}")))?;
            (v, v)
        };
        if start < min || end > max || start > end {
            return Err(AppError::InvalidInput(format!(
                "cron 字段超出范围[{min},{max}]: {part}"
            )));
        }
        let mut v = start;
        while v <= end {
            values.push(v);
            v += step;
        }
    }
    values.sort_unstable();
    values.dedup();
    Ok(values)
}

struct CronSpec {
    minutes: Vec<u32>,
    hours: Vec<u32>,
    doms: Vec<u32>,
    months: Vec<u32>,
    dows: Vec<u32>,
    dom_any: bool,
    dow_any: bool,
}

fn parse_cron(expr: &str) -> Result<CronSpec, AppError> {
    let parts: Vec<&str> = expr.split_whitespace().collect();
    if parts.len() != 5 {
        return Err(AppError::InvalidInput(format!(
            "cron 需要 5 个字段（分 时 日 月 周），收到 {} 个: {expr}",
            parts.len()
        )));
    }
    let minutes = parse_cron_field(parts[0], 0, 59)?;
    let hours = parse_cron_field(parts[1], 0, 23)?;
    let doms = parse_cron_field(parts[2], 1, 31)?;
    let months = parse_cron_field(parts[3], 1, 12)?;
    let raw_dows = parse_cron_field(parts[4], 0, 7)?;
    let dows: Vec<u32> = raw_dows
        .into_iter()
        .map(|d| if d == 7 { 0 } else { d })
        .collect();
    Ok(CronSpec {
        minutes,
        hours,
        doms,
        months,
        dows,
        dom_any: parts[2].trim() == "*",
        dow_any: parts[4].trim() == "*",
    })
}

impl CronSpec {
    fn matches(&self, dt: DateTime<Local>) -> bool {
        if !self.minutes.contains(&dt.minute())
            || !self.hours.contains(&dt.hour())
            || !self.months.contains(&dt.month())
        {
            return false;
        }
        let dom_match = self.doms.contains(&dt.day());
        let dow_match = self.dows.contains(&dt.weekday().num_days_from_sunday());
        if self.dom_any && self.dow_any {
            true
        } else if self.dom_any {
            dow_match
        } else if self.dow_any {
            dom_match
        } else {
            dom_match || dow_match
        }
    }
}

/// 计算 `after` 之后的下一个触发时间；返回本地时间字符串。
/// - `once`：若时间已过返回 None
/// - cron：最多向后搜索 366 天
pub fn next_run_after(schedule: &str, after: DateTime<Local>) -> Result<Option<String>, AppError> {
    let s = schedule.trim();
    if let Some(rest) = s.strip_prefix("every:") {
        let minutes: u64 = rest
            .trim()
            .parse()
            .map_err(|_| AppError::InvalidInput(format!("every 分钟数非法: {schedule}")))?;
        if minutes == 0 || minutes > 60 * 24 * 31 {
            return Err(AppError::InvalidInput(
                "every 间隔需在 1..43200 分钟之间".into(),
            ));
        }
        return Ok(Some(fmt_ts(after + Duration::minutes(minutes as i64))));
    }
    if let Some(rest) = s.strip_prefix("once:") {
        let Some(at) = parse_once(rest) else {
            return Err(AppError::InvalidInput(format!(
                "once 时间格式非法（应为 YYYY-MM-DD HH:MM）: {schedule}"
            )));
        };
        if at <= after {
            return Ok(None);
        }
        return Ok(Some(fmt_ts(at)));
    }
    // cron
    let spec = parse_cron(s)?;
    let mut cursor = (after + Duration::minutes(1))
        .with_second(0)
        .and_then(|d| d.with_nanosecond(0))
        .unwrap_or(after + Duration::minutes(1));
    let limit = cursor + Duration::days(366);
    while cursor <= limit {
        if spec.matches(cursor) {
            return Ok(Some(fmt_ts(cursor)));
        }
        cursor += Duration::minutes(1);
    }
    Ok(None)
}

/// 校验表达式并返回下次执行时间（enabled 时不应为 None）
fn validate_schedule(schedule: &str, enabled: bool) -> Result<Option<String>, AppError> {
    let next = next_run_after(schedule, Local::now())?;
    if enabled && next.is_none() {
        return Err(AppError::InvalidInput(
            "调度表达式在将来没有触发时间（once 时间可能已过）".into(),
        ));
    }
    Ok(next)
}

pub fn create_automation(
    db: &crate::database::Database,
    name: &str,
    prompt: &str,
    schedule: &str,
    conversation_id: Option<i64>,
    model_id: Option<i64>,
    enabled: bool,
) -> Result<AiAutomation, AppError> {
    if name.trim().is_empty() {
        return Err(AppError::InvalidInput("自动化任务名称不能为空".into()));
    }
    if prompt.trim().is_empty() {
        return Err(AppError::InvalidInput("自动化任务提示词不能为空".into()));
    }
    let next = validate_schedule(schedule, enabled)?;
    db.create_ai_automation(
        name.trim(),
        prompt.trim(),
        schedule.trim(),
        conversation_id,
        model_id,
        enabled,
        next.as_deref(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn update_automation(
    db: &crate::database::Database,
    id: i64,
    name: Option<&str>,
    prompt: Option<&str>,
    schedule: Option<&str>,
    enabled: Option<bool>,
    conversation_id: Option<Option<i64>>,
    model_id: Option<Option<i64>>,
) -> Result<AiAutomation, AppError> {
    let existing = db
        .get_ai_automation(id)?
        .ok_or_else(|| AppError::NotFound(format!("自动化任务 {id} 不存在")))?;
    let new_schedule = schedule.map(str::trim).unwrap_or(&existing.schedule);
    let new_enabled = enabled.unwrap_or(existing.enabled);
    let next = validate_schedule(new_schedule, new_enabled)?;
    db.update_ai_automation(
        id,
        name.map(str::trim),
        prompt.map(str::trim),
        Some(new_schedule),
        Some(new_enabled),
        conversation_id,
        model_id,
        Some(next.as_deref()),
    )?;
    db.get_ai_automation(id)?
        .ok_or_else(|| AppError::NotFound(format!("自动化任务 {id} 不存在")))
}

/// 一次性执行一个自动化任务：把 prompt 送入会话（复用 Agent 工具循环）。
pub async fn execute_automation(
    app: &AppHandle,
    automation: &AiAutomation,
) -> Result<i64, AppError> {
    let state = app
        .try_state::<AppState>()
        .ok_or_else(|| AppError::Custom("AppState 未就绪".into()))?;
    let db = state.db.clone();

    let conversation_id = match automation.conversation_id {
        Some(cid) if db.get_ai_conversation(cid).is_ok() => cid,
        _ => {
            let model_id = match automation.model_id {
                Some(mid) => mid,
                None => db.get_default_ai_model()?.id,
            };
            let conv = db.create_ai_conversation(
                &format!("[自动] {}", automation.name),
                model_id,
                None,
            )?;
            conv.id
        }
    };

    // 复用 send_ai_message 的取消通道语义
    let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
    if let Ok(mut map) = state.ai_cancel.lock() {
        map.insert(conversation_id, cancel_tx);
    }
    if let Ok(mut cancelled) = state.ai_cancelled.lock() {
        cancelled.remove(&conversation_id);
    }

    let result = AiService::chat_stream_with_skills(
        app.clone(),
        &db,
        conversation_id,
        &automation.prompt,
        cancel_rx,
    )
    .await;

    if let Ok(mut map) = state.ai_cancel.lock() {
        map.remove(&conversation_id);
    }
    let _ = app.emit(
        "ai:automation_run",
        serde_json::json!({
            "automationId": automation.id,
            "conversationId": conversation_id,
            "ok": result.is_ok(),
            "error": result.as_ref().err().map(|e| e.to_string()),
        }),
    );
    result.map(|_| conversation_id)
}

/// 检查并执行全部到期任务（调度循环每轮调用）
pub async fn run_due_automations(app: &AppHandle) -> usize {
    let Some(state) = app.try_state::<AppState>() else {
        return 0;
    };
    let now = fmt_ts(Local::now());
    let due = match state.db.list_due_ai_automations(&now) {
        Ok(list) => list,
        Err(e) => {
            log::warn!("[automations] 查询到期任务失败: {e}");
            return 0;
        }
    };
    let mut count = 0;
    for auto in due {
        // 先推进调度状态并落库，避免同一分钟内重复触发
        let next = match next_run_after(&auto.schedule, Local::now()) {
            Ok(n) => n,
            Err(e) => {
                log::warn!("[automations] 任务 {} 调度计算失败: {e}", auto.id);
                let _ = state.db.mark_ai_automation_run(auto.id, &now, None);
                continue;
            }
        };
        if let Err(e) = state.db.mark_ai_automation_run(auto.id, &now, next.as_deref()) {
            log::warn!("[automations] 任务 {} 状态更新失败: {e}", auto.id);
            continue;
        }
        let app_clone = app.clone();
        let auto_clone = auto.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(e) = execute_automation(&app_clone, &auto_clone).await {
                log::warn!("[automations] 任务 {} 执行失败: {e}", auto_clone.id);
            }
        });
        count += 1;
    }
    count
}

/// 调度循环：每 30 秒检查一次到期任务
pub async fn run_scheduler(app: AppHandle) {
    log::info!("[automations] 调度器已启动");
    loop {
        let _ = run_due_automations(&app).await;
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
    }
}

/// 供命令层返回的执行结果
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationRunResult {
    pub conversation_id: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(y, mo, d, h, mi, 0)
            .single()
            .expect("合法本地时间")
    }

    #[test]
    fn every_minutes_schedule() {
        let now = local(2026, 1, 1, 10, 0);
        let next = next_run_after("every:15", now).unwrap().unwrap();
        assert_eq!(next, "2026-01-01 10:15:00");
        assert!(next_run_after("every:0", now).is_err());
        assert!(next_run_after("every:abc", now).is_err());
    }

    #[test]
    fn once_schedule_past_and_future() {
        let now = local(2026, 1, 1, 10, 0);
        assert!(next_run_after("once:2026-01-01 09:00", now).unwrap().is_none());
        let next = next_run_after("once:2026-01-02 08:30", now).unwrap().unwrap();
        assert_eq!(next, "2026-01-02 08:30:00");
        assert!(next_run_after("once:bad-time", now).is_err());
    }

    #[test]
    fn cron_every_15_minutes() {
        let now = local(2026, 1, 1, 10, 7);
        let next = next_run_after("*/15 * * * *", now).unwrap().unwrap();
        assert_eq!(next, "2026-01-01 10:15:00");
    }

    #[test]
    fn cron_weekday_workday() {
        // 2026-01-03 是周六；下一个工作日 9:00 应为周一 2026-01-05 09:00
        let now = local(2026, 1, 3, 10, 0);
        let next = next_run_after("0 9 * * 1-5", now).unwrap().unwrap();
        assert_eq!(next, "2026-01-05 09:00:00");
    }

    #[test]
    fn cron_invalid_fields_rejected() {
        let now = local(2026, 1, 1, 10, 0);
        assert!(next_run_after("60 * * * *", now).is_err());
        assert!(next_run_after("* * * *", now).is_err());
        assert!(next_run_after("a b c d e", now).is_err());
    }

    #[test]
    fn cron_day_of_month_matches() {
        let now = local(2026, 1, 1, 0, 0);
        let next = next_run_after("30 8 15 * *", now).unwrap().unwrap();
        assert_eq!(next, "2026-01-15 08:30:00");
    }
}
