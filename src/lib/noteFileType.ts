/**
 * 只读源文件类型（Office / PDF / EPUB）。
 *
 * 这类文档在列表里只作为原文件的索引：标题用斜体区分，
 * 卡片视图不展示正文预览，只在内容区显示文件类型图标。
 */

const READONLY_SOURCE_TYPES = new Set([
  "pdf",
  "epub",
  "docx",
  "docm",
  "doc",
  "xlsx",
  "xls",
  "xlsm",
  "xlsb",
  "ods",
  "csv",
  "tsv",
  "pptx",
  "pptm",
  "ppt",
]);

export function isReadonlySourceType(type: string | null | undefined): boolean {
  return READONLY_SOURCE_TYPES.has((type ?? "").toLowerCase());
}

export function isReadonlySourcePath(path: string | null | undefined): boolean {
  if (!path) return false;
  const dot = path.lastIndexOf(".");
  if (dot < 0) return false;
  return isReadonlySourceType(path.slice(dot + 1));
}

export function isReadonlySourceNote(note: {
  source_file_type?: string | null;
}): boolean {
  return isReadonlySourceType(note.source_file_type);
}
