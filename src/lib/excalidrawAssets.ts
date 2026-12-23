/**
 * 白板（Excalidraw）字体资源路径解析。
 *
 * 生产包不再内嵌 Xiaolai 中文字体（约 12 MB），改为可选组件安装到应用数据目录；
 * 其他拉丁字体仍由 `public/excalidraw/fonts` 打进安装包。Excalidraw 支持
 * `EXCALIDRAW_ASSET_PATH` 为数组：按顺序尝试每个基址，因此组件已安装时把
 * asset 协议目录排在 `/excalidraw/` 之前即可同时覆盖两者。
 */
import { convertFileSrc } from "@tauri-apps/api/core";
import { componentApi } from "@/lib/api";

export interface ExcalidrawAssetState {
  hasZhFonts: boolean;
}

type WindowWithAssetPath = Window & {
  EXCALIDRAW_ASSET_PATH?: string | string[];
};

let statePromise: Promise<ExcalidrawAssetState> | null = null;

function joinFsPath(dir: string, rel: string): string {
  const sep = dir.includes("\\") ? "\\" : "/";
  return `${dir.replace(/[\\/]+$/, "")}${sep}${rel.split("/").join(sep)}`;
}

async function resolveAssetPath(): Promise<ExcalidrawAssetState> {
  const win = window as WindowWithAssetPath;
  let dir: string | null = null;
  try {
    dir = await componentApi.whiteboardFontsDir();
  } catch (e) {
    console.warn("[excalidraw] 读取白板字体组件目录失败:", e);
  }

  if (dir) {
    // convertFileSrc 对整个路径编码；用探针文件名反推出编码后的目录前缀
    const probeName = "__probe__.woff2";
    const probeUrl = convertFileSrc(
      joinFsPath(dir, `fonts/Xiaolai/${probeName}`),
    );
    const base = probeUrl.endsWith(probeName)
      ? probeUrl.slice(0, probeUrl.length - probeName.length)
      : convertFileSrc(dir);
    win.EXCALIDRAW_ASSET_PATH = [base, "/excalidraw/"];
    return { hasZhFonts: true };
  }

  win.EXCALIDRAW_ASSET_PATH = "/excalidraw/";
  // 开发模式 public 目录仍带有完整字体（由 Vite 插件同步）
  return { hasZhFonts: Boolean(import.meta.env.DEV) };
}

/** 解析并写入 `window.EXCALIDRAW_ASSET_PATH`；组件安装/卸载后可 force 重新解析 */
export function syncExcalidrawAssetPath(force = false): Promise<ExcalidrawAssetState> {
  if (!statePromise || force) {
    statePromise = resolveAssetPath().catch((e) => {
      statePromise = null;
      throw e;
    });
  }
  return statePromise;
}
