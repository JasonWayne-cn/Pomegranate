//! P0：把现有页级大纲派生为 `web-video-presentation` 可消费的三件套。
//!
//! 设计约束：
//! - `plan.json` 仍是唯一写入源，本模块只读取并派生；
//! - 产物全部落在 `<job>/project/web/`，不修改草稿与 PPTX 流程；
//! - 章 = 页（默认 1 页 1 step），信息池回指 plan 页号与素材；
//! - 任何内容缺失/降级都写入 `warnings`，由前端明确提示。

use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use chrono::Local;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Emitter};

use crate::database::Database;
use crate::error::AppError;
use crate::models::extension::{PptImageAsset, PptPlan, PptSlide, PptSourceMeta};
use crate::services::ppt_extension::PptExtensionService;
use crate::services::ppt_images::PptImagesService;
use crate::services::ppt_plan;

const WEB_DIR: &str = "web";
/// 单个 web 资产允许被前端读取的最大字节数。
const MAX_ASSET_BYTES: u64 = 2 * 1024 * 1024;
/// 中文口播估算速度（字/秒）。
const CHARS_PER_SECOND: f64 = 4.0;
/// outline 中 step 屏幕内容的最大展示字符数。
const STEP_SCREEN_CHARS: usize = 120;
/// 单页最多拆分的节拍数（与 ppt_plan 的 narrations 上限保持一致）。
const MAX_WEB_STEPS: usize = 6;
/// P2：可运行 React 工程目录（project/web/site）。
const SITE_DIR: &str = "site";
/// P3：口播音频目录（project/web/audio）。
const AUDIO_DIR: &str = "audio";
const DEFAULT_SHELL: &str = "#0b0d10";
const DEFAULT_SURFACE: &str = "#121722";
const DEFAULT_TEXT: &str = "#f4f1ea";
const DEFAULT_ACCENT: &str = "#f0a96b";
const FONT_CANDIDATES: &[&str] = &[
    "Microsoft YaHei",
    "PingFang SC",
    "Noto Serif SC",
    "Noto Sans SC",
    "Source Han Sans",
    "SimHei",
    "SimSun",
    "Inter",
    "Playfair Display",
    "Georgia",
    "Arial",
    "Consolas",
];

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WebCapacity {
    pub understanding_chars: usize,
    pub understanding_budget: usize,
    pub source_chars: usize,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebChapterMeta {
    /// 小写 + 连字符，作为目录/React key/音频子目录。
    pub id: String,
    pub title: String,
    pub page: u32,
    pub steps: usize,
    pub estimated_seconds: u32,
    /// 本页一句话摘要，供章节开发参考。
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebDeckFiles {
    /// 绝对目录，供“打开目录”使用。
    pub directory: String,
    /// 以下均为相对 `project/web/` 的路径，供 read_asset 使用。
    pub meta: String,
    /// 自包含网页预览（相对路径）。
    pub preview: String,
    /// 网页预览的绝对路径，供“打开网页预览”使用。
    pub preview_path: String,
    /// 主题 token（相对路径）。
    pub theme: String,
    pub tokens: String,
    /// 可运行的 React 工程目录（绝对路径）。
    pub site_directory: String,
    /// 口播音频目录（绝对路径）。
    pub audio_directory: String,
}

/// 口播音频合成结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebAudioResult {
    pub synthesized: usize,
    pub skipped: usize,
    pub failed: usize,
    pub directory: String,
    pub warnings: Vec<String>,
    /// 是否被用户取消（已完成部分保留）。
    #[serde(default)]
    pub cancelled: bool,
}

/// 网页演示视频导出结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebVideoResult {
    pub path: String,
    pub exported_path: Option<String>,
    pub frames: usize,
    pub duration_seconds: f64,
    pub warnings: Vec<String>,
}

/// 视频导出进度事件。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebVideoProgress {
    pub job_id: String,
    pub stage: String,
    pub current: usize,
    pub total: usize,
    pub percent: u32,
    pub message: String,
    pub duration_seconds: Option<f64>,
}

/// TTS 音色。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebTtsVoice {
    pub name: String,
    pub culture: String,
    pub gender: String,
    pub age: String,
    pub enabled: bool,
    /// 来源：local = 系统桌面 SAPI；online = Edge 神经语音。
    #[serde(default)]
    pub kind: String,
}

/// 精选常用 Edge 神经语音（在线，无需系统安装；名字均以 Neural 结尾）。
fn edge_neural_voices() -> Vec<WebTtsVoice> {
    const ITEMS: &[(&str, &str, &str, &str)] = &[
        ("zh-CN-XiaoxiaoNeural", "zh-CN", "Female", "Adult"),
        ("zh-CN-XiaoyiNeural", "zh-CN", "Female", "Adult"),
        ("zh-CN-YunxiNeural", "zh-CN", "Male", "Youth"),
        ("zh-CN-YunjianNeural", "zh-CN", "Male", "Adult"),
        ("zh-CN-YunxiaNeural", "zh-CN", "Male", "Youth"),
        ("zh-CN-YunyangNeural", "zh-CN", "Male", "Adult"),
        ("zh-CN-liaoning-XiaobeiNeural", "zh-CN-liaoning", "Female", "Adult"),
        ("zh-CN-shaanxi-XiaoniNeural", "zh-CN-shaanxi", "Female", "Adult"),
        ("zh-TW-HsiaoChenNeural", "zh-TW", "Female", "Adult"),
        ("zh-TW-YunJheNeural", "zh-TW", "Male", "Adult"),
        ("en-US-JennyNeural", "en-US", "Female", "Adult"),
        ("en-US-AriaNeural", "en-US", "Female", "Adult"),
        ("en-US-GuyNeural", "en-US", "Male", "Adult"),
        ("en-US-DavisNeural", "en-US", "Male", "Adult"),
    ];
    ITEMS
        .iter()
        .map(|(name, culture, gender, age)| WebTtsVoice {
            name: (*name).to_string(),
            culture: (*culture).to_string(),
            gender: (*gender).to_string(),
            age: (*age).to_string(),
            enabled: true,
            kind: "online".to_string(),
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebThemeColors {
    pub shell: String,
    pub surface: String,
    pub surface_2: String,
    pub text: String,
    pub text_2: String,
    pub text_mute: String,
    pub rule: String,
    pub accent: String,
    pub accent_soft: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebThemeFonts {
    pub display: String,
    pub body: String,
    pub mono: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebTheme {
    pub id: String,
    pub name: String,
    pub colors: WebThemeColors,
    pub fonts: WebThemeFonts,
}

/// 单页的可内联 SVG 与其顶层动画分组。
#[derive(Debug, Clone)]
struct VisualSlide {
    svg: String,
    groups: Vec<String>,
}

/// 页内动画参数（与 PPT 导出使用同一份 animations.json）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebAnimation {
    pub enabled: bool,
    pub duration: f32,
    pub stagger: f32,
    pub effect: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebDeckMeta {
    pub job_id: String,
    pub title: String,
    pub generated_at: String,
    pub total_seconds: u32,
    pub chapters: Vec<WebChapterMeta>,
    pub warnings: Vec<String>,
    pub capacity: WebCapacity,
    /// formal / preview / none
    pub visual_source: String,
    pub animation: WebAnimation,
    /// 生成时的口播/大纲指纹；用于检测后续修改。
    #[serde(default)]
    pub plan_hash: String,
    pub files: WebDeckFiles,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UnderstandingMetaLite {
    #[serde(default)]
    chars: usize,
    #[serde(default)]
    budget_chars: usize,
    #[serde(default)]
    source_chars: usize,
    #[serde(default)]
    truncated: bool,
    #[serde(default)]
    warnings: Vec<String>,
}

pub struct PptWebService;

impl PptWebService {
    /// 生成 `project/web/{script,outline,meta}.md/json` 等产物并返回元信息。
    pub fn prepare(
        db: &Database,
        job_id: &str,
        source: Option<String>,
    ) -> Result<WebDeckMeta, AppError> {
        let job = db
            .get_ppt_job(job_id)?
            .ok_or_else(|| AppError::NotFound(format!("作业 {job_id} 不存在")))?;
        let job_dir = PathBuf::from(&job.workspace_path);
        if let Some(source) = source.as_deref().filter(|value| !value.trim().is_empty()) {
            write_video_source(&job_dir, source)?;
        }
        let prefer = read_video_source(&job_dir);
        let plan = ppt_plan::read_plan(&job_dir, &job.title)?;
        if plan.slides.is_empty() {
            return Err(AppError::InvalidInput("大纲为空，无法生成网页脚本".into()));
        }

        let web_dir = job_dir.join("project").join(WEB_DIR);
        fs::create_dir_all(&web_dir)?;

        let sources = read_source_manifest(&job_dir);
        // 让 preview.html 的 ../images/ 相对引用可用；失败不阻塞脚本导出。
        let _ = PptImagesService::prepare_project_images(&job_dir);
        let images = PptImagesService::read_manifest(&job_dir).unwrap_or_default();
        let understanding_meta = read_understanding_meta(&job_dir);

        let mut warnings = validate_plan(&plan);
        if let Some(meta) = &understanding_meta {
            warnings.extend(meta.warnings.clone());
        }
        if let Ok(value) = PptExtensionService::job_warnings(db, job_id) {
            if let Some(items) = value.get("warnings").and_then(|value| value.as_array()) {
                warnings.extend(items.iter().filter_map(|item| item.as_str()).map(str::to_string));
            }
        }

        let chapters: Vec<WebChapterMeta> = plan
            .slides
            .iter()
            .map(|slide| chapter_meta(slide))
            .collect();
        let total_seconds = chapters.iter().map(|chapter| chapter.estimated_seconds).sum();

        let (visual_source, visuals) = load_visual_slides(&plan, &job_dir, &prefer);
        let animation = read_animation_params(&job_dir);
        let has_visual = visuals.iter().any(|visual| visual.is_some());
        let has_groups = visuals.iter().any(|visual| {
            visual
                .as_ref()
                .map(|visual| !visual.groups.is_empty())
                .unwrap_or(false)
        });
        if !has_visual {
            warnings.push(
                "未找到草稿 SVG，网页使用通用排版；先生成正式草稿可对齐 PPT".into(),
            );
        } else if visual_source == "preview" {
            warnings.push("当前使用模板预览稿，正式草稿可能不同".into());
        }
        if animation.enabled && has_visual && !has_groups {
            warnings.push(
                "草稿 SVG 未包含 <g id> 分组，页内动画将退化为静态；请重新生成草稿".into(),
            );
        }

        let (theme, tokens_css) = build_theme(&job_dir, job.template_id.as_deref());
        let chapters_json = build_chapters_json(&plan, &chapters, &images, &visuals, &animation)?;
        let slides_ts = build_slides_ts(&plan, &visuals)?;
        let preview = build_preview_html(&plan, &chapters, &images, &visuals, &animation)?;
        let site_dir = web_dir.join(SITE_DIR);
        let audio_dir = web_dir.join(AUDIO_DIR);
        fs::create_dir_all(&audio_dir)?;
        write_site(&site_dir, &tokens_css, &chapters_json, &slides_ts)?;
        sync_site_assets(&web_dir, &job_dir);

        // 保存自包含 SVG 副本，便于排查与站内引用。
        let slides_dir = web_dir.join("slides");
        let public_slides = site_dir.join("public").join("slides");
        fs::create_dir_all(&slides_dir)?;
        fs::create_dir_all(&public_slides)?;
        for (slide, visual) in plan.slides.iter().zip(visuals.iter()) {
            if let Some(visual) = visual {
                let name = format!("P{:02}.svg", slide.page);
                fs::write(slides_dir.join(&name), &visual.svg)?;
                let _ = fs::copy(slides_dir.join(&name), public_slides.join(&name));
            }
        }

        fs::write(web_dir.join("tokens.css"), &tokens_css)?;
        fs::write(
            web_dir.join("theme.json"),
            serde_json::to_vec_pretty(&theme)?,
        )?;
        fs::write(web_dir.join("preview.html"), preview)?;

        warnings.sort();
        warnings.dedup();

        let meta = WebDeckMeta {
            job_id: job.id.clone(),
            title: plan.title.clone(),
            generated_at: Local::now().to_rfc3339(),
            total_seconds,
            chapters,
            warnings,
            visual_source,
            animation,
            plan_hash: plan_narrations_hash(&plan),
            capacity: WebCapacity {
                understanding_chars: understanding_meta
                    .as_ref()
                    .map(|meta| meta.chars)
                    .unwrap_or(0),
                understanding_budget: understanding_meta
                    .as_ref()
                    .map(|meta| meta.budget_chars)
                    .unwrap_or(0),
                source_chars: understanding_meta
                    .as_ref()
                    .map(|meta| meta.source_chars)
                    .unwrap_or_else(|| sources.iter().map(|source| source.word_count).sum()),
                truncated: understanding_meta
                    .as_ref()
                    .map(|meta| meta.truncated)
                    .unwrap_or(false),
            },
            files: WebDeckFiles {
                directory: web_dir.to_string_lossy().to_string(),
                meta: "meta.json".into(),
                preview: "preview.html".into(),
                preview_path: web_dir
                    .join("preview.html")
                    .to_string_lossy()
                    .to_string(),
                theme: "theme.json".into(),
                tokens: "tokens.css".into(),
                site_directory: site_dir.to_string_lossy().to_string(),
                audio_directory: audio_dir.to_string_lossy().to_string(),
            },
        };

        fs::write(
            web_dir.join("meta.json"),
            serde_json::to_vec_pretty(&meta)?,
        )?;
        Ok(meta)
    }

    /// 读取已生成的网页演示元信息；未生成或产物不完整时返回 None。
    pub fn read_meta(db: &Database, job_id: &str) -> Result<Option<WebDeckMeta>, AppError> {
        let job = db
            .get_ppt_job(job_id)?
            .ok_or_else(|| AppError::NotFound(format!("作业 {job_id} 不存在")))?;
        let web_dir = PathBuf::from(&job.workspace_path)
            .join("project")
            .join(WEB_DIR);
        let Ok(text) = fs::read_to_string(web_dir.join("meta.json")) else {
            return Ok(None);
        };
        let Ok(mut meta) = serde_json::from_str::<WebDeckMeta>(&text) else {
            return Ok(None);
        };
        if !web_dir.join(&meta.files.preview).is_file() {
            return Ok(None);
        }
        if let Ok(plan) = ppt_plan::read_plan(
            &PathBuf::from(&job.workspace_path),
            &job.title,
        ) {
            let current = plan_narrations_hash(&plan);
            if !meta.plan_hash.is_empty() && meta.plan_hash != current {
                let warning = "大纲/口播已修改，请重新生成网页脚本".to_string();
                if !meta.warnings.contains(&warning) {
                    meta.warnings.push(warning);
                }
            }
        }
        Ok(Some(meta))
    }

    /// 受控读取 `project/web/` 下的文本资产。
    pub fn read_asset(db: &Database, job_id: &str, file: &str) -> Result<String, AppError> {
        let job = db
            .get_ppt_job(job_id)?
            .ok_or_else(|| AppError::NotFound(format!("作业 {job_id} 不存在")))?;
        let web_dir = PathBuf::from(&job.workspace_path)
            .join("project")
            .join(WEB_DIR);
        let relative = safe_relative(file)?;
        let target = web_dir.join(relative);
        let canonical_dir = fs::canonicalize(&web_dir)
            .map_err(|_| AppError::NotFound("网页脚本尚未生成".into()))?;
        let canonical = fs::canonicalize(&target)
            .map_err(|_| AppError::NotFound(format!("网页资产不存在: {file}")))?;
        if !canonical.starts_with(&canonical_dir) {
            return Err(AppError::InvalidInput("网页资产路径越界".into()));
        }
        let metadata = fs::metadata(&canonical)?;
        if metadata.len() > MAX_ASSET_BYTES {
            return Err(AppError::InvalidInput("网页资产过大".into()));
        }
        Ok(fs::read_to_string(canonical)?)
    }

    /// P3：按 step 合成口播音频（Windows SAPI），输出到 `project/web/audio/<chapter>/<step>.wav`。
    ///
    /// 已存在且非空的 wav 会跳过；单步超时 60 秒；失败只记录警告，不中断整册。
    /// 枚举 Windows SAPI 已安装音色。
    pub fn tts_voices() -> Result<Vec<WebTtsVoice>, AppError> {
        if !cfg!(target_os = "windows") {
            return Ok(Vec::new());
        }
        let script = "Add-Type -AssemblyName System.Speech\n\
             $s = New-Object System.Speech.Synthesis.SpeechSynthesizer\n\
             $list = @()\n\
             foreach ($v in $s.GetInstalledVoices()) {\n\
               $i = $v.VoiceInfo\n\
               $list += [pscustomobject]@{ Name = $i.Name; Culture = $i.Culture.Name; Gender = $i.Gender.ToString(); Age = $i.Age.ToString(); Enabled = $v.Enabled }\n\
             }\n\
             $s.Dispose()\n\
             ConvertTo-Json -InputObject @($list) -Compress\n";
        let bytes: Vec<u8> = script
            .encode_utf16()
            .flat_map(|unit| unit.to_le_bytes())
            .collect();
        let encoded = STANDARD.encode(bytes);
        let mut command = std::process::Command::new("powershell");
        command.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-EncodedCommand",
            &encoded,
        ]);
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        let output = command
            .output()
            .map_err(|error| AppError::Custom(format!("读取音色失败: {error}")))?;
        if !output.status.success() {
            return Err(AppError::Custom(format!(
                "读取音色失败: {}",
                String::from_utf8_lossy(&output.stderr)
                    .chars()
                    .take(300)
                    .collect::<String>()
            )));
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let value: serde_json::Value = serde_json::from_str(trimmed).unwrap_or_else(|_| json!([]));
        let items = value
            .as_array()
            .cloned()
            .or_else(|| value.is_object().then(|| vec![value]))
            .unwrap_or_default();
        let mut voices: Vec<WebTtsVoice> = items
            .into_iter()
            .filter_map(|item| {
                let name = item.get("Name").and_then(serde_json::Value::as_str)?.to_string();
                Some(WebTtsVoice {
                    name,
                    culture: item
                        .get("Culture")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    gender: item
                        .get("Gender")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    age: item
                        .get("Age")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    enabled: item
                        .get("Enabled")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(true),
                    kind: "local".into(),
                })
            })
            .collect();
        voices.extend(edge_neural_voices());
        Ok(voices)
    }

    /// 持久化音色与语速到 job.json。
    pub fn set_tts_config(
        db: &Database,
        job_id: &str,
        voice: Option<String>,
        rate: Option<i32>,
    ) -> Result<(), AppError> {
        let job = db
            .get_ppt_job(job_id)?
            .ok_or_else(|| AppError::NotFound(format!("作业 {job_id} 不存在")))?;
        if job.status == "running" {
            return Err(AppError::InvalidInput("作业正在运行，不能修改音色".into()));
        }
        let job_dir = PathBuf::from(&job.workspace_path);
        let tts_changed = voice.is_some() || rate.is_some();
        let mut spec = load_job_spec_value(&job_dir);
        if !spec.get("options").map(serde_json::Value::is_object).unwrap_or(false) {
            spec["options"] = json!({});
        }
        if let Some(voice) = voice {
            let voice = voice.trim();
            if voice.is_empty() {
                spec["options"]["ttsVoice"] = serde_json::Value::Null;
            } else {
                spec["options"]["ttsVoice"] = json!(voice);
            }
        }
        if let Some(rate) = rate {
            if !(-10..=10).contains(&rate) {
                return Err(AppError::InvalidInput("语速范围必须是 -10 到 10".into()));
            }
            spec["options"]["ttsRate"] = json!(rate);
        }
        fs::write(
            job_dir.join("job.json"),
            serde_json::to_vec_pretty(&spec)?,
        )?;
        if tts_changed {
            // 换音色/语速后旧音频失效：删除音频目录，下次「合成口播音频」会全部重新合成。
            let audio_dir = job_dir.join("project").join(WEB_DIR).join(AUDIO_DIR);
            let _ = fs::remove_dir_all(&audio_dir);
        }
        Ok(())
    }

    pub fn synthesize_audio(
        db: &Database,
        job_id: &str,
        voice: Option<String>,
        rate: Option<i32>,
        app: Option<&AppHandle>,
        cancel: &AtomicBool,
        pause: &AtomicBool,
    ) -> Result<WebAudioResult, AppError> {
        let job = db
            .get_ppt_job(job_id)?
            .ok_or_else(|| AppError::NotFound(format!("作业 {job_id} 不存在")))?;
        let job_dir = PathBuf::from(&job.workspace_path);
        let plan = ppt_plan::read_plan(&job_dir, &job.title)?;
        if plan.slides.is_empty() {
            return Err(AppError::InvalidInput("大纲为空，无法合成音频".into()));
        }
        if !cfg!(target_os = "windows") {
            return Err(AppError::InvalidInput(
                "当前平台暂不支持内置 TTS；可打开网页预览后使用外部配音".into(),
            ));
        }

        let spec = load_job_spec_value(&job_dir);
        let voice = voice
            .or_else(|| {
                spec.pointer("/options/ttsVoice")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
            })
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        let rate = rate
            .or_else(|| {
                spec.pointer("/options/ttsRate")
                    .and_then(serde_json::Value::as_i64)
                    .map(|value| value as i32)
            })
            .map(|value| value.clamp(-10, 10));

        let web_dir = job_dir.join("project").join(WEB_DIR);
        let audio_dir = web_dir.join(AUDIO_DIR);
        fs::create_dir_all(&audio_dir)?;
        // 音色/语速签名：与上次合成不同则清空旧音频，确保换音色后全部重新合成。
        let sig = format!(
            "{}|{}",
            voice.as_deref().unwrap_or(""),
            rate.unwrap_or(0)
        );
        let sig_path = web_dir.join(".tts_signature");
        let sig_changed = fs::read_to_string(&sig_path)
            .map(|prev| prev.trim() != sig)
            .unwrap_or(true);
        if sig_changed {
            let _ = fs::remove_dir_all(&audio_dir);
            fs::create_dir_all(&audio_dir)?;
            let _ = fs::write(&sig_path, &sig);
        }
        let mut result = WebAudioResult {
            synthesized: 0,
            skipped: 0,
            failed: 0,
            directory: audio_dir.to_string_lossy().to_string(),
            warnings: Vec::new(),
            cancelled: false,
        };
        let total: usize = plan
            .slides
            .iter()
            .map(|slide| effective_narrations(slide).len().max(1))
            .sum();
        let mut done: usize = 0;

        'outer: for slide in &plan.slides {
            let chapter = chapter_meta(slide);
            let chapter_dir = audio_dir.join(&chapter.id);
            fs::create_dir_all(&chapter_dir)?;
            for (index, text) in effective_narrations(slide).iter().enumerate() {
                // 取消/暂停：步边界生效
                if cancel.load(Ordering::SeqCst) {
                    result.cancelled = true;
                    break 'outer;
                }
                while pause.load(Ordering::SeqCst) && !cancel.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(100));
                }
                if cancel.load(Ordering::SeqCst) {
                    result.cancelled = true;
                    break 'outer;
                }
                let step = index + 1;
                let wav = chapter_dir.join(format!("{step}.wav"));
                if wav.is_file() && fs::metadata(&wav)?.len() > 44 {
                    result.skipped += 1;
                    done += 1;
                    emit_audio_progress(app, job_id, done, total, &result);
                    continue;
                }
                let text_file = chapter_dir.join(format!("{step}.txt"));
                fs::write(&text_file, text)?;
                let ok = speak_to_wav(&wav, &text_file, voice.as_deref(), rate, cancel)
                    .unwrap_or(false)
                    && wav.is_file()
                    && fs::metadata(&wav)?.len() > 44;
                let _ = fs::remove_file(&text_file);
                if cancel.load(Ordering::SeqCst) {
                    result.cancelled = true;
                    break 'outer;
                }
                if ok {
                    result.synthesized += 1;
                } else {
                    result.failed += 1;
                    result
                        .warnings
                        .push(format!("{} step {} 合成失败或超时", chapter.id, step));
                }
                done += 1;
                emit_audio_progress(app, job_id, done, total, &result);
            }
        }
        sync_site_assets(&web_dir, &job_dir);
        Ok(result)
    }

    /// 方案 B：Edge 无头截取每个 step 的 1920×1080 画面，再用 PyAV 合成 mp4。
    ///
    /// 依赖系统 Edge/Chrome 与 Python 3（`av`、`Pillow`）；不依赖 ffmpeg CLI。
    pub fn export_video(
        db: &Database,
        job_id: &str,
        export_dir: Option<&str>,
        app: Option<&AppHandle>,
        cancel: &AtomicBool,
        source: Option<String>,
    ) -> Result<WebVideoResult, AppError> {
        let job = db
            .get_ppt_job(job_id)?
            .ok_or_else(|| AppError::NotFound(format!("作业 {job_id} 不存在")))?;
        let job_dir = PathBuf::from(&job.workspace_path);
        if let Some(source) = source.as_deref().filter(|value| !value.trim().is_empty()) {
            write_video_source(&job_dir, source)?;
        }
        let web_dir = job_dir.join("project").join(WEB_DIR);
        let mut meta = Self::read_meta(db, job_id)?;
        let preview_ready = meta
            .as_ref()
            .map(|meta| web_dir.join(&meta.files.preview))
            .and_then(|path| fs::read_to_string(path).ok())
            .map(|text| {
                text.contains("params.get('capture')")
                    && text.contains("#stage.stage-svg>svg")
            })
            .unwrap_or(false);
        let plan_stale = meta
            .as_ref()
            .map(|meta| {
                !meta.plan_hash.is_empty()
                    && ppt_plan::read_plan(&job_dir, &job.title)
                        .map(|plan| plan_narrations_hash(&plan) != meta.plan_hash)
                        .unwrap_or(false)
            })
            .unwrap_or(false);
        // 期望来源与实际使用来源不一致（且期望目录确有页面）时需重编。
        let prefer = read_video_source(&job_dir);
        let source_mismatch = match (prefer.as_str(), meta.as_ref()) {
            ("preview", Some(meta)) => {
                meta.visual_source != "preview" && visual_dir_has_pages(&job_dir, "preview")
            }
            ("formal", Some(meta)) => {
                meta.visual_source != "formal" && visual_dir_has_pages(&job_dir, "formal")
            }
            _ => false,
        };
        if meta.is_none() || !preview_ready || plan_stale || source_mismatch {
            // 旧版 preview.html 不认识 capture 参数：导出前自动刷新一次。
            meta = Some(Self::prepare(db, job_id, None)?);
        }
        let meta = meta.unwrap();
        let preview = web_dir.join(&meta.files.preview);
        if !preview.is_file() {
            return Err(AppError::InvalidInput("网页预览不存在，请重新生成网页预览".into()));
        }
        // 时间轴直接由 plan 派生，不再依赖 chapters.json。
        let plan = ppt_plan::read_plan(&job_dir, &job.title)?;
        if plan.slides.is_empty() {
            return Err(AppError::InvalidInput("大纲为空，无法导出视频".into()));
        }
        let total_steps: usize = plan
            .slides
            .iter()
            .map(|slide| effective_narrations(slide).len().max(1))
            .sum();
        let estimate_seconds: f64 = plan
            .slides
            .iter()
            .map(|slide| chapter_meta(slide).estimated_seconds as f64)
            .sum();
        emit_video_progress(
            app,
            job_id,
            "prepare",
            0,
            total_steps,
            3,
            "正在准备视频导出…",
            Some(estimate_seconds),
        );
        let edge = find_edge_browser().ok_or_else(|| {
            AppError::InvalidInput("未找到 Edge/Chrome，视频导出需要 Chromium 内核浏览器".into())
        })?;
        let python = find_python_with_av().ok_or_else(|| {
            AppError::InvalidInput(
                "视频导出需要 Python 3 且安装 av、Pillow（pip install av Pillow）".into(),
            )
        })?;

        let video_dir = web_dir.join("video");
        let frames_dir = video_dir.join("frames");
        let profile_dir = video_dir.join("edge-profile");
        let _ = fs::remove_dir_all(&frames_dir);
        let _ = fs::remove_dir_all(&profile_dir);
        fs::create_dir_all(&frames_dir)?;
        fs::create_dir_all(&profile_dir)?;

        let mut frames: Vec<String> = Vec::new();
        let mut audios: Vec<String> = Vec::new();
        let mut index = 0usize;
        for (chapter_index, slide) in plan.slides.iter().enumerate() {
            let id = chapter_id(slide.page);
            let steps = effective_narrations(slide).len().max(1);
            for step in 0..steps {
                if cancel.load(Ordering::SeqCst) {
                    let _ = fs::remove_dir_all(&frames_dir);
                    return Err(AppError::Custom("已取消视频导出".into()));
                }
                let wav = web_dir
                    .join(AUDIO_DIR)
                    .join(&id)
                    .join(format!("{}.wav", step + 1));
                if !wav.is_file() {
                    return Err(AppError::InvalidInput(format!(
                        "缺少音频 {id}/{}.wav，请先合成口播音频",
                        step + 1
                    )));
                }
                let png = frames_dir.join(format!("frame-{:05}.png", index + 1));
                capture_video_frame(&edge, &preview, chapter_index, step, &png, &profile_dir)?;
                frames.push(png.to_string_lossy().to_string());
                audios.push(wav.to_string_lossy().to_string());
                index += 1;
                let percent = 5 + (index * 60 / total_steps.max(1)) as u32;
                emit_video_progress(
                    app,
                    job_id,
                    "frames",
                    index,
                    total_steps,
                    percent.min(65),
                    &format!("正在截取画面 {index}/{total_steps}"),
                    Some(estimate_seconds),
                );
            }
        }
        if frames.is_empty() {
            return Err(AppError::InvalidInput("没有可导出的页面".into()));
        }

        let final_output = video_dir.join("deck.mp4");
        let output = video_dir.join("deck.tmp.mp4");
        let _ = fs::remove_file(&output);
        let result_path = video_dir.join("video_meta.json");
        let manifest_path = video_dir.join("video_manifest.json");
        let manifest = json!({
            "frames": frames,
            "audio": audios,
            "output": output.to_string_lossy(),
            "result": result_path.to_string_lossy(),
        });
        fs::write(&manifest_path, serde_json::to_vec_pretty(&manifest)?)?;
        let script_path = video_dir.join("render_video.py");
        fs::write(&script_path, VIDEO_RENDER_SCRIPT)?;

        emit_video_progress(
            app,
            job_id,
            "encode",
            0,
            1,
            70,
            "正在编码视频…",
            Some(estimate_seconds),
        );
        if let Err(error) = run_python_encoder(&python, &script_path, &manifest_path, cancel) {
            let _ = fs::remove_file(&output);
            return Err(error);
        }
        if !output.is_file() {
            let _ = fs::remove_file(&output);
            return Err(AppError::Custom("视频合成未产出 mp4".into()));
        }
        let _ = fs::remove_file(&final_output);
        fs::rename(&output, &final_output)?;

        let result_value: serde_json::Value = fs::read_to_string(&result_path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_else(|| json!({}));
        let frames_count = result_value
            .get("frames")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(index as u64) as usize;
        let duration = result_value
            .get("durationSeconds")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(estimate_seconds);

        let mut exported_path: Option<String> = None;
        if let Some(dir) = export_dir.map(str::trim).filter(|dir| !dir.is_empty()) {
            emit_video_progress(
                app,
                job_id,
                "copy",
                0,
                1,
                92,
                "正在复制到导出目录…",
                Some(duration),
            );
            fs::create_dir_all(dir)?;
            let target = Path::new(dir).join(safe_video_file_name(&job.title));
            fs::copy(&final_output, &target)?;
            exported_path = Some(target.to_string_lossy().to_string());
        }

        let _ = fs::remove_dir_all(&profile_dir);
        let _ = fs::remove_file(&manifest_path);
        emit_video_progress(
            app,
            job_id,
            "done",
            1,
            1,
            100,
            "视频导出完成",
            Some(duration),
        );
        Ok(WebVideoResult {
            path: final_output.to_string_lossy().to_string(),
            exported_path,
            frames: frames_count,
            duration_seconds: duration,
            warnings: vec!["视频已按口播音频时长逐帧合成".into()],
        })
    }
}

fn emit_video_progress(
    app: Option<&AppHandle>,
    job_id: &str,
    stage: &str,
    current: usize,
    total: usize,
    percent: u32,
    message: &str,
    duration_seconds: Option<f64>,
) {
    if let Some(app) = app {
        let _ = app.emit(
            "ppt-web://video-progress",
            WebVideoProgress {
                job_id: job_id.to_string(),
                stage: stage.to_string(),
                current,
                total,
                percent,
                message: message.to_string(),
                duration_seconds,
            },
        );
    }
}

fn safe_video_file_name(title: &str) -> String {
    let mut name: String = title
        .chars()
        .map(|ch| {
            if matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                ch
            }
        })
        .collect();
    name = name.trim().trim_matches('.').to_string();
    if name.is_empty() {
        name = "presentation".into();
    }
    format!("{name}.mp4")
}

fn run_python_encoder(
    python: &Path,
    script: &Path,
    manifest: &Path,
    cancel: &AtomicBool,
) -> Result<(), AppError> {
    let log_path = script.with_file_name("encoder.log");
    let log = std::fs::File::create(&log_path)?;
    let log_err = log.try_clone()?;
    let mut command = std::process::Command::new(python);
    command
        .args([
            script.to_string_lossy().as_ref(),
            manifest.to_string_lossy().as_ref(),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::from(log_err));
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|error| AppError::Custom(format!("启动视频合成失败: {error}")))?;
    let started = Instant::now();
    loop {
        if cancel.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AppError::Custom("已取消视频导出".into()));
        }
        if started.elapsed() > Duration::from_secs(3600) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AppError::Custom("视频编码超时".into()));
        }
        match child.try_wait()? {
            Some(status) if status.success() => return Ok(()),
            Some(_) => {
                let text = fs::read_to_string(&log_path).unwrap_or_default();
                return Err(AppError::Custom(format!(
                    "视频合成失败: {}",
                    text.chars().take(600).collect::<String>()
                )));
            }
            None => std::thread::sleep(Duration::from_millis(150)),
        }
    }
}

fn find_edge_browser() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("MSEDGE_PATH") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let mut candidates = Vec::new();
    for base in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
        if let Ok(root) = std::env::var(base) {
            let root = PathBuf::from(root);
            candidates.push(
                root.join("Microsoft")
                    .join("Edge")
                    .join("Application")
                    .join("msedge.exe"),
            );
            candidates.push(
                root.join("Google")
                    .join("Chrome")
                    .join("Application")
                    .join("chrome.exe"),
            );
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

fn find_python_with_av() -> Option<PathBuf> {
    for name in ["python", "python3", "py"] {
        let mut command = std::process::Command::new(name);
        command
            .args(["-c", "import av, PIL"])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        if command.status().map(|status| status.success()).unwrap_or(false) {
            return Some(PathBuf::from(name));
        }
    }
    None
}

fn capture_video_frame(
    edge: &Path,
    preview: &Path,
    chapter: usize,
    step: usize,
    output: &Path,
    profile: &Path,
) -> Result<(), AppError> {
    let url = format!(
        "file:///{}?capture=1&frame={chapter},{step}",
        preview.to_string_lossy().replace('\\', "/")
    );
    let mut command = std::process::Command::new(edge);
    command
        .args([
            "--headless=new",
            "--disable-gpu",
            "--hide-scrollbars",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            "--force-device-scale-factor=1",
            "--window-size=1920,1080",
            "--virtual-time-budget=3000",
            &format!("--user-data-dir={}", profile.display()),
            &format!("--screenshot={}", output.display()),
            &url,
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let status = command
        .status()
        .map_err(|error| AppError::Custom(format!("启动无头浏览器失败: {error}")))?;
    if !status.success()
        || !output.is_file()
        || fs::metadata(output).map(|meta| meta.len()).unwrap_or(0) == 0
    {
        return Err(AppError::Custom(format!(
            "页面截图失败：章节 {chapter} step {}",
            step + 1
        )));
    }
    Ok(())
}

const VIDEO_RENDER_SCRIPT: &str = r##"import json
import sys
from fractions import Fraction

import av
from PIL import Image

manifest = json.load(open(sys.argv[1], encoding="utf-8"))
frames = manifest["frames"]
audios = manifest["audio"]
output = manifest["output"]
result_path = manifest["result"]
fps = 30
rate = 48000

container = av.open(output, "w")
video = container.add_stream("libx264", rate=fps)
video.width = 1920
video.height = 1080
video.pix_fmt = "yuv420p"
video.options = {"crf": "20", "preset": "medium"}
audio = container.add_stream("aac", rate=rate)
audio.layout = "stereo"
audio.bit_rate = 192000

video_pts = 0
audio_pts = 0
total_frames = 0
for png, wav in zip(frames, audios):
    source = av.open(wav)
    resampler = av.AudioResampler(format="fltp", layout="stereo", rate=rate)
    step_samples = 0
    for frame in source.decode(audio=0):
        for resampled in resampler.resample(frame):
            resampled.pts = audio_pts
            audio_pts += resampled.samples
            step_samples += resampled.samples
            for packet in audio.encode(resampled):
                container.mux(packet)
    for resampled in resampler.resample(None):
        resampled.pts = audio_pts
        audio_pts += resampled.samples
        step_samples += resampled.samples
        for packet in audio.encode(resampled):
            container.mux(packet)
    source.close()

    duration = step_samples / rate if step_samples else 1.0
    count = max(1, round(duration * fps))
    image = Image.open(png).convert("RGB").resize((1920, 1080))
    base = av.VideoFrame.from_image(image).reformat(
        format="yuv420p", width=1920, height=1080
    )
    for _ in range(count):
        frame = base.reformat(format="yuv420p", width=1920, height=1080)
        frame.pts = video_pts
        video_pts += 1
        for packet in video.encode(frame):
            container.mux(packet)
    total_frames += count

for packet in video.encode(None):
    container.mux(packet)
for packet in audio.encode(None):
    container.mux(packet)
container.close()

json.dump(
    {
        "frames": total_frames,
        "durationSeconds": audio_pts / rate,
        "steps": len(frames),
    },
    open(result_path, "w", encoding="utf-8"),
)
"##;

/// 用 Windows System.Speech 把文本文件合成为 wav。
fn emit_audio_progress(
    app: Option<&AppHandle>,
    job_id: &str,
    done: usize,
    total: usize,
    result: &WebAudioResult,
) {
    if let Some(app) = app {
        let _ = app.emit(
            "ppt-web://audio",
            json!({
                "jobId": job_id,
                "done": done,
                "total": total,
                "synthesized": result.synthesized,
                "skipped": result.skipped,
                "failed": result.failed,
            }),
        );
    }
}

fn speak_to_wav(
    wav: &Path,
    text_file: &Path,
    voice: Option<&str>,
    rate: Option<i32>,
    cancel: &AtomicBool,
) -> Result<bool, AppError> {
    // Edge 神经语音（在线，名字以 Neural 结尾）走 edge-tts；其余走系统 SAPI。
    if let Some(v) = voice.map(str::trim) {
        if v.ends_with("Neural") {
            return speak_edge_to_wav(wav, text_file, v, rate, cancel);
        }
    }
    let voice_line = voice
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| {
            format!(
                "try {{ $s.SelectVoice('{}') }} catch {{ }}\n",
                value.replace('\'', "''")
            )
        })
        .unwrap_or_default();
    let rate_line = rate
        .map(|value| format!("$s.Rate = {}\n", value.clamp(-10, 10)))
        .unwrap_or_default();
    let script = format!(
        "Add-Type -AssemblyName System.Speech\n\
         $s = New-Object System.Speech.Synthesis.SpeechSynthesizer\n\
         {voice_line}{rate_line}$s.SetOutputToWaveFile('{}')\n\
         $text = [IO.File]::ReadAllText('{}', [Text.Encoding]::UTF8)\n\
         $s.Speak($text)\n\
         $s.Dispose()\n",
        ps_quote(wav),
        ps_quote(text_file)
    );
    let bytes: Vec<u8> = script
        .encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    let encoded = STANDARD.encode(bytes);
    let mut command = std::process::Command::new("powershell");
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-EncodedCommand",
            &encoded,
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .spawn()
        .map_err(|error| AppError::Custom(format!("启动 PowerShell 失败: {error}")))?;
    let started = Instant::now();
    loop {
        if cancel.load(Ordering::SeqCst) {
            let _ = child.kill();
            return Ok(false);
        }
        if let Some(status) = child.try_wait()? {
            return Ok(status.success());
        }
        if started.elapsed() > Duration::from_secs(60) {
            let _ = child.kill();
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Edge 神经语音合成脚本：edge-tts 生成 mp3 → PyAV 解码为 24k 单声道 wav。
const EDGE_TTS_WAV_SCRIPT: &str = r##"import sys, asyncio, io, wave
def main():
    import edge_tts, av
    text_path, out_wav, voice, rate = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4]
    try:
        with open(text_path, "r", encoding="utf-8") as fh:
            text = fh.read()
    except OSError:
        return 2
    if not text.strip():
        text = " "
    async def synth():
        comm = edge_tts.Communicate(text, voice, rate=rate)
        buf = bytearray()
        async for chunk in comm.stream():
            if chunk.get("type") == "audio" and chunk.get("data"):
                buf += chunk["data"]
        return bytes(buf)
    try:
        mp3 = asyncio.run(synth())
    except Exception:
        return 3
    if not mp3:
        return 4
    try:
        container = av.open(io.BytesIO(mp3), format="mp3")
        resampler = av.AudioResampler(format="s16", layout="mono", rate=24000)
        chunks = []
        for frame in container.decode(audio=0):
            for rf in resampler.resample(frame):
                chunks.append(bytes(rf.planes[0]))
        for rf in resampler.resample(None):
            chunks.append(bytes(rf.planes[0]))
        pcm = b"".join(chunks)
        import array
        samples = array.array("h")
        samples.frombytes(pcm)
        # 去掉首尾静音（含 mp3 解码 priming），消逐句边界杂音
        thr = 300
        start = 0
        n0 = len(samples)
        while start < n0 and abs(samples[start]) < thr:
            start += 1
        end = n0
        while end > start and abs(samples[end - 1]) < thr:
            end -= 1
        if end - start > 2400:
            samples = samples[start:end]
        # 首尾 ~5ms 淡入淡出，消点击声
        n = len(samples)
        fade = 120
        for i in range(min(fade, n // 2)):
            samples[i] = int(samples[i] * i / fade)
            samples[n - 1 - i] = int(samples[n - 1 - i] * i / fade)
        with wave.open(out_wav, "wb") as w:
            w.setnchannels(1)
            w.setsampwidth(2)
            w.setframerate(24000)
            w.writeframes(samples.tobytes())
    except Exception:
        return 5
    return 0
sys.exit(main())
"##;

fn speak_edge_to_wav(
    wav: &Path,
    text_file: &Path,
    voice: &str,
    rate: Option<i32>,
    cancel: &AtomicBool,
) -> Result<bool, AppError> {
    let python = find_python_with_av().ok_or_else(|| {
        AppError::Custom(
            "Edge 神经语音需要 Python（已安装 av 与 edge-tts），未找到可用 Python".into(),
        )
    })?;
    let pct = rate.unwrap_or(0).clamp(-10, 10) * 10;
    let rate_str = if pct >= 0 {
        format!("+{}%", pct)
    } else {
        format!("{}%", pct)
    };
    let script_path = wav.with_extension("edge_tts.py");
    fs::write(&script_path, EDGE_TTS_WAV_SCRIPT)?;
    let mut command = std::process::Command::new(&python);
    command
        .args([
            script_path.to_string_lossy().as_ref(),
            text_file.to_string_lossy().as_ref(),
            wav.to_string_lossy().as_ref(),
            voice,
            rate_str.as_str(),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .spawn()
        .map_err(|error| AppError::Custom(format!("启动 Edge 语音合成失败: {error}")))?;
    let started = Instant::now();
    let status = loop {
        if cancel.load(Ordering::SeqCst) {
            let _ = child.kill();
            break None;
        }
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if started.elapsed() > Duration::from_secs(120) {
            let _ = child.kill();
            break None;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let _ = fs::remove_file(&script_path);
    Ok(matches!(status, Some(s) if s.success())
        && fs::metadata(wav)
            .map(|meta| meta.len() > 44)
            .unwrap_or(false))
}

fn ps_quote(path: &Path) -> String {
    path.to_string_lossy().replace('\'', "''")
}

fn read_source_manifest(job_dir: &Path) -> Vec<PptSourceMeta> {
    fs::read_to_string(job_dir.join("input").join("source_manifest.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn read_understanding_meta(job_dir: &Path) -> Option<UnderstandingMetaLite> {
    let text = fs::read_to_string(
        job_dir
            .join("input")
            .join("understanding_meta.json"),
    )
    .ok()?;
    serde_json::from_str(&text).ok()
}

/// 只允许普通相对路径，拒绝绝对路径与 `..`。
fn safe_relative(value: &str) -> Result<PathBuf, AppError> {
    let path = Path::new(value.trim());
    if path.as_os_str().is_empty() || path.is_absolute() {
        return Err(AppError::InvalidInput("非法的网页资产路径".into()));
    }
    let mut output = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => output.push(part),
            _ => return Err(AppError::InvalidInput("非法的网页资产路径".into())),
        }
    }
    Ok(output)
}

fn chapter_id(page: u32) -> String {
    format!("page-{page:02}")
}

fn chapter_meta(slide: &PptSlide) -> WebChapterMeta {
    let narrations = effective_narrations(slide);
    let seconds: u32 = narrations.iter().map(|text| estimate_seconds(text)).sum();
    let title = if slide.title.trim().is_empty() {
        format!("第 {} 页", slide.page)
    } else {
        slide.title.trim().to_string()
    };
    WebChapterMeta {
        id: chapter_id(slide.page),
        title,
        page: slide.page,
        steps: narrations.len().max(1),
        estimated_seconds: seconds,
        summary: if slide.core_message.trim().is_empty() {
            slide.main_claim.trim().to_string()
        } else {
            slide.core_message.trim().to_string()
        },
    }
}

/// 页面内节拍口播。
///
/// 优先使用 `slide.narrations`（AI 或用户显式拆分）；缺失时对 `speakerNote`
/// 按句号/问号/叹号/分号切分，最多 [`MAX_WEB_STEPS`] 步，保证至少有 1 步。
fn effective_narrations(slide: &PptSlide) -> Vec<String> {
    let explicit: Vec<String> = slide
        .narrations
        .iter()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
        .take(MAX_WEB_STEPS)
        .collect();
    if !explicit.is_empty() {
        return explicit;
    }
    let mut sentences = split_sentences(&narration_for(slide));
    sentences.truncate(MAX_WEB_STEPS);
    if sentences.is_empty() {
        sentences.push(if slide.title.trim().is_empty() {
            format!("第 {} 页", slide.page)
        } else {
            slide.title.trim().to_string()
        });
    }
    sentences
}

/// 按中文/英文句末标点切分，保留标点；过短片段与下一句合并。
fn split_sentences(text: &str) -> Vec<String> {
    let mut sentences: Vec<String> = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        current.push(ch);
        if matches!(ch, '。' | '！' | '？' | '!' | '?' | '；' | ';' | '\n') {
            let trimmed = current.trim();
            if !trimmed.is_empty() {
                sentences.push(trimmed.to_string());
            }
            current.clear();
        }
    }
    let trimmed = current.trim();
    if !trimmed.is_empty() {
        sentences.push(trimmed.to_string());
    }
    // 把过短片段并入前一句，避免产生只有一个字的 step。
    let mut merged: Vec<String> = Vec::new();
    for sentence in sentences {
        // 只合并真正的碎片（如“好。”“对。”），4 字以上的完整短句保留为独立节拍。
        let short = sentence.chars().filter(|ch| !ch.is_whitespace()).count() < 3;
        if short {
            if let Some(last) = merged.last_mut() {
                last.push_str(&sentence);
                continue;
            }
        }
        merged.push(sentence);
    }
    merged
}

/// 口播文本：优先 speakerNote；缺失时用核心信息与要点拼接。
fn narration_for(slide: &PptSlide) -> String {
    let note = slide.speaker_note.trim();
    if !note.is_empty() {
        return note.to_string();
    }
    let mut parts: Vec<&str> = Vec::new();
    if !slide.core_message.trim().is_empty() {
        parts.push(slide.core_message.trim());
    }
    for bullet in &slide.bullets {
        let bullet = bullet.trim();
        if !bullet.is_empty() {
            parts.push(bullet);
        }
    }
    if parts.is_empty() {
        parts.push(slide.title.trim());
    }
    let mut text = parts.join("。");
    if !text.is_empty() && !text.ends_with('。') {
        text.push('。');
    }
    text
}

fn estimate_seconds(text: &str) -> u32 {
    let chars = text.chars().filter(|ch| !ch.is_whitespace()).count();
    if chars == 0 {
        return 2;
    }
    ((chars as f64 / CHARS_PER_SECOND).ceil() as u32).max(2)
}

fn validate_plan(plan: &PptPlan) -> Vec<String> {
    let mut warnings = Vec::new();
    let total = plan.slides.len();
    for (index, slide) in plan.slides.iter().enumerate() {
        let page = slide.page;
        if slide.title.trim().is_empty() {
            warnings.push(format!("P{page:02} 缺少标题"));
        }
        // 封面 / 结束页按规划约定只保留标题与一句话主张，
        // 不要求 speakerNote 与 evidence，避免误报。
        let is_edge = index == 0 || index + 1 == total;
        if is_edge {
            continue;
        }
        if slide.speaker_note.trim().is_empty() {
            warnings.push(format!(
                "P{page:02} 缺少 speakerNote，口播稿已用要点拼接"
            ));
        }
        if slide.evidence.is_empty() {
            warnings.push(format!(
                "P{page:02} 缺少 evidence，outline 信息池不足，需回原文补充"
            ));
        }
    }
    warnings
}

fn plan_narrations_hash(plan: &PptPlan) -> String {
    let mut buffer = String::new();
    for slide in &plan.slides {
        buffer.push_str(&slide.page.to_string());
        buffer.push('|');
        buffer.push_str(&slide.speaker_note);
        buffer.push('|');
        for narration in &slide.narrations {
            buffer.push_str(narration);
            buffer.push('|');
        }
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in buffer.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

// 保留为「按需导出」构建器：默认流水线不再自动写盘。
#[allow(dead_code)]
fn build_script(title: &str, plan: &PptPlan, chapters: &[WebChapterMeta]) -> String {
    let total_seconds: u32 = chapters.iter().map(|chapter| chapter.estimated_seconds).sum();
    let mut output = String::new();
    output.push_str(&format!("# {title} · 口播稿\n\n"));
    output.push_str(
        "> 派生稿：优先使用大纲 `narrations`；缺失时按 `speakerNote` 句子切分（最多 6 步）；再缺失则用核心信息与要点拼接。\n",
    );
    output.push_str(&format!(
        "> 总时长：约 {}（按中文 ~{:.0} 字/秒估算）\n\n",
        format_duration(total_seconds),
        CHARS_PER_SECOND
    ));
    for (slide, chapter) in plan.slides.iter().zip(chapters.iter()) {
        output.push_str(&format!(
            "## P{:02} {}（约 {}s）\n\n",
            slide.page,
            if chapter.title.is_empty() {
                "未命名页面"
            } else {
                chapter.title.as_str()
            },
            chapter.estimated_seconds
        ));
        for (step, narration) in effective_narrations(slide).iter().enumerate() {
            output.push_str(&format!(
                "<!-- page:{} step:{} -->\n\n",
                slide.page,
                step + 1
            ));
            output.push_str(narration.trim());
            output.push_str("\n\n");
        }
    }
    output
}

// 保留为「按需导出」构建器：默认流水线不再自动写盘。
#[allow(dead_code)]
fn build_outline(
    plan: &PptPlan,
    chapters: &[WebChapterMeta],
    sources: &[PptSourceMeta],
    images: &[PptImageAsset],
) -> String {
    let total_seconds: u32 = chapters.iter().map(|chapter| chapter.estimated_seconds).sum();
    let mut output = String::new();
    output.push_str("# Video Outline\n\n");
    output.push_str("> **主题**：`inherited`（P0 沿用现有模板/主题，P2 再映射 tokens）\n");
    output.push_str(&format!("> **总时长**：约 {}\n", format_duration(total_seconds)));
    output.push_str(&format!(
        "> **章节数**：{} 章 / {} 步\n\n---\n\n",
        chapters.len(),
        chapters.iter().map(|chapter| chapter.steps).sum::<usize>()
    ));

    for (index, (slide, chapter)) in plan.slides.iter().zip(chapters.iter()).enumerate() {
        output.push_str(&format!(
            "## {}. {} — {}{}（{} steps · ~{}s）\n\n",
            index + 1,
            chapter.id,
            chapter.title,
            if chapter.title.is_empty() { "未命名页面" } else { "" },
            chapter.steps,
            chapter.estimated_seconds
        ));
        output.push_str("**信息池**（chapter agent 按需挂副标 / pull-quote / 角标）：\n");
        let is_cover = index == 0;
        let is_closing = index + 1 == plan.slides.len();
        if slide.evidence.is_empty() {
            if is_cover {
                output.push_str("- 封面页：仅展示标题与一句话主张，无需证据。\n");
            } else if is_closing {
                output.push_str("- 结束页：简要收束全篇，无需新增证据。\n");
            } else {
                output.push_str(&format!(
                    "- ⚠️ 本页暂无 evidence —— 来源 plan P{:02}（实现章节时请回原文补充）\n",
                    slide.page
                ));
            }
        } else {
            for evidence in &slide.evidence {
                output.push_str(&format!(
                    "- 事实：{} —— 来源 plan P{:02}\n",
                    evidence.trim(),
                    slide.page
                ));
            }
        }
        for image in images.iter().filter(|image| image.page == Some(slide.page)) {
            output.push_str(&format!(
                "- 配图：{} —— 来源配图资产 {}\n",
                image_label(image),
                image.id
            ));
        }
        output.push_str("\n**开发计划**：\n\n");
        let narrations = effective_narrations(slide);
        for (step, narration) in narrations.iter().enumerate() {
            output.push_str(&format!(
                "- step {} (~{}s) — {}\n",
                step + 1,
                estimate_seconds(narration),
                step_screen_at(slide, step)
            ));
        }
        output.push('\n');
        output.push_str("口播节选：\n> ");
        output.push_str(&first_sentences(&narrations.join(""), 3));
        output.push_str("\n\n---\n\n");
    }

    output.push_str("## 素材清单\n\n");
    if sources.is_empty() {
        output.push_str("- ⚠️ 尚无素材条目。\n");
    } else {
        for source in sources {
            output.push_str(&format!(
                "- ✓ {}（{}，{} 字{}）\n",
                source.title,
                source.source_type,
                source.word_count,
                if source.truncated { "，已截断" } else { "" }
            ));
        }
    }
    for image in images {
        output.push_str(&format!(
            "- ✓ 配图：{}{}\n",
            image_label(image),
            image
                .page
                .map(|page| format!("（P{page:02}）"))
                .unwrap_or_default()
        ));
    }
    output
}

fn extract_hex_colors(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut colors: Vec<String> = Vec::new();
    let mut index = 0;
    while index + 7 <= bytes.len() {
        if bytes[index] == b'#' {
            let candidate = &text[index + 1..index + 7];
            if candidate.chars().all(|ch| ch.is_ascii_hexdigit()) {
                let hex = format!("#{}", candidate.to_ascii_lowercase());
                if !colors.contains(&hex) {
                    colors.push(hex);
                }
                index += 7;
                continue;
            }
        }
        index += 1;
    }
    colors
}

fn hex_rgb(hex: &str) -> Option<(f32, f32, f32)> {
    let value = hex.trim_start_matches('#');
    if value.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&value[0..2], 16).ok()? as f32 / 255.0;
    let g = u8::from_str_radix(&value[2..4], 16).ok()? as f32 / 255.0;
    let b = u8::from_str_radix(&value[4..6], 16).ok()? as f32 / 255.0;
    Some((r, g, b))
}

fn rgb_hex(rgb: (f32, f32, f32)) -> String {
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}",
        channel(rgb.0),
        channel(rgb.1),
        channel(rgb.2)
    )
}

fn luminance(rgb: (f32, f32, f32)) -> f32 {
    0.2126 * rgb.0 + 0.7152 * rgb.1 + 0.0722 * rgb.2
}

fn saturation(rgb: (f32, f32, f32)) -> f32 {
    let max = rgb.0.max(rgb.1).max(rgb.2);
    let min = rgb.0.min(rgb.1).min(rgb.2);
    max - min
}

fn mix_hex(from: &str, to: &str, ratio: f32) -> String {
    match (hex_rgb(from), hex_rgb(to)) {
        (Some(a), Some(b)) => rgb_hex((
            a.0 * (1.0 - ratio) + b.0 * ratio,
            a.1 * (1.0 - ratio) + b.1 * ratio,
            a.2 * (1.0 - ratio) + b.2 * ratio,
        )),
        _ => from.to_string(),
    }
}

fn pick_font(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    FONT_CANDIDATES
        .iter()
        .find(|font| lower.contains(&font.to_lowercase()))
        .map(|font| (*font).to_string())
}

/// 从 `project/spec_lock.md` 的调色板推导主题；找不到时使用内置深色主题。
fn build_theme(job_dir: &Path, template_id: Option<&str>) -> (WebTheme, String) {
    let spec = fs::read_to_string(job_dir.join("project").join("spec_lock.md")).unwrap_or_default();
    let mut parsed: Vec<(String, (f32, f32, f32))> = extract_hex_colors(&spec)
        .into_iter()
        .filter_map(|hex| hex_rgb(&hex).map(|rgb| (hex, rgb)))
        .collect();

    let (shell, surface, text, accent) = if parsed.len() >= 3 {
        parsed.sort_by(|a, b| {
            luminance(a.1)
                .partial_cmp(&luminance(b.1))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let shell = parsed.first().map(|(hex, _)| hex.clone()).unwrap();
        let text = parsed.last().map(|(hex, _)| hex.clone()).unwrap();
        let surface = parsed
            .get(1)
            .map(|(hex, _)| hex.clone())
            .unwrap_or_else(|| mix_hex(&shell, &text, 0.08));
        let accent = parsed
            .iter()
            .filter(|(_, rgb)| saturation(*rgb) > 0.08)
            .max_by(|a, b| {
                saturation(a.1)
                    .partial_cmp(&saturation(b.1))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|(hex, _)| hex.clone())
            .unwrap_or_else(|| DEFAULT_ACCENT.to_string());
        (shell, surface, text, accent)
    } else {
        (
            DEFAULT_SHELL.to_string(),
            DEFAULT_SURFACE.to_string(),
            DEFAULT_TEXT.to_string(),
            DEFAULT_ACCENT.to_string(),
        )
    };

    let font = pick_font(&spec).unwrap_or_else(|| "Microsoft YaHei".to_string());
    let theme = WebTheme {
        id: template_id
            .filter(|value| !value.trim().is_empty())
            .unwrap_or("inherited")
            .to_string(),
        name: if spec.trim().is_empty() {
            "默认主题（未找到 spec_lock）".into()
        } else {
            "继承模板调色板".into()
        },
        colors: WebThemeColors {
            surface_2: mix_hex(&surface, &text, 0.06),
            text_2: mix_hex(&text, &shell, 0.28),
            text_mute: mix_hex(&text, &shell, 0.55),
            rule: mix_hex(&surface, &text, 0.18),
            accent_soft: mix_hex(&accent, &text, 0.35),
            shell,
            surface,
            text,
            accent,
        },
        fonts: WebThemeFonts {
            display: font.clone(),
            body: font,
            mono: "Consolas".into(),
        },
    };
    let css = theme_tokens_css(&theme);
    (theme, css)
}

fn theme_tokens_css(theme: &WebTheme) -> String {
    let colors = &theme.colors;
    let fonts = &theme.fonts;
    format!(
        ":root {{\n  --shell: {shell};\n  --surface: {surface};\n  --surface-2: {surface2};\n  --text: {text};\n  --text-2: {text2};\n  --text-mute: {mute};\n  --rule: {rule};\n  --accent: {accent};\n  --accent-soft: {accent_soft};\n  --font-display: \"{display}\", \"Microsoft YaHei\", system-ui, sans-serif;\n  --font-body: \"{body}\", \"Microsoft YaHei\", system-ui, sans-serif;\n  --font-mono: \"{mono}\", Consolas, monospace;\n}}\n",
        shell = colors.shell,
        surface = colors.surface,
        surface2 = colors.surface_2,
        text = colors.text,
        text2 = colors.text_2,
        mute = colors.text_mute,
        rule = colors.rule,
        accent = colors.accent,
        accent_soft = colors.accent_soft,
        display = fonts.display,
        body = fonts.body,
        mono = fonts.mono,
    )
}

fn layout_for(index: usize, total: usize, slide: &PptSlide, images: &[PptImageAsset]) -> &'static str {
    if index == 0 {
        return "cover";
    }
    if index + 1 == total {
        return "closing";
    }
    if images.iter().any(|image| image.page == Some(slide.page)) {
        return "media";
    }
    match slide.relation.as_str() {
        "timeline" => "timeline",
        "compare" => "compare",
        "process" | "cause" => "process",
        _ => match slide.chart_type.as_str() {
            "timeline" => "timeline",
            "compare" | "matrix" => "compare",
            "process" => "process",
            "cards" | "highlight" | "summary" => "cards",
            _ if !slide.content_blocks.is_empty() => "cards",
            _ => "list",
        },
    }
}

/// 读取每页的正式草稿 SVG（缺失时回退模板预览稿），并提取顶层动画分组。
fn load_visual_slides(
    plan: &PptPlan,
    job_dir: &Path,
    prefer: &str,
) -> (String, Vec<Option<VisualSlide>>) {
    let formal_dir = job_dir.join("project").join("svg_output");
    let preview_dir = job_dir.join("project").join("svg_preview");
    // 来源优先级：显式 preview 时先读预览；auto/formal 维持正式草稿优先。
    let order: [(&Path, bool); 2] = if prefer == "preview" {
        [(preview_dir.as_path(), false), (formal_dir.as_path(), true)]
    } else {
        [(formal_dir.as_path(), true), (preview_dir.as_path(), false)]
    };
    let mut used_formal = false;
    let mut used_preview = false;
    let visuals: Vec<Option<VisualSlide>> = plan
        .slides
        .iter()
        .map(|slide| {
            let name = format!("P{:02}.svg", slide.page);
            for (dir, is_formal) in order {
                let path = dir.join(&name);
                if let Ok(raw) = fs::read_to_string(&path) {
                    let svg = sanitize_inline_svg(&raw);
                    let groups = extract_top_level_groups(&svg);
                    if is_formal {
                        used_formal = true;
                    } else {
                        used_preview = true;
                    }
                    return Some(VisualSlide { svg, groups });
                }
            }
            None
        })
        .collect();
    let source = if used_formal {
        "formal"
    } else if used_preview {
        "preview"
    } else {
        "none"
    };
    (source.to_string(), visuals)
}

fn read_animation_params(job_dir: &Path) -> WebAnimation {
    let path = job_dir.join("animations.json");
    let value = fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    let animation = value
        .as_ref()
        .and_then(|value| value.pointer("/defaults/animation"));
    let number = |key: &str| {
        animation
            .and_then(|value| value.get(key))
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.4) as f32
    };
    let effect = animation
        .and_then(|value| value.get("effect"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("auto")
        .to_string();
    // 尚未导出过时没有 animations.json：以作业选项为准（默认 auto）。
    let enabled = if value.is_some() {
        true
    } else {
        load_job_spec_value(job_dir)
            .pointer("/options/animationMode")
            .and_then(serde_json::Value::as_str)
            .map(|mode| mode.trim().to_ascii_lowercase() != "none")
            .unwrap_or(true)
    };
    WebAnimation {
        enabled,
        duration: number("duration"),
        stagger: number("stagger"),
        effect,
    }
}

fn load_job_spec_value(job_dir: &Path) -> serde_json::Value {
    fs::read_to_string(job_dir.join("job.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| json!({}))
}

/// 视频画面来源偏好：auto（正式优先）/ formal / preview。默认 auto。
fn read_video_source(job_dir: &Path) -> String {
    match load_job_spec_value(job_dir)
        .pointer("/options/videoSource")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("preview") => "preview".into(),
        Some("formal") => "formal".into(),
        _ => "auto".into(),
    }
}

/// 写入 options.videoSource，保留 job.json 其它字段。
fn write_video_source(job_dir: &Path, source: &str) -> Result<(), AppError> {
    let normalized = match source.trim().to_ascii_lowercase().as_str() {
        "preview" => "preview",
        "formal" => "formal",
        _ => "auto",
    };
    let path = job_dir.join("job.json");
    let mut spec = if path.is_file() {
        serde_json::from_str::<serde_json::Value>(&fs::read_to_string(&path)?)?
    } else {
        json!({})
    };
    if !spec.is_object() {
        spec = json!({});
    }
    if !spec.get("options").map(|value| value.is_object()).unwrap_or(false) {
        spec["options"] = json!({});
    }
    spec["options"]["videoSource"] = json!(normalized);
    fs::write(&path, serde_json::to_vec_pretty(&spec)?)?;
    Ok(())
}

/// 指定来源目录下是否存在 SVG 页面。
fn visual_dir_has_pages(job_dir: &Path, source: &str) -> bool {
    let dir = match source {
        "preview" => job_dir.join("project").join("svg_preview"),
        "formal" => job_dir.join("project").join("svg_output"),
        _ => return false,
    };
    fs::read_dir(&dir)
        .map(|entries| {
            entries.flatten().any(|entry| {
                entry
                    .path()
                    .extension()
                    .and_then(|value| value.to_str())
                    .map(|value| value.eq_ignore_ascii_case("svg"))
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false)
}

/// 把 step 映射为“当前应可见的分组列表”。
fn reveal_step_groups(
    groups: &[String],
    steps: usize,
    enabled: bool,
) -> Vec<Vec<String>> {
    let steps = steps.max(1);
    if groups.is_empty() {
        return vec![Vec::new(); steps];
    }
    if !enabled {
        // PPT 未启用对象动画时，网页也保持静态：所有分组从第一步就可见。
        return vec![groups.to_vec(); steps];
    }
    (0..steps)
        .map(|step| {
            let count = if steps <= 1 {
                groups.len()
            } else {
                ((step + 1) * groups.len() + steps - 1) / steps
            };
            groups[..count.min(groups.len())].to_vec()
        })
        .collect()
}

/// 清洗内联 SVG：移除脚本、事件属性与外部链接，保留 id/分组与 data URI 图片。
fn sanitize_inline_svg(svg: &str) -> String {
    let mut cleaned = remove_tag_blocks(svg, "script");
    cleaned = remove_tag_blocks(&cleaned, "foreignObject");
    if let Ok(re) = Regex::new(r#"(?is)\son[a-z]+\s*=\s*("[^"]*"|'[^']*'|[^\s>]+)"#) {
        cleaned = re.replace_all(&cleaned, "").to_string();
    }
    if let Ok(re) = Regex::new(
        r#"(?i)\s(?:xlink:href|href)\s*=\s*"(?:https?:|javascript:|//)[^"]*""#,
    ) {
        cleaned = re.replace_all(&cleaned, "").to_string();
    }
    cleaned
}

fn remove_tag_blocks(input: &str, tag: &str) -> String {
    let pattern = format!(r"(?is)<{tag}\b[^>]*>.*?</{tag}\s*>|<{tag}\b[^>]*/>");
    Regex::new(&pattern)
        .map(|re| re.replace_all(input, "").to_string())
        .unwrap_or_else(|_| input.to_string())
}

/// 按文档顺序提取 `<svg>` 下直接子级、带 id 且非页面 chrome 的分组。
fn extract_top_level_groups(svg: &str) -> Vec<String> {
    let bytes = svg.as_bytes();
    let mut index = 0;
    let mut depth = 0i32;
    let mut groups: Vec<String> = Vec::new();
    while index < bytes.len() {
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }
        let rest = &svg[index..];
        if rest.starts_with("<!--") {
            if let Some(end) = rest[4..].find("-->") {
                index += 4 + end + 3;
                continue;
            }
            break;
        }
        if rest.starts_with("</g") {
            depth = (depth - 1).max(0);
            index += 1;
            continue;
        }
        if rest.starts_with("<g") {
            let tag_end = rest.find('>').map(|offset| index + offset);
            let Some(tag_end) = tag_end else { break };
            let tag = &svg[index..=tag_end];
            let self_closing = tag.trim_end().ends_with("/>");
            if depth == 0 && !self_closing {
                if let Some(id) = extract_attr(tag, "id") {
                    if !is_chrome_group(&id) && !groups.contains(&id) {
                        groups.push(id);
                    }
                }
            }
            if !self_closing {
                depth += 1;
            }
            index = tag_end + 1;
            continue;
        }
        if let Some(offset) = rest.find('>') {
            index += offset + 1;
        } else {
            break;
        }
    }
    groups
}

fn extract_attr(tag: &str, name: &str) -> Option<String> {
    for quote in ['"', '\''] {
        let needle = format!("{name}={quote}");
        if let Some(position) = tag.find(&needle) {
            let rest = &tag[position + needle.len()..];
            if let Some(end) = rest.find(quote) {
                return Some(rest[..end].to_string());
            }
        }
    }
    None
}

fn is_chrome_group(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    lower
        .split(|ch| ch == '-' || ch == '_' || ch == '.')
        .any(|token| {
            matches!(
                token,
                "header"
                    | "footer"
                    | "background"
                    | "watermark"
                    | "logo"
                    | "pagenumber"
                    | "pageno"
            )
        })
}

fn build_slides_ts(
    plan: &PptPlan,
    visuals: &[Option<VisualSlide>],
) -> Result<String, AppError> {
    let mut map = serde_json::Map::new();
    for (slide, visual) in plan.slides.iter().zip(visuals.iter()) {
        if let Some(visual) = visual {
            map.insert(
                chapter_id(slide.page),
                serde_json::Value::String(visual.svg.clone()),
            );
        }
    }
    Ok(format!(
        "export const slides: Record<string, string> = {};\n",
        serde_json::to_string(&serde_json::Value::Object(map))?
    ))
}

fn build_chapters_json(
    plan: &PptPlan,
    chapters: &[WebChapterMeta],
    images: &[PptImageAsset],
    visuals: &[Option<VisualSlide>],
    animation: &WebAnimation,
) -> Result<String, AppError> {
    let total = plan.slides.len();
    let list: Vec<_> = plan
        .slides
        .iter()
        .zip(chapters.iter())
        .enumerate()
        .map(|(index, (slide, chapter))| {
            let narrations = effective_narrations(slide);
            let step_seconds: Vec<u32> = narrations
                .iter()
                .map(|text| estimate_seconds(text))
                .collect();
            let blocks: Vec<_> = slide
                .content_blocks
                .iter()
                .map(|block| json!({ "label": block.label, "text": block.text }))
                .collect();
            let page_images: Vec<_> = images
                .iter()
                .filter(|image| image.page == Some(slide.page))
                .map(|image| {
                    json!({
                        "src": format!("../images/{}", image.filename),
                        "caption": image_label(image),
                    })
                })
                .collect();
            let visual = visuals.get(index).and_then(|item| item.as_ref());
            let groups = visual
                .map(|item| item.groups.clone())
                .unwrap_or_default();
            let step_groups = reveal_step_groups(&groups, chapter.steps, animation.enabled);
            json!({
                "id": chapter.id,
                "title": chapter.title,
                "page": slide.page,
                "layout": layout_for(index, total, slide, images),
                "visual": if visual.is_some() { "svg" } else { "generic" },
                "slide": visual.map(|_| format!("slides/P{:02}.svg", slide.page)),
                "svgGroups": groups,
                "stepGroups": step_groups,
                "animation": animation,
                "core": slide.core_message,
                "claim": slide.main_claim,
                "bullets": slide.bullets,
                "blocks": blocks,
                "evidence": slide.evidence,
                "images": page_images,
                "steps": chapter.steps,
                "seconds": chapter.estimated_seconds,
                "stepSeconds": step_seconds,
                "narrations": narrations,
            })
        })
        .collect();
    Ok(serde_json::to_string_pretty(&json!({
        "title": plan.title,
        "chapters": list,
    }))?)
}

/// 把配图与音频同步到 React 工程的 `public/`，保证 Vite 预览可访问。
fn sync_site_assets(web_dir: &Path, job_dir: &Path) {
    let public_dir = web_dir.join(SITE_DIR).join("public");
    let images_src = job_dir.join("project").join("images");
    let images_dst = public_dir.join("images");
    if images_src.is_dir() {
        let _ = fs::create_dir_all(&images_dst);
        if let Ok(entries) = fs::read_dir(&images_src) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() {
                    let _ = fs::copy(&path, images_dst.join(entry.file_name()));
                }
            }
        }
    }
    let audio_src = web_dir.join(AUDIO_DIR);
    let audio_dst = public_dir.join(AUDIO_DIR);
    if let Ok(chapters) = fs::read_dir(&audio_src) {
        for chapter in chapters.flatten() {
            let path = chapter.path();
            if !path.is_dir() {
                continue;
            }
            let target = audio_dst.join(chapter.file_name());
            let _ = fs::create_dir_all(&target);
            if let Ok(files) = fs::read_dir(&path) {
                for file in files.flatten() {
                    let file_path = file.path();
                    if file_path.extension().and_then(|ext| ext.to_str()) == Some("wav") {
                        let _ = fs::copy(&file_path, target.join(file.file_name()));
                    }
                }
            }
        }
    }
}

fn write_site(
    site_dir: &Path,
    tokens_css: &str,
    deck_json: &str,
    slides_ts: &str,
) -> Result<(), AppError> {
    let src = site_dir.join("src");
    fs::create_dir_all(&src)?;
    fs::write(site_dir.join("package.json"), SITE_PACKAGE_JSON)?;
    fs::write(site_dir.join("vite.config.ts"), SITE_VITE_CONFIG)?;
    fs::write(site_dir.join("tsconfig.json"), SITE_TSCONFIG)?;
    fs::write(site_dir.join("index.html"), SITE_INDEX_HTML)?;
    fs::write(src.join("main.tsx"), SITE_MAIN_TSX)?;
    fs::write(src.join("App.tsx"), SITE_APP_TSX)?;
    fs::write(src.join("styles.css"), SITE_STYLES_CSS)?;
    fs::write(src.join("tokens.css"), tokens_css)?;
    fs::write(src.join("deck.ts"), format!("export const deck = {deck_json};\n"))?;
    fs::write(src.join("slides.ts"), slides_ts)?;
    Ok(())
}

const SITE_PACKAGE_JSON: &str = r##"{
  "name": "ppt-web-deck",
  "private": true,
  "version": "0.1.0",
  "type": "module",
  "scripts": {
    "dev": "vite",
    "build": "vite build",
    "preview": "vite preview"
  },
  "dependencies": {
    "react": "^19.0.0",
    "react-dom": "^19.0.0"
  },
  "devDependencies": {
    "@vitejs/plugin-react": "^5.0.0",
    "typescript": "^5.8.0",
    "vite": "^7.0.0"
  }
}
"##;

const SITE_VITE_CONFIG: &str = r##"import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  server: { port: 5173 },
});
"##;

const SITE_TSCONFIG: &str = r##"{
  "compilerOptions": {
    "target": "ES2020",
    "lib": ["ES2020", "DOM", "DOM.Iterable"],
    "module": "ESNext",
    "moduleResolution": "Bundler",
    "jsx": "react-jsx",
    "strict": false,
    "skipLibCheck": true,
    "noEmit": true
  },
  "include": ["src"]
}
"##;

const SITE_INDEX_HTML: &str = r##"<!doctype html>
<html lang="zh-CN">
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width,initial-scale=1" />
    <title>PPT Web Deck</title>
  </head>
  <body>
    <div id="root"></div>
    <script type="module" src="/src/main.tsx"></script>
  </body>
</html>
"##;

const SITE_MAIN_TSX: &str = r##"import { createRoot } from "react-dom/client";
import App from "./App";

createRoot(document.getElementById("root")!).render(<App />);
"##;

const SITE_STYLES_CSS: &str = r##"@import "./tokens.css";

html, body, #root {
  margin: 0;
  height: 100%;
  background: var(--shell);
  color: var(--text);
  overflow: hidden;
  font-family: var(--font-body), system-ui, sans-serif;
}
.root { position: fixed; inset: 0; }
.stage-wrap {
  position: fixed; inset: 0; display: flex; align-items: center; justify-content: center;
}
.stage {
  width: 1920px; height: 1080px; transform-origin: center center;
  box-sizing: border-box; padding: 140px 160px;
  display: flex; flex-direction: column; justify-content: center; gap: 36px;
  background: radial-gradient(circle at 25% 20%, var(--surface) 0%, var(--shell) 70%);
  overflow: hidden; cursor: pointer;
}
h1 {
  font-family: var(--font-display), system-ui, sans-serif;
  font-size: 112px; line-height: 1.08; margin: 0; letter-spacing: -2px; color: var(--text);
}
.core { font-size: 44px; line-height: 1.35; color: var(--text-2); max-width: 1450px; margin: 0; }
.claim { font-size: 56px; line-height: 1.25; color: var(--accent); margin: 0; font-family: var(--font-display); }
ul.bullets { list-style: none; padding: 0; margin: 0; display: flex; flex-direction: column; gap: 26px; max-width: 1450px; }
ul.bullets li {
  font-size: 42px; line-height: 1.35; color: var(--text);
  opacity: 0; transform: translateY(14px); transition: opacity .35s ease, transform .35s ease;
}
ul.bullets li.on { opacity: 1; transform: none; }
.blocks { display: grid; grid-template-columns: repeat(auto-fit, minmax(360px, 1fr)); gap: 28px; max-width: 1500px; }
.block {
  border: 1px solid var(--rule); background: var(--surface-2); border-radius: 6px; padding: 28px 32px;
  opacity: 0; transform: translateY(14px); transition: opacity .35s ease, transform .35s ease;
}
.block.on { opacity: 1; transform: none; }
.block .label { font-size: 26px; color: var(--accent); margin-bottom: 10px; font-family: var(--font-mono), monospace; }
.block .text { font-size: 32px; line-height: 1.4; }
.evidence {
  margin-top: 10px; font-size: 26px; line-height: 1.5; color: var(--text-mute);
  max-width: 1450px; opacity: 0; transition: opacity .35s ease;
}
.evidence.on { opacity: 1; }
.media { display: flex; gap: 28px; align-items: center; flex-wrap: wrap; }
.media img { max-height: 360px; max-width: 46%; object-fit: contain; border-radius: 4px; }
.layout-cover h1 { font-size: 136px; }
.layout-closing h1 { font-size: 96px; }
.layout-compare .blocks { grid-template-columns: repeat(2, 1fr); }
.layout-timeline ul.bullets li { border-left: 4px solid var(--accent); padding-left: 24px; }
.layout-process .blocks { grid-template-columns: repeat(auto-fit, minmax(300px, 1fr)); }
.layout-media .media img { max-height: 420px; }
.stage-svg { padding: 0; gap: 0; background: var(--surface); }
.svg-host { width: 100%; height: 100%; }
.svg-host svg { width: 100%; height: 100%; display: block; }
.reveal { opacity: 0; transition: opacity .4s ease; }
.reveal.on { opacity: 1; }
.bar { position: fixed; left: 0; right: 0; bottom: 0; height: 8px; display: flex; gap: 2px; opacity: 0; transition: opacity .2s; }
.bar:hover { opacity: .9; }
.seg { flex: 1; background: var(--surface); position: relative; cursor: pointer; }
.seg .fill { position: absolute; inset: 0; width: 0; background: var(--accent); transition: width .2s; }
.hint {
  position: fixed; right: 18px; bottom: 16px; font-size: 12px; color: var(--text-mute);
  opacity: 0; transition: opacity .2s; font-family: var(--font-mono), monospace;
}
.root:hover .hint { opacity: .6; }
"##;

const SITE_APP_TSX: &str = r##"import { useEffect, useRef, useState } from "react";
import { deck } from "./deck";
import { slides } from "./slides";
import "./styles.css";

type Block = { label: string; text: string };
type DeckImage = { src: string; caption: string };
type Animation = { enabled: boolean; duration: number; stagger: number; effect: string };
type Chapter = {
  id: string;
  title: string;
  page: number;
  layout: string;
  visual: string;
  slide: string | null;
  svgGroups: string[];
  stepGroups: string[][];
  animation: Animation;
  core: string;
  claim: string;
  bullets: string[];
  blocks: Block[];
  evidence: string[];
  images: DeckImage[];
  steps: number;
  seconds: number;
  stepSeconds: number[];
  narrations: string[];
};

const chapters = (deck as { title: string; chapters: Chapter[] }).chapters;

export default function App() {
  const [cursor, setCursor] = useState({ c: 0, s: 0 });
  const [auto, setAuto] = useState(
    () => new URLSearchParams(location.search).get("auto") === "1",
  );
  const stageRef = useRef<HTMLDivElement>(null);
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const timerRef = useRef<number | null>(null);
  const pendingRef = useRef(false);
  const svgRef = useRef<HTMLDivElement>(null);
  const lastChapterRef = useRef<string | null>(null);

  const chapter = chapters[cursor.c];
  const steps = Math.max(1, chapter?.steps || 1);

  function stopAudio() {
    if (audioRef.current) {
      audioRef.current.onended = null;
      audioRef.current.onerror = null;
      audioRef.current.pause();
      audioRef.current = null;
    }
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
  }

  function next() {
    setCursor(({ c, s }) => {
      const total = Math.max(1, chapters[c].steps || 1);
      if (s < total - 1) return { c, s: s + 1 };
      if (c < chapters.length - 1) return { c: c + 1, s: 0 };
      return { c, s };
    });
  }

  function prev() {
    setCursor(({ c, s }) => {
      if (s > 0) return { c, s: s - 1 };
      if (c > 0) return { c: c - 1, s: Math.max(0, (chapters[c - 1].steps || 1) - 1) };
      return { c, s };
    });
  }

  useEffect(() => {
    const fit = () => {
      const scale = Math.min(window.innerWidth / 1920, window.innerHeight / 1080);
      if (stageRef.current) stageRef.current.style.transform = `scale(${scale})`;
    };
    fit();
    window.addEventListener("resize", fit);
    return () => window.removeEventListener("resize", fit);
  }, []);

  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (event.key === "ArrowRight" || event.key === " ") {
        event.preventDefault();
        next();
      } else if (event.key === "ArrowLeft" || event.key === "Backspace") {
        event.preventDefault();
        prev();
      } else if (event.key.toLowerCase() === "a") {
        setAuto((value) => !value);
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  useEffect(() => {
    stopAudio();
    if (!auto || !chapter) return;
    const audio = new Audio(`audio/${chapter.id}/${cursor.s + 1}.wav`);
    audioRef.current = audio;
    audio.onended = () => next();
    audio.onerror = () => {
      const seconds = chapter.stepSeconds[cursor.s] ?? chapter.seconds ?? 3;
      timerRef.current = window.setTimeout(() => next(), Math.max(1500, seconds * 1000));
    };
    audio.play().catch(() => {
      pendingRef.current = true;
    });
    return stopAudio;
  }, [cursor.c, cursor.s, auto]);

  useEffect(() => {
    const node = svgRef.current;
    if (!node) return;
    if (!chapter || chapter.visual !== "svg") {
      lastChapterRef.current = null;
      return;
    }
    const svg = slides[chapter.id];
    if (!svg) {
      lastChapterRef.current = null;
      return;
    }
    const isNewChapter = lastChapterRef.current !== chapter.id;
    if (isNewChapter) {
      lastChapterRef.current = chapter.id;
      node.innerHTML = svg;
    }
    const groups = Array.from(node.querySelectorAll<SVGGElement>("svg > g[id]"));
    const visibleIds = new Set(chapter.stepGroups[cursor.s] ?? []);
    const duration = chapter.animation?.duration ?? 0.4;
    const stagger = chapter.animation?.stagger ?? 0.4;
    const apply = () => {
      groups.forEach((group, index) => {
        group.classList.add("reveal");
        group.style.transitionDuration = `${duration}s`;
        if (visibleIds.has(group.id)) {
          group.classList.add("on");
          if (isNewChapter) {
            group.style.transitionDelay = `${(index * stagger).toFixed(2)}s`;
          }
        } else {
          group.classList.remove("on");
        }
      });
    };
    if (isNewChapter) {
      requestAnimationFrame(apply);
    } else {
      apply();
    }
  }, [cursor.c, cursor.s, chapter]);

  function handleAdvance() {
    if (auto && pendingRef.current) {
      pendingRef.current = false;
      audioRef.current?.play().catch(() => undefined);
      return;
    }
    next();
  }

  if (!chapter) return null;
  const visible = (index: number) => cursor.s >= index;

  return (
    <div className="root">
      <div className="stage-wrap">
        <div
          ref={stageRef}
          className={`stage ${chapter.visual === "svg" ? "stage-svg" : `layout-${chapter.layout}`}`}
          onClick={handleAdvance}
        >
          {chapter.visual === "svg" && slides[chapter.id] ? (
            <div className="svg-host" ref={svgRef} />
          ) : (
            <>
          <h1>{chapter.title}</h1>
          {chapter.claim && chapter.claim !== chapter.core && <p className="claim">{chapter.claim}</p>}
          {chapter.core && <p className="core">{chapter.core}</p>}
          {chapter.blocks.length > 0 ? (
            <div className="blocks">
              {chapter.blocks.map((block, index) => (
                <div key={index} className={`block${visible(index) ? " on" : ""}`}>
                  <div className="label">{block.label}</div>
                  <div className="text">{block.text}</div>
                </div>
              ))}
            </div>
          ) : (
            <ul className="bullets">
              {chapter.bullets.map((bullet, index) => (
                <li key={index} className={visible(index) ? "on" : ""}>{bullet}</li>
              ))}
            </ul>
          )}
          {chapter.evidence.length > 0 && (
            <div className={`evidence${cursor.s >= steps - 1 ? " on" : ""}`}>
              {chapter.evidence.join("  ·  ")}
            </div>
          )}
          {chapter.images.length > 0 && (
            <div className="media">
              {chapter.images.map((image, index) => (
                <img key={index} src={image.src.replace("../images/", "/images/")} alt={image.caption} />
              ))}
            </div>
          )}
            </>
          )}
        </div>
      </div>
      <div className="bar">
        {chapters.map((item, index) => {
          const percent = index < cursor.c
            ? 100
            : index === cursor.c
              ? Math.round(((cursor.s + 1) / Math.max(1, item.steps || 1)) * 100)
              : 0;
          return (
            <div key={item.id} className="seg" onClick={() => setCursor({ c: index, s: 0 })}>
              <div className="fill" style={{ width: `${percent}%` }} />
            </div>
          );
        })}
      </div>
      <div className="hint">
        {auto ? "自动播放（A 切换）" : "A 自动播放"} · ← → / Space · 点击推进
      </div>
    </div>
  );
}
"##;

// 保留为「按需导出」构建器：默认流水线不再自动写盘。
#[allow(dead_code)]
fn build_narrations_json(
    job_id: &str,
    plan: &PptPlan,
    chapters: &[WebChapterMeta],
) -> Result<String, AppError> {
    let chapters_json: Vec<_> = plan
        .slides
        .iter()
        .zip(chapters.iter())
        .map(|(slide, chapter)| {
            let steps: Vec<_> = effective_narrations(slide)
                .iter()
                .enumerate()
                .map(|(index, text)| {
                    json!({
                        "step": index + 1,
                        "text": text,
                        "estimatedSeconds": estimate_seconds(text),
                    })
                })
                .collect();
            json!({
                "id": chapter.id,
                "title": chapter.title,
                "page": slide.page,
                "steps": steps,
                "estimatedSeconds": chapter.estimated_seconds,
            })
        })
        .collect();
    let value = json!({
        "jobId": job_id,
        "title": plan.title,
        "chapters": chapters_json,
    });
    Ok(serde_json::to_string_pretty(&value)?)
}

fn build_preview_html(
    plan: &PptPlan,
    chapters: &[WebChapterMeta],
    images: &[PptImageAsset],
    visuals: &[Option<VisualSlide>],
    animation: &WebAnimation,
) -> Result<String, AppError> {
    let chapters_json: Vec<_> = plan
        .slides
        .iter()
        .zip(chapters.iter())
        .map(|(slide, chapter)| {
            let blocks: Vec<_> = slide
                .content_blocks
                .iter()
                .map(|block| json!({ "label": block.label, "text": block.text }))
                .collect();
            let page_images: Vec<_> = images
                .iter()
                .filter(|image| image.page == Some(slide.page))
                .map(|image| {
                    json!({
                        "src": format!("../images/{}", image.filename),
                        "caption": image_label(image),
                    })
                })
                .collect();
            let narrations = effective_narrations(slide);
            let step_seconds: Vec<u32> = narrations
                .iter()
                .map(|text| estimate_seconds(text))
                .collect();
            let visual = visuals
                .get(chapter.page.saturating_sub(1) as usize)
                .and_then(|item| item.as_ref());
            let groups = visual
                .map(|item| item.groups.clone())
                .unwrap_or_default();
            let step_groups = reveal_step_groups(&groups, chapter.steps, animation.enabled);
            json!({
                "id": chapter.id,
                "title": chapter.title,
                "page": slide.page,
                "layout": layout_for(
                    slide.page.saturating_sub(1) as usize,
                    plan.slides.len(),
                    slide,
                    images,
                ),
                "visual": if visual.is_some() { "svg" } else { "generic" },
                "svg": visual.map(|item| item.svg.clone()).unwrap_or_default(),
                "svgGroups": groups,
                "stepGroups": step_groups,
                "animation": animation,
                "core": slide.core_message,
                "claim": slide.main_claim,
                "bullets": slide.bullets,
                "blocks": blocks,
                "evidence": slide.evidence,
                "images": page_images,
                "steps": chapter.steps,
                "seconds": chapter.estimated_seconds,
                "stepSeconds": step_seconds,
                "narrations": narrations,
            })
        })
        .collect();
    let deck = json!({
        "title": plan.title,
        "animation": animation,
        "chapters": chapters_json,
    });
    // 防止素材中的 `</script>` 提前结束脚本块。
    let deck_json = serde_json::to_string(&deck)?.replace("</", "<\\/");

    let mut html = String::new();
    html.push_str("<!doctype html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\">");
    html.push_str("<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">");
    html.push_str("<title>");
    html.push_str(&html_escape(&plan.title));
    html.push_str(" · 网页预览</title><link rel=\"stylesheet\" href=\"tokens.css\"><style>");
    html.push_str(
        "html,body{margin:0;height:100%;background:var(--shell,#0b0d10);color:var(--text,#f4f1ea);overflow:hidden;"
    );
    html.push_str("font-family:var(--font-body,'Microsoft YaHei'),'PingFang SC',system-ui,sans-serif}");
    html.push_str("#stage-wrap{position:fixed;inset:0;display:flex;align-items:center;justify-content:center}");
    html.push_str("#stage{width:1920px;height:1080px;flex:0 0 auto;transform-origin:center center;position:relative;");
    html.push_str("box-sizing:border-box;padding:140px 160px;display:flex;flex-direction:column;justify-content:center;gap:36px;");
    html.push_str("background:radial-gradient(circle at 25% 20%,var(--surface,#1b2230) 0%,var(--shell,#0b0d10) 70%);overflow:hidden;cursor:pointer}");
    html.push_str("h1{font-family:var(--font-display,'Microsoft YaHei'),system-ui,sans-serif;font-size:112px;line-height:1.08;margin:0;letter-spacing:-2px;color:var(--text,#f4f1ea)}");
    html.push_str(".core{font-size:44px;line-height:1.35;color:var(--text-2,#c9d1e0);max-width:1450px;margin:0}");
    html.push_str(".claim{font-size:56px;line-height:1.25;color:var(--accent,#f0a96b);margin:0;font-family:var(--font-display,'Microsoft YaHei')}");
    html.push_str("ul.bullets{list-style:none;padding:0;margin:0;display:flex;flex-direction:column;gap:26px;max-width:1450px}");
    html.push_str("ul.bullets li{font-size:42px;line-height:1.35;color:var(--text,#e7e2d8);opacity:0;transform:translateY(14px);");
    html.push_str("transition:opacity .35s ease,transform .35s ease}ul.bullets li.on{opacity:1;transform:none}");
    html.push_str(".blocks{display:grid;grid-template-columns:repeat(auto-fit,minmax(360px,1fr));gap:28px;max-width:1500px}");
    html.push_str(".block{border:1px solid var(--rule,#2a3242);background:var(--surface-2,#121722);border-radius:6px;padding:28px 32px;");
    html.push_str("opacity:0;transform:translateY(14px);transition:opacity .35s ease,transform .35s ease}.block.on{opacity:1;transform:none}");
    html.push_str(".block .label{font-size:26px;color:var(--accent,#f0a96b);margin-bottom:10px;font-family:var(--font-mono,Consolas),monospace}");
    html.push_str(".block .text{font-size:32px;line-height:1.4}");
    html.push_str(".evidence{margin-top:10px;font-size:26px;line-height:1.5;color:var(--text-mute,#8d99ae);max-width:1450px;");
    html.push_str("opacity:0;transition:opacity .35s ease}.evidence.on{opacity:1}");
    html.push_str(".media{display:flex;gap:28px;align-items:center;flex-wrap:wrap}.media img{max-height:360px;max-width:46%;object-fit:contain;border-radius:4px}");
    html.push_str("#bar{position:fixed;left:0;right:0;bottom:0;height:8px;display:flex;gap:2px;opacity:0;transition:opacity .2s;cursor:pointer}");
    html.push_str("#bar:hover{opacity:.9}#bar .seg{flex:1;background:var(--surface,#2a3242);position:relative}");
    html.push_str("#bar .seg .fill{position:absolute;inset:0;width:0;background:var(--accent,#f0a96b);transition:width .2s}");
    html.push_str("#hint{position:fixed;right:18px;bottom:16px;font-size:12px;color:var(--text-mute,#555f70);opacity:0;");
    html.push_str("transition:opacity .2s;font-family:var(--font-mono,Consolas),monospace}body:hover #hint{opacity:.6}");
    html.push_str(".layout-cover h1{font-size:136px}.layout-closing h1{font-size:96px}");
    html.push_str(".layout-compare .blocks{grid-template-columns:repeat(2,1fr)}");
    html.push_str(".layout-timeline ul.bullets li{border-left:4px solid var(--accent,#f0a96b);padding-left:24px}");
    html.push_str(".layout-process .blocks{grid-template-columns:repeat(auto-fit,minmax(300px,1fr))}");
    html.push_str(".layout-media .media img{max-height:420px}");
    html.push_str("#stage.stage-svg{padding:0;gap:0;background:var(--surface,#121722)}");
    html.push_str("#stage.stage-svg>svg{width:100%!important;height:100%!important;display:block}");
    html.push_str(".svg-host{width:100%;height:100%}.svg-host svg{width:100%;height:100%;display:block}");
    html.push_str(".reveal{opacity:0;transition:opacity .4s ease}.reveal.on{opacity:1}");
    html.push_str("body.capture #bar,body.capture #hint{display:none}");
    html.push_str("body.capture{width:1920px;height:1080px;overflow:hidden}");
    html.push_str("body.capture #stage-wrap{width:1920px;height:1080px}");
    html.push_str("body.capture *{transition:none!important;animation:none!important}");
    html.push_str("</style></head><body>");
    html.push_str("<div id=\"stage-wrap\"><div id=\"stage\"></div></div><div id=\"bar\"></div>");
    html.push_str("<div id=\"hint\"></div><script>const deck = ");
    html.push_str(&deck_json);
    html.push_str(";\n");
    html.push_str(
        "let params=new URLSearchParams(location.search),capture=params.get('capture')==='1';\n\
         let c=0,s=0,auto=params.get('auto')==='1',audio=null,timer=null,pending=false,currentChapter='';\n\
         if(capture){var frame=(params.get('frame')||'0,0').split(',');c=Math.max(0,parseInt(frame[0])||0);s=Math.max(0,parseInt(frame[1])||0);auto=false;document.body.classList.add('capture');}\n\
         const stage=document.getElementById('stage');const bar=document.getElementById('bar');const hint=document.getElementById('hint');\n\
         function stepCount(ch){return Math.max(1,ch.steps||1)}\n\
         function stopAudio(){if(audio){audio.onended=null;audio.onerror=null;audio.pause();audio=null;}if(timer){clearTimeout(timer);timer=null;}}\n\
         function scheduleFallback(ms){if(timer)clearTimeout(timer);timer=setTimeout(function(){timer=null;next();},Math.max(1500,ms));}\n\
         function playAudio(){stopAudio();if(!auto)return;var ch=deck.chapters[c];var a=new Audio('audio/'+ch.id+'/'+(s+1)+'.wav');audio=a;a.onended=function(){next();};a.onerror=function(){var sec=(ch.stepSeconds&&ch.stepSeconds[s])||3;scheduleFallback(sec*1000);};var p=a.play();if(p&&p.catch)p.catch(function(){pending=true;});}\n\
         function updateHint(){hint.textContent=(auto?'自动播放（A 切换）':'A 自动播放')+' · ← → / Space · 点击推进';}\n\
         function buildBar(){bar.innerHTML='';deck.chapters.forEach(function(ch,i){var seg=document.createElement('div');seg.className='seg';var fill=document.createElement('div');fill.className='fill';seg.appendChild(fill);seg.addEventListener('click',function(e){e.stopPropagation();c=i;s=0;render();playAudio();});bar.appendChild(seg);});}\n\
         function updateBars(steps){var fills=bar.querySelectorAll('.fill');fills.forEach(function(fill,i){var pct=0;if(i<c)pct=100;else if(i===c)pct=Math.round(((s+1)/steps)*100);fill.style.width=pct+'%';});}\n\
         function applyGroups(ch,isNew){var animate=ch.animation&&ch.animation.enabled;var groups=stage.querySelectorAll('svg > g[id]');var visible={};(ch.stepGroups&&ch.stepGroups[s]||[]).forEach(function(id){visible[id]=true;});groups.forEach(function(g,index){if(animate){g.classList.add('reveal');g.style.transitionDuration=((ch.animation.duration||0.4))+'s';}else{g.classList.remove('reveal');}if(visible[g.id]){if(isNew&&animate){g.style.transitionDelay=(index*(ch.animation.stagger||0.4)).toFixed(2)+'s';}g.classList.add('on');}else{g.classList.remove('on');}});}\n\
         function render(){var ch=deck.chapters[c];var steps=stepCount(ch);if(ch.visual==='svg'&&ch.svg){var isNew=currentChapter!==ch.id;if(isNew){currentChapter=ch.id;stage.className='stage stage-svg';stage.innerHTML=ch.svg;if(ch.animation&&ch.animation.enabled){var gs=stage.querySelectorAll('svg > g[id]');gs.forEach(function(g){g.classList.add('reveal');});}if(capture){applyGroups(ch,false);}else{requestAnimationFrame(function(){applyGroups(ch,true);});}}else{applyGroups(ch,false);}updateBars(steps);updateHint();return;}currentChapter=ch.id;var items=(ch.blocks&&ch.blocks.length)?ch.blocks:null;var list=items?items:(ch.bullets||[]);stage.className='stage layout-'+(ch.layout||'list');stage.innerHTML='';var h=document.createElement('h1');h.textContent=ch.title;stage.appendChild(h);if(ch.claim&&ch.claim!==ch.core){var p=document.createElement('p');p.className='claim';p.textContent=ch.claim;stage.appendChild(p);}if(ch.core){var core=document.createElement('p');core.className='core';core.textContent=ch.core;stage.appendChild(core);}if(items){var grid=document.createElement('div');grid.className='blocks';items.forEach(function(b,i){var d=document.createElement('div');d.className='block'+(s>=i?' on':'');var l=document.createElement('div');l.className='label';l.textContent=b.label||'';var t=document.createElement('div');t.className='text';t.textContent=b.text||'';d.appendChild(l);d.appendChild(t);grid.appendChild(d);});stage.appendChild(grid);}else if(list.length){var ul=document.createElement('ul');ul.className='bullets';list.forEach(function(text,i){var li=document.createElement('li');li.textContent=text;if(s>=i)li.className='on';ul.appendChild(li);});stage.appendChild(ul);}if(ch.evidence&&ch.evidence.length){var ev=document.createElement('div');ev.className='evidence'+(s>=steps-1?' on':'');ev.textContent=ch.evidence.join('  ·  ');stage.appendChild(ev);}if(ch.images&&ch.images.length){var media=document.createElement('div');media.className='media';ch.images.forEach(function(img){var im=document.createElement('img');im.src=img.src;im.alt=img.caption||'';media.appendChild(im);});stage.appendChild(media);}updateBars(steps);updateHint();}\n\
         function next(){var ch=deck.chapters[c];var steps=stepCount(ch);if(s<steps-1){s++;}else if(c<deck.chapters.length-1){c++;s=0;}else{return;}render();playAudio();}\n\
         function prev(){var ch=deck.chapters[c];if(s>0){s--;}else if(c>0){c--;s=stepCount(deck.chapters[c])-1;}else{return;}render();playAudio();}\n\
         function advance(){if(auto&&pending){pending=false;if(audio){var p=audio.play();if(p&&p.catch)p.catch(function(){});}return;}next();}\n\
         function fit(){if(capture){stage.style.transform='scale(1)';return;}var k=Math.min(window.innerWidth/1920,window.innerHeight/1080);stage.style.transform='scale('+k+')';}\n\
         window.addEventListener('resize',fit);\n\
         window.addEventListener('keydown',function(e){if(e.key==='ArrowRight'||e.key===' '){e.preventDefault();advance();}else if(e.key==='ArrowLeft'||e.key==='Backspace'){e.preventDefault();prev();}else if(e.key.toLowerCase()==='a'){auto=!auto;if(auto){playAudio();}else{stopAudio();}updateHint();}});\n\
         stage.addEventListener('click',function(){advance();});\n\
         buildBar();fit();render();if(auto){playAudio();}\n",
    );
    html.push_str("</script></body></html>");
    Ok(html)
}

fn html_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn image_label(image: &PptImageAsset) -> String {
    if !image.caption.trim().is_empty() {
        image.caption.trim().to_string()
    } else if !image.original_name.trim().is_empty() {
        image.original_name.trim().to_string()
    } else if !image.filename.trim().is_empty() {
        image.filename.trim().to_string()
    } else {
        image.id.clone()
    }
}

fn step_screen_text(slide: &PptSlide) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !slide.core_message.trim().is_empty() {
        parts.push(slide.core_message.trim().to_string());
    } else if !slide.main_claim.trim().is_empty() {
        parts.push(slide.main_claim.trim().to_string());
    }
    let bullets: Vec<&str> = slide
        .bullets
        .iter()
        .map(|bullet| bullet.trim())
        .filter(|bullet| !bullet.is_empty())
        .collect();
    if !bullets.is_empty() {
        parts.push(format!("要点：{}", bullets.join(" / ")));
    }
    if parts.is_empty() {
        parts.push(slide.title.trim().to_string());
    }
    let text = parts.join("；");
    truncate_chars(&text, STEP_SCREEN_CHARS)
}

/// 单个 step 的屏幕内容：step 0 展示标题/核心信息，之后逐个揭示内容块或要点。
fn step_screen_at(slide: &PptSlide, step: usize) -> String {
    if step == 0 {
        let mut parts: Vec<String> = Vec::new();
        if !slide.core_message.trim().is_empty() {
            parts.push(slide.core_message.trim().to_string());
        } else if !slide.main_claim.trim().is_empty() {
            parts.push(slide.main_claim.trim().to_string());
        }
        if parts.is_empty() {
            parts.push(slide.title.trim().to_string());
        }
        return truncate_chars(&parts.join("；"), STEP_SCREEN_CHARS);
    }
    let index = step - 1;
    if let Some(block) = slide.content_blocks.get(index) {
        let text = if !block.text.trim().is_empty() {
            block.text.trim()
        } else {
            block.label.trim()
        };
        if !text.is_empty() {
            return truncate_chars(text, STEP_SCREEN_CHARS);
        }
    }
    if let Some(bullet) = slide.bullets.get(index) {
        if !bullet.trim().is_empty() {
            return truncate_chars(bullet.trim(), STEP_SCREEN_CHARS);
        }
    }
    if let Some(evidence) = slide.evidence.get(index.saturating_sub(slide.bullets.len())) {
        if !evidence.trim().is_empty() {
            return truncate_chars(&format!("证据：{}", evidence.trim()), STEP_SCREEN_CHARS);
        }
    }
    truncate_chars(&format!("承接上一步，继续展开：{}", step_screen_text(slide)), STEP_SCREEN_CHARS)
}

fn first_sentences(text: &str, count: usize) -> String {
    let mut result = String::new();
    let mut seen = 0;
    for ch in text.chars() {
        result.push(ch);
        if matches!(ch, '。' | '！' | '？' | '!' | '?' | '\n') {
            seen += 1;
            if seen >= count {
                break;
            }
        }
    }
    let trimmed = result.trim();
    if trimmed.is_empty() {
        text.chars().take(80).collect()
    } else {
        trimmed.to_string()
    }
}

fn truncate_chars(value: &str, limit: usize) -> String {
    let mut out: String = value.chars().take(limit).collect();
    if value.chars().count() > limit {
        out.push('…');
    }
    out
}

fn format_duration(seconds: u32) -> String {
    let minutes = seconds / 60;
    let rest = seconds % 60;
    if minutes == 0 {
        format!("{rest} 秒")
    } else {
        format!("{minutes} 分 {rest} 秒")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::extension::PptContentBlock;

    fn slide(page: u32, title: &str) -> PptSlide {
        PptSlide {
            page,
            title: title.into(),
            core_message: "核心信息".into(),
            bullets: vec!["要点一".into(), "要点二".into()],
            evidence: vec!["证据一".into()],
            speaker_note: "这是一段口播。".into(),
            ..Default::default()
        }
    }

    #[test]
    fn chapter_id_is_lowercase_hyphen() {
        assert_eq!(chapter_id(1), "page-01");
        assert_eq!(chapter_id(12), "page-12");
    }

    #[test]
    fn estimates_seconds_by_chinese_speed() {
        // 8 个非空白字符 / 4 字每秒 = 2 秒
        assert_eq!(estimate_seconds("一二三四五六七八"), 2);
        assert_eq!(estimate_seconds("一 二 三 四"), 2);
        assert_eq!(estimate_seconds(""), 2);
        assert_eq!(estimate_seconds("一".repeat(20).as_str()), 5);
    }

    #[test]
    fn narration_falls_back_to_core_and_bullets() {
        let mut item = slide(2, "第二章");
        item.speaker_note.clear();
        let text = narration_for(&item);
        assert!(text.contains("核心信息"));
        assert!(text.contains("要点一"));
        assert!(text.ends_with('。'));
    }

    #[test]
    fn validation_reports_missing_fields() {
        let mut middle = slide(2, "");
        middle.evidence.clear();
        middle.speaker_note.clear();
        let warnings = validate_plan(&PptPlan {
            title: "测试".into(),
            slides: vec![slide(1, "封面"), middle, slide(3, "结束")],
        });
        assert!(warnings.iter().any(|warning| warning.contains("缺少标题")));
        assert!(warnings.iter().any(|warning| warning.contains("speakerNote")));
        assert!(warnings.iter().any(|warning| warning.contains("evidence")));
    }

    #[test]
    fn validation_skips_cover_and_closing() {
        let mut cover = slide(1, "封面");
        cover.evidence.clear();
        cover.speaker_note.clear();
        let mut closing = slide(3, "结束");
        closing.evidence.clear();
        closing.speaker_note.clear();
        let plan = PptPlan {
            title: "测试".into(),
            slides: vec![cover, slide(2, "正文"), closing],
        };
        let warnings = validate_plan(&plan);
        assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");

        let chapters: Vec<WebChapterMeta> = plan.slides.iter().map(chapter_meta).collect();
        let outline = build_outline(&plan, &chapters, &[], &[]);
        assert!(outline.contains("封面页：仅展示标题"));
        assert!(outline.contains("结束页：简要收束"));
        assert!(!outline.contains("暂无 evidence"));
    }

    #[test]
    fn outline_contains_info_pool_and_step() {
        let plan = PptPlan {
            title: "测试".into(),
            slides: vec![slide(1, "开场")],
        };
        let chapters: Vec<WebChapterMeta> = plan.slides.iter().map(chapter_meta).collect();
        let outline = build_outline(&plan, &chapters, &[], &[]);
        assert!(outline.contains("## 1. page-01 — 开场"));
        assert!(outline.contains("**信息池**"));
        assert!(outline.contains("证据一"));
        assert!(outline.contains("step 1"));
        assert!(outline.contains("素材清单"));
    }

    #[test]
    fn outline_marks_missing_evidence() {
        let mut middle = slide(2, "缺证据");
        middle.evidence.clear();
        let plan = PptPlan {
            title: "测试".into(),
            slides: vec![slide(1, "封面"), middle, slide(3, "结束")],
        };
        let chapters: Vec<WebChapterMeta> = plan.slides.iter().map(chapter_meta).collect();
        let outline = build_outline(&plan, &chapters, &[], &[]);
        assert!(outline.contains("暂无 evidence"));
    }

    #[test]
    fn effective_narrations_prefers_explicit() {
        let mut item = slide(2, "章");
        item.narrations = vec!["第一步。".into(), "第二步。".into()];
        assert_eq!(effective_narrations(&item), vec!["第一步。", "第二步。"]);
    }

    #[test]
    fn effective_narrations_splits_speaker_note() {
        let mut item = slide(2, "章");
        item.speaker_note = "第一句。第二句！第三句？".into();
        let list = effective_narrations(&item);
        assert_eq!(list.len(), 3);
        assert_eq!(list[1], "第二句！");
    }

    #[test]
    fn script_emits_multi_step_markers() {
        let mut item = slide(1, "开场");
        item.narrations = vec!["甲。".into(), "乙。".into()];
        let plan = PptPlan {
            title: "测试".into(),
            slides: vec![item],
        };
        let chapters: Vec<WebChapterMeta> = plan.slides.iter().map(chapter_meta).collect();
        let script = build_script(&plan.title, &plan, &chapters);
        assert!(script.contains("<!-- page:1 step:1 -->"));
        assert!(script.contains("<!-- page:1 step:2 -->"));
    }

    #[test]
    fn narrations_json_contains_steps() {
        let mut item = slide(1, "开场");
        item.narrations = vec!["甲。".into(), "乙。".into()];
        let plan = PptPlan {
            title: "测试".into(),
            slides: vec![item],
        };
        let chapters: Vec<WebChapterMeta> = plan.slides.iter().map(chapter_meta).collect();
        let json = build_narrations_json("job-1", &plan, &chapters).unwrap();
        assert!(json.contains("\"step\": 1"));
        assert!(json.contains("\"step\": 2"));
        assert!(json.contains("job-1"));
    }

    #[test]
    fn preview_html_escapes_script_close() {
        let mut item = slide(1, "</script><b>x</b>");
        item.speaker_note = "危险内容。".into();
        let plan = PptPlan {
            title: "测试".into(),
            slides: vec![item],
        };
        let chapters: Vec<WebChapterMeta> = plan.slides.iter().map(chapter_meta).collect();
        let animation = WebAnimation {
            enabled: true,
            duration: 0.4,
            stagger: 0.4,
            effect: "auto".into(),
        };
        let html = build_preview_html(&plan, &chapters, &[], &[], &animation).unwrap();
        assert!(!html.contains("</script><b>"));
        assert!(html.contains("<\\/script>"));
        assert!(html.contains("id=\"stage\""));
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ppt-web-{tag}-{}-{}",
            std::process::id(),
            chrono::Local::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn extracts_and_classifies_theme() {
        let dir = temp_dir("theme");
        let project = dir.join("project");
        fs::create_dir_all(&project).unwrap();
        fs::write(
            project.join("spec_lock.md"),
            "Colors: #0b0d10 #121722 #f4f1ea #f0a96b\nfont-family: Inter",
        )
        .unwrap();
        let (theme, css) = build_theme(&dir, Some("newsroom"));
        assert_eq!(theme.id, "newsroom");
        assert_eq!(theme.colors.shell, "#0b0d10");
        assert_eq!(theme.colors.text, "#f4f1ea");
        assert_eq!(theme.colors.accent, "#f0a96b");
        assert_eq!(theme.fonts.display, "Inter");
        assert!(css.contains("--accent: #f0a96b"));
        assert!(css.contains("--font-display: \"Inter\""));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn layout_variants_follow_relation() {
        let mut timeline = slide(2, "时间线");
        timeline.relation = "timeline".into();
        let mut compare = slide(3, "对比");
        compare.relation = "compare".into();
        assert_eq!(layout_for(0, 4, &slide(1, "封面"), &[]), "cover");
        assert_eq!(layout_for(1, 4, &timeline, &[]), "timeline");
        assert_eq!(layout_for(2, 4, &compare, &[]), "compare");
        assert_eq!(layout_for(3, 4, &slide(4, "结束"), &[]), "closing");
    }

    #[test]
    fn chapters_json_has_layout_and_step_seconds() {
        let mut middle = slide(2, "正文");
        middle.relation = "timeline".into();
        middle.narrations = vec!["甲。".into(), "乙。".into()];
        let plan = PptPlan {
            title: "测试".into(),
            slides: vec![slide(1, "封面"), middle, slide(3, "结束")],
        };
        let chapters: Vec<WebChapterMeta> = plan.slides.iter().map(chapter_meta).collect();
        let animation = WebAnimation {
            enabled: true,
            duration: 0.4,
            stagger: 0.4,
            effect: "auto".into(),
        };
        let json = build_chapters_json(&plan, &chapters, &[], &[], &animation).unwrap();
        assert!(json.contains("\"layout\": \"timeline\""));
        assert!(json.contains("\"stepSeconds\""));
        assert!(json.contains("\"narrations\""));
    }

    #[test]
    fn writes_runnable_site_files() {
        let dir = temp_dir("site");
        write_site(
            &dir,
            ":root{--shell:#000}",
            "{\"chapters\":[]}",
            "export const slides: Record<string, string> = {};\n",
        )
        .unwrap();
        assert!(dir.join("package.json").is_file());
        assert!(dir.join("vite.config.ts").is_file());
        assert!(dir.join("src/App.tsx").is_file());
        assert!(dir.join("src/tokens.css").is_file());
        let app = fs::read_to_string(dir.join("src/App.tsx")).unwrap();
        assert!(app.contains("audio/"));
        let deck = fs::read_to_string(dir.join("src/deck.ts")).unwrap();
        assert!(deck.starts_with("export const deck = {"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn quotes_powershell_paths() {
        assert_eq!(ps_quote(Path::new("C:/a'b")), "C:/a''b");
    }

    #[test]
    fn extracts_top_level_animation_groups() {
        let svg = r#"<svg><rect x="0" y="0" width="1" height="1"/><g id="blk-1"><g id="nested"></g></g><g id="blk-2"></g><g id="header"></g></svg>"#;
        assert_eq!(
            extract_top_level_groups(svg),
            vec!["blk-1".to_string(), "blk-2".to_string()]
        );
    }

    #[test]
    fn sanitize_removes_scripts_and_events() {
        let svg = r#"<svg onload="x()"><script>alert(1)</script><g id="blk-1" onclick="y()"><a href="https://x">t</a></g></svg>"#;
        let clean = sanitize_inline_svg(svg);
        assert!(!clean.contains("script"));
        assert!(!clean.contains("onload"));
        assert!(!clean.contains("onclick"));
        assert!(!clean.contains("https://x"));
        assert!(clean.contains("blk-1"));
    }

    #[test]
    fn reveal_step_groups_scales_to_steps() {
        let groups = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let plan = reveal_step_groups(&groups, 2, true);
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0], vec!["a".to_string(), "b".to_string()]);
        assert_eq!(plan[1], groups.clone());
        let disabled = reveal_step_groups(&groups, 2, false);
        assert_eq!(disabled[0], groups);
    }

    #[test]
    #[ignore]
    fn capture_mode_renders_different_steps() {
        let Some(edge) = find_edge_browser() else {
            return;
        };
        let dir = temp_dir("capture");
        let mut item = slide(1, "捕获测试");
        item.narrations = vec!["第一步。".into(), "第二步。".into()];
        let plan = PptPlan {
            title: "捕获测试".into(),
            slides: vec![item],
        };
        let chapters: Vec<WebChapterMeta> = plan.slides.iter().map(chapter_meta).collect();
        let visual = VisualSlide {
            svg: r##"<svg xmlns="http://www.w3.org/2000/svg" width="1280" height="720" viewBox="0 0 1280 720"><rect width="1280" height="720" fill="#ffffff"/><g id="blk-1"><rect x="80" y="80" width="400" height="200" fill="#0f766e"/></g><g id="blk-2"><rect x="600" y="80" width="400" height="200" fill="#b45309"/></g></svg>"##.into(),
            groups: vec!["blk-1".into(), "blk-2".into()],
        };
        let animation = WebAnimation {
            enabled: true,
            duration: 0.2,
            stagger: 0.1,
            effect: "auto".into(),
        };
        let html = build_preview_html(
            &plan,
            &chapters,
            &[],
            &[Some(visual)],
            &animation,
        )
        .unwrap();
        let preview = dir.join("preview.html");
        fs::write(&preview, html).unwrap();
        let profile = dir.join("profile");
        fs::create_dir_all(&profile).unwrap();

        let first = dir.join("s0.png");
        let second = dir.join("s1.png");
        capture_video_frame(&edge, &preview, 0, 0, &first, &profile).unwrap();
        capture_video_frame(&edge, &preview, 0, 1, &second, &profile).unwrap();
        let first_bytes = fs::read(&first).unwrap();
        let second_bytes = fs::read(&second).unwrap();
        assert_ne!(first_bytes, second_bytes, "不同 step 的截图应不同");
        let image = image::open(&first).unwrap().to_rgb8();
        assert_eq!(image.dimensions(), (1920, 1080));
        let edge = image.get_pixel(10, 10);
        assert!(
            edge[0] > 200 && edge[1] > 200 && edge[2] > 200,
            "SVG 应铺满画面，边缘不应出现深色留白: {:?}",
            edge
        );
        let _ = fs::remove_dir_all(dir);
    }

    fn write_silence_wav(path: &Path, seconds: f32) {
        let rate: u32 = 48_000;
        let samples = (rate as f32 * seconds) as u32;
        let data_len = samples * 2;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&rate.to_le_bytes());
        bytes.extend_from_slice(&(rate * 2).to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        bytes.extend(std::iter::repeat(0).take(data_len as usize));
        fs::write(path, bytes).unwrap();
    }

    #[test]
    #[ignore]
    fn export_video_smoke() {
        use crate::models::extension::PptJob;
        if find_edge_browser().is_none() || find_python_with_av().is_none() {
            return;
        }
        let root = std::env::temp_dir().join(format!(
            "ppt-video-smoke-{}-{}",
            std::process::id(),
            chrono::Local::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let workspace = root.join("workspace");
        let web_dir = workspace.join("project").join("web");
        fs::create_dir_all(web_dir.join("audio").join("page-01")).unwrap();
        let db = crate::database::Database::init(root.join("app.db").to_str().unwrap()).unwrap();
        let job = PptJob {
            id: format!("job-{}", std::process::id()),
            extension_id: "ppt-master".into(),
            status: "ready".into(),
            stage: "outline_ready".into(),
            title: "视频测试".into(),
            template_id: None,
            workspace_path: workspace.to_string_lossy().to_string(),
            project_path: None,
            pptx_path: None,
            final_pptx_path: None,
            error_code: None,
            error_message: None,
            log_tail: None,
            created_at: "2026-11-30T00:00:00+08:00".into(),
            started_at: None,
            finished_at: None,
        };
        db.insert_ppt_job(&job).unwrap();

        let mut item = slide(1, "视频测试");
        item.narrations = vec!["第一步。".into(), "第二步。".into()];
        let plan = PptPlan {
            title: "视频测试".into(),
            slides: vec![item],
        };
        let chapters: Vec<WebChapterMeta> = plan.slides.iter().map(chapter_meta).collect();
        let visual = VisualSlide {
            svg: r##"<svg xmlns="http://www.w3.org/2000/svg" width="1280" height="720" viewBox="0 0 1280 720"><rect width="1280" height="720" fill="#ffffff"/><g id="blk-1"><rect x="80" y="80" width="400" height="200" fill="#0f766e"/></g><g id="blk-2"><rect x="600" y="80" width="400" height="200" fill="#b45309"/></g></svg>"##.into(),
            groups: vec!["blk-1".into(), "blk-2".into()],
        };
        let animation = WebAnimation {
            enabled: true,
            duration: 0.2,
            stagger: 0.1,
            effect: "auto".into(),
        };
        let html = build_preview_html(&plan, &chapters, &[], &[Some(visual)], &animation).unwrap();
        fs::write(web_dir.join("preview.html"), html).unwrap();
        fs::write(
            web_dir.join("chapters.json"),
            serde_json::to_vec_pretty(&json!({
                "chapters": [{ "id": "page-01", "steps": 2 }]
            }))
            .unwrap(),
        )
        .unwrap();
        write_silence_wav(&web_dir.join("audio").join("page-01").join("1.wav"), 0.4);
        write_silence_wav(&web_dir.join("audio").join("page-01").join("2.wav"), 0.5);

        let meta = WebDeckMeta {
            job_id: job.id.clone(),
            title: plan.title.clone(),
            generated_at: "2026-11-30T00:00:00+08:00".into(),
            total_seconds: chapters.iter().map(|c| c.estimated_seconds).sum(),
            chapters: chapters.clone(),
            warnings: Vec::new(),
            capacity: WebCapacity::default(),
            visual_source: "formal".into(),
            animation: animation.clone(),
            plan_hash: String::new(),
            files: WebDeckFiles {
                directory: web_dir.to_string_lossy().to_string(),
                meta: "meta.json".into(),
                preview: "preview.html".into(),
                preview_path: web_dir.join("preview.html").to_string_lossy().to_string(),
                theme: "theme.json".into(),
                tokens: "tokens.css".into(),
                site_directory: web_dir.join("site").to_string_lossy().to_string(),
                audio_directory: web_dir.join("audio").to_string_lossy().to_string(),
            },
        };
        fs::write(
            web_dir.join("meta.json"),
            serde_json::to_vec_pretty(&meta).unwrap(),
        )
        .unwrap();

        let result = PptWebService::export_video(
            &db,
            &job.id,
            None,
            None,
            &AtomicBool::new(false),
            None,
        )
        .unwrap();
        assert!(Path::new(&result.path).is_file());
        assert!(result.frames > 0);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn script_keeps_page_markers() {
        let plan = PptPlan {
            title: "测试".into(),
            slides: vec![slide(1, "开场")],
        };
        let chapters: Vec<WebChapterMeta> = plan.slides.iter().map(chapter_meta).collect();
        let script = build_script(&plan.title, &plan, &chapters);
        assert!(script.contains("<!-- page:1 step:1 -->"));
        assert!(script.contains("这是一段口播。"));
    }

    #[test]
    fn safe_relative_rejects_traversal() {
        assert!(safe_relative("outline.md").is_ok());
        assert!(safe_relative("../secret").is_err());
        assert!(safe_relative("C:\\secret").is_err());
        assert!(safe_relative("").is_err());
    }

    #[test]
    fn step_screen_text_does_not_dump_blocks() {
        let mut item = slide(1, "标题");
        item.content_blocks = vec![PptContentBlock {
            label: "块".into(),
            text: "很长的正文".into(),
            detail: String::new(),
        }];
        let text = step_screen_text(&item);
        assert!(text.contains("核心信息"));
        assert!(!text.contains("很长的正文"));
    }
}
