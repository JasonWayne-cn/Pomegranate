//! 诊断包导出：把应用日志、崩溃日志和系统信息打包成 zip 放到桌面。
//!
//! 日志文件位置与 `lib.rs` 中 tauri-plugin-log 的配置保持一致：
//! 写在**可执行文件同目录**的 `log.txt`（安装目录在用户目录下，可写）。
//!
//! 诊断包只包含排查所需的最小信息：
//! - `system.json`：版本 / 系统 / 架构 / 数据目录 / 实例 ID
//! - `log.txt`：应用日志（超过阈值只保留尾部，避免 zip 过大）
//! - `crash.txt`：崩溃日志（若存在）
//! - `README.txt`：说明
//!
//! **不包含**数据库、文档内容或附件，避免用户误传隐私数据。

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use chrono::Local;
use tauri::Manager;

use crate::error::AppError;

/// 日志文件超过该大小时只保留尾部，避免诊断包过大
const MAX_LOG_BYTES: u64 = 20 * 1024 * 1024;
/// 超限时保留的尾部字节数
const TAIL_LOG_BYTES: usize = 5 * 1024 * 1024;

pub struct DiagnosticsService;

impl DiagnosticsService {
    /// 导出诊断包到桌面，返回 zip 的绝对路径。
    ///
    /// 桌面路径不可用时回退到临时目录，保证命令不因环境问题失败。
    pub fn export(
        app: &tauri::AppHandle,
        data_dir: &Path,
        instance_id: Option<u32>,
    ) -> Result<String, AppError> {
        let log_dir = log_dir();
        let out_dir = app
            .path()
            .desktop_dir()
            .unwrap_or_else(|_| std::env::temp_dir());
        fs::create_dir_all(&out_dir)?;

        let stamp = Local::now().format("%Y%m%d-%H%M%S");
        let mut zip_path = out_dir.join(format!("Pomegranate-diagnostics-{}.zip", stamp));
        if zip_path.exists() {
            // 同一秒内重复导出时避免覆盖
            zip_path = out_dir.join(format!("Pomegranate-diagnostics-{}-2.zip", stamp));
        }

        let file = fs::File::create(&zip_path)?;
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);

        // 1) 系统信息
        let info = serde_json::json!({
            "appVersion": app.package_info().version.to_string(),
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "dataDir": data_dir.to_string_lossy(),
            "instanceId": instance_id,
            "isDev": cfg!(debug_assertions),
            "exportedAt": Local::now().to_rfc3339(),
        });
        zip.start_file("system.json", options)?;
        zip.write_all(serde_json::to_string_pretty(&info)?.as_bytes())?;

        // 2) 日志与崩溃日志（不存在则跳过）
        for name in ["log.txt", "crash.txt"] {
            let path = log_dir.join(name);
            if !path.is_file() {
                continue;
            }
            let bytes = read_limited(&path)?;
            if bytes.is_empty() {
                continue;
            }
            zip.start_file(name, options)?;
            zip.write_all(&bytes)?;
        }

        // 3) 说明文件
        let readme = format!(
            "Pomegranate 诊断包\n\
             应用版本：{}\n\
             导出时间：{}\n\n\
             包含：system.json、log.txt、crash.txt（若存在）。\n\
             不包含文档内容、数据库与附件。\n",
            app.package_info().version,
            Local::now().to_rfc3339(),
        );
        zip.start_file("README.txt", options)?;
        zip.write_all(readme.as_bytes())?;

        zip.finish()?;

        log::info!("[diagnostics] 诊断包已导出: {}", zip_path.display());
        Ok(zip_path.to_string_lossy().into_owned())
    }

    /// 生成反馈用的诊断摘要：版本 / 系统 / 时间 + 最近日志尾部。
    ///
    /// 不包含数据目录、数据库或文档内容；文本直接随钉钉消息内嵌发送，
    /// 不落盘（钉钉自定义机器人不支持文件上传）。
    ///
    /// `max_chars` 控制日志尾部字符数；总输出再额外保留少量头部空间。
    pub fn summary(
        app: &tauri::AppHandle,
        instance_id: Option<u32>,
        max_chars: usize,
    ) -> Result<String, AppError> {
        let log_path = log_dir().join("log.txt");
        let tail = if log_path.is_file() {
            read_tail_chars(&log_path, max_chars)?
        } else {
            String::new()
        };

        let mut out = String::new();
        out.push_str(&format!(
            "应用版本：v{}\n操作系统：{} / {}\n实例：{}\n生成时间：{}\n",
            app.package_info().version,
            std::env::consts::OS,
            std::env::consts::ARCH,
            instance_id
                .map(|i| i.to_string())
                .unwrap_or_else(|| "默认".to_string()),
            Local::now().to_rfc3339(),
        ));
        if tail.is_empty() {
            out.push_str("\n（未找到日志文件）");
        } else {
            out.push_str("\n--- 最近日志 ---\n");
            out.push_str(&tail);
        }
        Ok(truncate_chars(&out, max_chars + 400))
    }
}

/// 读取日志文件尾部并转换为合法 UTF-8 文本（只读尾部的 `max_chars*4` 字节）。
fn read_tail_chars(path: &Path, max_chars: usize) -> Result<String, AppError> {
    let mut file = fs::File::open(path)?;
    let len = file.metadata()?.len();
    let keep = (max_chars.saturating_mul(4)).max(4096) as u64;
    let start = len.saturating_sub(keep);
    file.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::with_capacity(keep as usize);
    file.read_to_end(&mut buf)?;

    let mut text = String::from_utf8_lossy(&buf).into_owned();
    if start > 0 {
        // 丢弃可能被截断的首行
        if let Some(pos) = text.find('\n') {
            text.drain(..=pos);
        }
    }
    Ok(tail_chars(&text, max_chars))
}

fn tail_chars(s: &str, max: usize) -> String {
    let count = s.chars().count();
    if count <= max {
        return s.to_string();
    }
    s.chars().skip(count - max).collect()
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max).collect();
    out.push_str("\n…（已截断）");
    out
}

/// 与 lib.rs 中日志配置一致：可执行文件所在目录
///
/// 前端「打开日志目录」也应使用这个路径，而不是 `appLogDir()`
/// （后者指向 `%LOCALAPPDATA%\<bundle-id>\logs`，实际没有写日志）。
pub fn log_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(std::env::temp_dir)
}

/// 读取日志；超限时只取尾部，并尽量对齐到行首
fn read_limited(path: &Path) -> Result<Vec<u8>, AppError> {
    let len = fs::metadata(path)?.len();
    if len <= MAX_LOG_BYTES {
        return Ok(fs::read(path)?);
    }
    let bytes = fs::read(path)?;
    let mut start = bytes.len().saturating_sub(TAIL_LOG_BYTES);
    if let Some(pos) = bytes[start..].iter().position(|&b| b == b'\n') {
        start += pos + 1;
    }
    Ok(bytes[start..].to_vec())
}
