import { describe, expect, it } from "vitest";
import {
  namespaceSvg,
  parseArchifySource,
  renderArchitectureSvgAsync,
  setSvgTheme,
  type ArchifyArchitectureIR,
} from "./index";
import { renderArchitectureSvg } from "./renderCore";

/** 测试用假 Worker：在“worker”里用 renderCore 同步渲染（不依赖浏览器环境） */
class FakeArchifyWorker {
  private listeners = new Map<string, Array<(event: { data: unknown }) => void>>();

  addEventListener(type: string, cb: (event: { data: unknown }) => void): void {
    const list = this.listeners.get(type) ?? [];
    list.push(cb);
    this.listeners.set(type, list);
  }

  removeEventListener(): void {}

  terminate(): void {}

  postMessage(message: {
    id: number;
    ir: ArchifyArchitectureIR;
    theme?: "light" | "dark";
  }): void {
    const emit = (data: unknown) => {
      for (const cb of this.listeners.get("message") ?? []) cb({ data });
    };
    void renderArchitectureSvg(
      message.ir,
      message.theme ? { theme: message.theme } : {},
    )
      .then((svg) => emit({ id: message.id, ok: true, svg }))
      .catch((error: unknown) =>
        emit({ id: message.id, ok: false, error: String(error) }),
      );
  }
}

function sampleIr(): ArchifyArchitectureIR {
  return {
    schema_version: 1,
    diagram_type: "architecture",
    meta: { title: "测试架构" },
    components: [
      { id: "ui", type: "frontend", label: "界面", sublabel: "React" },
      { id: "core", type: "backend", label: "核心服务", sublabel: "Rust" },
      { id: "db", type: "database", label: "本地库", sublabel: "SQLite" },
    ],
    boundaries: [{ kind: "region", label: "本机", wraps: ["ui", "core"] }],
    connections: [
      { id: "ui-core", from: "ui", to: "core", label: "invoke" },
      { id: "core-db", from: "core", to: "db", label: "读写", variant: "emphasis" },
    ],
  };
}

describe("archify 浏览器渲染", () => {
  it(
    "渲染 architecture IR 为自包含 SVG",
    async () => {
      const svg = await renderArchitectureSvg(sampleIr(), {
        theme: "dark",
        namespace: "t1",
      });
      expect(svg).toContain("<svg");
      expect(svg).toContain("data-node-id=\"ui\"");
      expect(svg).toContain("t1-arrowhead");
      expect(svg).toContain("t1-archify-diagram-title");
      expect(svg).toMatch(/<svg[^>]*data-theme="dark"/);
      expect(svg).not.toContain("foreignObject");
    },
    // 渲染器整包懒加载在冷缓存 / 高负载机器上可能超过默认 5s
    30000,
  );

  it(
    "renderArchitectureSvgAsync 通过 Worker 渲染并缓存结果（namespace 隔离）",
    async () => {
      const originalWorker = globalThis.Worker;
      globalThis.Worker = FakeArchifyWorker as unknown as typeof Worker;
      try {
        const ir = sampleIr();
        const a = await renderArchitectureSvgAsync(ir, { theme: "light", namespace: "na" });
        const t0 = performance.now();
        const b = await renderArchitectureSvgAsync(ir, { theme: "light", namespace: "nb" });
        const elapsed = performance.now() - t0;
        expect(a).toContain('id="na-arrowhead"');
        expect(b).toContain('id="nb-arrowhead"');
        // 命中缓存不应再次触发秒级编译
        expect(elapsed).toBeLessThan(500);
      } finally {
        globalThis.Worker = originalWorker;
      }
    },
    30000,
  );

  it(
    "非法 IR 给出可读错误",
    async () => {
      await expect(
        renderArchitectureSvg({
          ...sampleIr(),
          connections: [{ from: "ui", to: "missing", label: "x" }],
        }),
      ).rejects.toThrow(/Archify 渲染失败/);
    },
    30000,
  );

  it("parseArchifySource 拒绝非 architecture 类型", () => {
    expect(() => parseArchifySource("{bad json")).toThrow(/JSON 解析失败/);
    expect(() =>
      parseArchifySource(JSON.stringify({ diagram_type: "erd", components: [] })),
    ).toThrow(/architecture/);
    expect(parseArchifySource(JSON.stringify(sampleIr())).components).toHaveLength(3);
  });

  it("namespaceSvg 同步改写引用，setSvgTheme 不产生重复属性", () => {
    const raw = `<svg data-theme="light" aria-labelledby="a b"><title id="a">t</title><desc id="b">d</desc><marker id="arrowhead"/><path marker-end="url(#arrowhead)"/><a href="#a">x</a></svg>`;
    const ns = namespaceSvg(setSvgTheme(raw, "dark"), "p");
    expect(ns).toContain('data-theme="dark"');
    expect(ns).not.toContain('data-theme="light"');
    expect(ns).toContain('id="p-a"');
    expect(ns).toContain('aria-labelledby="p-a p-b"');
    expect(ns).toContain('marker-end="url(#p-arrowhead)"');
    expect(ns).toContain('href="#p-a"');
  });
});
