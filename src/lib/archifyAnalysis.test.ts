import { describe, expect, it } from "vitest";
import type { ArchifyAnalysisStatus } from "@/types";
import {
  ARCHIFY_SUPPORTED_DIAGRAM_TYPES,
  archifyDiagramLabel,
  detectArchifyBlocks,
  extractArchifyBlocks,
  summarizeArchifyStatuses,
} from "./archifyAnalysis";

function status(
  partial: Partial<ArchifyAnalysisStatus>,
): ArchifyAnalysisStatus {
  return {
    note_id: 1,
    has_archify: false,
    archify_block_count: 0,
    suitability: "not_suitable",
    score: 0,
    suggested_types: [],
    reasons: [],
    is_stale: false,
    engine_version: "rules-v1",
    analyzed_at: "2026-12-20 10:00:00",
    ...partial,
  };
}

describe("detectArchifyBlocks", () => {
  it("统计 ```archify 与 ~~~archify 围栏数量", () => {
    const md = [
      "# 标题",
      "```archify",
      "{}",
      "```",
      "~~~archify title=\"x\"",
      "{}",
      "~~~",
      "```json",
      "{}",
      "```",
    ].join("\n");
    expect(detectArchifyBlocks(md)).toBe(2);
  });

  it("忽略缩进超过 3 空格与非 archify 语言", () => {
    expect(detectArchifyBlocks("    ```archify\n{}\n    ```")).toBe(0);
    expect(detectArchifyBlocks("```mermaid\nflowchart TD\n```")).toBe(0);
    expect(detectArchifyBlocks("")).toBe(0);
    expect(detectArchifyBlocks(null)).toBe(0);
  });

  it("未闭合围栏不产生关闭误判", () => {
    const md = "```archify\n{}\n```archify\n{}";
    expect(detectArchifyBlocks(md)).toBe(1);
  });
});

describe("extractArchifyBlocks", () => {
  it("提取已闭合 archify 围栏正文并忽略其他语言", () => {
    const md = [
      "# t",
      "```json",
      '{"not":"archify"}',
      "```",
      "```archify",
      '{"schema_version":1}',
      "```",
      "~~~archify",
      "{}",
      "~~~",
    ].join("\n");
    expect(extractArchifyBlocks(md)).toEqual([
      '{"schema_version":1}',
      "{}",
    ]);
  });

  it("忽略未闭合的 archify 围栏", () => {
    expect(extractArchifyBlocks("```archify\n{\"a\":1}")).toEqual([]);
    expect(extractArchifyBlocks(null)).toEqual([]);
  });
});

describe("summarizeArchifyStatuses", () => {
  it("汇总等级、已有框图与建议图型分布", () => {
    const text = summarizeArchifyStatuses([
      status({
        note_id: 1,
        has_archify: true,
        suitability: "recommended",
        suggested_types: [
          { diagram_type: "architecture", score: 90 },
          { diagram_type: "sequence", score: 40 },
        ],
      }),
      status({
        note_id: 2,
        suitability: "recommended",
        suggested_types: [{ diagram_type: "architecture", score: 80 }],
      }),
      status({ note_id: 3, suitability: "maybe", suggested_types: [{ diagram_type: "sequence", score: 50 }] }),
      status({ note_id: 4, suitability: "not_suitable" }),
      status({ note_id: 5, suitability: "not_applicable" }),
    ]);
    expect(text).toContain("分析 5 篇");
    expect(text).toContain("推荐 2");
    expect(text).toContain("可选 1");
    expect(text).toContain("不适合 1");
    expect(text).toContain("不适用 1");
    expect(text).toContain("已有框图 1");
    expect(text).toContain("建议图型：架构 2、时序 2");
  });

  it("空列表与图型标签/支持集合", () => {
    expect(summarizeArchifyStatuses([])).toBe("没有可分析的文档");
    expect(archifyDiagramLabel("erd")).toBe("表关系");
    expect(archifyDiagramLabel("unknown-type")).toBe("unknown-type");
    expect(ARCHIFY_SUPPORTED_DIAGRAM_TYPES.has("architecture")).toBe(true);
    expect(ARCHIFY_SUPPORTED_DIAGRAM_TYPES.has("sequence")).toBe(false);
  });
});
