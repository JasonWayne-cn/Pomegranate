//! 独立保存的 Archify 框图业务逻辑。
//!
//! 提供两类持久化：
//! - 草稿（status='draft'）：AI 生成后自动落草，每篇文档最多 1 条，避免返回文档丢失
//! - 保存（status='saved'）：用户确认保存的框图，存 `ir_json` 不写原文档正文

use serde_json::Value;

use crate::database::Database;
use crate::error::AppError;
use crate::models::ArchifyDiagram;

/// 单张框图 IR 的大小上限（防止误传超大 JSON 撑爆数据库）
const MAX_IR_JSON_BYTES: usize = 2 * 1024 * 1024;
const MAX_TITLE_CHARS: usize = 120;

fn normalize_title(title: &str) -> String {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return "未命名框图".to_string();
    }
    trimmed.chars().take(MAX_TITLE_CHARS).collect()
}

fn normalize_diagram_type(diagram_type: &str) -> String {
    let trimmed = diagram_type.trim();
    if trimmed.is_empty() {
        "architecture".to_string()
    } else {
        trimmed.to_string()
    }
}

fn validate_ir_json(ir_json: &str) -> Result<(), AppError> {
    if ir_json.len() > MAX_IR_JSON_BYTES {
        return Err(AppError::InvalidInput(format!(
            "框图 JSON 过大（{} bytes，上限 {}）",
            ir_json.len(),
            MAX_IR_JSON_BYTES
        )));
    }
    if ir_json.trim().is_empty() {
        return Err(AppError::InvalidInput("框图 JSON 不能为空".into()));
    }
    let value: Value = serde_json::from_str(ir_json)
        .map_err(|e| AppError::InvalidInput(format!("框图 JSON 解析失败: {e}")))?;
    let obj = value
        .as_object()
        .ok_or_else(|| AppError::InvalidInput("框图 JSON 必须是一个对象".into()))?;
    let components = obj
        .get("components")
        .and_then(|v| v.as_array())
        .ok_or_else(|| AppError::InvalidInput("框图至少需要一个组件（components）".into()))?;
    if components.is_empty() {
        return Err(AppError::InvalidInput("框图至少需要一个组件（components）".into()));
    }
    Ok(())
}

fn ensure_note_exists(db: &Database, note_id: i64) -> Result<(), AppError> {
    let note = db
        .get_note(note_id)?
        .ok_or_else(|| AppError::NotFound(format!("文档 {note_id} 不存在")))?;
    if note.is_encrypted {
        return Err(AppError::InvalidInput(
            "加密文档暂不支持保存框图（框图内容可能包含明文）".into(),
        ));
    }
    Ok(())
}

/// 列出某篇文档保存的框图（含草稿）
pub fn list(db: &Database, note_id: i64) -> Result<Vec<ArchifyDiagram>, AppError> {
    db.list_archify_diagrams(note_id)
}

/// 读取某篇文档当前未确认的生成草稿
pub fn get_draft(db: &Database, note_id: i64) -> Result<Option<ArchifyDiagram>, AppError> {
    db.get_archify_diagram_draft(note_id)
}

/// 保存 / 覆盖 AI 生成草稿（每篇文档只保留一份）
pub fn save_draft(
    db: &Database,
    note_id: i64,
    title: &str,
    diagram_type: &str,
    ir_json: &str,
) -> Result<ArchifyDiagram, AppError> {
    ensure_note_exists(db, note_id)?;
    validate_ir_json(ir_json)?;
    db.save_archify_diagram_draft(
        note_id,
        &normalize_title(title),
        &normalize_diagram_type(diagram_type),
        ir_json,
    )
}

/// 直接保存一张框图（status='saved'）
pub fn save(
    db: &Database,
    note_id: i64,
    title: &str,
    diagram_type: &str,
    ir_json: &str,
) -> Result<ArchifyDiagram, AppError> {
    ensure_note_exists(db, note_id)?;
    validate_ir_json(ir_json)?;
    db.insert_archify_diagram(
        note_id,
        &normalize_title(title),
        &normalize_diagram_type(diagram_type),
        ir_json,
        "saved",
    )
}

/// 草稿转正为已保存框图
pub fn promote(db: &Database, id: i64) -> Result<ArchifyDiagram, AppError> {
    db.promote_archify_diagram(id)?
        .ok_or_else(|| AppError::NotFound(format!("框图 {id} 不存在")))
}

pub fn rename(db: &Database, id: i64, title: &str) -> Result<ArchifyDiagram, AppError> {
    db.rename_archify_diagram(id, &normalize_title(title))?
        .ok_or_else(|| AppError::NotFound(format!("框图 {id} 不存在")))
}

pub fn delete(db: &Database, id: i64) -> Result<bool, AppError> {
    db.delete_archify_diagram(id)
}
