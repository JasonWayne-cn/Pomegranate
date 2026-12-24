/** Office 工作台：格式识别与对话框过滤器。 */

export type OfficeFormat = "pptx" | "docx" | "doc" | "xlsx" | "pdf";

export const OFFICE_FORMATS: OfficeFormat[] = ["pptx", "docx", "xlsx", "pdf", "doc"];

export const FORMAT_LABEL: Record<OfficeFormat, string> = {
  pptx: "PowerPoint",
  docx: "Word",
  doc: "Word (旧版)",
  xlsx: "Excel",
  pdf: "PDF",
};

export const FORMAT_EXTENSION: Record<OfficeFormat, string> = {
  pptx: "pptx",
  docx: "docx",
  doc: "doc",
  xlsx: "xlsx",
  pdf: "pdf",
};

/** 统一打开对话框的过滤器。`doc` 也列出：选中后展示空白 Word 页并提示不支持解析。 */
export const OFFICE_OPEN_FILTERS = [
  {
    name: "Office / PDF",
    extensions: ["pptx", "pptm", "docx", "docm", "doc", "xlsx", "xlsm", "pdf"],
  },
];

export function formatOf(nameOrPath: string): OfficeFormat | null {
  const ext = nameOrPath.toLowerCase().split(".").pop() ?? "";
  if (ext === "pptx" || ext === "pptm") return "pptx";
  if (ext === "docx" || ext === "docm") return "docx";
  if (ext === "doc") return "doc";
  if (ext === "xlsx" || ext === "xlsm") return "xlsx";
  if (ext === "pdf") return "pdf";
  return null;
}

export function baseName(path: string): string {
  return path.split(/[\\/]/).pop() || path;
}

export function stripExtension(name: string): string {
  return name.replace(/\.[^.]+$/, "");
}

export function isEditable(format: OfficeFormat): boolean {
  return format === "pptx" || format === "docx" || format === "xlsx";
}

/** 打开某个已会话的 Office 文件对应的路由（供标签栏切换使用）。 */
export function officePathForFile(
  path: string,
  readOnly: boolean,
  noteId?: number,
): string {
  const params = new URLSearchParams({
    path,
    readonly: readOnly ? "1" : "0",
  });
  if (noteId != null && Number.isFinite(noteId)) {
    params.set("note", String(noteId));
  }
  return `/office?${params.toString()}`;
}

/**
 * 文档（文档/外部文档）对应的 Office 工作台路由；不支持的类型返回 null。
 *
 * 外部 PDF/Word/Excel 以只读方式打开，避免误写回源文件。
 */
export function officePathForSource(
  sourcePath: string | null | undefined,
  noteId?: number,
): string | null {
  if (!sourcePath) return null;
  const format = formatOf(sourcePath);
  if (!format) return null;
  // t 保证重复点击同一文件也会触发 Office 的 query effect
  const params = new URLSearchParams({
    path: sourcePath,
    readonly: "1",
    t: String(Date.now()),
  });
  if (noteId != null && Number.isFinite(noteId)) {
    params.set("note", String(noteId));
  }
  return `/office?${params.toString()}`;
}
