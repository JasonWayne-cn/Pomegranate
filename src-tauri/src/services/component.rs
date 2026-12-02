//! 可选组件管理（B 方案）：OCR 引擎 / PPT 扩展 / 助研插件。
//!
//! 组件清单来自发布仓库的 `components.json`（Gitee 主、GitHub 备）：
//! - 安装包只带核心功能时分发完整清单；
//! - 组件安装到应用数据目录（OCR）或复用扩展/插件安装服务（PPT/助研）；
//! - 下载后必须校验 sha256，失败保留旧版本。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use uuid::Uuid;

use crate::database::Database;
use crate::error::AppError;
use crate::models::ComponentInfo;
use crate::services::extension::ExtensionService;
use crate::services::hash::sha256_hex_bytes;
use crate::services::ocr;
use crate::services::plugin_token::PluginTokenRegistry;
use crate::services::plugins::PluginService;
use crate::services::safe_archive;

const COMPONENTS_DIR: &str = "components";
const OCR_ID: &str = "ocr";
const PPT_ID: &str = "ppt-master";
const RESEARCH_ID: &str = "research-assistant";
const DISABLED_KEY_PREFIX: &str = "component_disabled:";

/// 组件清单端点：Gitee 主、GitHub 备（与主程序更新源顺序一致）。
const MANIFEST_URLS: [&str; 3] = [
    "https://raw.githubusercontent.com/JasonWayne-cn/Pomegranate-release/main/components.json",
    // jsDelivr 国内可达性通常更好，作为 GitHub raw 的备源
    "https://cdn.jsdelivr.net/gh/JasonWayne-cn/Pomegranate-release@main/components.json",
    // Gitee 仓库因 RAW 外链风控目前不可匿名访问；保留为将来的备源。
    "https://gitee.com/kadywen/Pomegranate-release/raw/master/components.json",
];

const MAX_COMPONENT_FILES: usize = 20_000;
const MAX_COMPONENT_BYTES: u64 = 1024 * 1024 * 1024;

fn disabled_key(id: &str) -> String {
    format!("{DISABLED_KEY_PREFIX}{id}")
}

fn platform_key() -> &'static str {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "windows-x86_64"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "darwin-aarch64"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "darwin-x86_64"
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "linux-x86_64"
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    )))]
    {
        "unsupported"
    }
}

fn defs() -> [(&'static str, &'static str, &'static str); 3] {
    [
        (
            OCR_ID,
            "OCR 引擎",
            "本地扫描件 / 图片文字识别（RapidOCR）。Windows 需要安装；macOS 使用系统 Vision。",
        ),
        (
            PPT_ID,
            "PPT 扩展",
            "PPT-Master 模板、版式与生成工具链。",
        ),
        (
            RESEARCH_ID,
            "助研插件",
            "学术文献检索与题录导入插件。",
        ),
    ]
}

#[derive(Debug, Deserialize, Default)]
struct RemoteManifest {
    #[serde(default)]
    components: HashMap<String, RemoteComponent>,
}

#[derive(Debug, Deserialize, Default)]
struct RemoteComponent {
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    platforms: HashMap<String, RemotePlatform>,
}

#[derive(Debug, Clone, Deserialize)]
struct RemotePlatform {
    version: String,
    url: String,
    #[serde(default)]
    sha256: String,
    #[serde(default)]
    size: u64,
}

fn resolve_release(component: &RemoteComponent) -> Option<RemotePlatform> {
    if let Some(p) = component.platforms.get(platform_key()) {
        return Some(p.clone());
    }
    // 兼容平铺写法（单平台）
    match (&component.version, &component.url) {
        (Some(version), Some(url)) => Some(RemotePlatform {
            version: version.clone(),
            url: url.clone(),
            sha256: component.sha256.clone().unwrap_or_default(),
            size: component.size.unwrap_or(0),
        }),
        _ => None,
    }
}

async fn fetch_manifest() -> Result<RemoteManifest, AppError> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| AppError::Custom(format!("创建组件清单请求失败: {e}")))?;

    let mut last_error = String::from("组件清单不可用");
    for url in MANIFEST_URLS {
        match client.get(url).send().await {
            Ok(resp) if resp.status().is_success() => match resp.json::<RemoteManifest>().await {
                Ok(manifest) => return Ok(manifest),
                Err(e) => last_error = format!("解析组件清单失败: {e}"),
            },
            Ok(resp) => last_error = format!("组件清单返回 HTTP {}", resp.status()),
            Err(e) => last_error = format!("下载组件清单失败: {e}"),
        }
    }
    Err(AppError::Custom(last_error))
}

fn compare_versions(a: &str, b: &str) -> i32 {
    let parse = |v: &str| -> Vec<u64> {
        v.trim_start_matches('v')
            .split('.')
            .filter_map(|s| s.parse::<u64>().ok())
            .collect()
    };
    let (pa, pb) = (parse(a), parse(b));
    for i in 0..pa.len().max(pb.len()) {
        let x = pa.get(i).copied().unwrap_or(0);
        let y = pb.get(i).copied().unwrap_or(0);
        if x != y {
            return if x > y { 1 } else { -1 };
        }
    }
    0
}

fn rel_posix(path: &Path, base: &Path) -> Option<String> {
    path.strip_prefix(base).ok().map(|p| {
        p.components()
            .filter_map(|c| c.as_os_str().to_str())
            .collect::<Vec<_>>()
            .join("/")
    })
}

fn find_engine_exe(root: &Path) -> Option<PathBuf> {
    let target = if cfg!(windows) {
        "rapidocr-json.exe"
    } else {
        "rapidocr-json"
    };
    fn walk(dir: &Path, target: &str, depth: usize) -> Option<PathBuf> {
        if depth > 4 {
            return None;
        }
        let entries = fs::read_dir(dir).ok()?;
        let mut dirs = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() {
                if path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_lowercase() == target)
                    .unwrap_or(false)
                {
                    return Some(path);
                }
            } else if path.is_dir() {
                dirs.push(path);
            }
        }
        for dir in dirs {
            if let Some(found) = walk(&dir, target, depth + 1) {
                return Some(found);
            }
        }
        None
    }
    walk(root, target, 0)
}

fn copy_dir(src: &Path, dst: &Path) -> Result<(), AppError> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            copy_dir(&from, &to)?;
        } else {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

pub struct ComponentService;

impl ComponentService {
    /// 组件目录（`<data_dir>/components`）。
    pub fn components_dir(data_dir: &Path) -> PathBuf {
        data_dir.join(COMPONENTS_DIR)
    }

    /// 当前已安装 OCR 引擎的绝对路径（来自组件目录的 active.json）。
    pub fn active_ocr_exe(data_dir: &Path) -> Option<PathBuf> {
        let raw = fs::read_to_string(
            Self::components_dir(data_dir)
                .join(OCR_ID)
                .join("active.json"),
        )
        .ok()?;
        let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
        let rel = value.get("exe")?.as_str()?;
        let mut path = data_dir.to_path_buf();
        for part in rel.split('/') {
            if !part.is_empty() {
                path.push(part);
            }
        }
        path.exists().then_some(path)
    }

    fn active_ocr_version(data_dir: &Path) -> Option<String> {
        let raw = fs::read_to_string(
            Self::components_dir(data_dir)
                .join(OCR_ID)
                .join("active.json"),
        )
        .ok()?;
        let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
        value
            .get("version")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
    }

    fn ocr_info(data_dir: &Path) -> (bool, Option<String>) {
        let version = Self::active_ocr_version(data_dir);
        let installed = if version.is_some() {
            true
        } else if cfg!(target_os = "macos") {
            // macOS 走系统 Vision，零二进制可用
            ocr::is_available()
        } else {
            // 安装包内置兜底（未组件化前的旧安装）
            ocr::is_available()
        };
        if installed && version.is_none() {
            (true, Some("bundled".to_string()))
        } else {
            (installed, version)
        }
    }

    /// 本地状态列表（不联网）。
    pub fn list(db: &Database, data_dir: &Path) -> Result<Vec<ComponentInfo>, AppError> {
        let (ocr_installed, ocr_version) = Self::ocr_info(data_dir);
        let ppt_version = db.get_extension(PPT_ID)?.map(|e| e.version);
        let research_version = PluginService::list(db)?
            .into_iter()
            .find(|p| p.id == RESEARCH_ID)
            .map(|p| p.version);

        let mut out = Vec::new();
        for (id, name, description) in defs() {
            let (installed, version) = match id {
                OCR_ID => (ocr_installed, ocr_version.clone()),
                PPT_ID => (ppt_version.is_some(), ppt_version.clone()),
                _ => (research_version.is_some(), research_version.clone()),
            };
            let platform_supported = true;
            let status = if installed {
                "installed"
            } else {
                "not_installed"
            };
            out.push(ComponentInfo {
                id: id.to_string(),
                name: name.to_string(),
                description: description.to_string(),
                installed,
                installed_version: version,
                latest_version: None,
                update_available: false,
                platform_supported,
                size: None,
                status: status.to_string(),
            });
        }
        Ok(out)
    }

    /// 拉取远程清单并合并版本信息。
    pub async fn check_updates(
        db: &Database,
        data_dir: &Path,
    ) -> Result<Vec<ComponentInfo>, AppError> {
        let manifest = fetch_manifest().await?;
        let mut infos = Self::list(db, data_dir)?;

        for info in &mut infos {
            let Some(component) = manifest.components.get(&info.id) else {
                continue;
            };
            let Some(release) = resolve_release(component) else {
                info.platform_supported = false;
                info.status = "unsupported".to_string();
                continue;
            };
            info.platform_supported = true;
            info.latest_version = Some(release.version.clone());
            if release.size > 0 {
                info.size = Some(release.size);
            }
            if let Some(installed) = &info.installed_version {
                if compare_versions(&release.version, installed) > 0 {
                    info.update_available = true;
                    info.status = "update_available".to_string();
                }
            }
        }
        Ok(infos)
    }

    /// 下载并安装 / 更新组件。
    ///
    /// 优先使用远程清单；清单不可用或该组件无当前平台包时，回退到安装包内置资源，
    /// 保证卸载后仍可离线恢复。
    pub async fn install(
        db: &Database,
        data_dir: &Path,
        tokens: &PluginTokenRegistry,
        id: &str,
        resource_dir: Option<PathBuf>,
    ) -> Result<Vec<ComponentInfo>, AppError> {
        let _ = tokens;
        let release = match fetch_manifest().await {
            Ok(manifest) => manifest.components.get(id).and_then(resolve_release),
            Err(_) => None,
        };
        let Some(release) = release else {
            Self::install_bundled(db, data_dir, id, resource_dir.as_deref())?;
            let _ = db.delete_config(&disabled_key(id));
            return Self::list(db, data_dir);
        };

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(600))
            .build()
            .map_err(|e| AppError::Custom(format!("创建下载请求失败: {e}")))?;
        let resp = client
            .get(&release.url)
            .send()
            .await
            .map_err(|e| AppError::Custom(format!("下载组件失败: {e}")))?;
        if !resp.status().is_success() {
            return Err(AppError::Custom(format!(
                "下载组件失败: HTTP {}",
                resp.status()
            )));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| AppError::Custom(format!("读取组件数据失败: {e}")))?;

        let expected = release.sha256.trim();
        if !expected.is_empty() {
            let actual = sha256_hex_bytes(&bytes);
            if !actual.eq_ignore_ascii_case(expected) {
                return Err(AppError::Custom(format!(
                    "组件校验失败：sha256 不匹配（期望 {expected}，实际 {actual}）"
                )));
            }
        }

        let comp_root = Self::components_dir(data_dir);
        fs::create_dir_all(&comp_root)?;
        let zip_path = comp_root.join(format!(".download-{}.zip", Uuid::new_v4()));
        fs::write(&zip_path, &bytes)?;

        let result = match id {
            OCR_ID => Self::install_ocr_zip(data_dir, &zip_path, &release.version),
            PPT_ID => ExtensionService::install_zip(
                db,
                data_dir,
                zip_path.to_string_lossy().as_ref(),
            )
            .map(|_| ()),
            RESEARCH_ID => PluginService::install_from_zip(
                db,
                data_dir,
                zip_path.to_string_lossy().as_ref(),
            )
            .map(|_| ()),
            other => Err(AppError::InvalidInput(format!("未知组件: {other}"))),
        };
        let _ = fs::remove_file(&zip_path);
        result?;

        // 用户重新安装后清除"已卸载"标记
        let _ = db.delete_config(&disabled_key(id));
        Self::list(db, data_dir)
    }

    /// 卸载组件（OCR 删除组件并禁用内置兜底；PPT/助研复用现有卸载逻辑）。
    pub fn uninstall(
        db: &Database,
        data_dir: &Path,
        tokens: &PluginTokenRegistry,
        id: &str,
    ) -> Result<Vec<ComponentInfo>, AppError> {
        match id {
            OCR_ID => {
                ocr::stop_engine();
                ocr::set_engine_path(None);
                let dir = Self::components_dir(data_dir).join(OCR_ID);
                if dir.exists() {
                    fs::remove_dir_all(&dir)?;
                }
                db.set_config(&disabled_key(OCR_ID), "1")?;
            }
            PPT_ID => {
                ExtensionService::uninstall(db, data_dir, PPT_ID)?;
            }
            RESEARCH_ID => {
                PluginService::uninstall(db, data_dir, tokens, RESEARCH_ID)?;
            }
            other => return Err(AppError::InvalidInput(format!("未知组件: {other}"))),
        }
        Self::list(db, data_dir)
    }

    /// 从安装包内置资源安装（离线回退）。
    fn install_bundled(
        db: &Database,
        data_dir: &Path,
        id: &str,
        resource_dir: Option<&Path>,
    ) -> Result<(), AppError> {
        let resource_root = resource_dir
            .ok_or_else(|| AppError::Custom("没有可用的在线清单，也没有内置组件包".into()))?;

        match id {
            OCR_ID => {
                let src = resource_root.join("resources").join("ocr");
                let exe_name = if cfg!(windows) {
                    "RapidOCR-json.exe"
                } else {
                    "RapidOCR-json"
                };
                let src_exe = src.join(exe_name);
                if !src_exe.is_file() {
                    return Err(AppError::NotFound(
                        "安装包未内置 OCR 引擎，请联网安装".into(),
                    ));
                }
                let ocr_root = Self::components_dir(data_dir).join(OCR_ID);
                let dest = ocr_root.join("versions").join("bundled");
                if dest.exists() {
                    fs::remove_dir_all(&dest)?;
                }
                copy_dir(&src, &dest)?;
                let final_exe = dest.join(exe_name);
                if !final_exe.exists() {
                    return Err(AppError::Custom("内置 OCR 引擎复制失败".into()));
                }
                let exe_rel = rel_posix(&final_exe, data_dir)
                    .ok_or_else(|| AppError::Custom("OCR 引擎路径无法归一化".into()))?;
                let active = serde_json::json!({ "version": "bundled", "exe": exe_rel });
                fs::create_dir_all(&ocr_root)?;
                fs::write(
                    ocr_root.join("active.json"),
                    serde_json::to_vec_pretty(&active)?,
                )?;
                ocr::stop_engine();
                ocr::set_engine_path(Some(final_exe));
                Ok(())
            }
            PPT_ID => {
                let zip = resource_root
                    .join("resources")
                    .join("ppt-extension")
                    .join("ppt-master-extension.zip");
                if !zip.is_file() {
                    return Err(AppError::NotFound(
                        "安装包未内置 PPT 扩展，请联网安装".into(),
                    ));
                }
                ExtensionService::install_zip(db, data_dir, zip.to_string_lossy().as_ref())
                    .map(|_| ())
            }
            RESEARCH_ID => {
                let dir = resource_root
                    .join("resources")
                    .join("plugins")
                    .join(RESEARCH_ID);
                if !dir.is_dir() {
                    return Err(AppError::NotFound(
                        "安装包未内置助研插件，请联网安装".into(),
                    ));
                }
                PluginService::install_from_dir(db, data_dir, dir.to_string_lossy().as_ref())
                    .map(|_| ())
            }
            other => Err(AppError::InvalidInput(format!("未知组件: {other}"))),
        }
    }

    fn install_ocr_zip(
        data_dir: &Path,
        zip_path: &Path,
        version: &str,
    ) -> Result<(), AppError> {
        let ocr_root = Self::components_dir(data_dir).join(OCR_ID);
        let versions_dir = ocr_root.join("versions");
        fs::create_dir_all(&versions_dir)?;

        let tmp = ocr_root.join(format!(".tmp-{}", Uuid::new_v4()));
        let dest = versions_dir.join(version);

        let result = (|| -> Result<(), AppError> {
            fs::create_dir_all(&tmp)?;
            safe_archive::extract_zip_safely(
                zip_path,
                &tmp,
                MAX_COMPONENT_FILES,
                MAX_COMPONENT_BYTES,
            )?;
            let exe = find_engine_exe(&tmp).ok_or_else(|| {
                AppError::InvalidInput(
                    "组件包中未找到 RapidOCR-json 可执行文件".to_string(),
                )
            })?;
            let rel = exe
                .strip_prefix(&tmp)
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|_| PathBuf::from("RapidOCR-json.exe"));

            if dest.exists() {
                fs::remove_dir_all(&dest)?;
            }
            fs::rename(&tmp, &dest)?;
            let final_exe = dest.join(&rel);
            if !final_exe.exists() {
                return Err(AppError::Custom("OCR 引擎解压路径异常".to_string()));
            }
            let exe_rel = rel_posix(&final_exe, data_dir)
                .ok_or_else(|| AppError::Custom("OCR 引擎路径无法归一化".to_string()))?;
            let active = serde_json::json!({
                "version": version,
                "exe": exe_rel,
            });
            fs::write(
                ocr_root.join("active.json"),
                serde_json::to_vec_pretty(&active)?,
            )?;

            // 切换前停掉旧常驻进程，再注入新路径
            ocr::stop_engine();
            ocr::set_engine_path(Some(final_exe));
            Ok(())
        })();

        let _ = fs::remove_dir_all(&tmp);
        result
    }
}
