/**
 * Archify 纯渲染核心（可在主线程或 Web Worker 中运行）。
 *
 * 只复用 archify 的 architecture 渲染器：JSON IR → 自包含 SVG（约 30-40 KB），
 * 不携带 viewer 运行时。vendored 源码由 scripts/vendor-archify.mjs 同步。
 *
 * 注意：`compileArchitecture` 是同步重计算（复杂图可达数秒~十几秒），
 * 浏览器侧请优先使用 `./index` 的 `renderArchitectureSvgAsync`（Worker + 缓存），
 * 只有 Worker 不可用时才回退到这里的同步实现。
 */
import type { ArchifyArchitectureIR } from "./ir";
import { namespaceSvg, setSvgTheme } from "./namespaceSvg";

export type { ArchifyArchitectureIR } from "./ir";
export { namespaceSvg, setSvgTheme } from "./namespaceSvg";

export interface ArchifyRenderOptions {
  theme?: "light" | "dark";
  /** 多图同页时的 id 前缀 */
  namespace?: string;
}

/** vendored 模块里有 `process.env.ARCHIFY_*` 读取；浏览器无 process，补一个空壳 */
function ensureProcessShim(): void {
  const g = globalThis as unknown as { process?: { env?: Record<string, string>; argv?: string[] } };
  if (!g.process) {
    g.process = { env: {}, argv: [] };
  } else if (!g.process.env) {
    g.process.env = {};
  }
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
  out.meta = { ...(out.meta ?? ({} as ArchifyArchitectureIR["meta"])) };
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

function formatDiagnostics(error: unknown): string {
  const anyError = error as { message?: string; archifyDiagnostics?: Array<{ code?: string; message?: string }> };
  const diagnostics = anyError?.archifyDiagnostics;
  if (Array.isArray(diagnostics) && diagnostics.length > 0) {
    return diagnostics
      .slice(0, 5)
      .map((d) => (d.code ? `[${d.code}] ${d.message ?? ""}` : d.message ?? ""))
      .join("；");
  }
  return anyError?.message ?? String(error);
}

/** 渲染 architecture IR 为 SVG 字符串（含实例前缀与主题标记）——同步，慢 */
export async function renderArchitectureSvg(
  ir: ArchifyArchitectureIR,
  options: ArchifyRenderOptions = {},
): Promise<string> {
  ensureProcessShim();
  const architecture = normalizeArchitectureIr(ir);
  const { compileArchitecture } = await import(
    "./vendor/architecture/architecture-compiler.mjs"
  );
  let svg: string;
  try {
    const compiled = compileArchitecture(architecture);
    compiled.validateArchitecture();
    svg = compiled.renderSvg();
  } catch (error) {
    throw new Error(`Archify 渲染失败：${formatDiagnostics(error)}`);
  }
  let result = svg;
  if (options.theme) result = setSvgTheme(result, options.theme);
  if (options.namespace) result = namespaceSvg(result, options.namespace);
  return result;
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
