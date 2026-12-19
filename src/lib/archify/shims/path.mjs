/** archify 浏览器 shim：node:path（仅覆盖 diagnostics 用到的最小面） */
export function resolve(...parts) {
  return parts.filter(Boolean).join("/").replace(/\/+/g, "/");
}

export function dirname(p) {
  const s = String(p);
  const i = s.lastIndexOf("/");
  return i > 0 ? s.slice(0, i) : ".";
}

export default { resolve, dirname };
