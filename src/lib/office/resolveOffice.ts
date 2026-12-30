/** 根据文档的源文件路径解析应打开的 Office 工作台路由（只读原文件）。 */
import type { Note } from "@/types";
import { sourceFileApi } from "@/lib/api";
import { formatOf, officePathForSource } from "./formats";

function isAbsolutePath(p: string): boolean {
  return /^[A-Za-z]:[\\/]/.test(p) || p.startsWith("\\\\") || p.startsWith("/");
}

/**
 * Office / PDF 文档 → `/office?...&readonly=1`，普通文档返回 null。
 *
 * `source_file_path` 可能是：
 * - 外部挂载文件的磁盘绝对路径（含 Windows `\\?\` 前缀）
 * - 导入文档时拷贝到数据目录的相对路径（如 `pdfs/1/a.pdf`、`sources/a.docx`）
 * - 外部挂载文档经过统一索引后可能为 NULL，此时仅 `source_file_type` 可靠，
 *   绝对路径需从后端 documents 表解析
 * 相对路径交由后端按 app_data_dir 解析成绝对路径，避免 Office 工作台找不到原文件。
 */
export async function officePathForNote(
  note: Pick<Note, "id" | "source_file_path" | "source_file_type"> | null | undefined,
): Promise<string | null> {
  if (!note) return null;
  const source = note.source_file_path;
  const format = formatOf(source ?? "") ?? formatOf(note.source_file_type ?? "");
  if (!format) return null;
  let abs = source ?? "";
  if (!abs || !isAbsolutePath(abs)) {
    try {
      abs = (await sourceFileApi.getAbsolutePath(note.id)) ?? abs;
    } catch {
      /* 解析失败则按原值尝试 */
    }
  }
  if (!abs) return null;
  return officePathForSource(abs, note.id);
}
