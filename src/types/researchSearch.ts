/** 学术文献检索 / 题录导入类型（与 Rust models/research_search.rs 对齐） */

import type { ResearchLiterature } from "@/types/research";

export interface ReferenceItem {
  source: string;
  externalId: string;
  title: string;
  authors: string;
  year: number | null;
  venue: string;
  abstractText: string;
  doi: string | null;
  url: string | null;
  citedBy: number | null;
  openAccessUrl: string | null;
}

export interface ReferenceSearchPage {
  source: string;
  query: string;
  page: number;
  pageSize: number;
  total: number | null;
  items: ReferenceItem[];
  cached: boolean;
}

export interface ReferenceSourceInfo {
  id: string;
  name: string;
  searchable: boolean;
  importable: boolean;
  note: string;
}

export interface ImportItemResult {
  title: string;
  status: "imported" | "skipped" | "failed" | string;
  message: string;
  literatureId: number | null;
}

export interface CitationImportOutcome {
  imported: number;
  skipped: number;
  failed: number;
  format: string;
  items: ImportItemResult[];
}

export interface AddReferenceResult {
  literature: ResearchLiterature;
  created: boolean;
}
