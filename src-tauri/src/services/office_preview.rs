//! Word / Excel / PDF 的只读预览（Spike 验证用）。
//!
//! - Excel：复用 `excel_parser`（calamine），返回每表头几行。
//! - PDF：复用 `pdf::with_pdfium` 渲染前 N 页为 PNG。
//! - Word：预览在 WebView 内由 GenOffice docx-engine 完成，这里不涉及。

use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::path::PathBuf;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use quick_xml::events::Event;
use quick_xml::Reader;
use serde::Serialize;

use crate::error::AppError;
use crate::services::excel_parser;
use crate::services::excel_parser::SheetMerge;
use crate::services::pdf::with_pdfium;

const MAX_XLSX_SHEETS: usize = 12;
const MAX_PDF_PAGES: u32 = 5;
const MAX_PDF_BYTES: u64 = 512 * 1024 * 1024;
/// 单页文本层字符数上限，避免极端页面把 IPC 载荷与 DOM 节点数撑爆。
const MAX_PDF_TEXT_CHARS: usize = 8000;
const PDF_RENDER_WIDTH: i32 = 1200;

fn is_false(b: &bool) -> bool {
    !*b
}

/// 单元格可视样式（只带非默认值，避免 payload 膨胀）。
#[derive(Debug, Clone, Default, Serialize)]
pub struct XlsxCellStyle {
    #[serde(skip_serializing_if = "is_false")]
    pub bold: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub italic: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub underline: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub strike: bool,
    /// 字体名称（宋体 / 等线 / Times New Roman…）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
    /// "#RRGGBB"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// 背景填充色 "#RRGGBB"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    /// left / center / right / justify
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<String>,
    /// top / middle / bottom
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valign: Option<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub wrap: bool,
    /// Excel 文本旋转：0=水平，255=竖排，1..90=逆时针角度
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotation: Option<u32>,
    /// 单元格缩进级数（Excel 的 alignment indent）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent: Option<u32>,
    /// 非细线边框（细线由表格自带网格近似）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub borders: Option<XlsxBorders>,
}

#[derive(Debug, Clone, Serialize)]
pub struct XlsxBorders {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<XlsxBorderSide>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right: Option<XlsxBorderSide>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top: Option<XlsxBorderSide>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottom: Option<XlsxBorderSide>,
}

impl XlsxBorders {
    fn is_empty(&self) -> bool {
        self.left.is_none() && self.right.is_none() && self.top.is_none() && self.bottom.is_none()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct XlsxBorderSide {
    /// thin / medium / dashed / double / dotted / thick…
    pub style: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

impl XlsxCellStyle {
    fn is_default(&self) -> bool {
        !self.bold
            && !self.italic
            && !self.underline
            && !self.strike
            && self.font_name.is_none()
            && self.font_size.is_none()
            && self.color.is_none()
            && self.fill.is_none()
            && self.align.is_none()
            && self.valign.is_none()
            && !self.wrap
            && self.rotation.is_none()
            && self.indent.is_none()
            && self.borders.is_none()
    }
}

#[derive(Debug, Serialize)]
pub struct XlsxSheetPreview {
    pub name: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub total_rows: usize,
    pub truncated_rows: usize,
    /// 合并单元格矩形（展示网格坐标），前端用 rowSpan/colSpan 渲染
    pub merges: Vec<SheetMerge>,
    /// 表头行在 Excel 里的真实行号（1-based；0 = 未知）
    pub start_row: u32,
    /// 第一列在 Excel 里的真实列号（1-based；0 = 未知）
    pub start_col: u32,
    /// 每个展示列对应的真实 Excel 列号（1-based，已剔除隐藏列）
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub col_indexes: Vec<u32>,
    /// 每个展示行（含表头）对应的真实 Excel 行号（1-based，已剔除隐藏行）
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub row_indexes: Vec<u32>,
    /// 每列像素宽度（与 headers 对齐）
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub col_widths: Vec<f64>,
    /// 每行像素高度（含表头行；0/null = 用默认）
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub row_heights: Vec<f64>,
    /// 样式池：去重后的样式列表，单元格只存索引（大表 payload 优化）
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub styles: Vec<XlsxCellStyle>,
    /// 样式索引网格（行 0 为表头行），与 headers/rows 对齐；None = 默认样式
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub style_indexes: Vec<Vec<Option<u32>>>,
}

pub fn xlsx_preview(path: &str) -> Result<Vec<XlsxSheetPreview>, AppError> {
    crate::services::zip_guard::check_zip_file(std::path::Path::new(path))?;
    // 优先用 umya-spreadsheet 读取：它能拿到单元格的「数字格式」（百分比 / 小数位 / 千分位 / 日期），
    // 预览才能像 Excel 一样显示 2.59% 而不是 0.0258872867534754。
    // xls / ods 等 umya 不支持的格式，回落到 calamine（无格式，但值正确）。
    match preview_with_umya(path) {
        Ok(sheets) if !sheets.is_empty() => return Ok(sheets),
        Ok(_) => {}
        Err(err) => {
            log::debug!("[office] umya 预览失败，回落 calamine：{err}");
        }
    }

    let summary = excel_parser::read_workbook_preview(path)?;
    Ok(summary
        .sheets
        .into_iter()
        .take(MAX_XLSX_SHEETS)
        .map(|sheet| XlsxSheetPreview {
            name: sheet.name,
            headers: sheet.headers,
            rows: sheet.rows,
            total_rows: sheet.total_rows,
            truncated_rows: sheet.truncated_rows,
            merges: sheet.merges,
            start_row: 0,
            start_col: 0,
            col_indexes: Vec::new(),
            row_indexes: Vec::new(),
            col_widths: Vec::new(),
            row_heights: Vec::new(),
            styles: Vec::new(),
            style_indexes: Vec::new(),
        })
        .collect())
}

/// 预览行数上限（与 calamine 预览口径一致）
const MAX_PREVIEW_ROWS: usize = 500;

fn preview_with_umya(path: &str) -> Result<Vec<XlsxSheetPreview>, AppError> {
    let book = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        umya_spreadsheet::reader::xlsx::read(std::path::Path::new(path))
    }))
    .map_err(|_| AppError::Custom("xlsx 解析器异常退出".into()))?
    .map_err(|e| AppError::Custom(format!("读取 xlsx 失败: {e}")))?;

    let theme = book.get_theme();
    // umya 未暴露 alignment.indent，这里补读 sheet XML 拿到缩进（失败不影响预览）
    let indents = read_sheet_indents(path);
    Ok(book
        .get_sheet_collection()
        .iter()
        .take(MAX_XLSX_SHEETS)
        .map(|sheet| {
            let sheet_indents = indents
                .as_ref()
                .and_then(|map| map.get(sheet.get_name()));
            preview_sheet_with_umya(sheet, theme, sheet_indents)
        })
        .collect())
}

/// 单个工作表 → 预览数据（值 + 合并矩形 + 样式，按展示网格裁到 500 行）。
fn preview_sheet_with_umya(
    sheet: &umya_spreadsheet::Worksheet,
    theme: &umya_spreadsheet::drawing::Theme,
    indents: Option<&HashMap<(u32, u32), u32>>,
) -> XlsxSheetPreview {
    let name = sheet.get_name().to_string();
    let cells = sheet.get_collection_to_hashmap();

    // 用「有非空显示值」的单元格确定实际使用范围，跳过纯样式撑大的空行/空列
    let mut min_c = u32::MAX;
    let mut max_c = 0u32;
    let mut min_r = u32::MAX;
    let mut max_r = 0u32;
    // ⚠️ umya 内部 map 的键是 (row, col)，不是文档里 get_cell((col,row)) 的顺序
    for (&(r, c), cell) in cells.iter() {
        if c == 0 || r == 0 {
            continue;
        }
        if cell_preview_text(cell).is_empty() {
            continue;
        }
        min_c = min_c.min(c);
        max_c = max_c.max(c);
        min_r = min_r.min(r);
        max_r = max_r.max(r);
    }

    if max_c == 0 || max_r == 0 {
        return XlsxSheetPreview {
            name,
            headers: Vec::new(),
            rows: Vec::new(),
            total_rows: 0,
            truncated_rows: 0,
            merges: Vec::new(),
            start_row: 0,
            start_col: 0,
            col_indexes: Vec::new(),
            row_indexes: Vec::new(),
            col_widths: Vec::new(),
            row_heights: Vec::new(),
            styles: Vec::new(),
            style_indexes: Vec::new(),
        };
    }

    let read_cell = |c: u32, r: u32| -> String {
        cells
            .get(&(r, c))
            .map(cell_preview_text)
            .unwrap_or_default()
    };

    // 剔除隐藏列 / 隐藏行：Excel 中隐藏的行列不占视觉空间
    let is_col_hidden = |c: u32| {
        sheet
            .get_column_dimension_by_number(&c)
            .map(|col| *col.get_hidden())
            .unwrap_or(false)
    };
    let visible_cols: Vec<u32> = (min_c..=max_c).filter(|c| !is_col_hidden(*c)).collect();
    if visible_cols.is_empty() {
        return XlsxSheetPreview {
            name,
            headers: Vec::new(),
            rows: Vec::new(),
            total_rows: 0,
            truncated_rows: 0,
            merges: Vec::new(),
            start_row: 0,
            start_col: 0,
            col_indexes: Vec::new(),
            row_indexes: Vec::new(),
            col_widths: Vec::new(),
            row_heights: Vec::new(),
            styles: Vec::new(),
            style_indexes: Vec::new(),
        };
    }
    let is_row_hidden = |r: u32| {
        sheet
            .get_row_dimension(&r)
            .map(|row| *row.get_hidden())
            .unwrap_or(false)
    };
    let data_rows_all: Vec<u32> = ((min_r + 1)..=max_r)
        .filter(|r| !is_row_hidden(*r))
        .collect();
    let total_data_rows = data_rows_all.len();
    let data_rows_kept: Vec<u32> = data_rows_all
        .iter()
        .copied()
        .take(MAX_PREVIEW_ROWS)
        .collect();
    let keep = data_rows_kept.len();

    // 展示网格：表头行（保留真实行号）+ 保留的数据行
    let mut row_indexes: Vec<u32> = std::iter::once(min_r)
        .chain(data_rows_kept.iter().copied())
        .collect();
    let col_indexes = visible_cols.clone();

    let mut headers: Vec<String> = visible_cols.iter().map(|&c| read_cell(c, min_r)).collect();
    let mut rows: Vec<Vec<String>> = data_rows_kept
        .iter()
        .map(|&r| visible_cols.iter().map(|&c| read_cell(c, r)).collect())
        .collect();

    // 样式网格（行 0 = 表头行）与列宽 / 行高：尽量还原 Office 的视觉排版
    // 样式池化：相同样式只存一份，单元格保存索引（大表可显著减小 IPC payload）
    let mut style_pool: Vec<XlsxCellStyle> = Vec::new();
    let mut style_lookup: std::collections::HashMap<String, u32> =
        std::collections::HashMap::new();
    let mut style_indexes: Vec<Vec<Option<u32>>> = Vec::with_capacity(row_indexes.len());
    for &r in &row_indexes {
        let mut row: Vec<Option<u32>> = Vec::with_capacity(visible_cols.len());
        for &c in &visible_cols {
            let cell_indent = indents
                .and_then(|map| map.get(&(r, c)).copied())
                .unwrap_or(0);
            let idx = match cells
                .get(&(r, c))
                .and_then(|cell| cell_style(cell, theme, cell_indent))
            {
                Some(st) => {
                    let key = serde_json::to_string(&st).unwrap_or_default();
                    let idx = match style_lookup.get(&key) {
                        Some(&i) => i,
                        None => {
                            let i = style_pool.len() as u32;
                            style_pool.push(st);
                            style_lookup.insert(key, i);
                            i
                        }
                    };
                    Some(idx)
                }
                None => None,
            };
            row.push(idx);
        }
        style_indexes.push(row);
    }
    let mut row_heights: Vec<f64> = row_indexes
        .iter()
        .map(|&r| {
            sheet
                .get_row_dimension(&r)
                .map(|row| (*row.get_height() * 96.0 / 72.0).clamp(18.0, 400.0))
                .unwrap_or(0.0)
        })
        .collect();
    // Excel 列宽单位 → 像素（近似：1 字符 ≈ 7px + 5px 内边距）
    let col_widths: Vec<f64> = visible_cols
        .iter()
        .map(|&c| {
            sheet
                .get_column_dimension_by_number(&c)
                .map(|col| (*col.get_width() * 7.0 + 5.0).clamp(40.0, 800.0))
                .unwrap_or(110.0)
        })
        .collect();

    // 合并矩形：绝对坐标 → 展示网格（跳过隐藏行列，跨度按可见格数收缩）
    let col_pos: std::collections::HashMap<u32, usize> = visible_cols
        .iter()
        .enumerate()
        .map(|(i, &c)| (c, i))
        .collect();
    let row_pos: std::collections::HashMap<u32, usize> = row_indexes
        .iter()
        .enumerate()
        .map(|(i, &r)| (r, i))
        .collect();
    let mut merges: Vec<SheetMerge> = Vec::new();
    for range in sheet.get_merge_cells() {
        let sc = range
            .get_coordinate_start_col()
            .map(|v| *v.get_num())
            .unwrap_or(0);
        let sr = range
            .get_coordinate_start_row()
            .map(|v| *v.get_num())
            .unwrap_or(0);
        let ec = range
            .get_coordinate_end_col()
            .map(|v| *v.get_num())
            .unwrap_or(0);
        let er = range
            .get_coordinate_end_row()
            .map(|v| *v.get_num())
            .unwrap_or(0);
        if sc == 0 || sr == 0 || ec < sc || er < sr {
            continue;
        }
        let (Some(&col), Some(&row)) = (col_pos.get(&sc), row_pos.get(&sr)) else {
            continue;
        };
        let col_span = (sc..=ec)
            .filter(|c| col_pos.contains_key(c))
            .count()
            .min(col_indexes.len() - col);
        let row_span = (sr..=er)
            .filter(|r| row_pos.contains_key(r))
            .count()
            .min(row_indexes.len() - row);
        if row_span <= 1 && col_span <= 1 {
            continue;
        }
        merges.push(SheetMerge {
            row,
            col,
            row_span,
            col_span,
        });
    }

    // 表头行若全部为空，说明首个非空行其实是数据（与 calamine 的行为对齐）
    let mut start_row = min_r;
    let start_col = visible_cols[0];
    if headers.iter().all(|h| h.is_empty()) && !rows.is_empty() {
        headers = rows.remove(0);
        row_indexes.remove(0);
        start_row = row_indexes[0];
        // 删掉空表头行后：样式索引/行高同样上移一行
        if !style_indexes.is_empty() {
            style_indexes.remove(0);
        }
        if !row_heights.is_empty() {
            row_heights.remove(0);
        }
        // 落在该行上的合并直接丢弃，其余上移 1 行
        merges.retain(|m| m.row > 0);
        for m in &mut merges {
            m.row -= 1;
        }
        merges.retain(|m| m.row < rows.len() + 1);
    }

    XlsxSheetPreview {
        name,
        headers,
        rows,
        total_rows: total_data_rows,
        truncated_rows: total_data_rows.saturating_sub(keep),
        merges,
        start_row,
        start_col,
        col_indexes,
        row_indexes,
        col_widths,
        row_heights,
        styles: style_pool,
        style_indexes,
    }
}

/// 提取单元格可视样式；全默认时返回 None（前端按主题默认渲染）。
fn cell_style(
    cell: &umya_spreadsheet::Cell,
    theme: &umya_spreadsheet::drawing::Theme,
    indent: u32,
) -> Option<XlsxCellStyle> {
    use umya_spreadsheet::{
        HorizontalAlignmentValues, PatternValues, UnderlineValues, VerticalAlignmentValues,
    };

    let style = cell.get_style();
    let mut out = XlsxCellStyle::default();

    if let Some(font) = style.get_font() {
        out.bold = *font.get_bold();
        out.italic = *font.get_italic();
        out.strike = *font.get_font_strike().get_val();
        // ⚠️ get_underline() 的默认枚举值是 Single（无 <u> 标签时也返回 "single"），
        // 必须用 get_val() 判断"是否真的设置过"，否则整表都会被画上下划线。
        out.underline = !matches!(
            font.get_font_underline().get_val(),
            UnderlineValues::None
        );
        let name = font.get_name();
        if !name.is_empty() {
            out.font_name = Some(name.to_string());
        }
        let size = *font.get_size();
        if size > 0.0 && (size - 11.0).abs() > 0.01 {
            out.font_size = Some(size);
        }
        if let Some(hex) = resolve_color(font.get_color(), theme) {
            // 默认黑字交给主题（暗色主题下不能强行黑）
            if hex != "#000000" {
                out.color = Some(hex);
            }
        }
    }

    if let Some(fill) = style.get_fill() {
        if let Some(pf) = fill.get_pattern_fill() {
            if !matches!(pf.get_pattern_type(), PatternValues::None) {
                if let Some(fg) = pf.get_foreground_color() {
                    if let Some(hex) = resolve_color(fg, theme) {
                        // 纯白填充视作"无底色"，避免破坏暗色主题
                        if hex != "#FFFFFF" {
                            out.fill = Some(hex);
                        }
                    }
                }
            }
        }
    }

    if let Some(alignment) = style.get_alignment() {
        out.align = match alignment.get_horizontal() {
            HorizontalAlignmentValues::Left => Some("left".into()),
            HorizontalAlignmentValues::Center
            | HorizontalAlignmentValues::CenterContinuous => Some("center".into()),
            HorizontalAlignmentValues::Right => Some("right".into()),
            HorizontalAlignmentValues::Justify
            | HorizontalAlignmentValues::Distributed => Some("justify".into()),
            _ => None,
        };
        out.valign = match alignment.get_vertical() {
            VerticalAlignmentValues::Top => Some("top".into()),
            VerticalAlignmentValues::Center => Some("middle".into()),
            VerticalAlignmentValues::Bottom => Some("bottom".into()),
            VerticalAlignmentValues::Justify | VerticalAlignmentValues::Distributed => {
                Some("middle".into())
            }
            _ => None,
        };
        out.wrap = *alignment.get_wrap_text();
        let rotation = *alignment.get_text_rotation();
        if rotation != 0 {
            out.rotation = Some(rotation);
        }
    }
    if indent > 0 {
        out.indent = Some(indent);
    }

    // 非细线边框（细线交给表格自带网格，既省 payload 视觉也一致）
    if let Some(borders) = style.get_borders() {
        let side = |border: &umya_spreadsheet::Border| -> Option<XlsxBorderSide> {
            let name = border_style_name(border.get_style())?;
            let color = resolve_color(border.get_color(), theme);
            Some(XlsxBorderSide {
                style: name.to_string(),
                color,
            })
        };
        let b = XlsxBorders {
            left: side(borders.get_left()),
            right: side(borders.get_right()),
            top: side(borders.get_top()),
            bottom: side(borders.get_bottom()),
        };
        if !b.is_empty() {
            out.borders = Some(b);
        }
    }

    if out.is_default() {
        None
    } else {
        Some(out)
    }
}

/// 边框线型 → CSS 可映射的名称；细线 / 无线返回 None（由表格网格承担）。
fn border_style_name(style: &umya_spreadsheet::BorderStyleValues) -> Option<&'static str> {
    use umya_spreadsheet::BorderStyleValues as B;
    match style {
        B::None | B::Thin | B::Hair => None,
        B::Medium => Some("medium"),
        B::Thick => Some("thick"),
        B::Double => Some("double"),
        B::Dashed => Some("dashed"),
        B::Dotted => Some("dotted"),
        B::DashDot => Some("dashDot"),
        B::DashDotDot => Some("dashDotDot"),
        B::MediumDashed => Some("mediumDashed"),
        B::MediumDashDot => Some("mediumDashDot"),
        B::MediumDashDotDot => Some("mediumDashDotDot"),
        B::SlantDashDot => Some("dashed"),
    }
}

/// 解析颜色：优先 RGB，其次主题色。
///
/// ⚠️ 不能用 umya 的 `get_argb_with_theme`：Excel 的主题索引顺序是
/// `0=lt1, 1=dk1, 2=lt2, 3=dk2, 4..=accent1..`，而 clrScheme 的存储顺序是
/// `dk1, lt1, dk2, lt2, ...`。umya 直接按索引取，会把 `theme=1`（正文黑字）
/// 解析成白色 —— 整张表变成白字白底。这里手动交换 0/1、2/3 再取色。
fn resolve_color(
    color: &umya_spreadsheet::Color,
    theme: &umya_spreadsheet::drawing::Theme,
) -> Option<String> {
    let argb = color.get_argb();
    let base = if !argb.is_empty() {
        argb_to_hex(argb)?
    } else {
        let idx = *color.get_theme_index() as usize;
        let mapped = match idx {
            0 => 1,
            1 => 0,
            2 => 3,
            3 => 2,
            other => other,
        };
        let map = theme.get_theme_elements().get_color_scheme().get_color_map();
        argb_to_hex(map.get(mapped)?)?
    };
    Some(apply_tint(&base, *color.get_tint()))
}

/// Excel 颜色 tint：正数向白色提亮，负数向黑色压暗（范围 -1..1）。
fn apply_tint(hex: &str, tint: f64) -> String {
    if tint.abs() < 1e-6 || hex.len() != 7 {
        return hex.to_string();
    }
    let parse = |s: &str| u8::from_str_radix(s, 16).unwrap_or(0);
    let r = parse(&hex[1..3]) as f64;
    let g = parse(&hex[3..5]) as f64;
    let b = parse(&hex[5..7]) as f64;
    let adjust = |c: f64| -> u8 {
        let v = if tint > 0.0 {
            c + (255.0 - c) * tint
        } else {
            c * (1.0 + tint)
        };
        v.round().clamp(0.0, 255.0) as u8
    };
    format!("#{:02X}{:02X}{:02X}", adjust(r), adjust(g), adjust(b))
}

// ─── 直接读 sheet/styles XML，补 umya 未暴露的 alignment.indent ───

/// 读取每个工作表的单元格缩进：sheet 名 → (行, 列) → indent 级数。
/// 任何一步失败都返回 None（预览照常进行，只是没有缩进）。
fn read_sheet_indents(path: &str) -> Option<HashMap<String, HashMap<(u32, u32), u32>>> {
    let file = std::fs::File::open(path).ok()?;
    let mut zip = zip::ZipArchive::new(file).ok()?;
    let style_indents = read_style_indents(&mut zip)?;

    let rels_xml = read_zip_entry(&mut zip, "xl/_rels/workbook.xml.rels")?;
    let rels = parse_workbook_rels(&rels_xml);
    let workbook_xml = read_zip_entry(&mut zip, "xl/workbook.xml")?;
    let sheets = parse_workbook_sheets(&workbook_xml, &rels);

    let mut out = HashMap::new();
    for (name, target) in sheets {
        let entry = normalize_zip_target(&target);
        if let Some(xml) = read_zip_entry(&mut zip, &entry) {
            out.insert(name, parse_sheet_indents(&xml, &style_indents));
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn read_zip_entry(zip: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<Vec<u8>> {
    let mut file = zip.by_name(name).ok()?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).ok()?;
    Some(buf)
}

fn normalize_zip_target(target: &str) -> String {
    let t = target.trim_start_matches('/');
    if t.starts_with("xl/") {
        t.to_string()
    } else {
        format!("xl/{t}")
    }
}

fn xml_attr(e: &quick_xml::events::BytesStart, key: &[u8]) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| a.key.local_name().as_ref() == key)
        .map(|a| String::from_utf8_lossy(&a.value).into_owned())
}

fn parse_workbook_rels(xml: &[u8]) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                if e.local_name().as_ref() == b"Relationship" {
                    if let (Some(id), Some(target)) = (xml_attr(&e, b"Id"), xml_attr(&e, b"Target"))
                    {
                        map.insert(id, target);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    map
}

fn parse_workbook_sheets(
    xml: &[u8],
    rels: &HashMap<String, String>,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                if e.local_name().as_ref() == b"sheet" {
                    // r:id 的 local name 是 "id"；sheetId 的 local name 是 "sheetId"
                    if let (Some(name), Some(rid)) =
                        (xml_attr(&e, b"name"), xml_attr(&e, b"id"))
                    {
                        if let Some(target) = rels.get(&rid) {
                            out.push((name, target.clone()));
                        }
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

fn read_style_indents(zip: &mut zip::ZipArchive<std::fs::File>) -> Option<Vec<u32>> {
    let xml = read_zip_entry(zip, "xl/styles.xml")?;
    let mut reader = Reader::from_reader(&xml[..]);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut indents: Vec<u32> = Vec::new();
    let mut in_cell_xfs = false;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let local = e.local_name();
                match local.as_ref() {
                    b"cellXfs" => in_cell_xfs = true,
                    b"xf" if in_cell_xfs => indents.push(0),
                    b"alignment" if in_cell_xfs => {
                        if let Some(v) =
                            xml_attr(&e, b"indent").and_then(|s| s.parse::<u32>().ok())
                        {
                            if let Some(last) = indents.last_mut() {
                                *last = v;
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let local = e.local_name();
                match local.as_ref() {
                    b"xf" if in_cell_xfs => indents.push(0),
                    b"alignment" if in_cell_xfs => {
                        if let Some(v) =
                            xml_attr(&e, b"indent").and_then(|s| s.parse::<u32>().ok())
                        {
                            if let Some(last) = indents.last_mut() {
                                *last = v;
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                if e.local_name().as_ref() == b"cellXfs" {
                    in_cell_xfs = false;
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    if indents.is_empty() {
        None
    } else {
        Some(indents)
    }
}

fn parse_sheet_indents(xml: &[u8], style_indents: &[u32]) -> HashMap<(u32, u32), u32> {
    let mut out = HashMap::new();
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                if e.local_name().as_ref() == b"c" {
                    if let Some(reference) = xml_attr(&e, b"r") {
                        let style = xml_attr(&e, b"s")
                            .and_then(|v| v.parse::<usize>().ok())
                            .unwrap_or(0);
                        let indent = style_indents.get(style).copied().unwrap_or(0);
                        if indent > 0 {
                            if let Some((row, col)) = parse_cell_ref(&reference) {
                                out.insert((row, col), indent);
                            }
                        }
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

/// "B12" → (12, 2)
fn parse_cell_ref(reference: &str) -> Option<(u32, u32)> {
    let mut col = 0u32;
    let mut row = 0u32;
    let mut in_digits = false;
    for ch in reference.chars() {
        if ch.is_ascii_alphabetic() && !in_digits {
            col = col * 26 + (ch.to_ascii_uppercase() as u32 - 64);
        } else if ch.is_ascii_digit() {
            in_digits = true;
            row = row * 10 + (ch as u32 - 48);
        } else {
            return None;
        }
    }
    if col == 0 || row == 0 {
        None
    } else {
        Some((row, col))
    }
}

/// ARGB（AARRGGBB / RRGGBB）→ "#RRGGBB"
fn argb_to_hex(argb: &str) -> Option<String> {
    let s = argb.trim();
    if s.len() < 6 {
        return None;
    }
    if s.len() >= 8 {
        // 全透明色不参与渲染
        let alpha = &s[s.len() - 8..s.len() - 6];
        if alpha.eq_ignore_ascii_case("00") {
            return None;
        }
    }
    let hex = &s[s.len() - 6..];
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!("#{}", hex.to_ascii_uppercase()))
}

/// 单元格显示文本：把数字格式（百分比 / 小数位 / 千分位 / 日期）应用到原始值上。
///
/// 为什么不用 umya 自带的 `to_formatted_string`：1.2.7 的百分比实现会先 round 再补小数位，
/// 0.0258 + "0.00%" 会输出 "3.00%"（正确应为 "2.59%"）。这里实现常用格式的子集。
fn cell_preview_text(cell: &umya_spreadsheet::Cell) -> String {
    let raw = cell.get_value().to_string();
    if raw.is_empty() {
        return raw;
    }
    let fmt = cell
        .get_style()
        .get_number_format()
        .map(|f| f.get_format_code().to_string());
    match fmt {
        Some(code) => format_with_code(&raw, &code),
        None => raw,
    }
}

/// 按 Excel number format 输出显示文本（常用子集）。
fn format_with_code(raw: &str, code: &str) -> String {
    let trimmed = code.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("general") || trimmed == "@" {
        return raw.to_string();
    }
    let Ok(num) = raw.trim().parse::<f64>() else {
        return raw.to_string();
    };

    let sections = split_format_sections(trimmed);
    let (section, used_negative_section) = if num < 0.0 && sections.len() >= 2 {
        (sections[1].clone(), true)
    } else if num == 0.0 && sections.len() >= 3 {
        (sections[2].clone(), false)
    } else {
        (sections.first().cloned().unwrap_or_default(), false)
    };
    if section.is_empty() {
        return raw.to_string();
    }

    let clean = strip_format_noise(&section);
    if clean.is_empty() {
        return raw.to_string();
    }

    let abs = num.abs();

    // 百分比
    if clean.contains('%') {
        let dec = count_decimals(&clean);
        let mut s = format_fixed(abs * 100.0, dec, clean.contains(','));
        s.push('%');
        return apply_sign(s, num < 0.0, used_negative_section, &clean);
    }

    // 日期 / 时间：交给 umya 的日期格式化（它这部分实现是正确的）
    if is_date_format(&clean) {
        return umya_spreadsheet::helper::number_format::to_formatted_string(raw, &clean);
    }

    // 科学计数法
    if clean.contains('E') || clean.contains('e') {
        let dec = count_decimals(&clean);
        let s = format!("{:.*E}", dec, abs);
        return apply_sign(s, num < 0.0, used_negative_section, &clean);
    }

    // 普通数字（可选千分位）
    if clean.contains('0') || clean.contains('#') {
        let dec = count_decimals(&clean);
        let (prefix, suffix) = number_affixes(&clean);
        let mut s = format_fixed(abs, dec, clean.contains(','));
        s = format!("{prefix}{s}{suffix}");
        return apply_sign(s, num < 0.0, used_negative_section, &clean);
    }

    raw.to_string()
}

/// 按分号拆分格式段（忽略括号/引号里的分号）
fn split_format_sections(code: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    let mut bracket = 0i32;
    for ch in code.chars() {
        match ch {
            '"' => {
                in_quote = !in_quote;
                cur.push(ch);
            }
            '[' if !in_quote => {
                bracket += 1;
                cur.push(ch);
            }
            ']' if !in_quote && bracket > 0 => {
                bracket -= 1;
                cur.push(ch);
            }
            ';' if !in_quote && bracket == 0 => {
                out.push(std::mem::take(&mut cur));
            }
            _ => cur.push(ch),
        }
    }
    out.push(cur);
    out
}

/// 去掉 [颜色/条件]、`_x`（留一个空格）、`\x` 转义；保留引号内的字面量文本。
fn strip_format_noise(section: &str) -> String {
    let mut out = String::new();
    let mut chars = section.chars().peekable();
    let mut bracket = 0i32;
    let mut in_quote = false;
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                in_quote = !in_quote;
            }
            '[' if !in_quote => bracket += 1,
            ']' if !in_quote && bracket > 0 => bracket -= 1,
            _ if bracket > 0 => {}
            '\\' if !in_quote => {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            }
            '_' if !in_quote => {
                chars.next();
                out.push(' ');
            }
            '*' if !in_quote => {
                chars.next();
            }
            _ => out.push(ch),
        }
    }
    out
}

fn count_decimals(clean: &str) -> usize {
    match clean.find('.') {
        Some(idx) => clean[idx + 1..]
            .chars()
            .take_while(|c| *c == '0' || *c == '#')
            .count(),
        None => 0,
    }
}

/// 数字占位符前后、非占位的字面量（货币符号 / 单位等）
fn number_affixes(clean: &str) -> (String, String) {
    let chars: Vec<char> = clean.chars().collect();
    let is_ph = |c: char| matches!(c, '0' | '#' | '?' | '.' | ',' | '%' | 'E' | 'e' | '+' | '-');
    let first = chars.iter().position(|c| *c == '0' || *c == '#');
    let last = chars.iter().rposition(|c| *c == '0' || *c == '#');
    let (Some(first), Some(last)) = (first, last) else {
        return (String::new(), String::new());
    };
    let prefix: String = chars[..first]
        .iter()
        .filter(|c| !is_ph(**c) && !c.is_whitespace())
        .collect();
    let suffix: String = chars[last + 1..]
        .iter()
        .filter(|c| !is_ph(**c) && !c.is_whitespace())
        .collect();
    (prefix, suffix)
}

fn format_fixed(value: f64, decimals: usize, grouping: bool) -> String {
    let s = format!("{:.*}", decimals, value);
    if !grouping {
        return s;
    }
    let (int_part, frac) = match s.split_once('.') {
        Some((i, f)) => (i.to_string(), Some(f)),
        None => (s, None),
    };
    let mut grouped = String::new();
    for (i, ch) in int_part.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    let int_grouped: String = grouped.chars().rev().collect();
    match frac {
        Some(f) => format!("{int_grouped}.{f}"),
        None => int_grouped,
    }
}

fn apply_sign(mut s: String, negative: bool, negative_section: bool, clean: &str) -> String {
    if !negative {
        return s;
    }
    // 负数段写成括号：数字路径的前后缀可能已经带出括号，百分比路径在这里补
    if clean.contains('(') {
        if s.starts_with('(') && s.ends_with(')') {
            return s;
        }
        return format!("({s})");
    }
    // 负数段自己写了负号
    if negative_section && clean.contains('-') {
        return s;
    }
    s.insert(0, '-');
    s
}

/// 日期/时间格式判定（去掉引号字面量后看日期占位符）
fn is_date_format(clean: &str) -> bool {
    let lower = clean.to_ascii_lowercase();
    if !(lower.contains('y') || lower.contains('d') || lower.contains('h') || lower.contains('s')) {
        return false;
    }
    // 纯 "0.00s" 这类后缀单位不应误判
    !lower.chars().any(|c| c.is_ascii_digit()) || lower.contains('/') || lower.contains('-') || lower.contains(':')
}

fn valid_cell_ref(cell: &str) -> bool {
    let mut letters = 0;
    let mut digits = 0;
    for ch in cell.chars() {
        if ch.is_ascii_alphabetic() && digits == 0 {
            letters += 1;
        } else if ch.is_ascii_digit() {
            digits += 1;
        } else {
            return false;
        }
    }
    letters > 0 && letters <= 3 && digits > 0 && digits <= 7
}

/// 修改一个单元格并原子写回 xlsx；返回更新后的预览由命令层调用 `xlsx_preview`。
pub fn xlsx_set_cell(path: &str, sheet: &str, cell: &str, value: &str) -> Result<(), AppError> {
    crate::services::zip_guard::check_zip_file(std::path::Path::new(path))?;
    if !valid_cell_ref(cell) {
        return Err(AppError::InvalidInput(format!("无效的单元格地址: {cell}")));
    }
    if value.len() > 10_000 {
        return Err(AppError::InvalidInput("单元格内容过长".into()));
    }
    let mut book = umya_spreadsheet::reader::xlsx::read(path)
        .map_err(|e| AppError::Custom(format!("读取 xlsx 失败: {e}")))?;
    let worksheet = book
        .get_sheet_by_name_mut(sheet)
        .ok_or_else(|| AppError::NotFound(format!("工作表不存在: {sheet}")))?;
    worksheet.get_cell_mut(cell).set_value(value);

    let parent = std::path::Path::new(path)
        .parent()
        .ok_or_else(|| AppError::InvalidInput("无法确定目标目录".into()))?;
    let tmp: PathBuf = parent.join(format!(".office-edit-{}.xlsx", uuid::Uuid::new_v4()));
    umya_spreadsheet::writer::xlsx::write(&book, &tmp)
        .map_err(|e| AppError::Custom(format!("写入 xlsx 失败: {e}")))?;
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err.into());
    }
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct PdfPageChar {
    /// 单个字符（多字节字符以字符串传递）
    pub c: String,
    /// 页面坐标系（点，原点在页面左上角）下的字符外框
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Debug, Serialize)]
pub struct PdfPagePreview {
    pub page: u32,
    pub width: u32,
    pub height: u32,
    pub png_base64: String,
    /// 页面原始尺寸（PDF 点），前端按容器宽度计算文本层缩放比例
    pub page_width: f32,
    pub page_height: f32,
    /// 文本层字符外框（按页面点坐标）；旧前端可忽略
    pub chars: Vec<PdfPageChar>,
}

/// 不含位图的页元数据（二进制页图传输链路使用）。
#[derive(Debug, Serialize)]
pub struct PdfPageMeta {
    pub page: u32,
    pub width: u32,
    pub height: u32,
    pub page_width: f32,
    pub page_height: f32,
    pub chars: Vec<PdfPageChar>,
}

/// 单页搜索命中统计（页码 1-based）。
#[derive(Debug, Serialize)]
pub struct PdfSearchPageHit {
    pub page: u32,
    pub count: u32,
}

fn check_pdf_size(path: &str) -> Result<(), AppError> {
    let meta = std::fs::metadata(path)?;
    if meta.len() > MAX_PDF_BYTES {
        return Err(AppError::InvalidInput(format!(
            "PDF 文件过大（{} MB），上限 {} MB",
            meta.len() / 1024 / 1024,
            MAX_PDF_BYTES / 1024 / 1024
        )));
    }
    Ok(())
}

fn collect_pdf_text_chars(
    page: &pdfium_render::prelude::PdfPage<'_>,
    page_width: f32,
    page_height: f32,
) -> Vec<PdfPageChar> {
    if page_width <= 0.0 || page_height <= 0.0 {
        return Vec::new();
    }
    let Ok(text) = page.text() else {
        return Vec::new();
    };
    let mut chars = Vec::new();
    for ch in text.chars().iter() {
        let Some(c) = char::from_u32(ch.unicode_value()) else {
            continue;
        };
        if c.is_control() {
            continue;
        }
        let Ok(rect) = ch.loose_bounds() else {
            continue;
        };
        let left = rect.left().value;
        let right = rect.right().value;
        let top = rect.top().value;
        let bottom = rect.bottom().value;
        let w = right - left;
        let h = top - bottom;
        if w <= 0.0 || h <= 0.0 {
            continue;
        }
        chars.push(PdfPageChar {
            c: c.to_string(),
            x: left,
            y: page_height - top,
            w,
            h,
        });
        if chars.len() >= MAX_PDF_TEXT_CHARS {
            break;
        }
    }
    chars
}

/// 单页 PNG 渲染（页码从 0 开始）。
fn render_pdf_page(
    document: &pdfium_render::prelude::PdfDocument,
    index: u32,
) -> Result<PdfPagePreview, String> {
    let page = document
        .pages()
        .get(index as u16)
        .map_err(|e| format!("读取第 {} 页失败: {e}", index + 1))?;
    let page_width = page.width().value;
    let page_height = page.height().value;
    let config = pdfium_render::prelude::PdfRenderConfig::new()
        .set_target_width(PDF_RENDER_WIDTH);
    let image = page
        .render_with_config(&config)
        .map_err(|e| format!("渲染第 {} 页失败: {e}", index + 1))?
        .as_image();
    let (width, height) = (image.width(), image.height());
    let mut png = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| format!("编码第 {} 页失败: {e}", index + 1))?;
    let chars = collect_pdf_text_chars(&page, page_width, page_height);
    Ok(PdfPagePreview {
        page: index + 1,
        width,
        height,
        png_base64: STANDARD.encode(png),
        page_width,
        page_height,
        chars,
    })
}

/// PDF 总页数（前端据此决定加载多少批）。
pub fn pdf_page_count(path: &str) -> Result<u32, AppError> {
    pdf_page_count_pw(path, None)
}

pub fn pdf_page_count_pw(path: &str, password: Option<&str>) -> Result<u32, AppError> {
    check_pdf_size(path)?;
    with_pdfium(|pdfium| {
        let document = pdfium
            .load_pdf_from_file(path, password)
            .map_err(|e| format!("打开 PDF 失败: {e}"))?;
        Ok(document.pages().len() as u32)
    })
    .map_err(AppError::Custom)
}

/// 按范围渲染 PDF 页（`start` 从 0 开始）。单次最多 24 页，避免 IPC 载荷过大。
pub fn pdf_render_pages(
    path: &str,
    start: u32,
    count: u32,
) -> Result<Vec<PdfPagePreview>, AppError> {
    pdf_render_pages_pw(path, start, count, None)
}

pub fn pdf_render_pages_pw(
    path: &str,
    start: u32,
    count: u32,
    password: Option<&str>,
) -> Result<Vec<PdfPagePreview>, AppError> {
    check_pdf_size(path)?;
    let count = count.clamp(1, 24);
    with_pdfium(|pdfium| {
        let document = pdfium
            .load_pdf_from_file(path, password)
            .map_err(|e| format!("打开 PDF 失败: {e}"))?;
        let total = document.pages().len() as u32;
        if total == 0 || start >= total {
            return Ok(Vec::new());
        }
        let end = start.saturating_add(count).min(total);
        (start..end)
            .map(|index| render_pdf_page(&document, index))
            .collect()
    })
    .map_err(AppError::Custom)
}

pub fn pdf_preview(path: &str, max_pages: Option<u32>) -> Result<Vec<PdfPagePreview>, AppError> {
    pdf_preview_pw(path, max_pages, None)
}

pub fn pdf_preview_pw(
    path: &str,
    max_pages: Option<u32>,
    password: Option<&str>,
) -> Result<Vec<PdfPagePreview>, AppError> {
    check_pdf_size(path)?;
    let limit = max_pages.unwrap_or(MAX_PDF_PAGES).clamp(1, MAX_PDF_PAGES);
    with_pdfium(|pdfium| {
        let document = pdfium
            .load_pdf_from_file(path, password)
            .map_err(|e| format!("打开 PDF 失败: {e}"))?;
        let total = document.pages().len() as u32;
        (0..total.min(limit))
            .map(|index| render_pdf_page(&document, index))
            .collect()
    })
    .map_err(AppError::Custom)
}

fn pdf_page_meta(
    page: &pdfium_render::prelude::PdfPage<'_>,
    index: u32,
) -> Result<PdfPageMeta, String> {
    let page_width = page.width().value;
    let page_height = page.height().value;
    let height = if page_width > 0.0 && page_height > 0.0 {
        (PDF_RENDER_WIDTH as f32 * page_height / page_width).round() as u32
    } else {
        PDF_RENDER_WIDTH as u32
    };
    let chars = collect_pdf_text_chars(page, page_width, page_height);
    Ok(PdfPageMeta {
        page: index + 1,
        width: PDF_RENDER_WIDTH as u32,
        height: height.max(1),
        page_width,
        page_height,
        chars,
    })
}

/// 按范围读取页元数据（文本层字符），不渲染位图。
pub fn pdf_pages_meta(
    path: &str,
    start: u32,
    count: u32,
    password: Option<&str>,
) -> Result<Vec<PdfPageMeta>, AppError> {
    check_pdf_size(path)?;
    let count = count.clamp(1, 24);
    with_pdfium(|pdfium| {
        let document = pdfium
            .load_pdf_from_file(path, password)
            .map_err(|e| format!("打开 PDF 失败: {e}"))?;
        let total = document.pages().len() as u32;
        if total == 0 || start >= total {
            return Ok(Vec::new());
        }
        let end = start.saturating_add(count).min(total);
        (start..end)
            .map(|index| {
                let page = document
                    .pages()
                    .get(index as u16)
                    .map_err(|e| format!("读取第 {} 页失败: {e}", index + 1))?;
                pdf_page_meta(&page, index)
            })
            .collect()
    })
    .map_err(AppError::Custom)
}

/// 渲染单页并返回原始 PNG 字节（二进制 IPC，避免 base64 膨胀）。
pub fn pdf_render_page_png(
    path: &str,
    page_index: u32,
    password: Option<&str>,
) -> Result<Vec<u8>, AppError> {
    check_pdf_size(path)?;
    with_pdfium(|pdfium| {
        let document = pdfium
            .load_pdf_from_file(path, password)
            .map_err(|e| format!("打开 PDF 失败: {e}"))?;
        let page = document
            .pages()
            .get(page_index as u16)
            .map_err(|e| format!("读取第 {} 页失败: {e}", page_index + 1))?;
        let config = pdfium_render::prelude::PdfRenderConfig::new()
            .set_target_width(PDF_RENDER_WIDTH);
        let image = page
            .render_with_config(&config)
            .map_err(|e| format!("渲染第 {} 页失败: {e}", page_index + 1))?
            .as_image();
        let mut png = Vec::new();
        image
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|e| format!("编码第 {} 页失败: {e}", page_index + 1))?;
        Ok(png)
    })
    .map_err(AppError::Custom)
}

/// 全文搜索：返回有命中的页及每页命中数（页码 1-based）。
pub fn pdf_search(
    path: &str,
    query: &str,
    limit: Option<u32>,
    password: Option<&str>,
) -> Result<Vec<PdfSearchPageHit>, AppError> {
    check_pdf_size(path)?;
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let limit = limit.unwrap_or(500).clamp(1, 2000) as usize;
    with_pdfium(|pdfium| {
        let document = pdfium
            .load_pdf_from_file(path, password)
            .map_err(|e| format!("打开 PDF 失败: {e}"))?;
        let total = document.pages().len() as u32;
        let mut hits = Vec::new();
        let mut found = 0usize;
        for index in 0..total {
            let page = document
                .pages()
                .get(index as u16)
                .map_err(|e| format!("读取第 {} 页失败: {e}", index + 1))?;
            let Ok(text) = page.text() else {
                continue;
            };
            let Ok(search) = text.search(
                query,
                &pdfium_render::prelude::PdfSearchOptions::new(),
            ) else {
                continue;
            };
            let mut count = 0u32;
            for _ in search.iter(pdfium_render::prelude::PdfSearchDirection::SearchForward) {
                count = count.saturating_add(1);
                found += 1;
                if found >= limit {
                    break;
                }
            }
            if count > 0 {
                hits.push(PdfSearchPageHit {
                    page: index + 1,
                    count,
                });
            }
            if found >= limit {
                break;
            }
        }
        Ok(hits)
    })
    .map_err(AppError::Custom)
}

#[cfg(test)]
mod pdf_tests {
    use super::*;

    /// 验证「页数 + 按范围渲染」能真正出图。
    /// 需要真实 PDF：设置 `KB_PDF_TEST_FILE` 为绝对路径后运行；未设置时跳过。
    #[test]
    fn pdf_paging_renders_requested_pages() {
        let Ok(path) = std::env::var("KB_PDF_TEST_FILE") else {
            return;
        };
        crate::services::pdf::init_pdfium().expect("pdfium init");
        let count = pdf_page_count(&path).expect("page count");
        assert!(count >= 4, "count={count}");
        let pages = pdf_render_pages(&path, 0, 4).expect("render pages");
        assert_eq!(pages.len(), 4, "应渲染 4 页，实际 {}", pages.len());
        assert!(!pages[0].png_base64.is_empty(), "PNG base64 不应为空");
        assert_eq!(pages[0].page, 1);
        assert_eq!(pages[3].page, 4);
    }
}

#[cfg(test)]
mod preview_format_tests {
    use super::*;

    #[test]
    fn percent_and_fixed_formats() {
        assert_eq!(format_with_code("0.0258872867534754", "0.00%"), "2.59%");
        assert_eq!(format_with_code("0.267661601387559", "0.00%"), "26.77%");
        assert_eq!(
            format_with_code("154.37", "0.000_);[Red](0.000)"),
            "154.370"
        );
        assert_eq!(format_with_code("10", "0.000_);[Red](0.000)"), "10.000");
        assert_eq!(
            format_with_code("-12.5", "0.000_);[Red](0.000)"),
            "(12.500)"
        );
        assert_eq!(format_with_code("1234567.891", "#,##0.00"), "1,234,567.89");
        assert_eq!(format_with_code("123", "General"), "123");
        assert_eq!(format_with_code("abc", "0.00%"), "abc");
    }
}
