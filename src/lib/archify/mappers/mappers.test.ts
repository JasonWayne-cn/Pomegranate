import { describe, expect, it } from "vitest";
import type { GraphData, LlmGraphData } from "@/types";
import { renderArchitectureSvg } from "../renderCore";
import { llmGraphToArchify } from "./llmGraphToArchify";
import { noteGraphToArchify } from "./noteGraphToArchify";

function llmFixture(): LlmGraphData {
  return {
    note_count: 2,
    note_titles: ["A", "B"],
    nodes: [
      { id: 1, name: "检索增强", entity_type: "concept", description: "", note_ids: [1, 2], degree: 3 },
      { id: 2, name: "SQLite", entity_type: "data", description: "", note_ids: [1], degree: 2 },
      { id: 3, name: "BM25", entity_type: "method", description: "", note_ids: [2], degree: 1 },
      { id: 4, name: "知识图谱", entity_type: "concept", description: "", note_ids: [1], degree: 1 },
      { id: 5, name: "孤立实体", entity_type: "person", description: "", note_ids: [2], degree: 0 },
    ],
    edges: [
      { source: 1, target: 2, description: "使用", keywords: "检索", note_ids: [1] },
      { source: 1, target: 3, description: "算法", keywords: "召回", note_ids: [2] },
      { source: 2, target: 5, description: "关联", keywords: "", note_ids: [2] },
      { source: 1, target: 1, description: "自环", keywords: "", note_ids: [] },
      { source: 3, target: 4, description: "*", keywords: "", note_ids: [] },
    ],
  };
}

function ruleFixture(): GraphData {
  return {
    nodes: [
      { id: 1, title: "文档一", node_type: "note", is_daily: false, is_pinned: true, tag_count: 1, link_count: 5, color: null },
      { id: 2, title: "文档二", node_type: "note", is_daily: true, is_pinned: false, tag_count: 0, link_count: 1, color: null },
      { id: 3, title: "文档三", node_type: "note", is_daily: false, is_pinned: false, tag_count: 0, link_count: 0, color: null },
      { id: 10, title: "研究", node_type: "folder", is_daily: false, is_pinned: false, tag_count: 0, link_count: 0, color: null },
      { id: 11, title: "日记夹", node_type: "folder", is_daily: false, is_pinned: false, tag_count: 0, link_count: 0, color: null },
    ],
    edges: [
      { source: 1, target: 2, edge_type: "link" },
      { source: 2, target: 1, edge_type: "link" },
      { source: 1, target: 3, edge_type: "link" },
      { source: 10, target: 1, edge_type: "folder_note" },
      { source: 10, target: 2, edge_type: "folder_note" },
      { source: 11, target: 3, edge_type: "folder_note" },
      { source: 10, target: 11, edge_type: "folder_child" },
    ],
  };
}

describe("图谱 → Archify IR mapper", () => {
  it("LLM 图谱：按连接度截断、按类型分组、保留两端入选的边", () => {
    const mapped = llmGraphToArchify(llmFixture(), { maxNodes: 4 });
    expect(mapped.totalNodes).toBe(5);
    expect(mapped.shownNodes).toBe(4);
    const ir = mapped.ir!;
    expect(ir.components.map((c) => c.id)).toEqual(["e1", "e2", "e3", "e4"]);
    expect(ir.components[0].type).toBe("frontend");
    expect(ir.boundaries).toEqual([
      { kind: "region", label: "概念 · 2", wraps: ["e1", "e4"] },
    ]);
    // 自环跳过；e3-e4 两端入选保留；e2-e5 另一端未入选丢弃
    expect(ir.connections?.map((c) => `${c.from}->${c.to}`)).toEqual([
      "e1->e2",
      "e1->e3",
      "e3->e4",
    ]);
    expect(ir.cards?.[0].items[0]).toContain("4 / 5");
  });

  it("文档关系：文件夹成 region、置顶/日记分类、目录归属边不生成连线", () => {
    const mapped = noteGraphToArchify(ruleFixture(), { maxNodes: 40 });
    const ir = mapped.ir!;
    expect(ir.components.map((c) => c.id)).toEqual(["n1", "n2", "n3"]);
    expect(ir.components[0].type).toBe("security");
    expect(ir.components[1].type).toBe("frontend");
    expect(ir.boundaries).toEqual([
      { kind: "region", label: "研究", wraps: ["n1", "n2"] },
      { kind: "region", label: "日记夹", wraps: ["n3"] },
    ]);
    expect(ir.connections).toHaveLength(3);
    expect(ir.connections?.every((c) => c.from.startsWith("n") && c.to.startsWith("n"))).toBe(true);
  });

  it("截断时给出提示并允许空数据", () => {
    const mapped = noteGraphToArchify(ruleFixture(), { maxNodes: 2 });
    expect(mapped.shownNodes).toBe(2);
    expect(mapped.totalNodes).toBe(3);
    expect(mapped.ir?.cards?.[0].items[0]).toContain("2 / 3");
    expect(llmGraphToArchify(null).ir).toBeNull();
    expect(noteGraphToArchify({ nodes: [], edges: [] }).ir).toBeNull();
  });

  it(
    "mapper 输出能通过 archify 渲染器校验并渲染出 SVG",
    async () => {
      const llm = llmGraphToArchify(llmFixture()).ir!;
      const rule = noteGraphToArchify(ruleFixture()).ir!;
      const svgLlm = await renderArchitectureSvg(llm, { theme: "dark", namespace: "llm" });
      const svgRule = await renderArchitectureSvg(rule, { theme: "light", namespace: "rule" });
      expect(svgLlm).toContain('data-node-id="e1"');
      expect(svgRule).toContain('data-node-id="n1"');
    },
    30000,
  );
});
