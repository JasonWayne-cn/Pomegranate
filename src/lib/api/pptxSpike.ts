/**
 * PPTX Spike 文件 API。
 *
 * 读：Rust 返回 `tauri::ipc::Response`，前端拿到 ArrayBuffer。
 * 写：原始 Uint8Array 作为请求体，路径放 base64 头（避免非 ASCII 头值）。
 */
import { invoke } from "@tauri-apps/api/core";

function encodePathHeader(path: string): string {
  const bytes = new TextEncoder().encode(path);
  let binary = "";
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return btoa(binary);
}

/** 文件指纹：size（字节）+ mtime（Unix 秒） */
export interface OfficeFileStat {
  size: number;
  mtime: number;
}

/** 合并单元格矩形（展示网格坐标：row=0 为表头行，col=0 为第一列） */
export interface XlsxSheetMerge {
  row: number;
  col: number;
  row_span: number;
  col_span: number;
}

export interface XlsxBorderSide {
  /** thin / medium / thick / double / dashed / dotted / dashDot… */
  style: string;
  color?: string;
}

export interface XlsxBorders {
  left?: XlsxBorderSide;
  right?: XlsxBorderSide;
  top?: XlsxBorderSide;
  bottom?: XlsxBorderSide;
}

/** 单元格可视样式（仅非默认值；显示文本已由后端按数字格式生成） */
export interface XlsxCellStyle {
  bold?: boolean;
  italic?: boolean;
  underline?: boolean;
  strike?: boolean;
  /** 字体名（宋体 / 等线 / Times New Roman…） */
  font_name?: string;
  /** 字号（pt） */
  font_size?: number;
  color?: string;
  fill?: string;
  align?: "left" | "center" | "right" | "justify";
  valign?: "top" | "middle" | "bottom";
  wrap?: boolean;
  /** Excel 文本旋转：255=竖排，1..90=角度 */
  rotation?: number;
  /** 单元格缩进级数 */
  indent?: number;
  borders?: XlsxBorders;
}

export interface XlsxSheetPreview {
  name: string;
  headers: string[];
  rows: string[][];
  total_rows: number;
  truncated_rows: number;
  /** 合并单元格信息：预览用 rowSpan/colSpan 渲染，避免重复文本铺满网格 */
  merges: XlsxSheetMerge[];
  /** 表头行在 Excel 里的真实行号（1-based；0 = 未知） */
  start_row?: number;
  /** 第一列在 Excel 里的真实列号（1-based；0 = 未知） */
  start_col?: number;
  /** 每个展示列的真实 Excel 列号（1-based，已剔除隐藏列） */
  col_indexes?: number[];
  /** 每个展示行（含表头）的真实 Excel 行号（1-based，已剔除隐藏行） */
  row_indexes?: number[];
  /** 每列像素宽度（与 headers 对齐） */
  col_widths?: number[];
  /** 每行像素高度（含表头行；0 = 默认） */
  row_heights?: number[];
  /** 样式池（去重）；单元格通过 style_indexes 引用 */
  styles?: XlsxCellStyle[];
  /** 样式索引网格：行 0 为表头行，null = 默认样式 */
  style_indexes?: (number | null)[][];
}

export interface PdfPagePreview {
  page: number;
  width: number;
  height: number;
  png_base64: string;
}

export const pptxSpikeApi = {
  read: (path: string): Promise<ArrayBuffer> =>
    invoke<ArrayBuffer>("pptx_spike_read", { path }),

  write: (path: string, bytes: Uint8Array): Promise<void> =>
    invoke<void>("pptx_spike_write", bytes, {
      headers: { "x-pptx-path": encodePathHeader(path) },
    }),

  /** 导出 PNG/SVG 专用写入（Rust 侧仅校验 .png/.svg）。 */
  writeExport: (path: string, bytes: Uint8Array): Promise<void> =>
    invoke<void>("office_export_write", bytes, {
      headers: { "x-export-path": encodePathHeader(path) },
    }),

  displayName: (path: string): Promise<string> =>
    invoke<string>("pptx_spike_display_name", { path }),

  fileSize: (path: string): Promise<number> =>
    invoke<number>("office_file_size", { path }),

  /** 文件指纹（size + mtime 秒）；文件不存在返回 null。用于改名后找回同一文件。 */
  fileStat: (path: string): Promise<OfficeFileStat | null> =>
    invoke<OfficeFileStat | null>("office_file_stat", { path }),

  /** 原路径不存在时，按 (同目录, 同扩展名, size, mtime) 找改名后的唯一候选。 */
  findRenamed: (
    path: string,
    size: number,
    mtime: number,
  ): Promise<string | null> =>
    invoke<string | null>("office_find_renamed", { path, size, mtime }),

  xlsxPreview: (path: string): Promise<XlsxSheetPreview[]> =>
    invoke<XlsxSheetPreview[]>("office_xlsx_preview", { path }),

  pdfPreview: (path: string, maxPages = 3): Promise<PdfPagePreview[]> =>
    invoke<PdfPagePreview[]>("office_pdf_preview", { path, maxPages }),

  /** PDF 总页数（分批加载用）。 */
  pdfPageCount: (path: string): Promise<number> =>
    invoke<number>("office_pdf_page_count", { path }),

  /** 按页范围渲染（start 从 0 开始；后端单次最多 24 页）。 */
  pdfRenderPages: (path: string, start: number, count: number): Promise<PdfPagePreview[]> =>
    invoke<PdfPagePreview[]>("office_pdf_render_pages", { path, start, count }),

  xlsxSetCell: (path: string, sheet: string, cell: string, value: string) =>
    invoke<XlsxSheetPreview[]>("office_xlsx_set_cell", { path, sheet, cell, value }),
};
