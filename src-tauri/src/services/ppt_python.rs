//! PPT 上游 Python 脚本桥：定位扩展脚本、寻找 3.10+ Python、受控执行。
//!
//! 仅用于 AI 生图 / 网络搜图这类上游已有工具链；找不到可用 Python 时
//! 返回明确错误，由前端提示用户配置，而不是静默失败。

use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::process::Command;

use crate::error::AppError;

#[derive(Debug, Clone)]
pub struct PythonCommand {
    pub program: String,
    pub prefix: Vec<String>,
}

/// 扩展包内 scripts 目录。
pub fn scripts_dir(extension_path: &Path) -> Option<PathBuf> {
    let candidates = [
        extension_path.join("ppt-master").join("skills").join("ppt-master").join("scripts"),
        extension_path.join("skills").join("ppt-master").join("scripts"),
    ];
    for candidate in candidates {
        if candidate.join("image_gen.py").is_file() || candidate.join("image_search.py").is_file()
        {
            return Some(candidate);
        }
    }
    None
}

/// 优先系统 Python 3.10+；`PPT_MASTER_PYTHON` 可覆盖。
pub async fn resolve_python() -> Result<PythonCommand, AppError> {
    let mut candidates: Vec<PythonCommand> = Vec::new();
    if let Ok(value) = std::env::var("PPT_MASTER_PYTHON") {
        let value = value.trim();
        if !value.is_empty() {
            candidates.push(PythonCommand {
                program: value.to_string(),
                prefix: Vec::new(),
            });
        }
    }
    #[cfg(target_os = "windows")]
    {
        candidates.push(PythonCommand {
            program: "py".into(),
            prefix: vec!["-3".into()],
        });
        candidates.push(PythonCommand {
            program: "python".into(),
            prefix: Vec::new(),
        });
    }
    #[cfg(not(target_os = "windows"))]
    {
        candidates.push(PythonCommand {
            program: "python3".into(),
            prefix: Vec::new(),
        });
        candidates.push(PythonCommand {
            program: "python".into(),
            prefix: Vec::new(),
        });
    }

    let mut last_error = String::new();
    for candidate in candidates {
        match probe_python(&candidate).await {
            Ok(true) => return Ok(candidate),
            Ok(false) => last_error = "Python 版本低于 3.10".into(),
            Err(error) => last_error = error,
        }
    }
    Err(AppError::InvalidInput(format!(
        "未找到可用 Python 3.10+：{last_error}。可通过环境变量 PPT_MASTER_PYTHON 指定解释器。"
    )))
}

async fn probe_python(command: &PythonCommand) -> Result<bool, String> {
    let mut cmd = Command::new(&command.program);
    cmd.args(&command.prefix);
    cmd.args([
        "-c",
        "import sys; print(sys.version_info[0], sys.version_info[1])",
    ]);
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = cmd
        .output()
        .await
        .map_err(|error| format!("{}: {error}", command.program))?;
    if !output.status.success() {
        return Err(format!(
            "{} 不可用: {}",
            command.program,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut parts = text.split_whitespace();
    let major = parts.next().and_then(|value| value.parse::<u32>().ok());
    let minor = parts.next().and_then(|value| value.parse::<u32>().ok());
    Ok(matches!((major, minor), (Some(major), Some(minor)) if major > 3 || (major == 3 && minor >= 10)))
}

/// 执行脚本，返回 (退出码, stdout, stderr)。
pub async fn run_script(
    script: &Path,
    args: &[String],
    timeout: Duration,
) -> Result<(i32, String, String), AppError> {
    let python = resolve_python().await?;
    let mut cmd = Command::new(&python.program);
    cmd.args(&python.prefix);
    cmd.arg(script);
    cmd.args(args);
    cmd.current_dir(script.parent().unwrap_or(Path::new(".")));
    cmd.env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .env("PPT_MASTER_DISABLE_WORKFLOW_TRANSCRIPT", "1");
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = tokio::time::timeout(timeout, cmd.output())
        .await
        .map_err(|_| AppError::Custom("Python 脚本执行超时".into()))?
        .map_err(|error| AppError::Custom(format!("启动 Python 失败: {error}")))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    Ok((output.status.code().unwrap_or(-1), stdout, stderr))
}

/// 把脚本失败信息收敛成用户可读的短句。
pub fn failure_message(stdout: &str, stderr: &str, code: i32) -> String {
    let text = if !stderr.trim().is_empty() {
        stderr
    } else {
        stdout
    };
    let line = text
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("未知错误")
        .trim();
    format!("{line}（退出码 {code}）")
}
