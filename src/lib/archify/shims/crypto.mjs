/**
 * archify 浏览器 shim：node:crypto
 *
 * 只有 brand-marks.mjs 的远程品牌图标捕获路径会调用 createHash；本工程不启用
 * 品牌图标，走到这里说明用到了未支持的能力，直接报错而不是静默给出错误结果。
 */
export function createHash(algorithm) {
  throw new Error(`archify 浏览器渲染暂不支持 createHash(${algorithm})`);
}

export default { createHash };
