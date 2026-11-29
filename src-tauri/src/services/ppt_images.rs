//! PPT 用户配图：导入、校验、内容哈希落盘、清单、预览与页绑定。
//!
//! 设计要点：
//! - 图片按内容哈希命名，替换图片必然改变 `PptSlide.images`，草稿指纹自动失效；
//! - 原图存 `input/images/`，渲染/导出工作区镜像到 `project/images/`；
//! - 前端预览用降采样 JPEG 内联，原图只用于导出；
//! - SVG 只允许引用 `../images/<safe-name>`，其余外部链接由 QA 拦截。

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use image::{DynamicImage, ImageFormat};
use regex::{Captures, Regex};
use serde_json::Value;

use crate::error::AppError;
use crate::models::extension::{PptImageAsset, PptImageAssignmentInput, PptImagePreview, PptPlan};
use crate::services::hash::sha256_hex_bytes;

const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
const MAX_IMAGES: usize = 50;
const MAX_TOTAL_BYTES: u64 = 200 * 1024 * 1024;
const PREVIEW_MAX_DIM: u32 = 1280;
const THUMB_MAX_DIM: u32 = 360;
const INLINE_MAX_BYTES: u64 = 8 * 1024 * 1024;

const MANIFEST_FILE: &str = "images_manifest.json";

/// 作业配图服务。
pub struct PptImagesService;

impl PptImagesService {
    pub fn input_images_dir(job_dir: &Path) -> PathBuf {
        job_dir.join("input").join("images")
    }

    pub fn project_images_dir(job_dir: &Path) -> PathBuf {
        job_dir.join("project").join("images")
    }

    fn preview_dir(job_dir: &Path) -> PathBuf {
        Self::project_images_dir(job_dir).join("preview")
    }

    fn manifest_path(job_dir: &Path) -> PathBuf {
        job_dir.join("input").join(MANIFEST_FILE)
    }

    /// 读取清单（不存在时为空）。
    pub fn read_manifest(job_dir: &Path) -> Result<Vec<PptImageAsset>, AppError> {
        let path = Self::manifest_path(job_dir);
        if !path.is_file() {
            return Ok(Vec::new());
        }
        let text = fs::read_to_string(path)?;
        Ok(serde_json::from_str::<Vec<PptImageAsset>>(&text).unwrap_or_default())
    }

    pub(crate) fn write_manifest(
        job_dir: &Path,
        assets: &[PptImageAsset],
    ) -> Result<(), AppError> {
        let path = Self::manifest_path(job_dir);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        // 预览只存在于响应里，不落盘。
        let persisted: Vec<PptImageAsset> = assets
            .iter()
            .cloned()
            .map(|mut asset| {
                asset.preview_data_url = None;
                asset
            })
            .collect();
        let text = serde_json::to_string_pretty(&persisted)?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, text)?;
        fs::rename(tmp, path)?;
        Ok(())
    }

    /// 导入图片并返回完整清单。重复内容按哈希去重。
    pub fn import(
        job_dir: &Path,
        paths: &[String],
        assignments: &[PptImageAssignmentInput],
        source_kind: &str,
    ) -> Result<Vec<PptImageAsset>, AppError> {
        let mut assets = Self::read_manifest(job_dir)?;
        let mut seen: std::collections::HashSet<String> =
            assets.iter().map(|asset| asset.id.clone()).collect();
        let mut total: u64 = assets.iter().map(|asset| asset.bytes).sum();

        fs::create_dir_all(Self::input_images_dir(job_dir))?;
        fs::create_dir_all(Self::project_images_dir(job_dir))?;
        fs::create_dir_all(Self::preview_dir(job_dir))?;

        for raw in paths {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let source = fs::canonicalize(trimmed)
                .map_err(|e| AppError::InvalidInput(format!("图片不存在: {trimmed} ({e})")))?;
            let bytes = fs::read(&source)?;
            if bytes.is_empty() {
                return Err(AppError::InvalidInput(format!(
                    "图片为空文件: {}",
                    source.display()
                )));
            }
            if bytes.len() as u64 > MAX_IMAGE_BYTES {
                return Err(AppError::InvalidInput(format!(
                    "图片超过 20MB 上限: {}",
                    source.display()
                )));
            }
            let format = image::guess_format(&bytes).map_err(|_| {
                AppError::InvalidInput(format!("不是受支持的图片格式: {}", source.display()))
            })?;
            let ext = match format {
                ImageFormat::Png => "png",
                ImageFormat::Jpeg => "jpg",
                ImageFormat::WebP => "webp",
                _ => {
                    return Err(AppError::InvalidInput(format!(
                        "仅支持 PNG/JPG/WebP 图片: {}",
                        source.display()
                    )))
                }
            };
            let decoded = image::load_from_memory(&bytes).map_err(|e| {
                AppError::InvalidInput(format!("图片解码失败: {} ({e})", source.display()))
            })?;
            let (width, height) = (decoded.width(), decoded.height());
            if width == 0 || height == 0 {
                return Err(AppError::InvalidInput(format!(
                    "图片尺寸无效: {}",
                    source.display()
                )));
            }

            let id = sha256_hex_bytes(&bytes)
                .chars()
                .take(12)
                .collect::<String>();
            let filename = format!("{id}.{ext}");
            if seen.contains(&id) {
                let key = path_key(&source);
                if let Some(asset) = assets.iter_mut().find(|asset| asset.id == id) {
                    if asset.original_name.trim().is_empty() {
                        asset.original_name = source
                            .file_name()
                            .and_then(|value| value.to_str())
                            .unwrap_or("image")
                            .chars()
                            .take(200)
                            .collect();
                    }
                    if asset.source.trim().is_empty() {
                        asset.source = source_kind.to_string();
                    }
                    apply_assignment(asset, assignments, &key);
                }
                continue;
            }

            if assets.len() >= MAX_IMAGES {
                return Err(AppError::InvalidInput(format!(
                    "单份 PPT 最多 {MAX_IMAGES} 张配图"
                )));
            }
            if total + bytes.len() as u64 > MAX_TOTAL_BYTES {
                return Err(AppError::InvalidInput(
                    "配图总大小超过 200MB 上限".to_string(),
                ));
            }
            total += bytes.len() as u64;

            let input_path = Self::input_images_dir(job_dir).join(&filename);
            let project_path = Self::project_images_dir(job_dir).join(&filename);
            fs::write(&input_path, &bytes)?;
            fs::write(&project_path, &bytes)?;
            let _ = write_preview(&decoded, &Self::preview_dir(job_dir).join(format!("{id}.jpg")));

            let original_name = source
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("image")
                .chars()
                .take(200)
                .collect::<String>();
            let mut asset = PptImageAsset {
                id: id.clone(),
                filename: filename.clone(),
                width,
                height,
                bytes: bytes.len() as u64,
                original_name,
                caption: String::new(),
                source: source_kind.to_string(),
                source_url: None,
                author: None,
                license_name: None,
                attribution_text: None,
                tags: Vec::new(),
                suggested_page: None,
                page: None,
                preview_data_url: None,
            };
            apply_assignment(&mut asset, assignments, &path_key(&source));
            seen.insert(id);
            assets.push(asset);
        }

        Self::write_manifest(job_dir, &assets)?;
        Ok(assets)
    }

    /// 导入一段内存图片字节（AI 生图、网络搜图使用）。
    pub fn import_bytes(
        job_dir: &Path,
        bytes: &[u8],
        original_name: &str,
        caption: &str,
        source_kind: &str,
    ) -> Result<PptImageAsset, AppError> {
        let id = sha256_hex_bytes(bytes)
            .chars()
            .take(12)
            .collect::<String>();
        let safe_name = Path::new(original_name)
            .file_name()
            .and_then(|value| value.to_str())
            .filter(|value| !value.is_empty())
            .unwrap_or("image.png");
        let staging = job_dir
            .join("input")
            .join("bytes_staging")
            .join(&id);
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging)?;
        let target = staging.join(safe_name);
        fs::write(&target, bytes)?;
        let path_text = target.to_string_lossy().to_string();
        let assignment = PptImageAssignmentInput {
            path: path_text.clone(),
            page: None,
            caption: caption.chars().take(200).collect(),
        };
        let assets = Self::import(
            job_dir,
            &[path_text],
            &[assignment],
            source_kind,
        )?;
        let _ = fs::remove_dir_all(&staging);
        assets
            .into_iter()
            .find(|asset| asset.id == id)
            .ok_or_else(|| AppError::Custom("图片导入后未找到清单条目".into()))
    }

    /// 写入视觉识别结果（图注、标签、建议页）。
    pub fn update_analysis(
        job_dir: &Path,
        image_id: &str,
        caption: Option<String>,
        tags: Vec<String>,
        suggested_page: Option<u32>,
    ) -> Result<PptImageAsset, AppError> {
        let mut assets = Self::read_manifest(job_dir)?;
        let Some(asset) = assets.iter_mut().find(|asset| asset.id == image_id) else {
            return Err(AppError::NotFound("配图不存在".into()));
        };
        if let Some(caption) = caption {
            if !caption.trim().is_empty() {
                asset.caption = caption.trim().chars().take(200).collect();
            }
        }
        if !tags.is_empty() {
            asset.tags = tags
                .into_iter()
                .filter(|tag| !tag.trim().is_empty())
                .take(8)
                .collect();
        }
        if suggested_page.is_some() {
            asset.suggested_page = suggested_page;
        }
        let result = asset.clone();
        Self::write_manifest(job_dir, &assets)?;
        Ok(result)
    }

    /// 写入网络图片的来源与许可信息。
    pub fn update_source_meta(
        job_dir: &Path,
        image_id: &str,
        source_url: Option<String>,
        author: Option<String>,
        license_name: Option<String>,
        attribution_text: Option<String>,
    ) -> Result<PptImageAsset, AppError> {
        let mut assets = Self::read_manifest(job_dir)?;
        let Some(asset) = assets.iter_mut().find(|asset| asset.id == image_id) else {
            return Err(AppError::NotFound("配图不存在".into()));
        };
        asset.source_url = source_url;
        asset.author = author;
        asset.license_name = license_name;
        asset.attribution_text = attribution_text;
        let result = asset.clone();
        Self::write_manifest(job_dir, &assets)?;
        Ok(result)
    }

    /// 从 Word 文档抽取内嵌图片并导入清单，返回新增张数。
    pub fn import_docx_sources(job_dir: &Path, paths: &[String]) -> Result<usize, AppError> {
        let before = Self::read_manifest(job_dir)?.len();
        for raw in paths {
            let path = Path::new(raw);
            let ext = path
                .extension()
                .and_then(|value| value.to_str())
                .map(|value| value.to_ascii_lowercase())
                .unwrap_or_default();
            if !matches!(ext.as_str(), "docx" | "docm" | "doc") || !path.is_file() {
                continue;
            }
            let images =
                match crate::services::doc_extract::DocExtractService::extract_word_images(path) {
                    Ok(images) => images,
                    Err(error) => {
                        log::warn!(
                            "[ppt-images] 抽取 Word 图片失败 {}: {error}",
                            path.display()
                        );
                        continue;
                    }
                };
            if images.is_empty() {
                continue;
            }
            let stem = path
                .file_stem()
                .and_then(|value| value.to_str())
                .unwrap_or("docx");
            let hash = sha256_hex_bytes(stem.as_bytes());
            let staging = job_dir
                .join("input")
                .join("docx_staging")
                .join(&hash[..12]);
            let _ = fs::remove_dir_all(&staging);
            fs::create_dir_all(&staging)?;
            let mut staged = Vec::new();
            let mut assignments = Vec::new();
            for (index, image) in images.iter().enumerate() {
                let name = Path::new(&image.name)
                    .file_name()
                    .and_then(|value| value.to_str())
                    .unwrap_or("image.png");
                let target = staging.join(format!("{index:02}_{name}"));
                fs::write(&target, &image.bytes)?;
                let path_text = target.to_string_lossy().to_string();
                staged.push(path_text.clone());
                assignments.push(PptImageAssignmentInput {
                    path: path_text,
                    page: None,
                    caption: image.caption.clone(),
                });
            }
            let _ = Self::import(job_dir, &staged, &assignments, "docx");
            let _ = fs::remove_dir_all(&staging);
        }
        let after = Self::read_manifest(job_dir)?.len();
        Ok(after.saturating_sub(before))
    }

    /// 读取清单并为前端补充缩略图。
    pub fn list(job_dir: &Path) -> Result<Vec<PptImageAsset>, AppError> {
        let mut assets = Self::read_manifest(job_dir)?;
        for asset in &mut assets {
            asset.preview_data_url = Self::thumbnail_data_url(job_dir, asset).ok();
        }
        Ok(assets)
    }

    pub fn remove(job_dir: &Path, plan: &mut PptPlan, image_id: &str) -> Result<Vec<PptImageAsset>, AppError> {
        let mut assets = Self::read_manifest(job_dir)?;
        let Some(position) = assets.iter().position(|asset| asset.id == image_id) else {
            return Err(AppError::NotFound("配图不存在".into()));
        };
        let removed = assets.remove(position);
        let mut changed_pages = Vec::new();
        for slide in &mut plan.slides {
            let before = slide.images.len();
            slide.images.retain(|name| name != &removed.filename);
            if slide.images.len() != before {
                changed_pages.push(slide.page);
            }
        }
        remove_files(job_dir, &removed);
        Self::write_manifest(job_dir, &assets)?;
        invalidate_pages(job_dir, &changed_pages)?;
        Ok(assets)
    }

    /// 把图片绑定到页（None 表示取消绑定）。
    pub fn assign(
        job_dir: &Path,
        plan: &mut PptPlan,
        image_id: &str,
        page: Option<u32>,
    ) -> Result<PptImageAsset, AppError> {
        let mut assets = Self::read_manifest(job_dir)?;
        let Some(asset) = assets.iter_mut().find(|asset| asset.id == image_id) else {
            return Err(AppError::NotFound("配图不存在".into()));
        };
        if let Some(page) = page {
            if !plan.slides.iter().any(|slide| slide.page == page) {
                return Err(AppError::InvalidInput(format!("第 {page} 页不存在")));
            }
        }
        let filename = asset.filename.clone();
        asset.page = page;

        let mut changed_pages = Vec::new();
        for slide in &mut plan.slides {
            let before = slide.images.len();
            slide.images.retain(|name| name != &filename);
            if slide.images.len() != before {
                changed_pages.push(slide.page);
            }
        }
        if let Some(page) = page {
            if let Some(slide) = plan.slides.iter_mut().find(|slide| slide.page == page) {
                if !slide.images.iter().any(|name| name == &filename) {
                    slide.images.push(filename);
                }
                if !changed_pages.contains(&page) {
                    changed_pages.push(page);
                }
            }
        }
        let result = assets
            .iter()
            .find(|item| item.id == image_id)
            .cloned()
            .unwrap_or_default();
        Self::write_manifest(job_dir, &assets)?;
        invalidate_pages(job_dir, &changed_pages)?;
        Ok(result)
    }

    /// 直接设置某页的图片列表（大纲编辑器使用）。
    pub fn set_slide_images(
        job_dir: &Path,
        plan: &mut PptPlan,
        page: u32,
        filenames: &[String],
    ) -> Result<(), AppError> {
        let mut assets = Self::read_manifest(job_dir)?;
        let known: std::collections::HashSet<String> =
            assets.iter().map(|asset| asset.filename.clone()).collect();
        let mut next: Vec<String> = Vec::new();
        for name in filenames {
            let name = name.trim();
            if name.is_empty() || !known.contains(name) || next.iter().any(|item| item == name) {
                continue;
            }
            next.push(name.to_string());
        }
        let Some(slide) = plan.slides.iter_mut().find(|slide| slide.page == page) else {
            return Err(AppError::InvalidInput(format!("第 {page} 页不存在")));
        };
        slide.images = next.clone();
        for asset in &mut assets {
            if next.iter().any(|name| name == &asset.filename) {
                asset.page = Some(page);
            } else if asset.page == Some(page) {
                asset.page = None;
            }
        }
        Self::write_manifest(job_dir, &assets)?;
        invalidate_pages(job_dir, &[page])?;
        Ok(())
    }

    /// 渲染/导出前把 input 图片同步到 project，并补齐预览。
    pub fn prepare_project_images(job_dir: &Path) -> Result<(), AppError> {
        let input = Self::input_images_dir(job_dir);
        let project = Self::project_images_dir(job_dir);
        let preview = Self::preview_dir(job_dir);
        fs::create_dir_all(&project)?;
        fs::create_dir_all(&preview)?;
        if input.is_dir() {
            for entry in fs::read_dir(&input)? {
                let entry = entry?;
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let Some(name) = path.file_name() else {
                    continue;
                };
                let target = project.join(name);
                if !target.is_file() || fs::metadata(&target)?.len() != fs::metadata(&path)?.len() {
                    fs::copy(&path, &target)?;
                }
                let stem = path.file_stem().and_then(|value| value.to_str()).unwrap_or("");
                let preview_path = preview.join(format!("{stem}.jpg"));
                if !preview_path.is_file() {
                    if let Ok(img) = image::open(&target) {
                        let _ = write_preview(&img, &preview_path);
                    }
                }
            }
        }
        Ok(())
    }

    /// 把 SVG 中的 `../images/...` 内联为 data URI，仅用于前端预览。
    pub fn inline_for_preview(job_dir: &Path, svg: &str) -> String {
        if !svg.contains("../images/") {
            return svg.to_string();
        }
        let regex = href_regex();
        let result = regex.replace_all(svg, |caps: &Captures<'_>| {
            let name = &caps["name"];
            match preview_data_uri(job_dir, name) {
                Some(uri) => format!("{}{}{}", &caps["prefix"], uri, &caps["suffix"]),
                None => caps[0].to_string(),
            }
        });
        result.to_string()
    }

    /// 更新图注（自动分配与 AI 判断依据）。
    pub fn set_caption(
        job_dir: &Path,
        image_id: &str,
        caption: &str,
    ) -> Result<Vec<PptImageAsset>, AppError> {
        let mut assets = Self::read_manifest(job_dir)?;
        let Some(asset) = assets.iter_mut().find(|asset| asset.id == image_id) else {
            return Err(AppError::NotFound("配图不存在".into()));
        };
        asset.caption = caption.trim().chars().take(200).collect();
        Self::write_manifest(job_dir, &assets)?;
        Ok(assets)
    }

    /// 启发式分配：文件名/图注与页标题、主题、内容块的词面匹配。
    pub fn heuristic_assignments(
        plan: &PptPlan,
        assets: &[PptImageAsset],
    ) -> Vec<(String, u32)> {
        let unbound: Vec<&PptImageAsset> = assets
            .iter()
            .filter(|asset| asset.page.is_none())
            .collect();
        if unbound.is_empty() {
            return Vec::new();
        }
        let mut capacity: std::collections::HashMap<u32, usize> = plan
            .slides
            .iter()
            .map(|slide| {
                let max: usize = if slide.page == 1 { 1 } else { 4 };
                (slide.page, max.saturating_sub(slide.images.len()))
            })
            .collect();
        let mut mappings = Vec::new();
        let mut remaining = Vec::new();

        for asset in unbound {
            if let Some(page) = asset.suggested_page {
                if let Some(value) = capacity.get_mut(&page) {
                    if *value > 0
                        && plan.slides.iter().any(|slide| slide.page == page)
                    {
                        *value -= 1;
                        mappings.push((asset.id.clone(), page));
                        continue;
                    }
                }
            }
            let blob = image_text(asset);
            let best = plan
                .slides
                .iter()
                .filter(|slide| capacity.get(&slide.page).copied().unwrap_or(0) > 0)
                .map(|slide| {
                    let mut score = keyword_score(&blob, &slide_text(slide));
                    if slide.chart.is_some() {
                        score -= 2;
                    }
                    if slide.page == 1 && is_cover_like(&blob) {
                        score += 4;
                    }
                    (score, slide.page)
                })
                .filter(|(score, _)| *score > 0)
                .max_by_key(|(score, page)| (*score, std::cmp::Reverse(*page)));
            if let Some((_, page)) = best {
                if let Some(value) = capacity.get_mut(&page) {
                    if *value > 0 {
                        *value -= 1;
                        mappings.push((asset.id.clone(), page));
                        continue;
                    }
                }
            }
            remaining.push(asset);
        }

        // 无词面匹配的图片按页序填充空页，封面最多 1 张。
        for asset in remaining {
            let target = plan
                .slides
                .iter()
                .filter(|slide| capacity.get(&slide.page).copied().unwrap_or(0) > 0)
                .min_by_key(|slide| (slide.images.len(), slide.page))
                .map(|slide| slide.page);
            if let Some(page) = target {
                if let Some(value) = capacity.get_mut(&page) {
                    if *value > 0 {
                        *value -= 1;
                        mappings.push((asset.id.clone(), page));
                    }
                }
            }
        }
        mappings
    }

    /// 应用分配结果（仅未绑定图片），返回发生变化的页。
    pub fn apply_assignments_map(
        plan: &mut PptPlan,
        assets: &mut [PptImageAsset],
        mappings: &[(String, u32)],
    ) -> Vec<u32> {
        let mut changed = Vec::new();
        for (id, page) in mappings {
            let Some(asset) = assets.iter_mut().find(|asset| asset.id == *id) else {
                continue;
            };
            if asset.page.is_some() {
                continue;
            }
            let Some(slide) = plan.slides.iter_mut().find(|slide| slide.page == *page) else {
                continue;
            };
            let max: usize = if slide.page == 1 { 1 } else { 4 };
            if slide.images.len() >= max {
                continue;
            }
            if !slide.images.iter().any(|name| name == &asset.filename) {
                slide.images.push(asset.filename.clone());
            }
            asset.page = Some(*page);
            if !changed.contains(page) {
                changed.push(*page);
            }
        }
        changed
    }

    /// 上传前缩略图（任意本地路径，只读一次）。
    pub fn preview_for_path(path: &str) -> Result<PptImagePreview, AppError> {
        let source = fs::canonicalize(path)
            .map_err(|e| AppError::InvalidInput(format!("图片不存在: {path} ({e})")))?;
        let bytes = fs::read(&source)?;
        if bytes.len() as u64 > MAX_IMAGE_BYTES {
            return Err(AppError::InvalidInput("图片超过 20MB 上限".into()));
        }
        let format = image::guess_format(&bytes).map_err(|_| {
            AppError::InvalidInput("不是受支持的图片格式".to_string())
        })?;
        if !matches!(
            format,
            ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
        ) {
            return Err(AppError::InvalidInput(
                "仅支持 PNG/JPG/WebP 图片".to_string(),
            ));
        }
        let decoded = image::load_from_memory(&bytes)
            .map_err(|e| AppError::InvalidInput(format!("图片解码失败: {e}")))?;
        let (width, height) = (decoded.width(), decoded.height());
        let thumb = downscale(&decoded, THUMB_MAX_DIM);
        let jpeg = encode_jpeg(&thumb)?;
        let data_url = format!("data:image/jpeg;base64,{}", B64.encode(jpeg));
        Ok(PptImagePreview {
            path: source.to_string_lossy().to_string(),
            filename: source
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("image")
                .to_string(),
            width,
            height,
            bytes: bytes.len() as u64,
            data_url,
        })
    }

    /// 移除大纲中不在清单内的图片引用（AI 规划可能编造文件名）。
    pub fn sanitize_plan_images(plan: &mut PptPlan, assets: &[PptImageAsset]) -> usize {
        let known: std::collections::HashSet<&str> =
            assets.iter().map(|asset| asset.filename.as_str()).collect();
        let mut removed = 0usize;
        for slide in &mut plan.slides {
            let before = slide.images.len();
            slide.images.retain(|name| known.contains(name.as_str()));
            removed += before - slide.images.len();
        }
        removed
    }

    /// 用大纲中的实际引用回写清单页绑定（AI 规划/AI 分配后保持界面一致）。
    pub fn sync_plan_bindings(plan: &PptPlan, assets: &mut [PptImageAsset]) -> bool {
        let mut bindings: std::collections::HashMap<&str, u32> =
            std::collections::HashMap::new();
        for slide in &plan.slides {
            for name in &slide.images {
                bindings.entry(name.as_str()).or_insert(slide.page);
            }
        }
        let mut changed = false;
        for asset in assets.iter_mut() {
            let page = bindings.get(asset.filename.as_str()).copied();
            if asset.page != page {
                asset.page = page;
                changed = true;
            }
        }
        changed
    }

    /// 把清单中的页绑定写回大纲（规划/重新规划后调用）。
    pub fn apply_assignments(plan: &mut PptPlan, assets: &[PptImageAsset]) {
        let known: std::collections::HashSet<&str> =
            assets.iter().map(|asset| asset.filename.as_str()).collect();
        for slide in &mut plan.slides {
            slide.images.retain(|name| known.contains(name.as_str()));
        }
        for asset in assets {
            let Some(page) = asset.page else {
                continue;
            };
            if let Some(slide) = plan.slides.iter_mut().find(|slide| slide.page == page) {
                if !slide.images.iter().any(|name| name == &asset.filename) {
                    slide.images.push(asset.filename.clone());
                }
            }
        }
    }

    pub(crate) fn thumbnail_data_url(
        job_dir: &Path,
        asset: &PptImageAsset,
    ) -> Result<String, AppError> {
        let stem = Path::new(&asset.filename)
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or(&asset.id);
        let preview = Self::preview_dir(job_dir).join(format!("{stem}.jpg"));
        let bytes = if preview.is_file() {
            fs::read(preview)?
        } else {
            let original = Self::project_images_dir(job_dir).join(&asset.filename);
            let img = image::open(&original)
                .map_err(|e| AppError::Custom(format!("图片读取失败: {e}")))?;
            encode_jpeg(&downscale(&img, THUMB_MAX_DIM))?
        };
        Ok(format!("data:image/jpeg;base64,{}", B64.encode(bytes)))
    }
}

fn is_cjk(ch: char) -> bool {
    ('\u{4e00}'..='\u{9fff}').contains(&ch)
}

fn tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() || is_cjk(ch) {
            current.push(ch);
        } else if !current.is_empty() {
            out.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out.into_iter()
        .filter(|token| token.chars().count() >= 2)
        .collect()
}

fn keyword_score(image_blob: &str, slide_blob: &str) -> i32 {
    let image = image_blob.to_lowercase();
    let slide = slide_blob.to_lowercase();
    let mut score = 0i32;
    for token in tokens(&image) {
        if slide.contains(&token) {
            score += 4;
        }
    }
    let chars: Vec<char> = image.chars().filter(|ch| is_cjk(*ch)).collect();
    for window in chars.windows(2) {
        let bigram: String = window.iter().collect();
        if slide.contains(&bigram) {
            score += 2;
        }
    }
    score.min(24)
}

fn image_text(asset: &PptImageAsset) -> String {
    let stem = Path::new(&asset.original_name)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("");
    format!(
        "{stem} {} {} {}",
        asset.original_name,
        asset.caption,
        asset.tags.join(" ")
    )
}

fn slide_text(slide: &crate::models::extension::PptSlide) -> String {
    let mut text = format!(
        "{} {} {} {}",
        slide.title, slide.page_theme, slide.main_claim, slide.core_message
    );
    for block in &slide.content_blocks {
        text.push(' ');
        text.push_str(&block.label);
        text.push(' ');
        text.push_str(&block.text);
        text.push(' ');
        text.push_str(&block.detail);
    }
    text
}

fn is_cover_like(blob: &str) -> bool {
    let lower = blob.to_lowercase();
    ["cover", "封面", "首图", "hero", "logo", "title"]
        .iter()
        .any(|keyword| lower.contains(keyword))
}

fn href_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r#"(?P<prefix>(?:xlink:)?href=")\.\./images/(?P<name>[^"]+)(?P<suffix>")"#)
            .expect("valid image href regex")
    })
}

fn preview_data_uri(job_dir: &Path, raw_name: &str) -> Option<String> {
    let name = Path::new(raw_name).file_name()?.to_str()?;
    if name != raw_name || name.contains("..") {
        return None;
    }
    let stem = Path::new(name).file_stem()?.to_str()?;
    let preview = PptImagesService::preview_dir(job_dir).join(format!("{stem}.jpg"));
    if preview.is_file() {
        let bytes = fs::read(preview).ok()?;
        return Some(format!("data:image/jpeg;base64,{}", B64.encode(bytes)));
    }
    let original = PptImagesService::project_images_dir(job_dir).join(name);
    let bytes = fs::read(&original).ok()?;
    if bytes.len() as u64 > INLINE_MAX_BYTES {
        return None;
    }
    let mime = match Path::new(name).extension().and_then(|value| value.to_str()) {
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        _ => "image/jpeg",
    };
    Some(format!("data:{mime};base64,{}", B64.encode(bytes)))
}

fn path_key(path: &Path) -> String {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let text = resolved
        .to_string_lossy()
        .replace('\\', "/")
        .to_lowercase();
    text.strip_prefix("//?/").unwrap_or(&text).to_string()
}

fn apply_assignment(
    asset: &mut PptImageAsset,
    assignments: &[PptImageAssignmentInput],
    key: &str,
) {
    let Some(item) = assignments
        .iter()
        .find(|item| path_key(Path::new(&item.path)) == key)
    else {
        return;
    };
    if !item.caption.trim().is_empty() {
        asset.caption = item.caption.trim().chars().take(200).collect();
    }
    if item.page.is_some() {
        asset.page = item.page;
    }
}

fn remove_files(job_dir: &Path, asset: &PptImageAsset) {
    let stem = Path::new(&asset.filename)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or(&asset.id);
    let paths = [
        PptImagesService::input_images_dir(job_dir).join(&asset.filename),
        PptImagesService::project_images_dir(job_dir).join(&asset.filename),
        PptImagesService::preview_dir(job_dir).join(format!("{stem}.jpg")),
    ];
    for path in paths {
        let _ = fs::remove_file(path);
    }
}

/// 删除指定页的草稿、候选与选择记录，让下一页生成/导出重新走一遍。
pub fn invalidate_pages(job_dir: &Path, pages: &[u32]) -> Result<(), AppError> {
    if pages.is_empty() {
        return Ok(());
    }
    let project = job_dir.join("project");
    for page in pages {
        let file = format!("P{page:02}.svg");
        for dir in ["svg_output", "svg_preview", "svg_native", "svg_native_preview"] {
            let path = project.join(dir).join(&file);
            if path.is_file() {
                let _ = fs::remove_file(path);
            }
        }
        let candidates = project.join("candidates");
        if candidates.is_dir() {
            let prefix = format!("P{page:02}_");
            if let Ok(entries) = fs::read_dir(&candidates) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.starts_with(&prefix) {
                        let _ = fs::remove_file(entry.path());
                    }
                }
            }
        }
    }
    let selection_path = project.join("page_selection.json");
    if selection_path.is_file() {
        if let Ok(text) = fs::read_to_string(&selection_path) {
            if let Ok(mut value) = serde_json::from_str::<Value>(&text) {
                if let Some(items) = value
                    .get_mut("pages")
                    .and_then(|value| value.as_array_mut())
                {
                    items.retain(|item| {
                        item.get("page")
                            .and_then(Value::as_u64)
                            .map(|page| !pages.contains(&(page as u32)))
                            .unwrap_or(true)
                    });
                }
                let _ = fs::write(&selection_path, serde_json::to_string_pretty(&value)?);
            }
        }
    }
    Ok(())
}

fn downscale(image: &DynamicImage, max_dim: u32) -> DynamicImage {
    let (w, h) = (image.width(), image.height());
    if w <= max_dim && h <= max_dim {
        return image.clone();
    }
    image.resize(max_dim, max_dim, image::imageops::FilterType::Triangle)
}

fn encode_jpeg(image: &DynamicImage) -> Result<Vec<u8>, AppError> {
    let rgb = image.to_rgb8();
    let mut out = Cursor::new(Vec::new());
    rgb.write_to(&mut out, ImageFormat::Jpeg)
        .map_err(|e| AppError::Custom(format!("图片编码失败: {e}")))?;
    Ok(out.into_inner())
}

fn write_preview(image: &DynamicImage, path: &Path) -> Result<(), AppError> {
    let jpeg = encode_jpeg(&downscale(image, PREVIEW_MAX_DIM))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, jpeg)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ppt-images-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn png_bytes(color: [u8; 3]) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        let image = image::RgbImage::from_pixel(8, 8, image::Rgb(color));
        image.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn import_dedupes_by_content_hash_and_binds_page() {
        let dir = temp_dir("import");
        let src = dir.join("a.png");
        fs::write(&src, png_bytes([10, 20, 30])).unwrap();
        let paths = vec![src.to_string_lossy().to_string()];
        let assignments = vec![PptImageAssignmentInput {
            path: paths[0].clone(),
            page: Some(2),
            caption: "封面图".into(),
        }];
        let assets = PptImagesService::import(&dir, &paths, &assignments, "user").unwrap();
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].page, Some(2));
        assert_eq!(assets[0].caption, "封面图");
        assert!(PptImagesService::input_images_dir(&dir)
            .join(&assets[0].filename)
            .is_file());
        assert!(PptImagesService::project_images_dir(&dir)
            .join(&assets[0].filename)
            .is_file());

        let again = PptImagesService::import(&dir, &paths, &assignments, "user").unwrap();
        assert_eq!(again.len(), 1);
    }

    #[test]
    fn assignment_updates_plan_and_clears_old_page() {
        let dir = temp_dir("assign");
        let src = dir.join("a.png");
        fs::write(&src, png_bytes([1, 2, 3])).unwrap();
        let assets =
            PptImagesService::import(&dir, &[src.to_string_lossy().to_string()], &[], "user").unwrap();
        let mut plan = PptPlan {
            title: "t".into(),
            slides: vec![
                crate::models::extension::PptSlide { page: 1, ..Default::default() },
                crate::models::extension::PptSlide { page: 2, ..Default::default() },
            ],
        };
        PptImagesService::assign(&dir, &mut plan, &assets[0].id, Some(2)).unwrap();
        assert!(plan.slides[1].images.contains(&assets[0].filename));
        PptImagesService::assign(&dir, &mut plan, &assets[0].id, Some(1)).unwrap();
        assert!(!plan.slides[1].images.contains(&assets[0].filename));
        assert!(plan.slides[0].images.contains(&assets[0].filename));
    }

    #[test]
    fn import_bytes_marks_source_and_dedupes() {
        let dir = temp_dir("bytes");
        let bytes = png_bytes([5, 6, 7]);
        let first =
            PptImagesService::import_bytes(&dir, &bytes, "ai.png", "生成配图", "ai").unwrap();
        assert_eq!(first.source, "ai");
        assert_eq!(first.caption, "生成配图");
        let second =
            PptImagesService::import_bytes(&dir, &bytes, "ai.png", "生成配图", "ai").unwrap();
        assert_eq!(first.id, second.id);
        assert_eq!(PptImagesService::read_manifest(&dir).unwrap().len(), 1);
    }

    #[test]
    fn heuristic_matches_caption_to_page_and_keeps_manual() {
        let assets = vec![
            PptImageAsset {
                id: "a".into(),
                filename: "a.png".into(),
                original_name: "产品架构图.png".into(),
                caption: "系统架构".into(),
                ..Default::default()
            },
            PptImageAsset {
                id: "b".into(),
                filename: "b.png".into(),
                original_name: "已绑定.png".into(),
                page: Some(3),
                ..Default::default()
            },
        ];
        let plan = PptPlan {
            title: "t".into(),
            slides: vec![
                crate::models::extension::PptSlide {
                    page: 1,
                    title: "封面".into(),
                    ..Default::default()
                },
                crate::models::extension::PptSlide {
                    page: 2,
                    title: "产品系统架构".into(),
                    page_theme: "架构说明".into(),
                    ..Default::default()
                },
                crate::models::extension::PptSlide {
                    page: 3,
                    title: "市场".into(),
                    ..Default::default()
                },
            ],
        };
        let mappings = PptImagesService::heuristic_assignments(&plan, &assets);
        assert!(mappings.iter().any(|(id, page)| id == "a" && *page == 2));
        assert!(!mappings.iter().any(|(id, _)| id == "b"));
    }

    #[test]
    fn apply_map_respects_capacity_and_updates_plan() {
        let mut plan = PptPlan {
            title: "t".into(),
            slides: vec![crate::models::extension::PptSlide {
                page: 2,
                images: vec!["x.png".into(), "y.png".into(), "z.png".into(), "w.png".into()],
                ..Default::default()
            }],
        };
        let mut assets = vec![PptImageAsset {
            id: "a".into(),
            filename: "a.png".into(),
            ..Default::default()
        }];
        let changed =
            PptImagesService::apply_assignments_map(&mut plan, &mut assets, &[("a".into(), 2)]);
        assert!(changed.is_empty());
        assert!(assets[0].page.is_none());
    }

    #[test]
    fn sync_plan_bindings_reflects_ai_assignment() {
        let plan = PptPlan {
            title: "t".into(),
            slides: vec![crate::models::extension::PptSlide {
                page: 2,
                images: vec!["ai.png".into()],
                ..Default::default()
            }],
        };
        let mut assets = vec![PptImageAsset {
            id: "a".into(),
            filename: "ai.png".into(),
            page: None,
            ..Default::default()
        }];
        assert!(PptImagesService::sync_plan_bindings(&plan, &mut assets));
        assert_eq!(assets[0].page, Some(2));
        assert!(!PptImagesService::sync_plan_bindings(&plan, &mut assets));
    }

    #[test]
    fn sanitize_plan_drops_unknown_images() {
        let mut plan = PptPlan {
            title: "t".into(),
            slides: vec![crate::models::extension::PptSlide {
                page: 1,
                images: vec!["known.png".into(), "ghost.png".into()],
                ..Default::default()
            }],
        };
        let assets = vec![PptImageAsset {
            id: "k".into(),
            filename: "known.png".into(),
            ..Default::default()
        }];
        let removed = PptImagesService::sanitize_plan_images(&mut plan, &assets);
        assert_eq!(removed, 1);
        assert_eq!(plan.slides[0].images, vec!["known.png".to_string()]);
    }

    #[test]
    fn inline_for_preview_rewrites_local_href() {
        let dir = temp_dir("inline");
        let src = dir.join("a.png");
        fs::write(&src, png_bytes([9, 9, 9])).unwrap();
        let assets =
            PptImagesService::import(&dir, &[src.to_string_lossy().to_string()], &[], "user").unwrap();
        let svg = format!(
            r#"<svg><image href="../images/{}"/></svg>"#,
            assets[0].filename
        );
        let out = PptImagesService::inline_for_preview(&dir, &svg);
        assert!(out.contains("data:image/jpeg;base64,"));
        assert!(!out.contains("../images/"));
    }
}
