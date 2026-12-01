//! 学术文献检索与题录导入 Commands（IPC 入口）。

use tauri::State;

use crate::models::research_search::{
    AddReferenceResult, CitationImportOutcome, ReferenceItem, ReferenceSearchPage,
    ReferenceSourceInfo,
};
use crate::services::research_search;
use crate::state::AppState;

/// 列出检索 / 跳转来源及能力。
#[tauri::command]
pub fn research_reference_sources() -> Result<Vec<ReferenceSourceInfo>, String> {
    Ok(research_search::sources())
}

/// 在开放学术 API 中检索（OpenAlex / Crossref / arXiv / Semantic Scholar）。
#[tauri::command]
pub async fn research_search_reference(
    state: State<'_, AppState>,
    source: String,
    query: String,
    page: Option<u32>,
    page_size: Option<u32>,
) -> Result<ReferenceSearchPage, String> {
    let db = state.db.clone();
    research_search::search(
        &db,
        &source,
        &query,
        page.unwrap_or(1),
        page_size.unwrap_or(20),
    )
    .await
    .map_err(|e| e.to_string())
}

/// 生成知网 / 百度学术检索深链（仅返回 URL，由前端用系统浏览器打开）。
#[tauri::command]
pub fn research_build_scholar_url(source: String, query: String) -> Result<String, String> {
    research_search::deep_link::build_url(&source, &query).map_err(|e| e.to_string())
}

/// 把一条检索结果加入课题文献库（按标题 + 年份去重）。
#[tauri::command]
pub fn research_add_literature_from_reference(
    state: State<'_, AppState>,
    project_id: i64,
    item: ReferenceItem,
) -> Result<AddReferenceResult, String> {
    research_search::add_reference(&state.db, project_id, &item).map_err(|e| e.to_string())
}

/// 解析粘贴的题录文本并导入课题文献库。
#[tauri::command]
pub fn research_import_citation_text(
    state: State<'_, AppState>,
    project_id: i64,
    text: String,
) -> Result<CitationImportOutcome, String> {
    research_search::import_text(&state.db, project_id, &text).map_err(|e| e.to_string())
}

/// 读取题录文件并导入课题文献库。
#[tauri::command]
pub fn research_import_citation_file(
    state: State<'_, AppState>,
    project_id: i64,
    path: String,
) -> Result<CitationImportOutcome, String> {
    research_search::import_file(&state.db, project_id, &path).map_err(|e| e.to_string())
}
