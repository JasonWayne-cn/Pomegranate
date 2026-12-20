//! 文档列表 Archify 适用性分析的 IPC 入口。

use tauri::{AppHandle, State};

use crate::models::{ArchifyAnalysisStatus, ArchifyGeneratedDiagram};
use crate::services::archify_analysis;
use crate::state::AppState;

/// 单次分析请求的文档数上限（与 DAO 的 id 分块一致）
const MAX_ANALYZE_BATCH: usize = 500;

/// 批量分析文档的 Archify 适用性并持久化。
#[tauri::command]
pub fn analyze_notes_archify(
    app: AppHandle,
    state: State<'_, AppState>,
    note_ids: Vec<i64>,
) -> Result<Vec<ArchifyAnalysisStatus>, String> {
    if note_ids.is_empty() {
        return Ok(Vec::new());
    }
    if note_ids.len() > MAX_ANALYZE_BATCH {
        return Err(format!(
            "一次最多分析 {} 篇文档（本次 {} 篇）",
            MAX_ANALYZE_BATCH,
            note_ids.len()
        ));
    }
    archify_analysis::analyze_notes(state.db.as_ref(), &note_ids, Some(&app))
        .map_err(|e| e.to_string())
}

/// 批量查询一组文档已持久化的 Archify 分析状态（文档列表徽标用）。
#[tauri::command]
pub fn get_archify_analysis_statuses(
    state: State<'_, AppState>,
    note_ids: Vec<i64>,
) -> Result<Vec<ArchifyAnalysisStatus>, String> {
    if note_ids.is_empty() {
        return Ok(Vec::new());
    }
    archify_analysis::get_statuses(state.db.as_ref(), &note_ids).map_err(|e| e.to_string())
}

/// 调用默认 AI 模型为文档生成 Archify 框图（返回候选 JSON，不直接改写文档）。
#[tauri::command]
pub async fn generate_archify_diagram(
    state: State<'_, AppState>,
    note_id: i64,
    diagram_type: Option<String>,
) -> Result<ArchifyGeneratedDiagram, String> {
    archify_analysis::generate_diagram(state.db.as_ref(), note_id, diagram_type)
        .await
        .map_err(|e| e.to_string())
}
