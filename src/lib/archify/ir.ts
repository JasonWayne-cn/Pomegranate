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
