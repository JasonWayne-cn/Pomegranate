/// <reference lib="webworker" />
/**
 * Archify 框图渲染 Worker。
 *
 * `compileArchitecture` 对自动布局复杂图是数秒~十几秒的同步计算，放到 Worker
 * 里避免冻结 WebView 主线程。协议极简：{id, ir, theme} → {id, ok, svg|error}。
 */
import {
  renderArchitectureSvg,
  type ArchifyArchitectureIR,
} from "@/lib/archify/renderCore";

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

self.onmessage = (event: MessageEvent<ArchifyWorkerRequest>) => {
  const { id, ir, theme } = event.data;
  void renderArchitectureSvg(ir, theme ? { theme } : {})
    .then((svg) => {
      self.postMessage({ id, ok: true, svg } satisfies ArchifyWorkerResponse);
    })
    .catch((error: unknown) => {
      self.postMessage({
        id,
        ok: false,
        error: error instanceof Error ? error.message : String(error),
      } satisfies ArchifyWorkerResponse);
    });
};
