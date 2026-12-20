/**
 * Archify 框图渲染入口（浏览器侧）。
 *
 * - `renderCore.ts`：纯渲染核心，可在 Web Worker 中运行
 * - 本文件：UI 使用的 `renderArchitectureSvgAsync` —— Web Worker 渲染 + 内存缓存
 *   + 并发请求去重；Worker 不可用时回退主线程同步渲染
 *
 * 为什么要 Worker + 缓存：`compileArchitecture` 对自动布局的复杂图是数秒级的
 * 同步计算（12 组件/15 连线的图实测 8~20s），跑在主线程会冻结整个 WebView，
 * 表现为文档/大纲加载卡顿；而切 tab、光标进出代码块都会重新挂载预览，必须
 * 缓存同一 IR+主题的结果避免反复编译。
 */
import type { ArchifyArchitectureIR } from "./ir";
import {
  normalizeArchitectureIr,
  renderArchitectureSvg,
  type ArchifyRenderOptions,
} from "./renderCore";
import { namespaceSvg } from "./namespaceSvg";

export type { ArchifyArchitectureIR } from "./ir";
export type { ArchifyRenderOptions } from "./renderCore";
export {
  namespaceSvg,
  parseArchifySource,
  renderArchitectureSvg,
  setSvgTheme,
} from "./renderCore";

interface ArchifyWorkerRequest {
  id: number;
  ir: ArchifyArchitectureIR;
  theme?: "light" | "dark";
}

interface ArchifyWorkerResponse {
  id: number;
  ok: boolean;
  svg?: string;
  error?: string;
}

/** 编译结果缓存：key = `${theme}|${规范化 IR JSON}` → 已套主题、未加 namespace 的 SVG */
const SVG_CACHE = new Map<string, string>();
const MAX_SVG_CACHE = 32;
/** 同一 key 的并发请求共享一次编译（StrictMode 双触发 / 多实例同图） */
const IN_FLIGHT = new Map<string, Promise<string>>();

interface PendingCall {
  resolve: (svg: string) => void;
  reject: (error: Error) => void;
}

let worker: Worker | null = null;
let workerBroken = false;
let nextWorkerId = 1;
const pending = new Map<number, PendingCall>();

/** ok:false 是渲染本身失败（IR 非法等），不应在主线程重试 */
function renderError(message: string): Error {
  const err = new Error(message);
  err.name = "ArchifyRenderError";
  return err;
}

function settleAll(error: Error): void {
  for (const call of pending.values()) call.reject(error);
  pending.clear();
}

function ensureWorker(): Worker | null {
  if (worker) return worker;
  if (workerBroken || typeof Worker === "undefined") return null;
  try {
    const w = new Worker(
      new URL("../../workers/archify.worker.ts", import.meta.url),
      { type: "module" },
    );
    w.addEventListener("message", (event: MessageEvent<ArchifyWorkerResponse>) => {
      const data = event.data;
      const call = pending.get(data.id);
      if (!call) return;
      pending.delete(data.id);
      if (data.ok && typeof data.svg === "string") {
        call.resolve(data.svg);
      } else {
        call.reject(renderError(data.error ?? "Archify 渲染失败"));
      }
    });
    w.addEventListener("error", (event: ErrorEvent) => {
      // worker 脚本本身加载/运行崩溃：后面统一走主线程回退
      console.warn("[archify] worker 异常，回退主线程渲染:", event.message);
      workerBroken = true;
      worker = null;
      try {
        w.terminate();
      } catch {
        // ignore
      }
      settleAll(new Error(event.message || "Archify Worker 异常"));
    });
    worker = w;
    return w;
  } catch (error) {
    workerBroken = true;
    return null;
  }
}

function renderInWorker(
  ir: ArchifyArchitectureIR,
  theme?: "light" | "dark",
): Promise<string> {
  const w = ensureWorker();
  if (!w) return Promise.reject(new Error("Archify Worker 不可用"));
  const id = nextWorkerId++;
  return new Promise<string>((resolve, reject) => {
    pending.set(id, { resolve, reject });
    w.postMessage({ id, ir, theme } satisfies ArchifyWorkerRequest);
  });
}

function cacheGet(key: string): string | undefined {
  const hit = SVG_CACHE.get(key);
  if (hit === undefined) return undefined;
  // 刷新 LRU 顺序
  SVG_CACHE.delete(key);
  SVG_CACHE.set(key, hit);
  return hit;
}

function cacheSet(key: string, svg: string): void {
  if (SVG_CACHE.has(key)) SVG_CACHE.delete(key);
  SVG_CACHE.set(key, svg);
  while (SVG_CACHE.size > MAX_SVG_CACHE) {
    const oldest = SVG_CACHE.keys().next().value;
    if (oldest === undefined) break;
    SVG_CACHE.delete(oldest);
  }
}

/** 测试/调试用：清空编译缓存 */
export function clearArchifySvgCache(): void {
  SVG_CACHE.clear();
}

/**
 * 浏览器侧推荐入口：Worker 异步渲染 + 缓存 + 并发去重。
 * 结果按调用方的 namespace 套前缀（缓存里存的是未加前缀的版本）。
 */
export async function renderArchitectureSvgAsync(
  ir: ArchifyArchitectureIR,
  options: ArchifyRenderOptions = {},
): Promise<string> {
  const architecture = normalizeArchitectureIr(ir);
  const theme = options.theme;
  const key = `${theme ?? "auto"}|${JSON.stringify(architecture)}`;

  let base = cacheGet(key);
  if (base === undefined) {
    let inflight = IN_FLIGHT.get(key);
    if (!inflight) {
      inflight = (async () => {
        let svg: string;
        try {
          svg = await renderInWorker(architecture, theme);
        } catch (error) {
          if (error instanceof Error && error.name === "ArchifyRenderError") {
            throw error;
          }
          // Worker 不可用（老 WebView / 加载失败）：回退主线程渲染，功能不丢
          svg = await renderArchitectureSvg(architecture, theme ? { theme } : {});
        }
        cacheSet(key, svg);
        return svg;
      })().finally(() => {
        IN_FLIGHT.delete(key);
      });
      IN_FLIGHT.set(key, inflight);
    }
    base = await inflight;
  }

  let result = base;
  if (options.namespace) result = namespaceSvg(result, options.namespace);
  return result;
}
