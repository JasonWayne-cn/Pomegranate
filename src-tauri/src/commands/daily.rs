use crate::models::{DailyEntry, Note};
use crate::services::daily::DailyService;
use crate::state::AppState;

/// 列出全部日记（轻量元数据，前端按年月分组）
#[tauri::command(async)]
pub fn list_all_dailies(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<DailyEntry>, String> {
    DailyService::list_all(&state.db).map_err(|e| e.to_string())
}

/// 查询每日笔记（不创建）
#[tauri::command(async)]
pub fn get_daily(state: tauri::State<'_, AppState>, date: String) -> Result<Option<Note>, String> {
    DailyService::get(&state.db, &date).map_err(|e| e.to_string())
}

/// 获取或创建每日笔记
#[tauri::command(async)]
pub fn get_or_create_daily(
    state: tauri::State<'_, AppState>,
    date: String,
) -> Result<Note, String> {
    DailyService::get_or_create(&state.db, &date).map_err(|e| e.to_string())
}

/// 获取某月有日记的日期列表
#[tauri::command(async)]
pub fn list_daily_dates(
    state: tauri::State<'_, AppState>,
    year: i32,
    month: i32,
) -> Result<Vec<String>, String> {
    DailyService::list_dates(&state.db, year, month).map_err(|e| e.to_string())
}

/// 找当前日期相邻的"真实存在"的日记日期，返回 (prev, next)。
/// 用于 ← / → 跳转：跳过没写的日子，直接到上一篇/下一篇真实日记。
#[tauri::command(async)]
pub fn get_daily_neighbors(
    state: tauri::State<'_, AppState>,
    date: String,
) -> Result<(Option<String>, Option<String>), String> {
    DailyService::get_neighbors(&state.db, &date).map_err(|e| e.to_string())
}

/// 快速记一笔：带 `[HH:MM]` 时间戳追加到今天的日记末尾。
/// `images` 可选：已用 save_note_image 存进今天日记的图片相对路径。
/// 返回当天日记的 id（前端可决定是否跳转）。
#[tauri::command(async)]
pub fn append_quick_capture(
    state: tauri::State<'_, AppState>,
    text: String,
    images: Option<Vec<String>>,
) -> Result<i64, String> {
    DailyService::append_quick_capture(&state.db, &text, images.as_deref().unwrap_or(&[]))
        .map_err(|e| e.to_string())
}

/// 扫描库里「文件夹名是日期」的普通文档，生成历史日记转换计划（只读）。
#[tauri::command(async)]
pub fn scan_daily_convert(
    state: tauri::State<'_, AppState>,
) -> Result<crate::services::daily_import::DailyConvertPlan, String> {
    crate::services::daily_import::DailyImportService::scan_library(&state.db)
        .map_err(|e| e.to_string())
}

/// 执行历史日记转换（会改数据：合并模式下被并入的文档进回收站，可捞回）。
#[tauri::command]
pub fn apply_daily_convert(
    state: tauri::State<'_, AppState>,
    plan: crate::services::daily_import::DailyConvertPlan,
    options: crate::services::daily_import::DailyConvertOptions,
) -> Result<crate::services::daily_import::DailyConvertResult, String> {
    crate::services::daily_import::DailyImportService::apply(&state.db, &plan, &options)
        .map_err(|e| e.to_string())
}
