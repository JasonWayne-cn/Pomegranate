/**
 * Archify Architecture IR 的 TypeScript 类型（对齐 archify 3.3.5
 * schemas/architecture.schema.json + common.schema.json 的子集）。
 *
 * 只声明本项目会生成/消费的字段；展示渲染时仍由 vendored 渲染器做完整校验。
 */

export type ArchifyComponentType =
  | "frontend"
  | "backend"
  | "database"
  | "cloud"
  | "security"
  | "messagebus"
  | "external";

export type ArchifyBoundaryKind = "region" | "security-group";

export type ArchifyConnectionVariant =
  | "default"
  | "emphasis"
  | "security"
  | "dashed";

export interface ArchifyComponent {
  id: string;
  type: ArchifyComponentType;
  label: string;
  sublabel?: string;
  /** 右上角小标签（如「推荐」「高频」） */
  tag?: string;
  emphasis?: boolean;
}

export interface ArchifyBoundary {
  kind: ArchifyBoundaryKind;
  label: string;
  wraps: string[];
}

export interface ArchifyConnection {
  id?: string;
  from: string;
  to: string;
  label?: string;
  variant?: ArchifyConnectionVariant;
}

export interface ArchifyCard {
  dot?: string;
  title: string;
  items: string[];
}

export interface ArchifyArchitectureMeta {
  title: string;
  output?: string;
  locale?: string;
  subtitle?: string;
  quality_profile?: "standard" | "showcase";
  visual_preset?: string;
  [key: string]: unknown;
}

export interface ArchifyArchitectureLayout {
  mode: "auto" | "grid";
  origin?: [number, number];
  cols?: number;
  gapX?: number;
  gapY?: number;
  cellW?: number;
  cellH?: number;
}

export interface ArchifyArchitectureIR {
  schema_version: 1;
  diagram_type: "architecture";
  meta: ArchifyArchitectureMeta;
  layout?: ArchifyArchitectureLayout;
  components: ArchifyComponent[];
  boundaries?: ArchifyBoundary[];
  connections?: ArchifyConnection[];
  cards?: ArchifyCard[];
}

/** 规范化 IR（补齐默认值、清掉 auto 布局下的手工坐标），返回可独立使用的副本 */
export function normalizeArchitectureIr(
  ir: ArchifyArchitectureIR,
): ArchifyArchitectureIR {
  const out = JSON.parse(JSON.stringify(ir)) as ArchifyArchitectureIR;
  out.schema_version = 1;
  out.diagram_type = "architecture";
  if (!out.components || !Array.isArray(out.components) || out.components.length === 0) {
    throw new Error("Archify 框图至少需要一个组件（components）");
  }
  out.meta = { ...(out.meta ?? ({} as ArchifyArchitectureMeta)) };
  if (!out.meta.title) out.meta.title = "Archify Diagram";
  if (!out.meta.output) out.meta.output = "inline.html";
  if (!out.meta.locale) out.meta.locale = "zh-CN";
  if (!out.meta.quality_profile) out.meta.quality_profile = "showcase";
  // 独立 CSS 只生成了 classic 预设，强制统一避免样式缺失
  out.meta.visual_preset = "classic";
  if (!out.layout) out.layout = { mode: "auto" };
  if (out.layout.mode === "auto") {
    for (const component of out.components) {
      delete (component as unknown as Record<string, unknown>).row;
      delete (component as unknown as Record<string, unknown>).col;
    }
  }
  return out;
}

/** 解析笔记里 ```archify 代码块的 JSON 源码 */
export function parseArchifySource(source: string): ArchifyArchitectureIR {
  let parsed: unknown;
  try {
    parsed = JSON.parse(source);
  } catch (error) {
    throw new Error(`JSON 解析失败：${error instanceof Error ? error.message : String(error)}`);
  }
  if (!parsed || typeof parsed !== "object") {
    throw new Error("archify 代码块需要一个 JSON 对象");
  }
  const ir = parsed as Partial<ArchifyArchitectureIR>;
  if (ir.diagram_type && ir.diagram_type !== "architecture") {
    throw new Error(`暂只支持 architecture 类型，收到：${String(ir.diagram_type)}`);
  }
  return parsed as ArchifyArchitectureIR;
}
