//! 从用户 PPTX 制作模板：调度扩展包内的 `template_entry.py`。
//!
//! 职责边界：
//! - 扩展包负责 PPTX 解析、镜像生成与规范补全（Python 3.10+）；
//! - 主程序负责作业目录、进度事件、取消与安装复用；
//! - 模板是纯数据，安装后落在 `app_data/ppt-templates/<id>/`。
//!
//! 扩展未内置模板运行时时回退到系统 Python 3.10+；两者都不可用时返回
//! 明确的用户提示，而不是静默失败。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use uuid::Uuid;

use crate::database::Database;
use crate::error::AppError;
use crate::models::ppt_template::{
    PptTemplateConflictPolicy, PptTemplateInstallInput, PptTemplateInstallSelection,
    PptTemplateInstallResult, PptxTemplateCreateInput, PptxTemplateCreateResult,
    PptxTemplateProgress,
};
use crate::services::extension::ExtensionService;
use crate::services::ppt_python::{self, PythonCommand};
use crate::services::ppt_template::PptTemplateService;

/// 制作模板进度事件名。
pub const TEMPLATE_PROGRESS_EVENT: &str = "ppt-template-import://progress";
/// 内置扩展 id。
const TEMPLATE_EXTENSION_ID: &str = "ppt-master";
/// 源 PPTX 大小上限。
const MAX_SOURCE_BYTES: u64 = 300 * 1024 * 1024;
/// 整个转换作业的超时。
const JOB_TIMEOUT: Duration = Duration::from_secs(1800);
/// 取消信号轮询间隔。
const CANCEL_POLL: Duration = Duration::from_millis(250);

/// 活动作业的取消标志（jobId -> flag）。
fn active_jobs() -> &'static StdMutex<HashMap<String, Arc<AtomicBool>>> {
    static ACTIVE: OnceLock<StdMutex<HashMap<String, Arc<AtomicBool>>>> = OnceLock::new();
    ACTIVE.get_or_init(|| StdMutex::new(HashMap::new()))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TemplateJob {
    job_id: String,
    source_pptx: String,
    workspace_dir: String,
    template_id: String,
    display_name: String,
    description: String,
    kind: String,
    keep_images: bool,
}

/// `template_entry.py` 输出的 JSON Lines。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TemplateEvent {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    stage: Option<String>,
    #[serde(default)]
    percent: Option<u8>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    unit_id: Option<String>,
    #[serde(default)]
    warnings: Vec<String>,
}

pub struct PptTemplateImportService;

impl PptTemplateImportService {
    /// 请求取消某个制作作业；返回是否找到该作业。
    pub fn request_cancel(job_id: &str) -> bool {
        let map = match active_jobs().lock() {
            Ok(map) => map,
            Err(_) => return false,
        };
        if let Some(flag) = map.get(job_id) {
            flag.store(true, Ordering::SeqCst);
            true
        } else {
            false
        }
    }

    pub async fn create(
        app: AppHandle,
        db: Arc<Database>,
        data_dir: PathBuf,
        input: PptxTemplateCreateInput,
    ) -> Result<PptxTemplateCreateResult, AppError> {
        let source = PathBuf::from(input.source_path.trim());
        if !source.is_file() {
            return Err(AppError::InvalidInput(format!(
                "源 PPTX 不存在：{}",
                source.display()
            )));
        }
        if !source
            .extension()
            .and_then(|value| value.to_str())
            .map(|value| value.eq_ignore_ascii_case("pptx"))
            .unwrap_or(false)
        {
            return Err(AppError::InvalidInput("仅支持 .pptx 文件".into()));
        }
        let size = std::fs::metadata(&source).map(|meta| meta.len())?;
        if size > MAX_SOURCE_BYTES {
            return Err(AppError::InvalidInput(
                "PPTX 超过 300MB，暂不支持转换".into(),
            ));
        }
        let template_id = input.template_id.trim().to_string();
        if !valid_template_id(&template_id) {
            return Err(AppError::InvalidInput(
                "模板 ID 只能包含小写字母、数字、- 和 _，且以字母或数字开头（最多 64 位）".into(),
            ));
        }
        let display_name = input.display_name.trim().to_string();
        if display_name.is_empty() {
            return Err(AppError::InvalidInput("模板名称不能为空".into()));
        }
        let kind = match input.kind.trim().to_lowercase().as_str() {
            "deck" => "deck",
            "layout" => "layout",
            _ => {
                return Err(AppError::InvalidInput(
                    "模板类型只能是 deck 或 layout".into(),
                ))
            }
        };

        let extension = ExtensionService::get(&db, TEMPLATE_EXTENSION_ID)?;
        let extension_root = PathBuf::from(&extension.path);
        let entry = extension_root.join("template_entry.py");
        if !entry.is_file() {
            return Err(AppError::InvalidInput(
                "当前 PPT 扩展包不支持「从 PPTX 制作模板」，请更新扩展包后重试".into(),
            ));
        }
        let python = resolve_template_python(&extension, &extension_root).await?;

        let job_id = Uuid::new_v4().to_string();
        let job_root = data_dir.join("ppt-template-import").join(&job_id);
        let workspace = job_root.join("workspace").join(&template_id);
        std::fs::create_dir_all(&workspace)?;
        let job_path = job_root.join("job.json");
        let job = TemplateJob {
            job_id: job_id.clone(),
            source_pptx: source.to_string_lossy().to_string(),
            workspace_dir: workspace.to_string_lossy().to_string(),
            template_id: template_id.clone(),
            display_name: display_name.clone(),
            description: input.description.clone().unwrap_or_default(),
            kind: kind.to_string(),
            keep_images: input.keep_images.unwrap_or(true),
        };
        std::fs::write(&job_path, serde_json::to_vec_pretty(&job)?)?;

        let cancel_flag = Arc::new(AtomicBool::new(false));
        active_jobs()
            .lock()
            .map_err(|_| AppError::Custom("模板作业状态锁不可用".into()))?
            .insert(job_id.clone(), cancel_flag.clone());

        let run_result = Self::run_pipeline(
            &app,
            &job_id,
            &entry,
            &extension_root,
            &job_path,
            &python,
            &cancel_flag,
        )
        .await;

        if let Ok(mut map) = active_jobs().lock() {
            map.remove(&job_id);
        }

        let (unit_id, py_warnings) = match run_result {
            Ok(value) => value,
            Err(error) => {
                return Err(AppError::Custom(format!(
                    "{}（工作目录保留于 {}）",
                    error,
                    job_root.display()
                )))
            }
        };

        let _ = app.emit(
            TEMPLATE_PROGRESS_EVENT,
            PptxTemplateProgress {
                job_id: job_id.clone(),
                stage: "install".into(),
                percent: 98,
                message: "正在安装模板…".into(),
            },
        );

        let install_input = PptTemplateInstallInput {
            path: workspace.to_string_lossy().to_string(),
            selections: vec![PptTemplateInstallSelection {
                id: unit_id,
                display_name: Some(display_name),
                description: input.description.clone(),
                conflict: Some(
                    input
                        .conflict
                        .unwrap_or(PptTemplateConflictPolicy::Rename),
                ),
                keep_images: Some(input.keep_images.unwrap_or(true)),
            }],
        };
        let installed: PptTemplateInstallResult =
            PptTemplateService::install(db.as_ref(), &data_dir, install_input)?;
        let Some(template) = installed.installed.into_iter().next() else {
            let reason = installed
                .failed
                .into_iter()
                .next()
                .map(|item| item.message)
                .unwrap_or_else(|| "模板安装失败".into());
            return Err(AppError::Custom(reason));
        };

        let mut warnings = py_warnings;
        warnings.extend(installed.warnings);

        let _ = std::fs::remove_dir_all(&job_root);
        let _ = app.emit(
            TEMPLATE_PROGRESS_EVENT,
            PptxTemplateProgress {
                job_id: job_id.clone(),
                stage: "done".into(),
                percent: 100,
                message: "模板制作完成".into(),
            },
        );

        Ok(PptxTemplateCreateResult {
            job_id,
            template,
            warnings,
        })
    }

    /// 启动 Python 编排进程并消费其 JSON Lines 输出。
    #[allow(clippy::too_many_arguments)]
    async fn run_pipeline(
        app: &AppHandle,
        job_id: &str,
        entry: &Path,
        extension_root: &Path,
        job_path: &Path,
        python: &PythonCommand,
        cancel_flag: &Arc<AtomicBool>,
    ) -> Result<(String, Vec<String>), String> {
        let mut cmd = Command::new(&python.program);
        cmd.args(&python.prefix);
        cmd.arg(entry);
        cmd.arg("--job");
        cmd.arg(job_path);
        cmd.current_dir(extension_root);
        cmd.env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .env("PPT_MASTER_DISABLE_WORKFLOW_TRANSCRIPT", "1")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(target_os = "windows")]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd
            .spawn()
            .map_err(|error| format!("启动模板转换失败：{error}"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "无法读取模板转换输出".to_string())?;
        let mut stderr = child
            .stderr
            .take()
            .ok_or_else(|| "无法读取模板转换错误输出".to_string())?;

        let stderr_handle = tokio::spawn(async move {
            let mut buffer = String::new();
            let _ = stderr.read_to_string(&mut buffer).await;
            buffer
        });

        let mut lines = BufReader::new(stdout).lines();
        let mut unit_id: Option<String> = None;
        let mut warnings: Vec<String> = Vec::new();
        let mut py_error: Option<String> = None;
        let mut cancelled = false;
        let mut timed_out = false;

        let deadline = tokio::time::sleep(JOB_TIMEOUT);
        tokio::pin!(deadline);
        let mut ticker = tokio::time::interval(CANCEL_POLL);

        loop {
            tokio::select! {
                _ = &mut deadline => {
                    timed_out = true;
                    let _ = child.kill().await;
                    break;
                }
                _ = ticker.tick() => {
                    if cancel_flag.load(Ordering::SeqCst) {
                        cancelled = true;
                        let _ = child.kill().await;
                        break;
                    }
                }
                line = lines.next_line() => {
                    match line {
                        Ok(Some(line)) => {
                            let trimmed = line.trim();
                            if trimmed.is_empty() {
                                continue;
                            }
                            let Ok(event) = serde_json::from_str::<TemplateEvent>(trimmed) else {
                                continue;
                            };
                            match event.kind.as_str() {
                                "progress" => {
                                    let _ = app.emit(
                                        TEMPLATE_PROGRESS_EVENT,
                                        PptxTemplateProgress {
                                            job_id: job_id.to_string(),
                                            stage: event.stage.unwrap_or_default(),
                                            percent: event.percent.unwrap_or(0).min(100),
                                            message: event.message.unwrap_or_default(),
                                        },
                                    );
                                }
                                "result" => {
                                    unit_id = event.unit_id;
                                    warnings.extend(event.warnings);
                                }
                                "error" => {
                                    py_error = Some(
                                        event.message.unwrap_or_else(|| "模板转换失败".into()),
                                    );
                                }
                                _ => {}
                            }
                        }
                        Ok(None) => break,
                        Err(error) => {
                            py_error = Some(format!("读取模板转换输出失败：{error}"));
                            break;
                        }
                    }
                }
            }
        }

        if py_error.is_some() && !cancelled && !timed_out {
            let _ = child.kill().await;
        }
        let status = child
            .wait()
            .await
            .map_err(|error| format!("等待模板转换进程失败：{error}"))?;
        let stderr_text = stderr_handle.await.unwrap_or_default();

        if cancelled {
            return Err("已取消模板制作".into());
        }
        if timed_out {
            return Err("模板制作超时（超过 30 分钟）".into());
        }
        if let Some(message) = py_error {
            return Err(format!("{}：{}", message, tail(&stderr_text, 800)));
        }
        if !status.success() {
            return Err(format!(
                "模板转换进程退出异常（{}）：{}",
                status.code().unwrap_or(-1),
                tail(&stderr_text, 800)
            ));
        }
        let unit_id = unit_id.ok_or_else(|| "模板转换未返回模板 ID".to_string())?;
        Ok((unit_id, warnings))
    }
}

/// 解析模板转换使用的 Python：优先扩展内置的模板运行时，其次系统 3.10+。
async fn resolve_template_python(
    extension: &crate::models::extension::ExtensionInfo,
    extension_root: &Path,
) -> Result<PythonCommand, AppError> {
    let embedded = extension
        .manifest
        .contributes
        .get("ppt")
        .and_then(|value| value.get("templateImport"))
        .and_then(|value| value.get("pythonPath"))
        .and_then(|value| value.as_str());
    if let Some(relative) = embedded {
        let candidate = extension_root.join(relative);
        if candidate.is_file() {
            return Ok(PythonCommand {
                program: candidate.to_string_lossy().to_string(),
                prefix: Vec::new(),
            });
        }
    }
    ppt_python::resolve_python().await
}

fn valid_template_id(id: &str) -> bool {
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    id.len() <= 64
        && (first.is_ascii_lowercase() || first.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

fn tail(text: &str, limit: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= limit {
        return trimmed.to_string();
    }
    trimmed
        .chars()
        .rev()
        .take(limit)
        .collect::<String>()
        .chars()
        .rev()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{tail, valid_template_id};

    #[test]
    fn template_id_accepts_slug() {
        assert!(valid_template_id("deck-2026"));
        assert!(valid_template_id("a1_b2"));
        assert!(valid_template_id("x"));
    }

    #[test]
    fn template_id_rejects_invalid() {
        assert!(!valid_template_id(""));
        assert!(!valid_template_id("-deck"));
        assert!(!valid_template_id("Deck"));
        assert!(!valid_template_id("deck/two"));
        assert!(!valid_template_id("模板"));
        assert!(!valid_template_id(&"a".repeat(65)));
    }

    #[test]
    fn tail_keeps_last_chars() {
        assert_eq!(tail("  hello  ", 10), "hello");
        assert_eq!(tail("abcdefgh", 3), "fgh");
        assert_eq!(tail("模板失败：错误信息", 4), "错误信息");
    }
}
