//! 学术文献检索与题录导入的业务逻辑层。
//!
//! - 开放 API 检索：OpenAlex / Crossref / arXiv / Semantic Scholar（应用内即时结果）
//! - 中文平台：CNKI / 百度学术只生成深链，由系统浏览器打开
//! - 题录导入：解析 RIS / EndNote / RefWorks / BibTeX / EndNote XML，去重后入库
//!
//! 隐私与合规：出站请求只发往上述开放 API 的固定域名，用户输入仅作为 query 参数；
//! 应用不对知网 / 百度学术发起任何请求。

pub mod citations;
pub mod deep_link;
mod providers;

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use crate::database::Database;
use crate::error::AppError;
use crate::models::research::ResearchLiteratureInput;
use crate::models::research_search::{
    AddReferenceResult, CitationImportOutcome, ImportItemResult, ReferenceItem,
    ReferenceSearchPage, ReferenceSourceInfo,
};
use crate::services::http_client;
use crate::services::research::ResearchService;

/// 缓存有效期：24 小时。
const CACHE_TTL_SECS: i64 = 24 * 3600;
/// 关键词长度上限，避免超长输入。
const MAX_QUERY_CHARS: usize = 200;

const SEARCHABLE: [&str; 4] = ["openalex", "crossref", "arxiv", "semantic_scholar"];

/// 可检索与可跳转的来源清单。
pub fn sources() -> Vec<ReferenceSourceInfo> {
    vec![
        ReferenceSourceInfo {
            id: "openalex".into(),
            name: "OpenAlex".into(),
            searchable: true,
            importable: false,
            note: "开放学术图谱，覆盖广，免费无 Key".into(),
        },
        ReferenceSourceInfo {
            id: "crossref".into(),
            name: "Crossref".into(),
            searchable: true,
            importable: false,
            note: "DOI 权威元数据".into(),
        },
        ReferenceSourceInfo {
            id: "arxiv".into(),
            name: "arXiv".into(),
            searchable: true,
            importable: false,
            note: "预印本，物理 / 数学 / 计算机".into(),
        },
        ReferenceSourceInfo {
            id: "semantic_scholar".into(),
            name: "Semantic Scholar".into(),
            searchable: true,
            importable: false,
            note: "带被引与开放获取链接（有速率限制）".into(),
        },
        ReferenceSourceInfo {
            id: "cnki".into(),
            name: "中国知网".into(),
            searchable: false,
            importable: true,
            note: "浏览器中检索；导出 EndNote / RefWorks 后导入".into(),
        },
        ReferenceSourceInfo {
            id: "baidu_scholar".into(),
            name: "百度学术".into(),
            searchable: false,
            importable: true,
            note: "浏览器中检索；导出 EndNote / BibTeX 后导入".into(),
        },
    ]
}

/// 在开放学术 API 中检索（带 24h 缓存与来源限速）。
pub async fn search(
    db: &Database,
    source: &str,
    query: &str,
    page: u32,
    page_size: u32,
) -> Result<ReferenceSearchPage, AppError> {
    let source = source.trim();
    if !SEARCHABLE.contains(&source) {
        return Err(AppError::InvalidInput(format!(
            "「{source}」不支持应用内检索，请使用浏览器跳转或题录导入"
        )));
    }
    let query = query.trim();
    if query.is_empty() {
        return Err(AppError::InvalidInput("检索关键词不能为空".into()));
    }
    if query.chars().count() > MAX_QUERY_CHARS {
        return Err(AppError::InvalidInput(format!(
            "检索关键词过长（最多 {MAX_QUERY_CHARS} 字）"
        )));
    }

    let page = page.max(1);
    let page_size = page_size.clamp(1, 50);
    let hash = cache_hash(source, query, page, page_size);
    let now = unix_now();

    if let Some((payload, fetched_at)) = db.get_reference_cache(&hash)? {
        if now.saturating_sub(fetched_at) <= CACHE_TTL_SECS {
            if let Ok(cached) = serde_json::from_str::<CachedPage>(&payload) {
                return Ok(ReferenceSearchPage {
                    source: source.to_string(),
                    query: query.to_string(),
                    page,
                    page_size,
                    total: cached.total,
                    items: cached.items,
                    cached: true,
                });
            }
        }
    }

    throttle(source).await;
    let outcome = providers::search(
        http_client::shared_scholar(),
        source,
        query,
        page,
        page_size,
    )
    .await?;

    let cached = CachedPage {
        total: outcome.total,
        items: outcome.items.clone(),
    };
    if let Ok(payload) = serde_json::to_string(&cached) {
        // 缓存写入失败不影响检索结果
        if let Err(e) = db.put_reference_cache(source, &hash, page as i64, &payload, now) {
            log::warn!("[research_search] 写入检索缓存失败: {e}");
        }
    }

    Ok(ReferenceSearchPage {
        source: source.to_string(),
        query: query.to_string(),
        page,
        page_size,
        total: outcome.total,
        items: outcome.items,
        cached: false,
    })
}

/// 解析粘贴的题录文本并导入到课题。
pub fn import_text(
    db: &Database,
    project_id: i64,
    text: &str,
) -> Result<CitationImportOutcome, AppError> {
    require_project(db, project_id)?;
    let parsed = citations::parse(text)?;
    Ok(import_items(db, project_id, parsed.format, parsed.items)?)
}

/// 读取题录文件（自动识别编码）并导入到课题。
pub fn import_file(
    db: &Database,
    project_id: i64,
    path: &str,
) -> Result<CitationImportOutcome, AppError> {
    require_project(db, project_id)?;
    let text = decode_file(path)?;
    let parsed = citations::parse(&text)?;
    Ok(import_items(db, project_id, parsed.format, parsed.items)?)
}

/// 把一条检索结果加入课题文献库（按标题 + 年份去重）。
pub fn add_reference(
    db: &Database,
    project_id: i64,
    item: &ReferenceItem,
) -> Result<AddReferenceResult, AppError> {
    require_project(db, project_id)?;
    let title = item.title.trim();
    if title.is_empty() {
        return Err(AppError::InvalidInput("文献标题为空".into()));
    }

    let normalized = normalize_title(title);
    if let Some(id) = db.find_research_literature_id(project_id, &normalized, item.year)? {
        if let Some(literature) = db.get_research_literature(id)? {
            return Ok(AddReferenceResult {
                literature,
                created: false,
            });
        }
    }

    let input = reference_to_input(item);
    let literature = ResearchService::create_literature(db, project_id, &input)?;
    Ok(AddReferenceResult {
        literature,
        created: true,
    })
}

// ─── 内部实现 ──────────────────────────────────

#[derive(Serialize, Deserialize)]
struct CachedPage {
    total: Option<u32>,
    items: Vec<ReferenceItem>,
}

fn require_project(db: &Database, project_id: i64) -> Result<(), AppError> {
    if db.get_research_project(project_id)?.is_none() {
        return Err(AppError::NotFound(format!("课题 {project_id} 不存在")));
    }
    Ok(())
}

fn import_items(
    db: &Database,
    project_id: i64,
    format: &str,
    items: Vec<ReferenceItem>,
) -> Result<CitationImportOutcome, AppError> {
    let mut imported = 0u32;
    let mut skipped = 0u32;
    let mut failed = 0u32;
    let mut results = Vec::with_capacity(items.len());
    let mut seen: HashSet<String> = HashSet::new();

    for item in items {
        let title = item.title.trim().to_string();
        if title.is_empty() {
            failed += 1;
            results.push(ImportItemResult {
                title: "（无标题）".into(),
                status: "failed".into(),
                message: "题录缺少标题".into(),
                literature_id: None,
            });
            continue;
        }

        let normalized = normalize_title(&title);
        let dedupe_key = format!(
            "{}|{}",
            normalized,
            item.year.map(|y| y.to_string()).unwrap_or_default()
        );

        if !seen.insert(dedupe_key) {
            skipped += 1;
            results.push(ImportItemResult {
                title: title.clone(),
                status: "skipped".into(),
                message: "题录文件内重复".into(),
                literature_id: None,
            });
            continue;
        }

        if let Some(id) = db.find_research_literature_id(project_id, &normalized, item.year)? {
            skipped += 1;
            results.push(ImportItemResult {
                title: title.clone(),
                status: "skipped".into(),
                message: "文献库中已存在".into(),
                literature_id: Some(id),
            });
            continue;
        }

        match ResearchService::create_literature(db, project_id, &reference_to_input(&item)) {
            Ok(literature) => {
                imported += 1;
                results.push(ImportItemResult {
                    title: title.clone(),
                    status: "imported".into(),
                    message: "已导入".into(),
                    literature_id: Some(literature.id),
                });
            }
            Err(e) => {
                failed += 1;
                results.push(ImportItemResult {
                    title: title.clone(),
                    status: "failed".into(),
                    message: e.to_string(),
                    literature_id: None,
                });
            }
        }
    }

    Ok(CitationImportOutcome {
        imported,
        skipped,
        failed,
        format: format.to_string(),
        items: results,
    })
}

fn reference_to_input(item: &ReferenceItem) -> ResearchLiteratureInput {
    let url = match (
        item.doi.as_deref().filter(|s| !s.is_empty()),
        item.url.as_deref().filter(|s| !s.is_empty()),
        item.open_access_url.as_deref().filter(|s| !s.is_empty()),
    ) {
        (Some(doi), _, _) => format!("https://doi.org/{doi}"),
        (_, Some(url), _) => url.to_string(),
        (_, _, Some(open)) => open.to_string(),
        _ => String::new(),
    };

    ResearchLiteratureInput {
        title: item.title.trim().to_string(),
        authors: item.authors.clone(),
        year: item.year,
        venue: item.venue.clone(),
        abstract_text: item.abstract_text.clone(),
        url,
        file_path: String::new(),
        notes: String::new(),
        tags: format!("source:{}", item.source),
        status: None,
    }
}

/// 标题归一化：小写 + 压缩空白，用于去重。
fn normalize_title(title: &str) -> String {
    title
        .trim()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn cache_hash(source: &str, query: &str, page: u32, page_size: u32) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("{source}|{query}|{page}|{page_size}").as_bytes());
    format!("{:x}", hasher.finalize())
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// ─── 来源限速 ──────────────────────────────────

static LAST_CALL: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();

fn last_calls() -> &'static Mutex<HashMap<String, Instant>> {
    LAST_CALL.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 同一来源的最小请求间隔；Semantic Scholar 无 Key 时限流更严格。
async fn throttle(source: &str) {
    let min_gap = if source == "semantic_scholar" {
        Duration::from_millis(3200)
    } else {
        Duration::from_millis(1100)
    };

    let wait = {
        let mut guard = last_calls().lock().await;
        let now = Instant::now();
        let wait = guard
            .get(source)
            .map(|last| min_gap.saturating_sub(now.duration_since(*last)))
            .unwrap_or_default();
        guard.insert(source.to_string(), now + wait);
        wait
    };

    if !wait.is_zero() {
        tokio::time::sleep(wait).await;
    }
}

// ─── 文件解码 ──────────────────────────────────

/// 读取题录文件：UTF-8（含 BOM）优先，否则按 chardetng 嗅探（中文导出常为 GBK）。
fn decode_file(path: &str) -> Result<String, AppError> {
    let bytes = std::fs::read(path)?;
    let bytes = bytes
        .strip_prefix(&[0xEF, 0xBB, 0xBF])
        .unwrap_or(&bytes);

    if let Ok(text) = std::str::from_utf8(bytes) {
        return Ok(text.to_string());
    }

    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(bytes, true);
    let encoding = detector.guess(None, true);
    let (decoded, _, _) = encoding.decode(bytes);
    Ok(decoded.into_owned())
}
