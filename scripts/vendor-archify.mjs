#!/usr/bin/env node
/**
 * 同步 vendored archify 渲染核心（仅 architecture 依赖闭包）。
 *
 * 用法：
 *   node scripts/vendor-archify.mjs
 *   node scripts/vendor-archify.mjs --source D:/AI/ALL-Agent_Skills/archify/archify
 *
 * 说明：
 * - 从 archify 包内 renderers/ 递归收集 architecture-compiler / architecture-output 的依赖闭包
 * - 复制到 src/lib/archify/vendor/，保持相对目录结构（architecture/*、shared/*）
 * - 把 node:* 内置模块导入改写为 ../shims/*.mjs（浏览器可运行）
 * - 复制 LICENSE / NOTICE / VERSION 与 locale 资源（en / zh-CN / zh-TW）
 * - 上游以本地 skill 目录为准；升级时重跑本脚本并跑 pnpm test
 */
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  statSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";
import { dirname, join, relative, resolve, sep } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const OUT = join(ROOT, "src", "lib", "archify");
const VENDOR = join(OUT, "vendor");
const SHIMS = join(OUT, "shims");

const args = process.argv.slice(2);
const getArg = (name, fallback) => {
  const index = args.indexOf(name);
  return index >= 0 ? args[index + 1] : fallback;
};
const source = resolve(getArg("--source", "D:/AI/ALL-Agent_Skills/archify/archify"));

const ENTRIES = [
  "renderers/architecture/architecture-compiler.mjs",
  "renderers/architecture/architecture-output.mjs",
];

const SHIM_MAP = {
  "node:fs": "fs.mjs",
  "node:url": "url.mjs",
  "node:path": "path.mjs",
  "node:async_hooks": "async-hooks.mjs",
  "node:crypto": "crypto.mjs",
  "node:net": "net.mjs",
};

// locale 资源：复制上游 locales/ 下全部 .json（manifest + 所有内置目录）

function fail(message) {
  console.error(`[archify-vendor] ${message}`);
  process.exit(1);
}

if (!existsSync(join(source, "package.json")) || !existsSync(join(source, "renderers"))) {
  fail(`找不到 archify 源码：${source}（需要包含 package.json 与 renderers/ 的 archify 包目录）`);
}
if (!existsSync(SHIMS)) {
  fail(`缺少浏览器 shim 目录：${SHIMS}（shim 是手写维护的，不会被本脚本生成）`);
}

const pkg = JSON.parse(readFileSync(join(source, "package.json"), "utf8"));
const IMPORT_RE = /^\s*(?:import|export)\s+(?:[^'"]*?\s+from\s+)?['"]([^'"]+)['"]/gm;

function resolveImport(fromFile, spec) {
  if (!spec.startsWith(".")) return null;
  let candidate = resolve(dirname(fromFile), spec);
  if (!existsSync(candidate)) candidate += ".mjs";
  if (!existsSync(candidate) || !statSync(candidate).isFile()) {
    fail(`${fromFile} 的导入无法解析：${spec}`);
  }
  return candidate;
}

/** 收集依赖闭包（绝对路径 → 相对 renderers/ 的路径） */
function collectClosure() {
  const seen = new Map();
  const queue = ENTRIES.map((entry) => {
    const abs = join(source, entry);
    if (!existsSync(abs)) fail(`缺少入口：${abs}`);
    return abs;
  });
  while (queue.length) {
    const file = queue.pop();
    if (seen.has(file)) continue;
    const rel = relative(join(source, "renderers"), file).split(sep).join("/");
    seen.set(file, rel);
    const text = readFileSync(file, "utf8");
    IMPORT_RE.lastIndex = 0;
    let match;
    while ((match = IMPORT_RE.exec(text))) {
      const target = resolveImport(file, match[1]);
      if (target) queue.push(target);
    }
  }
  return [...seen.entries()].sort((a, b) => a[1].localeCompare(b[1]));
}

function rewriteNodeImports(file, text) {
  return text.replace(
    /(from\s+['"])(node:[a-z_]+)(['"])/g,
    (whole, before, spec, after) => {
      const shim = SHIM_MAP[spec];
      if (!shim) fail(`${file} 使用了未提供 shim 的模块：${spec}`);
      let rel = relative(dirname(file), join(SHIMS, shim)).split(sep).join("/");
      if (!rel.startsWith(".")) rel = `./${rel}`;
      return `${before}${rel}${after}`;
    },
  );
}

/**
 * 浏览器兼容补丁：上游 shared/diagnostics.mjs 在模块顶层构造 SharedArrayBuffer，
 * 非 cross-origin isolated 的 WebView 会直接抛 "SharedArrayBuffer is not defined"。
 * 改成惰性创建 + 能力探测；Atomics.wait 仅在 Node stderr 背压时使用，浏览器跳过即可。
 */
function patchBrowserDiagnostics(rel, text) {
  if (rel !== "shared/diagnostics.mjs") return text;
  const legacy = "const readerSignal = new Int32Array(new SharedArrayBuffer(4));";
  if (!text.includes(legacy)) return text;
  return text
    .replace(
      legacy,
      "let readerSignal = null;",
    )
    .replace(
      "  Atomics.wait(readerSignal, 0, 0, 1);",
      [
        "  if (!readerSignal) {",
        "    if (typeof SharedArrayBuffer === \"undefined\" || typeof Atomics === \"undefined\" || typeof Atomics.wait !== \"function\") return;",
        "    try { readerSignal = new Int32Array(new SharedArrayBuffer(4)); } catch { return; }",
        "  }",
        "  try { Atomics.wait(readerSignal, 0, 0, 1); } catch { /* main-thread browser disallows Atomics.wait */ }",
      ].join("\n"),
    );
}

function cleanVendorRenderers() {
  for (const sub of ["architecture", "shared"]) {
    const dir = join(VENDOR, sub);
    if (!existsSync(dir)) continue;
    for (const name of readdirSync(dir)) {
      if (name.endsWith(".mjs")) unlinkSync(join(dir, name));
    }
  }
}

const closure = collectClosure();
console.log(`[archify-vendor] archify ${pkg.version}，${closure.length} 个模块`);

mkdirSync(VENDOR, { recursive: true });
cleanVendorRenderers();

for (const [abs, rel] of closure) {
  const dest = join(VENDOR, rel);
  mkdirSync(dirname(dest), { recursive: true });
  const rewritten = patchBrowserDiagnostics(
    rel,
    rewriteNodeImports(dest, readFileSync(abs, "utf8")),
  );
  writeFileSync(dest, rewritten, "utf8");
}

// 授权与版本标记
for (const name of ["LICENSE", "NOTICE"]) {
  const src = join(source, name);
  if (existsSync(src)) copyFileSync(src, join(VENDOR, name));
}
writeFileSync(join(VENDOR, "VERSION"), `archify ${pkg.version}\n`, "utf8");

// locale 资源：i18n 运行时按需读取；未复制的语言由 fs shim 回退为空目录（走英文）
const localeDir = join(VENDOR, "locales");
mkdirSync(localeDir, { recursive: true });
const localeFiles = readdirSync(join(source, "locales")).filter((name) => name.endsWith(".json"));
for (const name of localeFiles) {
  copyFileSync(join(source, "locales", name), join(localeDir, name));
}
for (const name of readdirSync(localeDir)) {
  if (name.endsWith(".json") && !localeFiles.includes(name)) unlinkSync(join(localeDir, name));
}

/**
 * 生成独立 SVG 样式表：
 * raw renderSvg() 只有动态规则，`.c-* / .t-* / .a-* / .m-*` 的基础样式与主题变量在
 * viewer CSS 里。用上游 svg-bake 的提取逻辑生成 classic 预设 + 明暗两套规则，
 * 选择器统一收敛到 .archify-diagram-host 下，避免与项目样式互相污染。
 */
async function generateSvgCss() {
  const bake = await import(
    pathToFileURL(join(source, "renderers", "shared", "svg-bake.mjs")).href
  );
  const styles = bake.loadViewerStyles();
  const splitTopLevel = (text, delimiter) => {
    const parts = [];
    let depth = 0;
    let start = 0;
    for (let i = 0; i < text.length; i += 1) {
      const ch = text[i];
      if (ch === "(" || ch === "[") depth += 1;
      else if (ch === ")" || ch === "]") depth -= 1;
      else if (ch === delimiter && depth === 0) {
        parts.push(text.slice(start, i));
        start = i + 1;
      }
    }
    parts.push(text.slice(start));
    return parts;
  };
  const scopeSelector = (selector, theme) =>
    splitTopLevel(selector, ",")
      .map((part) => `.archify-diagram-host[data-theme="${theme}"] ${part.trim()}`)
      .join(", ");

  const blocks = ["/* 由 scripts/vendor-archify.mjs 生成，勿手改 */"];
  for (const theme of ["dark", "light"]) {
    const preset = "classic";
    const variables = bake.resolveThemeVariables(styles.rules, { theme, preset });
    const variableBlock = [...variables]
      .map(([name, value]) => `${name}: ${value};`)
      .join(" ");
    blocks.push(`.archify-diagram-host[data-theme="${theme}"] { ${variableBlock} }`);
    const rules = bake.collectSvgRules(styles.rules, { theme, preset, variables });
    for (const rule of rules) {
      const brace = rule.indexOf("{");
      if (brace < 0) continue;
      blocks.push(`${scopeSelector(rule.slice(0, brace), theme)} ${rule.slice(brace)}`);
    }
  }
  const cssPath = join(VENDOR, "archify-svg.css");
  writeFileSync(cssPath, `${blocks.join("\n")}\n`, "utf8");
  console.log(`[archify-vendor] 生成 SVG 样式表：${cssPath}`);
}

await generateSvgCss();

// 给 tsc 的声明（vendored .mjs 不上 TS 类型检查，只声明我们调用的入口）
writeFileSync(
  join(VENDOR, "architecture", "architecture-compiler.d.mts"),
  `export interface ArchifyCompiledArchitecture {
  validateArchitecture: (...args: unknown[]) => void;
  renderSvg: (repairLegend?: unknown) => string;
  renderLegend: (repairLegend?: unknown) => string;
  buildLayoutReport: () => unknown;
  hasVisibleLegend: () => boolean;
}

export function compileArchitecture(arch: unknown): ArchifyCompiledArchitecture;
`,
  "utf8",
);

console.log(`[archify-vendor] 已写入 ${VENDOR}`);
console.log(`[archify-vendor] 下一步：pnpm vitest run src/lib/archify`);
