/**
 * 文档关系图谱（规则关系）→ Archify architecture IR（静态框图）。
 *
 * 策略：
 * - 文档按链接数取 top-N 作为 component；置顶/日记用不同类型区分
 * - 文件夹作为 boundary（region），包裹归属其中的入选文档
 * - 双链作为 connection（emphasis），文件夹归属/父子关系体现在分组上
 */
import type { GraphData, GraphNode } from "@/types";
import type {
  ArchifyArchitectureIR,
  ArchifyBoundary,
  ArchifyComponent,
  ArchifyConnection,
} from "../ir";
import type { GraphMappingResult } from "./llmGraphToArchify";

function truncate(text: string, max: number): string {
  const clean = text.replace(/\s+/g, " ").trim();
  return clean.length > max ? `${clean.slice(0, max)}…` : clean;
}

export function noteGraphToArchify(
  data: GraphData | null | undefined,
  options: { maxNodes?: number; maxEdges?: number; title?: string } = {},
): GraphMappingResult {
  const totalNodes = data?.nodes.length ?? 0;
  if (!data || totalNodes === 0) {
    return { ir: null, totalNodes, shownNodes: 0 };
  }

  const notes = data.nodes.filter((n) => n.node_type === "note");
  const folders = data.nodes.filter((n) => n.node_type === "folder");
  const maxNodes = Math.max(1, options.maxNodes ?? 40);
  const maxEdges = Math.max(maxNodes, options.maxEdges ?? maxNodes * 2);

  const sortedNotes = [...notes].sort(
    (a, b) =>
      b.link_count - a.link_count ||
      Number(b.is_pinned) - Number(a.is_pinned) ||
      a.id - b.id,
  );
  const keptNotes = sortedNotes.slice(0, maxNodes);
  const keptNotesById = new Map(keptNotes.map((n) => [n.id, n]));
  const keptIds = new Set<string>(keptNotes.map((n) => `n${n.id}`));

  const components: ArchifyComponent[] = keptNotes.map((n) => ({
    id: `n${n.id}`,
    type: n.is_pinned ? "security" : n.is_daily ? "frontend" : "backend",
    label: truncate(n.title, 22),
    sublabel: n.is_pinned ? "置顶" : n.is_daily ? "日记" : `链接 ${n.link_count}`,
    ...(n.link_count >= 5 ? { tag: `链接 ${n.link_count}` } : {}),
  }));

  // 没有文档时退化为展示文件夹
  if (components.length === 0) {
    for (const folder of folders.slice(0, maxNodes)) {
      components.push({
        id: `f${folder.id}`,
        type: "cloud",
        label: truncate(folder.title, 22),
        sublabel: "文件夹",
      });
      keptIds.add(`f${folder.id}`);
    }
  }

  // 文件夹归属：folder_note 边的 source 是文件夹、target 是文档
  const folderById = new Map(folders.map((f) => [f.id, f]));
  const notesByFolder = new Map<number, GraphNode[]>();
  for (const edge of data.edges) {
    if (edge.edge_type !== "folder_note") continue;
    const note = keptNotesById.get(edge.target);
    if (!note || !folderById.has(edge.source)) continue;
    const list = notesByFolder.get(edge.source) ?? [];
    list.push(note);
    notesByFolder.set(edge.source, list);
  }
  const boundaries: ArchifyBoundary[] = [...notesByFolder.entries()].map(
    ([folderId, list]) => ({
      kind: "region" as const,
      label: truncate(folderById.get(folderId)?.title ?? `文件夹 #${folderId}`, 20),
      wraps: list.map((n) => `n${n.id}`),
    }),
  );

  const connections: ArchifyConnection[] = [];
  for (let i = 0; i < data.edges.length && connections.length < maxEdges; i += 1) {
    const edge = data.edges[i];
    if (edge.edge_type !== "link") continue;
    const source = `n${edge.source}`;
    const target = `n${edge.target}`;
    if (!keptIds.has(source) || !keptIds.has(target) || source === target) continue;
    connections.push({ id: `link-${i}`, from: source, to: target });
  }

  const hiddenNotes = notes.length - keptNotes.length;
  const keptFolders = new Set(
    boundaries.flatMap((b) => b.wraps),
  ).size;

  const ir: ArchifyArchitectureIR = {
    schema_version: 1,
    diagram_type: "architecture",
    meta: {
      title: options.title ?? "文档关系",
      locale: "zh-CN",
      quality_profile: "showcase",
    },
    layout: { mode: "auto" },
    components,
    boundaries,
    connections,
    cards: [
      {
        dot: "emerald",
        title: "视图说明",
        items: [
          hiddenNotes > 0
            ? `按链接数显示前 ${keptNotes.length} / ${notes.length} 篇文档，其余 ${hiddenNotes} 篇请在「图谱」模式查看`
            : `共 ${notes.length} 篇文档、${data.edges.filter((e) => e.edge_type === "link").length} 条双链`,
          folders.length > 0
            ? `按文件夹分组：${boundaries.length} 个分组、${keptFolders} 篇有归属文档`
            : "未按文件夹分组",
        ],
      },
    ],
  };

  return { ir, totalNodes: notes.length || totalNodes, shownNodes: keptNotes.length || components.length };
}
