//! SAG 双轨文档索引内核的数据模型。
//!
//! 磁盘文件是外部文档的唯一真相；SQLite 只存元数据、定位与可重建索引。

use serde::{Deserialize, Serialize};

/// 外部文档元数据（`documents` 表，1:1 关联 `notes.id`）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentRecord {
    pub note_id: i64,
    /// 所属根（外部挂载或内置托管根）；可空
    pub root_id: Option<i64>,
    /// 相对根的 POSIX 路径（身份）
    pub rel_path: String,
    /// 磁盘绝对路径（直接打开/读文件用）
    pub source_path: String,
    /// 来源类型：md / txt / pdf / docx / xlsx / pptx / epub / csv ...
    pub source_type: String,
    /// 磁盘原文 SHA-256
    pub source_hash: String,
    pub mtime: i64,
    pub size: i64,
    /// ok / missing
    pub status: String,
    /// pending / ok / failed / unsupported
    pub index_status: String,
    pub index_error: Option<String>,
    pub indexed_at: Option<String>,
}

/// chunk 定位信息（序列化后存入 `note_chunks.locator`）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChunkLocator {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_start: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_end: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub byte_start: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub byte_end: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sheet: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slide: Option<u32>,
}

/// 已落库的 chunk（只含定位，不含正文）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentChunk {
    pub id: i64,
    pub note_id: i64,
    pub chunk_index: i64,
    pub source_type: String,
    pub heading: String,
    pub locator: String,
    pub start_line: Option<i64>,
    pub end_line: Option<i64>,
    pub content_hash: String,
}

/// 待写入的 chunk（含正文，仅用于写 `chunk_fts`，不落 `note_chunks`）
#[derive(Debug, Clone)]
pub struct ChunkInput {
    pub chunk_index: i64,
    pub source_type: String,
    pub heading: String,
    pub locator: String,
    pub start_line: Option<i64>,
    pub end_line: Option<i64>,
    pub content_hash: String,
    pub body: String,
}

/// 二进制转换产物映射（`conversions` 表）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversionRecord {
    pub source: String,
    pub source_hash: String,
    pub output: String,
    pub output_hash: String,
    pub valid: bool,
    pub mtime: i64,
    pub size: i64,
}

/// 文件摘要（mtime / size / hash），用于增量判定
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SourceFingerprint {
    pub mtime: i64,
    pub size: i64,
}
