use tauri::State;

use crate::services::epub::{EpubImportResult, EpubService};
use crate::state::AppState;

/// 批量导入 EPUB 为文档
///
/// - 按 OPF spine 顺序合并各章节，标题/段落/表格保留结构；
/// - MathML 公式转换为 LaTeX（编辑器 KaTeX 渲染）；
/// - 引用的图片抽取到 assets 并改写为 kb-asset URL；
/// - 单个失败不影响其他，错误信息回填 `error` 字段。
#[tauri::command]
pub fn import_epubs(
    state: State<'_, AppState>,
    paths: Vec<String>,
    folder_id: Option<i64>,
) -> Result<Vec<EpubImportResult>, String> {
    // 与原 PDF 导入共享同一个「保留源文件」设置
    let copy_source = state
        .db
        .get_config("import_copy_source_file")
        .map_err(|e| e.to_string())?
        .map(|v| matches!(v.trim(), "1" | "true"))
        .unwrap_or(false);

    Ok(EpubService::import_many(
        &state.data_dir,
        &state.db,
        &paths,
        folder_id,
        copy_source,
    ))
}
