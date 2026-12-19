/**
 * archify 浏览器 shim：node:fs
 *
 * 渲染器只在 i18n.mjs 里用 readFileSync 读取 locales/*.json；这里改为读取
 * 打包时静态导入的 locale 数据（vendor/locales 下的全部 json，含 manifest）。
 */
const MODULES = import.meta.glob("../vendor/locales/*.json", {
  eager: true,
  import: "default",
});

/** @type {Record<string, unknown>} */
const FILES = {};
for (const [modulePath, data] of Object.entries(MODULES)) {
  const name = modulePath.split("/").pop();
  if (name) FILES[name] = data;
}

export function readFileSync(filePath) {
  const name = String(filePath).split(/[\\/]/).pop() ?? "";
  const data = FILES[name];
  if (data !== undefined) return JSON.stringify(data);
  // manifest 里登记但未复制的语言：返回空目录 → i18n 回退英文
  if (name.endsWith(".json")) return "{}";
  throw new Error(`archify 浏览器渲染无法读取文件：${filePath}`);
}

/** diagnostics.mjs 的诊断边界会写 stderr；浏览器里无操作 */
export function writeSync() {
  return 0;
}

export default { readFileSync, writeSync };
