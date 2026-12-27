//! 二进制文档转换服务（SAG 双轨索引内核）
//!
//! 抽取产物（Markdown/纯文本）落盘到 `<app_data_dir>/.converted/`，SQLite 的
//! `conversions` 表只存「原文件 → 产物」路径映射；正文不镜像进 SQLite。
//!
//! - md / txt：直接读源文件（自动编码嗅探），不产生转换产物。
//! - PDF / Word / PPT / Excel / EPUB：复用既有抽取器，产物写 `.converted/<stem>-<key>.md`；
//!   同一 `(source, source_hash)` 命中有效缓存时直接读产物，避免重复抽取。

use std::path::{Path, PathBuf};

use crate::database::Database;
use crate::error::AppError;
use crate::models::ConversionRecord;
use crate::services::hash::{sha256_file_hex, sha256_hex};
use crate::services::import::{read_file_mtime, read_text_auto_encoding};

/// 转换产物目录（位于 app 数据目录下）
pub const CONVERTED_DIR: &str = ".converted";

pub struct DocConversionService;

/// 把 `source_type` 归一化为小写扩展名；为空时从路径扩展名推断。
pub fn normalized_source_type(source_type: &str, path: &Path) -> String {
    let t = source_type
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();
    if !t.is_empty() {
        return t;
    }
    path.extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default()
}

impl DocConversionService {
    pub fn is_text_type(t: &str) -> bool {
        matches!(t, "md" | "markdown" | "txt" | "text")
    }

    pub fn is_binary_type(t: &str) -> bool {
        matches!(
            t,
            "pdf"
                | "docx"
                | "docm"
                | "doc"
                | "pptx"
                | "pptm"
                | "xlsx"
                | "xls"
                | "xlsm"
                | "xlsb"
                | "ods"
                | "csv"
                | "tsv"
                | "epub"
        )
    }

    pub fn converted_dir(app_data_dir: &Path) -> PathBuf {
        app_data_dir.join(CONVERTED_DIR)
    }

    /// 取得用于切块/检索的文档文本。
    ///
    /// - 文本类：读源文件
    /// - 二进制：命中 `conversions` 有效缓存读产物；否则抽取 → 落盘 → 登记
    pub fn load_text(
        db: &Database,
        app_data_dir: &Path,
        source_path: &Path,
        source_type: &str,
        source_hash: &str,
    ) -> Result<String, AppError> {
        let st = normalized_source_type(source_type, source_path);
        if Self::is_text_type(&st) {
            return read_text_auto_encoding(source_path);
        }
        if !Self::is_binary_type(&st) {
            return Err(AppError::Custom(format!(
                "不支持的文档类型: {} ({})",
                st,
                source_path.display()
            )));
        }

        let source_key = source_path.to_string_lossy().to_string();
        if let Some(rec) = db.get_valid_conversion(&source_key, source_hash)? {
            let out = PathBuf::from(&rec.output);
            if out.is_file() {
                if let Ok(text) = std::fs::read_to_string(&out) {
                    return Ok(text);
                }
            }
        }

        let text = Self::extract_text(source_path, &st)?;

        let dir = Self::ensure_dir(app_data_dir)?;
        let output = dir.join(Self::output_file_name(source_path, &source_key));
        write_atomic(&output, &text)?;

        let output_hash = sha256_hex(&text);
        let mtime = read_file_mtime(&output).unwrap_or(0);
        let size = std::fs::metadata(&output).map(|m| m.len() as i64).unwrap_or(0);

        db.invalidate_conversions_for_source(&source_key)?;
        db.upsert_conversion(&ConversionRecord {
            source: source_key,
            source_hash: source_hash.to_string(),
            output: output.to_string_lossy().to_string(),
            output_hash,
            valid: true,
            mtime,
            size,
        })?;

        Ok(text)
    }

    fn ensure_dir(app_data_dir: &Path) -> Result<PathBuf, AppError> {
        let dir = Self::converted_dir(app_data_dir);
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    fn output_file_name(source_path: &Path, source_key: &str) -> String {
        let stem_raw = source_path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("doc");
        let stem = sanitize_stem(stem_raw);
        let full = sha256_hex(source_key);
        let short = &full[..12.min(full.len())];
        format!("{}-{}.md", stem, short)
    }

    /// 按类型抽取文本（不读写缓存/产物）。
    fn extract_text(path: &Path, source_type: &str) -> Result<String, AppError> {
        match source_type {
            "pdf" => Self::extract_pdf(path),
            "docx" | "docm" | "doc" => {
                let text = crate::services::doc_extract::DocExtractService::extract_word_text(path)?;
                if text.trim().is_empty() {
                    return Err(AppError::Custom("Word 文件没有可抽取的文本".into()));
                }
                Ok(text)
            }
            "pptx" | "pptm" => {
                let text =
                    crate::services::doc_extract::DocExtractService::extract_presentation_text(path)?;
                if text.trim().is_empty() {
                    return Err(AppError::Custom("PowerPoint 文件没有可抽取的文本".into()));
                }
                Ok(text)
            }
            "xlsx" | "xls" | "xlsm" | "xlsb" | "ods" | "csv" | "tsv" => {
                #[cfg(desktop)]
                {
                    let (markdown, _truncated) =
                        crate::services::excel_import::ExcelImportService::extract_markdown(
                            &path.to_string_lossy(),
                        )?;
                    Ok(markdown)
                }
                #[cfg(not(desktop))]
                {
                    let _ = path;
                    Err(AppError::Custom("移动端暂不支持表格文档转换".into()))
                }
            }
            "epub" => {
                let html = crate::services::epub::EpubService::extract_index_html(path)?;
                Ok(crate::services::markdown::html_to_markdown(&html))
            }
            other => Err(AppError::Custom(format!("不支持的文档类型: {}", other))),
        }
    }

    fn extract_pdf(path: &Path) -> Result<String, AppError> {
        #[cfg(desktop)]
        {
            if let Ok(layout) = crate::services::pdf_layout::PdfLayoutService::extract(path, 0) {
                let text = layout.plain_text();
                if text.chars().count() >= 20 {
                    return Ok(page_marked_text(&layout));
                }
            }
        }
        crate::services::pdf::PdfService::extract_text_only(path)
    }
}

/// 把 PDF 版面文本按页拼成带 `## 第 N 页` 标题的 Markdown，便于按页切块与定位。
#[cfg(desktop)]
fn page_marked_text(layout: &crate::services::pdf_layout::PdfLayout) -> String {
    let mut out = String::new();
    let mut current_page: Option<u32> = None;
    for block in &layout.blocks {
        let Some(text) = block
            .text
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        else {
            continue;
        };
        if current_page != Some(block.page) {
            current_page = Some(block.page);
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(&format!("## 第 {} 页\n\n", block.page + 1));
        }
        out.push_str(text);
        out.push('\n');
    }
    if out.trim().is_empty() {
        layout.plain_text()
    } else {
        out
    }
}

fn sanitize_stem(stem: &str) -> String {
    let cleaned: String = stem
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').to_string();
    if cleaned.is_empty() {
        "doc".to_string()
    } else {
        cleaned
    }
}

fn write_atomic(path: &Path, content: &str) -> Result<(), AppError> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, content)?;
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

// 供未来产物校验复用
#[allow(dead_code)]
fn file_hash(path: &Path) -> std::io::Result<String> {
    sha256_file_hex(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "pomegranate-doc-conversion-{}-{}-{}",
            tag,
            std::process::id(),
            n
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn text_source_reads_directly() {
        let db = Database::init(":memory:").unwrap();
        let dir = temp_dir("text");
        let md = dir.join("a.md");
        std::fs::write(&md, "# 标题\n正文").unwrap();

        let text = DocConversionService::load_text(&db, &dir, &md, "md", "h").unwrap();
        assert_eq!(text, "# 标题\n正文");
        assert!(
            db.get_valid_conversion(&md.to_string_lossy(), "h")
                .unwrap()
                .is_none(),
            "文本类不产生转换产物"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn binary_uses_valid_conversion_cache() {
        let db = Database::init(":memory:").unwrap();
        let dir = temp_dir("cache");
        let converted_dir = DocConversionService::converted_dir(&dir);
        std::fs::create_dir_all(&converted_dir).unwrap();
        let out = converted_dir.join("x.md");
        std::fs::write(&out, "## 第 1 页\n缓存正文").unwrap();

        let source = dir.join("missing.pdf");
        let source_key = source.to_string_lossy().to_string();
        db.upsert_conversion(&ConversionRecord {
            source: source_key.clone(),
            source_hash: "h1".into(),
            output: out.to_string_lossy().to_string(),
            output_hash: "o1".into(),
            valid: true,
            mtime: 1,
            size: 2,
        })
        .unwrap();

        let text =
            DocConversionService::load_text(&db, &dir, &source, "pdf", "h1").unwrap();
        assert_eq!(text, "## 第 1 页\n缓存正文");

        // hash 变了且源文件不存在 → 缓存失效并尝试重新抽取 → 失败
        assert!(DocConversionService::load_text(&db, &dir, &source, "pdf", "h2").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsupported_type_returns_error() {
        let db = Database::init(":memory:").unwrap();
        let dir = temp_dir("unsupported");
        let f = dir.join("a.xyz");
        std::fs::write(&f, "x").unwrap();
        assert!(DocConversionService::load_text(&db, &dir, &f, "xyz", "h").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn source_type_normalization() {
        assert_eq!(normalized_source_type(".MD", Path::new("x")), "md");
        assert_eq!(normalized_source_type("", Path::new("a/b.PDF")), "pdf");
        assert_eq!(normalized_source_type("pdf", Path::new("a/b.md")), "pdf");
    }

    #[test]
    fn output_name_is_stable_and_sanitized() {
        let src = Path::new("/vault/a:b?.pdf");
        let key = "/vault/a:b?.pdf";
        let n1 = DocConversionService::output_file_name(src, key);
        let n2 = DocConversionService::output_file_name(src, key);
        assert_eq!(n1, n2);
        assert!(n1.ends_with(".md"));
        assert!(!n1.contains(':') && !n1.contains('?'));
    }
}
