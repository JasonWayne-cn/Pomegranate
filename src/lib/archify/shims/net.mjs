/** archify 浏览器 shim：node:net（品牌图标 URL 校验才会调用；这里按非 IP 处理） */
export function isIP() {
  return 0;
}

export default { isIP };
