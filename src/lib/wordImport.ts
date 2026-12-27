import { fsApi, noteApi } from "@/lib/api";
import type { Note } from "@/types";

export interface WordImportResult {
  sourcePath: string;
  noteId: number | null;
  title: string | null;
  error: string | null;
  warnings: string[];
}

/**
 * 导入单个 Word 文件（.docx / .doc）为 external 文档（SAG 双轨：原文件是唯一真相）。
 *
 * 原文件拷入内置托管根 `sources/`，抽取产物落 `.converted/`；正文不再镜像进 notes.content。
 */
export async function importWordFile(
  filePath: string,
  folderId: number | null = null,
): Promise<{ note: Note; warnings: string[] }> {
  const done = await fsApi.importExternal(filePath, folderId);
  const note = await noteApi.get(done.note_id);
  return { note, warnings: [] };
}

/**
 * 批量导入，每个文件独立处理失败。
 *
 * `onProgress(current, fileName)` 在**开始处理**每个文件前回调（current 从 1 起）。
 */
export async function importWordFiles(
  paths: string[],
  folderId: number | null = null,
  onProgress?: (current: number, fileName: string) => void,
): Promise<WordImportResult[]> {
  const results: WordImportResult[] = [];
  for (const [i, p] of paths.entries()) {
    onProgress?.(i + 1, p.split(/[\\/]/).pop() || p);
    try {
      const { note, warnings } = await importWordFile(p, folderId);
      results.push({
        sourcePath: p,
        noteId: note.id,
        title: note.title,
        error: null,
        warnings,
      });
    } catch (e) {
      results.push({
        sourcePath: p,
        noteId: null,
        title: null,
        error: String(e),
        warnings: [],
      });
    }
  }
  return results;
}
