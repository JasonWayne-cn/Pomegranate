//! 开放学术 API 的检索实现。
//!
//! 只访问以下固定域名的官方端点，用户输入仅作为 query 参数：
//! - OpenAlex        https://api.openalex.org
//! - Crossref        https://api.crossref.org
//! - arXiv           https://export.arxiv.org
//! - Semantic Scholar https://api.semanticscholar.org

use reqwest::Client;
use serde_json::Value;

use crate::error::AppError;
use crate::models::research_search::ReferenceItem;

pub struct SearchOutcome {
    pub items: Vec<ReferenceItem>,
    pub total: Option<u32>,
}

pub async fn search(
    client: &Client,
    source: &str,
    query: &str,
    page: u32,
    page_size: u32,
) -> Result<SearchOutcome, AppError> {
    match source {
        "openalex" => openalex(client, query, page, page_size).await,
        "crossref" => crossref(client, query, page, page_size).await,
        "arxiv" => arxiv(client, query, page, page_size).await,
        "semantic_scholar" => semantic_scholar(client, query, page, page_size).await,
        other => Err(AppError::InvalidInput(format!("不支持的检索来源: {other}"))),
    }
}

// ─── 通用请求 ───────────────────────────────────

async fn get_json(client: &Client, url: &str, source: &str) -> Result<Value, AppError> {
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| AppError::Custom(format!("请求 {source} 失败: {e}")))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(AppError::Custom(format!(
            "{source} 返回 HTTP {status}，请稍后重试"
        )));
    }
    resp.json::<Value>()
        .await
        .map_err(|e| AppError::Custom(format!("解析 {source} 响应失败: {e}")))
}

async fn get_text(client: &Client, url: &str, source: &str) -> Result<String, AppError> {
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| AppError::Custom(format!("请求 {source} 失败: {e}")))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(AppError::Custom(format!(
            "{source} 返回 HTTP {status}，请稍后重试"
        )));
    }
    resp.text()
        .await
        .map_err(|e| AppError::Custom(format!("读取 {source} 响应失败: {e}")))
}

fn encode(value: &str) -> String {
    urlencoding::encode(value).into_owned()
}

fn as_u32(value: Option<&Value>) -> Option<u32> {
    value.and_then(|v| v.as_u64()).map(|v| v.min(u32::MAX as u64) as u32)
}

fn strip_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// OpenAlex 的摘要以「词 → 位置数组」的倒排索引返回，按位置还原成正文。
fn abstract_from_inverted(value: Option<&Value>) -> String {
    let Some(obj) = value.and_then(|v| v.as_object()) else {
        return String::new();
    };
    let mut pairs: Vec<(i64, &str)> = Vec::new();
    for (word, positions) in obj {
        if let Some(arr) = positions.as_array() {
            for pos in arr {
                if let Some(index) = pos.as_i64() {
                    pairs.push((index, word.as_str()));
                }
            }
        }
    }
    pairs.sort_by_key(|(index, _)| *index);
    pairs.into_iter().map(|(_, word)| word).collect::<Vec<_>>().join(" ")
}

// ─── OpenAlex ──────────────────────────────────

async fn openalex(
    client: &Client,
    query: &str,
    page: u32,
    page_size: u32,
) -> Result<SearchOutcome, AppError> {
    let url = format!(
        "https://api.openalex.org/works?search={}&per-page={}&page={}",
        encode(query),
        page_size,
        page
    );
    let body = get_json(client, &url, "OpenAlex").await?;
    let total = as_u32(body.pointer("/meta/count"));
    let items = body
        .get("results")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(openalex_item).collect())
        .unwrap_or_default();
    Ok(SearchOutcome { items, total })
}

fn openalex_item(value: &Value) -> Option<ReferenceItem> {
    let title = value
        .get("title")
        .and_then(|v| v.as_str())
        .or_else(|| value.pointer("/display_name").and_then(|v| v.as_str()))?
        .trim()
        .to_string();
    if title.is_empty() {
        return None;
    }
    let id = value.get("id").and_then(|v| v.as_str()).unwrap_or_default();
    let external_id = id.rsplit('/').next().unwrap_or(id).to_string();
    let doi = value
        .get("doi")
        .and_then(|v| v.as_str())
        .map(|d| d.trim_start_matches("https://doi.org/").to_string());
    let authors = value
        .get("authorships")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|a| {
                    a.pointer("/author/display_name")
                        .and_then(|v| v.as_str())
                })
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    let venue = value
        .pointer("/primary_location/source/display_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let open_access_url = value
        .pointer("/best_oa_location/pdf_url")
        .and_then(|v| v.as_str())
        .or_else(|| value.pointer("/open_access/oa_url").and_then(|v| v.as_str()))
        .map(str::to_string);

    Some(ReferenceItem {
        source: "openalex".into(),
        external_id,
        title,
        authors,
        year: value.get("publication_year").and_then(|v| v.as_i64()),
        venue,
        abstract_text: abstract_from_inverted(value.get("abstract_inverted_index")),
        doi,
        url: value
            .get("doi")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .or_else(|| Some(id.to_string())),
        cited_by: value.get("cited_by_count").and_then(|v| v.as_i64()),
        open_access_url,
    })
}

// ─── Crossref ──────────────────────────────────

async fn crossref(
    client: &Client,
    query: &str,
    page: u32,
    page_size: u32,
) -> Result<SearchOutcome, AppError> {
    let offset = (page.saturating_sub(1)) as u64 * page_size as u64;
    let url = format!(
        "https://api.crossref.org/works?query={}&rows={}&offset={}&select=DOI,title,author,issued,container-title,abstract,URL,is-referenced-by-count",
        encode(query),
        page_size,
        offset
    );
    let body = get_json(client, &url, "Crossref").await?;
    let total = as_u32(body.pointer("/message/total-results"));
    let items = body
        .pointer("/message/items")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(crossref_item).collect())
        .unwrap_or_default();
    Ok(SearchOutcome { items, total })
}

fn crossref_item(value: &Value) -> Option<ReferenceItem> {
    let title = value
        .get("title")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.first())
        .and_then(|v| v.as_str())?
        .trim()
        .to_string();
    if title.is_empty() {
        return None;
    }
    let doi = value
        .get("DOI")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let authors = value
        .get("author")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|a| {
                    let given = a.get("given").and_then(|v| v.as_str()).unwrap_or("");
                    let family = a.get("family").and_then(|v| v.as_str()).unwrap_or("");
                    let name = format!("{given} {family}").trim().to_string();
                    if name.is_empty() {
                        a.get("name").and_then(|v| v.as_str()).map(str::to_string)
                    } else {
                        Some(name)
                    }
                })
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    let year = value
        .pointer("/issued/date-parts/0/0")
        .and_then(|v| v.as_i64());
    let venue = value
        .get("container-title")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.first())
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let abstract_text = value
        .get("abstract")
        .and_then(|v| v.as_str())
        .map(strip_tags)
        .unwrap_or_default();

    Some(ReferenceItem {
        source: "crossref".into(),
        external_id: doi.clone().unwrap_or_else(|| title.clone()),
        title,
        authors,
        year,
        venue,
        abstract_text,
        doi,
        url: value.get("URL").and_then(|v| v.as_str()).map(str::to_string),
        cited_by: value
            .get("is-referenced-by-count")
            .and_then(|v| v.as_i64()),
        open_access_url: None,
    })
}

// ─── arXiv ─────────────────────────────────────

#[derive(Default)]
struct ArxivEntry {
    title: String,
    summary: String,
    published: String,
    authors: Vec<String>,
    id: String,
    url: Option<String>,
    doi: Option<String>,
}

impl ArxivEntry {
    fn into_item(self) -> Option<ReferenceItem> {
        let title = self.title.trim().to_string();
        if title.is_empty() {
            return None;
        }
        let external_id = self
            .id
            .trim()
            .rsplit('/')
            .next()
            .unwrap_or("")
            .to_string();
        let year = self
            .published
            .get(..4)
            .and_then(|y| y.parse::<i64>().ok());
        Some(ReferenceItem {
            source: "arxiv".into(),
            external_id,
            title,
            authors: self.authors.join(", "),
            year,
            venue: "arXiv".into(),
            abstract_text: self.summary.split_whitespace().collect::<Vec<_>>().join(" "),
            doi: self.doi,
            url: self.url.or_else(|| Some(self.id)),
            cited_by: None,
            open_access_url: None,
        })
    }
}

async fn arxiv(
    client: &Client,
    query: &str,
    page: u32,
    page_size: u32,
) -> Result<SearchOutcome, AppError> {
    let start = (page.saturating_sub(1)) as u64 * page_size as u64;
    let url = format!(
        "https://export.arxiv.org/api/query?search_query=all:{}&start={}&max_results={}",
        encode(query),
        start,
        page_size
    );
    let xml = get_text(client, &url, "arXiv").await?;
    parse_arxiv(&xml)
}

fn parse_arxiv(xml: &str) -> Result<SearchOutcome, AppError> {
    use quick_xml::events::Event;

    let mut reader = quick_xml::Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut items = Vec::new();
    let mut total: Option<u32> = None;
    let mut in_entry = false;
    let mut current: Option<&'static str> = None;
    let mut buf = String::new();
    let mut entry = ArxivEntry::default();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = e.local_name();
                match name.as_ref() {
                    b"entry" => {
                        in_entry = true;
                        entry = ArxivEntry::default();
                    }
                    b"title" if in_entry => {
                        current = Some("title");
                        buf.clear();
                    }
                    b"summary" if in_entry => {
                        current = Some("summary");
                        buf.clear();
                    }
                    b"published" if in_entry => {
                        current = Some("published");
                        buf.clear();
                    }
                    b"name" if in_entry => {
                        current = Some("author");
                        buf.clear();
                    }
                    b"doi" if in_entry => {
                        current = Some("doi");
                        buf.clear();
                    }
                    b"id" if in_entry => {
                        current = Some("id");
                        buf.clear();
                    }
                    b"totalResults" if !in_entry => {
                        current = Some("total");
                        buf.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                if in_entry && e.local_name().as_ref() == b"link" {
                    if let Some(href) = attr_value(&e, b"href") {
                        let rel = attr_value(&e, b"rel").unwrap_or_default();
                        if rel == "alternate" || entry.url.is_none() {
                            entry.url = Some(href);
                        }
                    }
                }
            }
            Ok(Event::Text(e)) => {
                if current.is_some() {
                    if let Ok(text) = e.unescape() {
                        buf.push_str(text.as_ref());
                    }
                }
            }
            Ok(Event::End(e)) => {
                if e.local_name().as_ref() == b"entry" && in_entry {
                    in_entry = false;
                    if let Some(item) = std::mem::take(&mut entry).into_item() {
                        items.push(item);
                    }
                }
                if let Some(field) = current.take() {
                    match field {
                        "title" => entry.title = buf.trim().to_string(),
                        "summary" => entry.summary = buf.trim().to_string(),
                        "published" => entry.published = buf.trim().to_string(),
                        "author" => {
                            let name = buf.trim();
                            if !name.is_empty() {
                                entry.authors.push(name.to_string());
                            }
                        }
                        "doi" => entry.doi = Some(buf.trim().to_string()),
                        "id" => entry.id = buf.trim().to_string(),
                        "total" => total = buf.trim().parse::<u32>().ok(),
                        _ => {}
                    }
                    buf.clear();
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => {
                return Err(AppError::Custom(format!("解析 arXiv 响应失败: {e}")));
            }
        }
    }

    Ok(SearchOutcome { items, total })
}

fn attr_value(e: &quick_xml::events::BytesStart<'_>, key: &[u8]) -> Option<String> {
    for attr in e.attributes().flatten() {
        if attr.key.local_name().as_ref() == key {
            let raw = String::from_utf8_lossy(&attr.value);
            return Some(raw.replace("&amp;", "&"));
        }
    }
    None
}

// ─── Semantic Scholar ──────────────────────────

async fn semantic_scholar(
    client: &Client,
    query: &str,
    page: u32,
    page_size: u32,
) -> Result<SearchOutcome, AppError> {
    let offset = (page.saturating_sub(1)) as u64 * page_size as u64;
    let url = format!(
        "https://api.semanticscholar.org/graph/v1/paper/search?query={}&limit={}&offset={}&fields=title,authors,year,venue,abstract,externalIds,url,citationCount,openAccessPdf",
        encode(query),
        page_size,
        offset
    );
    let body = get_json(client, &url, "Semantic Scholar").await?;
    let total = as_u32(body.get("total"));
    let items = body
        .get("data")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(semantic_scholar_item).collect())
        .unwrap_or_default();
    Ok(SearchOutcome { items, total })
}

fn semantic_scholar_item(value: &Value) -> Option<ReferenceItem> {
    let title = value
        .get("title")
        .and_then(|v| v.as_str())?
        .trim()
        .to_string();
    if title.is_empty() {
        return None;
    }
    let doi = value
        .pointer("/externalIds/DOI")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let external_id = value
        .get("paperId")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or_else(|| doi.clone())
        .unwrap_or_else(|| title.clone());
    let authors = value
        .get("authors")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|a| a.get("name").and_then(|v| v.as_str()))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();

    Some(ReferenceItem {
        source: "semantic_scholar".into(),
        external_id,
        title,
        authors,
        year: value.get("year").and_then(|v| v.as_i64()),
        venue: value
            .get("venue")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        abstract_text: value
            .get("abstract")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        doi,
        url: value.get("url").and_then(|v| v.as_str()).map(str::to_string),
        cited_by: value.get("citationCount").and_then(|v| v.as_i64()),
        open_access_url: value
            .pointer("/openAccessPdf/url")
            .and_then(|v| v.as_str())
            .map(str::to_string),
    })
}
