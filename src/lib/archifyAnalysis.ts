/**
 * Archify 适用性分析的纯前端辅助函数（展示映射与即时检测）。
 *
 * 规则评分唯一来源在 Rust `services/archify_analysis.rs`；这里只负责：
 * - 图型中文名 / 当前应用已支持渲染的图型
 * - 从列表已有 content 即时检测 ```archify 代码块（不依赖先分析）
 * - 把一批分析状态汇总成一行 toast 文案
 */
import type { ArchifyAnalysisStatus } from "@/types";

/** 当前应用已 vendor 渲染器的图型（其余图型仅作为建议/迁移优先级参考） */
export const ARCHIFY_SUPPORTED_DIAGRAM_TYPES = new Set<string>(["architecture"]);

export const ARCHIFY_DIAGRAM_LABELS: Record<string, string> = {
  architecture: "架构",
  workflow: "流程",
  sequence: "时序",
  lifecycle: "状态机",
  erd: "表关系",
  dataflow: "数据流",
  tree: "层级",
  class: "类图",
  timeline: "时间线",
  waterfall: "耗时",
};

export function archifyDiagramLabel(type: string): string {
  return ARCHIFY_DIAGRAM_LABELS[type] ?? type;
}

/**
 * 扫描 Markdown 围栏代码块中的 ```archify（口径与 Rust 规则引擎一致）：
 * 允许 ≤3 个前导空格；``` 或 ~~~ 开头；info string 首词为 archify；
 * 关闭围栏需同字符且长度不短于开启围栏、尾部只允许空白。
 */
export function detectArchifyBlocks(content: string | undefined | null): number {
  if (!content) return 0;
  let open: { char: string; len: number } | null = null;
  let count = 0;
  for (const raw of content.split(/\r?\n/)) {
    const trimmedStart = raw.replace(/^[ \t]+/, "");
    const indent = raw.length - trimmedStart.length;
    let fence: { char: string; len: number; info: string } | null = null;
    if (indent <= 3) {
      const m = /^(`{3,}|~{3,})(.*)$/.exec(trimmedStart);
      if (m) {
        const marks = m[1];
        const info = m[2].trim();
        // 反引号围栏的 info 里不能再出现反引号（CommonMark）
        if (!(marks[0] === "`" && info.includes("`"))) {
          fence = { char: marks[0], len: marks.length, info };
        }
      }
    }
    if (fence) {
      if (!open) {
        open = { char: fence.char, len: fence.len };
        const lang = fence.info.split(/\s+/)[0]?.toLowerCase() ?? "";
        if (lang === "archify") count += 1;
        continue;
      }
      if (fence.char === open.char && fence.len >= open.len && fence.info === "") {
        open = null;
        continue;
      }
    }
  }
  return count;
}

/**
 * 提取所有已闭合的 ```archify 围栏块正文（原始 JSON 文本）。
 * 未闭合的围栏不计入（内容不完整，交给解析错误态处理也无意义）。
 */
export function extractArchifyBlocks(content: string | undefined | null): string[] {
  if (!content) return [];
  const blocks: string[] = [];
  let open: { char: string; len: number; isArchify: boolean; body: string[] } | null = null;
  for (const raw of content.split(/\r?\n/)) {
    const trimmedStart = raw.replace(/^[ \t]+/, "");
    const indent = raw.length - trimmedStart.length;
    let fence: { char: string; len: number; info: string } | null = null;
    if (indent <= 3) {
      const m = /^(`{3,}|~{3,})(.*)$/.exec(trimmedStart);
      if (m) {
        const marks = m[1];
        const info = m[2].trim();
        if (!(marks[0] === "`" && info.includes("`"))) {
          fence = { char: marks[0], len: marks.length, info };
        }
      }
    }
    if (fence) {
      if (!open) {
        const lang = fence.info.split(/\s+/)[0]?.toLowerCase() ?? "";
        open = { char: fence.char, len: fence.len, isArchify: lang === "archify", body: [] };
        continue;
      }
      if (fence.char === open.char && fence.len >= open.len && fence.info === "") {
        if (open.isArchify) blocks.push(open.body.join("\n"));
        open = null;
        continue;
      }
    }
    if (open) open.body.push(raw);
  }
  return blocks;
}

/**
 * 汇总一批刚分析完的状态，生成 toast 文案：
 * `推荐 2 · 可选 1 · 不适合 3 · 不适用 0 · 已有框图 1；建议图型：架构 2、时序 1`
 */
export function summarizeArchifyStatuses(statuses: ArchifyAnalysisStatus[]): string {
  if (statuses.length === 0) return "没有可分析的文档";
  let recommended = 0;
  let maybe = 0;
  let notSuitable = 0;
  let notApplicable = 0;
  let hasArchify = 0;
  const typeCount = new Map<string, number>();

  for (const s of statuses) {
    if (s.has_archify) hasArchify += 1;
    switch (s.suitability) {
      case "recommended":
        recommended += 1;
        break;
      case "maybe":
        maybe += 1;
        break;
      case "not_applicable":
        notApplicable += 1;
        break;
      default:
        notSuitable += 1;
    }
    if (s.suitability === "recommended" || s.suitability === "maybe") {
      for (const t of s.suggested_types ?? []) {
        typeCount.set(t.diagram_type, (typeCount.get(t.diagram_type) ?? 0) + 1);
      }
    }
  }

  const parts = [
    `推荐 ${recommended}`,
    `可选 ${maybe}`,
    `不适合 ${notSuitable}`,
  ];
  if (notApplicable > 0) parts.push(`不适用 ${notApplicable}`);
  parts.push(`已有框图 ${hasArchify}`);

  const topTypes = [...typeCount.entries()]
    .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))
    .slice(0, 3)
    .map(([type, n]) => `${archifyDiagramLabel(type)} ${n}`);
  const typeSuffix = topTypes.length > 0 ? `；建议图型：${topTypes.join("、")}` : "";
  return `分析 ${statuses.length} 篇：${parts.join(" · ")}${typeSuffix}`;
}
