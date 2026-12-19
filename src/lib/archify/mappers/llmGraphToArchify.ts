/**
 * LLM 实体图谱 → Archify architecture IR（静态框图）。
 *
 * 策略：
 * - 按连接度取 top-N 实体做 component，避免几千节点一次塞进框图
 * - 按 entity_type 分组为 boundary（region），同类型聚集
 * - 关系做 connection；仅保留两端都入选的边，自环跳过
 * - 卡片里注明截断信息，不改动 G6 模式的完整数据
 */
import type { LlmGraphData, LlmGraphNode } from "@/types";
import type {
  ArchifyArchitectureIR,
  ArchifyComponent,
  ArchifyComponentType,
  ArchifyConnection,
  ArchifyBoundary,
} from "../ir";

export const ENTITY_TYPE_LABELS: Record<string, string> = {
  artifact: "产物",
  concept: "概念",
  method: "方法",
  data: "数据",
  person: "人物",
  content: "内容",
  organization: "组织",
  event: "事件",
};

const ENTITY_TYPE_COMPONENT: Record<string, ArchifyComponentType> = {
  artifact: "backend",
  concept: "frontend",
  method: "messagebus",
  data: "database",
  person: "external",
  content: "cloud",
  organization: "security",
  event: "messagebus",
};

export interface GraphMappingResult {
  ir: ArchifyArchitectureIR | null;
  totalNodes: number;
  shownNodes: number;
}

function truncate(text: string, max: number): string {
  const clean = text.replace(/\s+/g, " ").trim();
  return clean.length > max ? `${clean.slice(0, max)}…` : clean;
}

function entityTypeLabel(type: string): string {
  return ENTITY_TYPE_LABELS[type] ?? (type || "其他");
}

export function llmGraphToArchify(
  data: LlmGraphData | null | undefined,
  options: { maxNodes?: number; maxEdges?: number; title?: string } = {},
): GraphMappingResult {
  const totalNodes = data?.nodes.length ?? 0;
  if (!data || totalNodes === 0) {
    return { ir: null, totalNodes, shownNodes: 0 };
  }
  const maxNodes = Math.max(1, options.maxNodes ?? 40);
  const maxEdges = Math.max(maxNodes, options.maxEdges ?? maxNodes * 2);

  const sorted = [...data.nodes].sort(
    (a, b) => b.degree - a.degree || b.note_ids.length - a.note_ids.length || a.id - b.id,
  );
  const kept = sorted.slice(0, maxNodes);
  const keptIds = new Set(kept.map((n) => n.id));

  const components: ArchifyComponent[] = kept.map((n: LlmGraphNode) => ({
    id: `e${n.id}`,
    type: ENTITY_TYPE_COMPONENT[n.entity_type] ?? "external",
    label: truncate(n.name, 24),
    sublabel: entityTypeLabel(n.entity_type),
    ...(n.degree >= 5 ? { tag: `连接 ${n.degree}` } : {}),
  }));

  // 同类型实体聚成一个 region；只有一个成员的分组不画框，减少噪声
  const groups = new Map<string, LlmGraphNode[]>();
  for (const node of kept) {
    const key = node.entity_type || "other";
    const list = groups.get(key) ?? [];
    list.push(node);
    groups.set(key, list);
  }
  const boundaries: ArchifyBoundary[] = [...groups.entries()]
    .filter(([, list]) => list.length >= 2)
    .map(([type, list]) => ({
      kind: "region" as const,
      label: `${entityTypeLabel(type)} · ${list.length}`,
      wraps: list.map((n) => `e${n.id}`),
    }));

  const connections: ArchifyConnection[] = [];
  for (let i = 0; i < data.edges.length && connections.length < maxEdges; i += 1) {
    const edge = data.edges[i];
    if (!keptIds.has(edge.source) || !keptIds.has(edge.target)) continue;
    if (edge.source === edge.target) continue;
    const labelSource = (edge.keywords || edge.description || "").trim();
    connections.push({
      id: `rel-${i}`,
      from: `e${edge.source}`,
      to: `e${edge.target}`,
      ...(labelSource ? { label: truncate(labelSource, 18) } : {}),
    });
  }

  const hidden = totalNodes - kept.length;
  const typeSummary = [...groups.entries()]
    .map(([type, list]) => `${entityTypeLabel(type)} ${list.length}`)
    .join(" · ");

  const ir: ArchifyArchitectureIR = {
    schema_version: 1,
    diagram_type: "architecture",
    meta: {
      title: options.title ?? "LLM 知识图谱",
      locale: "zh-CN",
      quality_profile: "showcase",
    },
    layout: { mode: "auto" },
    components,
    boundaries,
    connections,
    cards: [
      {
        dot: "cyan",
        title: "视图说明",
        items: [
          hidden > 0
            ? `按连接度显示前 ${kept.length} / ${totalNodes} 个实体，其余 ${hidden} 个请在「图谱」模式查看`
            : `共 ${totalNodes} 个实体、${data.edges.length} 条关系`,
          `实体类型：${typeSummary}`,
        ],
      },
    ],
  };

  return { ir, totalNodes, shownNodes: kept.length };
}
