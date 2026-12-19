//! 工具/回合生命周期 Hooks。
//!
//! 配置位置：
//! - `<data_dir>/hooks.json`
//! - `<data_dir>/plugins/<id>/hooks/hooks.json`
//!
//! 结构（参考 Open Plugins hooks 规范）：
//! ```json
//! {
//!   "hooks": {
//!     "PreToolUse": [
//!       { "matcher": "update_note|delete_note", "hooks": [ { "type": "command", "command": "node check.js" } ] }
//!     ]
//!   }
//! }
//! ```
//! 脚本从 stdin 读取 JSON 事件；退出码 2 或 stdout 输出 `{"decision":"block","reason":"..."}`
//! 表示阻断（仅 PreToolUse 生效）。其他失败只记录日志，不中断主流程。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 支持的 hook 事件
pub const EVENT_PRE_TOOL_USE: &str = "PreToolUse";
pub const EVENT_POST_TOOL_USE: &str = "PostToolUse";
pub const EVENT_TURN_END: &str = "TurnEnd";
pub const EVENT_SESSION_START: &str = "SessionStart";

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HooksFile {
    pub hooks: HashMap<String, Vec<HookMatcher>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HookMatcher {
    #[serde(default)]
    pub matcher: Option<String>,
    #[serde(default)]
    pub hooks: Vec<HookAction>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HookAction {
    #[serde(rename = "type")]
    pub kind: String,
    pub command: String,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    #[serde(default)]
    pub matcher: Option<String>,
}

/// hook 执行结果
#[derive(Debug, Clone, Default, Serialize)]
pub struct HookOutcome {
    pub blocked: Option<String>,
    pub messages: Vec<String>,
    pub ran: usize,
}

impl HookOutcome {
    fn merge(&mut self, other: HookOutcome) {
        self.ran += other.ran;
        if self.blocked.is_none() {
            self.blocked = other.blocked;
        }
        self.messages.extend(other.messages);
    }
}

/// matcher 匹配工具名：支持 `|` 分隔的多个正则；缺省匹配全部。
pub fn matcher_matches(matcher: Option<&str>, target: &str) -> bool {
    let Some(pattern) = matcher.map(str::trim).filter(|p| !p.is_empty()) else {
        return true;
    };
    if pattern == "*" {
        return true;
    }
    pattern.split('|').any(|part| {
        let part = part.trim();
        if part.is_empty() {
            return false;
        }
        match regex::Regex::new(part) {
            Ok(re) => re.is_match(target),
            Err(_) => target == part || target.contains(part),
        }
    })
}

/// 发现全部 hooks 文件
pub fn hook_files(data_dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let root = data_dir.join("hooks.json");
    if root.is_file() {
        files.push(root);
    }
    let plugins_dir = data_dir.join("plugins");
    if let Ok(entries) = std::fs::read_dir(&plugins_dir) {
        for entry in entries.flatten() {
            let candidate = entry.path().join("hooks").join("hooks.json");
            if candidate.is_file() {
                files.push(candidate);
            }
        }
    }
    files
}

/// 读取并解析全部 hooks 配置（解析失败的文件跳过并记日志）
pub fn load_hooks(data_dir: &Path) -> Vec<(String, HookAction)> {
    let mut out = Vec::new();
    for file in hook_files(data_dir) {
        let content = match std::fs::read_to_string(&file) {
            Ok(c) => c,
            Err(e) => {
                log::warn!("[hooks] 读取 {} 失败: {e}", file.display());
                continue;
            }
        };
        let parsed: HooksFile = match serde_json::from_str(&content) {
            Ok(p) => p,
            Err(e) => {
                log::warn!("[hooks] 解析 {} 失败: {e}", file.display());
                continue;
            }
        };
        for (event, matchers) in parsed.hooks {
            for m in matchers {
                for action in m.hooks {
                    // matcher 可放在 matcher 对象层或 action 层，合并为 action 上的有效 matcher
                    let mut action = action;
                    if action.matcher.is_none() {
                        action.matcher = m.matcher.clone();
                    }
                    out.push((event.clone(), action));
                }
            }
        }
    }
    out
}

/// 把命令按平台交给 shell 执行
fn shell_command(command: &str) -> tokio::process::Command {
    #[cfg(target_os = "windows")]
    {
        let mut cmd = tokio::process::Command::new("cmd");
        cmd.args(["/C", command]);
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd
    }
    #[cfg(not(target_os = "windows"))]
    {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.args(["-c", command]);
        cmd
    }
}

async fn run_action(action: &HookAction, payload: &Value) -> HookOutcome {
    let mut outcome = HookOutcome::default();
    if action.kind != "command" || action.command.trim().is_empty() {
        return outcome;
    }
    outcome.ran = 1;
    let timeout_secs = action.timeout_secs.unwrap_or(10).clamp(1, 120);
    let input = serde_json::to_vec(payload).unwrap_or_default();

    let mut cmd = shell_command(&action.command);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            log::warn!("[hooks] 启动失败 ({}): {e}", action.command);
            return outcome;
        }
    };
    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt;
        let _ = stdin.write_all(&input).await;
        let _ = stdin.shutdown().await;
    }

    let output = match tokio::time::timeout(
        std::time::Duration::from_secs(timeout_secs),
        child.wait_with_output(),
    )
    .await
    {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => {
            log::warn!("[hooks] 执行失败 ({}): {e}", action.command);
            return outcome;
        }
        Err(_) => {
            log::warn!("[hooks] 执行超时 ({}s): {}", timeout_secs, action.command);
            return outcome;
        }
    };

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let code = output.status.code().unwrap_or(-1);

    // stdout 最后一行可为 JSON：{"decision":"block","reason":"..."}
    if let Some(last) = stdout.lines().rev().find(|l| !l.trim().is_empty()) {
        if let Ok(v) = serde_json::from_str::<Value>(last.trim()) {
            if v.get("decision").and_then(|d| d.as_str()) == Some("block") {
                let reason = v
                    .get("reason")
                    .and_then(|r| r.as_str())
                    .unwrap_or("hook 阻断")
                    .to_string();
                outcome.blocked = Some(reason);
            }
            if let Some(msg) = v.get("message").and_then(|m| m.as_str()) {
                outcome.messages.push(msg.to_string());
            }
        }
    }

    // 退出码 2：约定为阻断
    if code == 2 && outcome.blocked.is_none() {
        let reason = if !stdout.trim().is_empty() {
            stdout.trim().chars().take(200).collect()
        } else if !stderr.trim().is_empty() {
            stderr.trim().chars().take(200).collect()
        } else {
            "hook 返回阻断（exit 2）".to_string()
        };
        outcome.blocked = Some(reason);
    } else if !output.status.success() && code != 2 {
        log::warn!(
            "[hooks] {} 非零退出({code}): {}",
            action.command,
            stderr.trim().chars().take(300).collect::<String>()
        );
    }
    outcome
}

/// 执行某事件下的全部匹配 hooks。
/// 对 PreToolUse，payload 必须包含 `"tool"` 字段用于 matcher 匹配。
pub async fn run_hooks(data_dir: &Path, event: &str, payload: &Value) -> HookOutcome {
    let target = payload
        .get("tool")
        .and_then(|t| t.as_str())
        .unwrap_or("");
    let mut outcome = HookOutcome::default();
    for (ev, action) in load_hooks(data_dir) {
        if ev != event {
            continue;
        }
        if !target.is_empty() && !matcher_matches(action.matcher.as_deref(), target) {
            continue;
        }
        if target.is_empty() && action.matcher.as_deref().map(|m| !m.trim().is_empty()).unwrap_or(false) {
            // 无 tool 上下文的事件（TurnEnd 等）：带 matcher 的 hook 不适用
            continue;
        }
        outcome.merge(run_action(&action, payload).await);
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matcher_matches_patterns() {
        assert!(matcher_matches(None, "update_note"));
        assert!(matcher_matches(Some(""), "update_note"));
        assert!(matcher_matches(Some("*"), "anything"));
        assert!(matcher_matches(Some("update_note|delete_note"), "delete_note"));
        assert!(matcher_matches(Some("^kb__"), "kb__update_note"));
        assert!(!matcher_matches(Some("update_note"), "search_notes"));
    }

    #[test]
    fn parses_hooks_file_and_discovers_plugin_hooks() {
        let dir = std::env::temp_dir().join(format!("pome-hooks-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("plugins/p1/hooks")).unwrap();
        std::fs::write(
            dir.join("hooks.json"),
            r#"{"hooks":{"PreToolUse":[{"matcher":"update_note","hooks":[{"type":"command","command":"echo hi"}]}]}}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("plugins/p1/hooks/hooks.json"),
            r#"{"hooks":{"TurnEnd":[{"hooks":[{"type":"command","command":"echo bye","timeout_secs":5}]}]}}"#,
        )
        .unwrap();
        let hooks = load_hooks(&dir);
        assert_eq!(hooks.len(), 2);
        assert!(hooks
            .iter()
            .any(|(ev, a)| ev == "PreToolUse" && a.matcher.as_deref() == Some("update_note")));
        assert!(hooks
            .iter()
            .any(|(ev, a)| ev == "TurnEnd" && a.timeout_secs == Some(5)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_hooks_file_is_skipped() {
        let dir = std::env::temp_dir().join(format!("pome-hooks-bad-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("hooks.json"), "{ not json").unwrap();
        assert!(load_hooks(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
