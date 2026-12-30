import { describe, expect, it } from "vitest";
import type { PdfPagePreview } from "@/lib/api/pptxSpike";
import { buildPdfPageText, charHighlightState, findPdfMatches } from "./pdfSearch";

function page(pageNo: number, text: string): PdfPagePreview {
  const chars = [...text].map((c, i) => ({
    c,
    x: i * 10,
    y: 0,
    w: 10,
    h: 10,
  }));
  return {
    page: pageNo,
    width: 100,
    height: 100,
    png_base64: "",
    page_width: 100,
    page_height: 100,
    chars,
  };
}

describe("buildPdfPageText", () => {
  it("拼接文本并给每个字符记录偏移", () => {
    const { text, offsets } = buildPdfPageText(page(1, "a中b").chars);
    expect(text).toBe("a中b");
    expect(offsets).toEqual([0, 1, 2]);
  });
});

describe("findPdfMatches", () => {
  it("跨页大小写不敏感匹配并映射回字符下标", () => {
    const pages = [page(1, "Hello World hello"), page(2, "HELLO again")];
    const hits = findPdfMatches(pages, "hello");
    expect(hits).toHaveLength(3);
    expect(hits[0]).toEqual({ page: 1, start: 0, end: 5 });
    expect(hits[1]).toEqual({ page: 1, start: 12, end: 17 });
    expect(hits[2]).toEqual({ page: 2, start: 0, end: 5 });
  });

  it("支持中文与重复重叠搜索推进", () => {
    const pages = [page(1, "文档文档")];
    const hits = findPdfMatches(pages, "文档");
    expect(hits).toHaveLength(2);
    expect(hits[0]).toEqual({ page: 1, start: 0, end: 2 });
    expect(hits[1]).toEqual({ page: 1, start: 2, end: 4 });
  });

  it("空查询返回空列表", () => {
    expect(findPdfMatches([page(1, "abc")], "  ")).toEqual([]);
  });

  it("限制返回数量", () => {
    const pages = [page(1, "aaaa")];
    expect(findPdfMatches(pages, "a", 2)).toHaveLength(2);
  });
});

describe("charHighlightState", () => {
  const hits = [{ page: 1, start: 1, end: 3 }];
  it("区分 active / hit / 无高亮", () => {
    expect(charHighlightState(1, hits, hits[0]!)).toBe("active");
    expect(charHighlightState(2, hits, null)).toBe("hit");
    expect(charHighlightState(0, hits, null)).toBeNull();
  });
});
