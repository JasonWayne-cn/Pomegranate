import { invoke } from "@tauri-apps/api/core";
import type {
  AddReferenceResult,
  CitationImportOutcome,
  ReferenceItem,
  ReferenceSearchPage,
  ReferenceSourceInfo,
} from "@/types/researchSearch";

/** 学术文献检索 / 题录导入 API */
export const researchSearchApi = {
  /** 列出检索 / 跳转来源及能力 */
  sources: () =>
    invoke<ReferenceSourceInfo[]>("research_reference_sources"),

  /** 开放学术 API 检索 */
  search: (source: string, query: string, page = 1, pageSize = 20) =>
    invoke<ReferenceSearchPage>("research_search_reference", {
      source,
      query,
      page,
      pageSize,
    }),

  /** 生成知网 / 百度学术检索深链（前端用 opener 打开） */
  buildScholarUrl: (source: string, query: string) =>
    invoke<string>("research_build_scholar_url", { source, query }),

  /** 单条检索结果加入文献库（去重） */
  addReference: (projectId: number, item: ReferenceItem) =>
    invoke<AddReferenceResult>("research_add_literature_from_reference", {
      projectId,
      item,
    }),

  /** 粘贴题录文本并导入 */
  importText: (projectId: number, text: string) =>
    invoke<CitationImportOutcome>("research_import_citation_text", {
      projectId,
      text,
    }),

  /** 读取题录文件并导入 */
  importFile: (projectId: number, path: string) =>
    invoke<CitationImportOutcome>("research_import_citation_file", {
      projectId,
      path,
    }),
};
