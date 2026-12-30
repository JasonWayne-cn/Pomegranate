/** PDF 文本层搜索：在已加载页的字符序列里做大小写不敏感匹配。 */
import type { PdfPageChar, PdfPagePreview } from "@/lib/api/pptxSpike";

export interface PdfSearchHit {
  /** 1-based 页码 */
  page: number;
  /** 匹配在页面字符数组中的起止下标（含 start，不含 end） */
  start: number;
  end: number;
}

export interface PdfPageText {
  text: string;
  /** 每个字符在 text 中的起始偏移 */
  offsets: number[];
}

export function buildPdfPageText(chars: PdfPageChar[] | undefined): PdfPageText {
  const safe = chars ?? [];
  const offsets: number[] = [];
  let text = "";
  for (const ch of safe) {
    offsets.push(text.length);
    text += ch.c;
  }
  return { text, offsets };
}

function charIndexAtOffset(offsets: number[], offset: number): number {
  // 找到最后一个 offsets[i] <= offset 的字符
  let lo = 0;
  let hi = offsets.length - 1;
  let ans = 0;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (offsets[mid]! <= offset) {
      ans = mid;
      lo = mid + 1;
    } else {
      hi = mid - 1;
    }
  }
  return ans;
}

function charIndexEndAtOffset(offsets: number[], textLen: number, endOffset: number): number {
  if (offsets.length === 0) return 0;
  // endOffset 为匹配结束后的第一个偏移（不含）；找到第一个 offsets[i] >= endOffset
  let lo = 0;
  let hi = offsets.length - 1;
  let ans = offsets.length;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (offsets[mid]! >= endOffset) {
      ans = mid;
      hi = mid - 1;
    } else {
      lo = mid + 1;
    }
  }
  // endOffset 可能落在最后一个字符内部
  if (ans === offsets.length && endOffset <= textLen) return offsets.length;
  return ans;
}

/**
 * 在已加载页中查找 query。最多返回 `limit` 条，避免极端短查询生成海量结果。
 */
export function findPdfMatches(
  pages: Array<Pick<PdfPagePreview, "page" | "chars">>,
  query: string,
  limit = 500,
): PdfSearchHit[] {
  const needle = query.trim().toLowerCase();
  if (!needle) return [];
  const hits: PdfSearchHit[] = [];
  for (const page of pages) {
    const chars = page.chars ?? [];
    if (chars.length === 0) continue;
    const { text, offsets } = buildPdfPageText(chars);
    const haystack = text.toLowerCase();
    // 小写化后长度可能变化（极少数 Unicode），退化为原串匹配
    const searchIn = haystack.length === text.length ? haystack : text;
    let from = 0;
    while (hits.length < limit) {
      const idx = searchIn.indexOf(needle, from);
      if (idx < 0) break;
      const endOffset = idx + needle.length;
      hits.push({
        page: page.page,
        start: charIndexAtOffset(offsets, idx),
        end: charIndexEndAtOffset(offsets, text.length, endOffset),
      });
      from = Math.max(endOffset, idx + 1);
    }
    if (hits.length >= limit) break;
  }
  return hits;
}

/** 某字符下标是否落在给定命中范围（供文本层高亮使用）。 */
export function charHighlightState(
  index: number,
  hits: PdfSearchHit[] | undefined,
  activeHit: PdfSearchHit | null | undefined,
): "active" | "hit" | null {
  if (!hits || hits.length === 0) return null;
  if (activeHit && index >= activeHit.start && index < activeHit.end) return "active";
  for (const hit of hits) {
    if (index >= hit.start && index < hit.end) return "hit";
  }
  return null;
}
