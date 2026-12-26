/**
 * 解析 Markdown 正文里的本地文件链接（相对路径）。
 *
 * 场景：把外部 Markdown（如仓库 `docs/README.md`）通过「关联打开 / 加入文档库」
 * 导入后，正文里的 `[architecture.md](./architecture.md)` 这类相对链接过去被直接
 * 交给 `openPath`，相对路径无法解析 → 点击报「打开失败」。
 *
 * 这里按文档关联的源文件 `source_file_path` 所在目录解析成绝对路径，并处理：
 * - `%20` 等 URL 编码
 * - `../` 与 `.`
 * - `?query` / `#hash`
 * - Windows 盘符、UNC 路径与 canonicalize 的 `\\?\` 前缀
 */

const SCHEME_RE = /^[a-zA-Z][a-zA-Z0-9+.-]*:/;

/** 是否是需要按「当前文档所在目录」解析的相对文件链接 */
export function isRelativeFileHref(href: string): boolean {
  const h = href.trim();
  if (!h || h.startsWith("#")) return false;
  // http: / mailto: / kb-asset: / file: / data: / javascript: / Windows 盘符 C:
  if (SCHEME_RE.test(h)) return false;
  // 已带根路径 / UNC 的绝对路径，不需要相对解析
  if (h.startsWith("/") || h.startsWith("\\")) return false;
  return true;
}

/** 去掉 Windows canonicalize 可能带上的扩展路径前缀（`\\?\` / `\\?\UNC\`） */
export function stripWindowsExtendedPrefix(path: string): string {
  if (path.startsWith("\\\\?\\UNC\\")) return "\\\\" + path.slice(8);
  if (path.startsWith("\\\\?\\")) return path.slice(4);
  return path;
}

/** 链接里的路径部分：去掉 `#hash` / `?query` 并做 URL 解码 */
function decodeLinkPath(href: string): string {
  const raw = href.trim().split(/[?#]/, 1)[0] ?? "";
  try {
    return decodeURIComponent(raw);
  } catch {
    return raw;
  }
}

interface BaseDir {
  prefix: string;
  sep: "/" | "\\";
  parts: string[];
}

/** 取源文件所在目录（去掉文件名），只接受绝对路径 */
function splitBaseDir(sourceFilePath: string): BaseDir | null {
  const p = stripWindowsExtendedPrefix(sourceFilePath.trim());
  const drive = p.match(/^([a-zA-Z]:)[\\/](.*)$/);
  if (drive) {
    const parts = drive[2].split(/[\\/]+/).filter(Boolean);
    parts.pop(); // 去掉文件名
    return { prefix: `${drive[1]}\\`, sep: "\\", parts };
  }
  if (p.startsWith("\\\\")) {
    const rest = p.slice(2).split(/[\\/]+/).filter(Boolean);
    const server = rest.shift();
    const share = rest.shift();
    if (!server || !share) return null;
    rest.pop();
    return { prefix: `\\\\${server}\\${share}\\`, sep: "\\", parts: rest };
  }
  if (p.startsWith("/")) {
    const parts = p.split("/").filter(Boolean);
    parts.pop();
    return { prefix: "/", sep: "/", parts };
  }
  return null;
}

/**
 * 把相对链接解析为绝对文件路径；无法解析时返回 null。
 *
 * @param href Markdown 中链接的 href（如 `./architecture.md`、`./A%20B.md`）
 * @param sourceFilePath 当前文档关联的源文件绝对路径（如 `C:\repo\docs\README.md`）
 */
export function resolveRelativeFileHref(
  href: string,
  sourceFilePath: string | null | undefined,
): string | null {
  if (!sourceFilePath) return null;
  if (!isRelativeFileHref(href)) return null;
  const base = splitBaseDir(sourceFilePath);
  if (!base) return null;

  const parts = [...base.parts];
  for (const seg of decodeLinkPath(href).split(/[\\/]+/)) {
    if (!seg || seg === ".") continue;
    if (seg === "..") {
      if (parts.length > 0) parts.pop();
      continue;
    }
    parts.push(seg);
  }
  return base.prefix + parts.join(base.sep);
}

/** 目标是否是可在应用内打开的 Markdown / 纯文本文件 */
export function isMarkdownLikeFile(path: string): boolean {
  return /\.(md|markdown|txt)$/i.test(path.trim());
}
