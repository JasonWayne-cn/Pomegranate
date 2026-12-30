import { describe, it, expect, vi, beforeEach } from "vitest";

const mocks = vi.hoisted(() => ({
  set: vi.fn(),
  save: vi.fn(),
  get: vi.fn(),
}));

vi.mock("@tauri-apps/plugin-store", () => ({
  Store: {
    load: vi.fn(async () => ({
      set: mocks.set,
      save: mocks.save,
      get: mocks.get,
    })),
  },
}));

async function freshModule() {
  vi.resetModules();
  return await import("./homeAiPrompts");
}

beforeEach(() => {
  mocks.set.mockReset();
  mocks.save.mockReset();
  mocks.get.mockReset();
});

describe("normalizeHomeAiSuggestions", () => {
  it("过滤无效项、trim 字段、去重 id、默认启用", async () => {
    const m = await freshModule();
    const out = m.normalizeHomeAiSuggestions([
      { id: "a", label: "  提示一  ", prompt: "  问题一 " },
      { id: "a", label: "提示二", enabled: false },
      { label: "   " },
      null,
      "bad",
      { label: "提示三", prompt: 123, enabled: "no" },
    ]);
    expect(out).toEqual([
      { id: "a", label: "提示一", prompt: "问题一", enabled: true },
      { id: "a-2", label: "提示二", prompt: "", enabled: false },
      { id: "prompt-3", label: "提示三", prompt: "", enabled: true },
    ]);
    expect(m.normalizeHomeAiSuggestions("garbage")).toBeNull();
  });
});

describe("useHomeAiPromptsStore", () => {
  it("初始为内置三条推荐提示", async () => {
    const m = await freshModule();
    expect(m.useHomeAiPromptsStore.getState().suggestions.map((s) => s.label)).toEqual([
      "总结我这周写的内容",
      "最近有哪些没写完的文档",
      "找出没有链接的孤立文档",
    ]);
  });

  it("hydrate 读回存档；非数组回退默认", async () => {
    const m = await freshModule();
    mocks.get.mockResolvedValueOnce([
      { id: "x", label: "自定义", prompt: "实际提问", enabled: true },
    ]);
    await m.useHomeAiPromptsStore.getState().hydrate();
    expect(m.useHomeAiPromptsStore.getState().suggestions).toEqual([
      { id: "x", label: "自定义", prompt: "实际提问", enabled: true },
    ]);

    const m2 = await freshModule();
    mocks.get.mockResolvedValueOnce("garbage");
    await m2.useHomeAiPromptsStore.getState().hydrate();
    expect(m2.useHomeAiPromptsStore.getState().suggestions.length).toBe(3);
  });

  it("hydrate 前不落盘；hydrate 后保存与恢复默认会写盘", async () => {
    const m = await freshModule();
    m.useHomeAiPromptsStore
      .getState()
      .setSuggestions([{ id: "x", label: "自定义", prompt: "", enabled: true }]);
    expect(mocks.set).not.toHaveBeenCalled();

    mocks.get.mockResolvedValue([]);
    await m.useHomeAiPromptsStore.getState().hydrate();

    m.useHomeAiPromptsStore
      .getState()
      .setSuggestions([{ id: "x", label: "自定义", prompt: "", enabled: true }]);
    await vi.waitFor(() => {
      expect(mocks.set).toHaveBeenCalledWith("homeAiPrompts", [
        { id: "x", label: "自定义", prompt: "", enabled: true },
      ]);
    });

    m.useHomeAiPromptsStore.getState().resetDefaults();
    await vi.waitFor(() => {
      const last = mocks.set.mock.calls.at(-1);
      expect(last?.[0]).toBe("homeAiPrompts");
      expect(last?.[1]).toHaveLength(3);
    });
    expect(mocks.save).toHaveBeenCalled();
  });
});
