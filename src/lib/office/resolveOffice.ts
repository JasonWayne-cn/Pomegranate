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
 * 相对路径交由后端按 app_data_dir 解析成绝对路径，避免 Office 工作台找不到原文件。
 */
export async function officePathForNote(
  note: Pick<Note, "id" | "source_file_path"> | null | undefined,
): Promise<string | null> {
  const source = note?.source_file_path;
  if (!note || !source || !formatOf(source)) return null;
  let abs = source;
  if (!isAbsolutePath(source)) {
    try {
      abs = (await sourceFileApi.getAbsolutePath(note.id)) ?? source;
    } catch {
      /* 解析失败则按原值尝试 */
    }
  }
  return officePathForSource(abs, note.id);
}
