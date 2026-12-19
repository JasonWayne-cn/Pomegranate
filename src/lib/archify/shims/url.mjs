/** archify 浏览器 shim：node:url */
export function fileURLToPath(url) {
  const parsed = url instanceof URL ? url : new URL(String(url));
  return decodeURIComponent(parsed.pathname);
}

export default { fileURLToPath };
