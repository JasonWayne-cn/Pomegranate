/**
 * Archify 纯渲染核心（在 Web Worker 中运行；主线程请走 `./index` 的异步入口）。
 *
 * 只复用 archify 的 architecture 渲染器：JSON IR → 自包含 SVG（约 30-40 KB），
 * 不携带 viewer 运行时。vendored 源码由 scripts/vendor-archify.mjs 同步。
 *
 * 注意：`compileArchitecture` 是同步重计算（复杂图可达数秒~十几秒），
 * 只能由 Worker 引入，避免该编译器再被主 bundle 打一份。
 */
import { normalizeArchitectureIr, type ArchifyArchitectureIR } from "./ir";
import { namespaceSvg, setSvgTheme } from "./namespaceSvg";

export type { ArchifyArchitectureIR } from "./ir";
export { namespaceSvg, setSvgTheme } from "./namespaceSvg";
export { normalizeArchitectureIr, parseArchifySource } from "./ir";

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
