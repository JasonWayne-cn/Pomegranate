/**
 * 内联 SVG 的多实例隔离与主题标记。
 *
 * archify 输出的 SVG 使用固定 id（arrowhead / grid / node-xxx / archify-diagram-title），
 * 同页渲染两张图时 id 会冲突。这里给每张图的 id 加实例前缀，并同步改写
 * url(#id) / href="#id" / aria-labelledby / aria-describedby 引用。
 */

function escapeRegExp(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/** 给 SVG 根元素写入（或替换）data-theme 属性 */
export function setSvgTheme(svg: string, theme: "light" | "dark"): string {
  return svg.replace(/<svg\b([^>]*)>/, (_match, attrs: string) => {
    const cleaned = attrs.replace(/\sdata-theme="[^"]*"/g, "");
    return `<svg${cleaned} data-theme="${theme}">`;
  });
}

export function namespaceSvg(svg: string, prefix: string): string {
  if (!prefix) return svg;

  const ids = new Set<string>();
  for (const match of svg.matchAll(/\sid="([^"]+)"/g)) ids.add(match[1]);
  if (ids.size === 0) return svg;

  let out = svg;
  for (const id of ids) {
    const escaped = escapeRegExp(id);
    out = out
      .replace(new RegExp(`(\\sid=")${escaped}(")`, "g"), `$1${prefix}-${id}$2`)
      .replace(new RegExp(`(url\\(#)${escaped}(\\))`, "g"), `$1${prefix}-${id}$2`)
      .replace(
        new RegExp(`((?:xlink:)?href="#)${escaped}(")`, "g"),
        `$1${prefix}-${id}$2`,
      );
  }
  // aria-labelledby / aria-describedby 是空格分隔的 id 列表
  out = out.replace(
    /\saria-(labelledby|describedby)="([^"]*)"/g,
    (_match, attr: string, list: string) => {
      const mapped = list
        .split(/\s+/)
        .filter(Boolean)
        .map((token) => (ids.has(token) ? `${prefix}-${token}` : token))
        .join(" ");
      return ` aria-${attr}="${mapped}"`;
    },
  );
  return out;
}
