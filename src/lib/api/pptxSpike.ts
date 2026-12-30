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

export interface PdfPageChar {
  c: string;
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface PdfPageMeta {
  page: number;
  width: number;
  height: number;
  /** 页面原始尺寸（PDF 点） */
  page_width: number;
  page_height: number;
  /** 文本层字符外框（页面点坐标，原点左上） */
  chars: PdfPageChar[];
}

export interface PdfPagePreview extends PdfPageMeta {
  png_base64: string;
}

/** 前端渲染用的 PDF 页：元数据 + Blob URL（二进制 PNG 传输） */
export interface PdfPageData extends PdfPageMeta {
  png_url: string;
}

export interface PdfSearchPageHit {
  page: number;
  count: number;
}

export interface OfficeBackupInfo {
  path: string;
  timestampMs: number;
  size: number;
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

  pdfPreview: (path: string, maxPages = 3, password?: string): Promise<PdfPagePreview[]> =>
    invoke<PdfPagePreview[]>("office_pdf_preview", {
      path,
      maxPages,
      password: password ?? null,
    }),

  /** PDF 总页数（分批加载用）。 */
  pdfPageCount: (path: string, password?: string): Promise<number> =>
    invoke<number>("office_pdf_page_count", { path, password: password ?? null }),

  /** 按页范围渲染（start 从 0 开始；后端单次最多 24 页）。 */
  pdfRenderPages: (
    path: string,
    start: number,
    count: number,
    password?: string,
  ): Promise<PdfPagePreview[]> =>
    invoke<PdfPagePreview[]>("office_pdf_render_pages", {
      path,
      start,
      count,
      password: password ?? null,
    }),

  /** 按范围读取页元数据（文本层字符，不含位图）。 */
  pdfPagesMeta: (
    path: string,
    start: number,
    count: number,
    password?: string,
  ): Promise<PdfPageMeta[]> =>
    invoke<PdfPageMeta[]>("office_pdf_pages_meta", {
      path,
      start,
      count,
      password: password ?? null,
    }),

  /** 渲染单页并返回原始 PNG 字节（二进制 IPC）。 */
  pdfRenderPage: (path: string, page: number, password?: string): Promise<ArrayBuffer> =>
    invoke<ArrayBuffer>("office_pdf_render_page", {
      path,
      page,
      password: password ?? null,
    }),

  /** PDF 全文搜索：返回每页命中数量。 */
  pdfSearch: (
    path: string,
    query: string,
    limit?: number,
    password?: string,
  ): Promise<PdfSearchPageHit[]> =>
    invoke<PdfSearchPageHit[]>("office_pdf_search", {
      path,
      query,
      limit: limit ?? null,
      password: password ?? null,
    }),

  /** 列出某个 Office 文件的自动备份（最新在前）。 */
  backupList: (path: string): Promise<OfficeBackupInfo[]> =>
    invoke<OfficeBackupInfo[]>("office_backup_list", { path }),

  /** 用指定备份恢复原文件（恢复前自动留底当前版本）。 */
  backupRestore: (path: string, backupPath: string): Promise<void> =>
    invoke<void>("office_backup_restore", { path, backupPath }),

  xlsxSetCell: (path: string, sheet: string, cell: string, value: string) =>
    invoke<XlsxSheetPreview[]>("office_xlsx_set_cell", { path, sheet, cell, value }),
};
