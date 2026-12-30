import { create } from "zustand";
import { Store } from "@tauri-apps/plugin-store";

/**
 * 首页「AI 助手」卡片的自定义推荐提示。
 *
 * 和 `homeWidgets` 一样写同一份 settings.json，但用独立键，避免污染主 store 的
 * 手工同步清单。属于本机 UI 使用偏好，不进入 SQLite / 同步。
 */

export interface HomeAiSuggestion {
  /** 稳定 ID；默认项使用内置 key，新增项用 uuid */
  id: string;
  /** 按钮显示文案 */
  label: string;
  /** 实际发给 AI 的提问；留空则直接发送 label */
  prompt: string;
  enabled: boolean;
}

export const DEFAULT_HOME_AI_SUGGESTIONS: HomeAiSuggestion[] = [
  { id: "week-summary", label: "总结我这周写的内容", prompt: "", enabled: true },
  { id: "unfinished-notes", label: "最近有哪些没写完的文档", prompt: "", enabled: true },
  { id: "orphan-notes", label: "找出没有链接的孤立文档", prompt: "", enabled: true },
];

/** 旧默认文案 → 新默认文案（带旧文案的存档读回时同步更新，保留用户自定义项） */
const LEGACY_LABELS: Record<string, string> = {
  "最近有哪些没写完的笔记": "最近有哪些没写完的文档",
  "找出没有链接的孤立笔记": "找出没有链接的孤立文档",
};

/** 与 `@/store/index.ts` 的 STORE_FILE 同口径（dev / prod 数据隔离） */
const STORE_FILE = import.meta.env.DEV ? "dev-settings.json" : "settings.json";
const PERSIST_KEY = "homeAiPrompts";

function cloneDefaults(): HomeAiSuggestion[] {
  return DEFAULT_HOME_AI_SUGGESTIONS.map((s) => ({ ...s }));
}

/**
 * 清洗持久化/外部传入的列表：
 * - 丢弃非对象、空 label
 * - 补全缺失字段；重复 id 自动加后缀
 * 返回 null 表示输入不是数组，调用方应回退默认值。
 */
export function normalizeHomeAiSuggestions(input: unknown): HomeAiSuggestion[] | null {
  if (!Array.isArray(input)) return null;
  const out: HomeAiSuggestion[] = [];
  const seen = new Set<string>();
  for (const item of input) {
    if (!item || typeof item !== "object") continue;
    const raw = item as Partial<HomeAiSuggestion>;
    const label = typeof raw.label === "string" ? raw.label.trim() : "";
    if (!label) continue;
    let id =
      typeof raw.id === "string" && raw.id.trim()
        ? raw.id.trim()
        : `prompt-${out.length + 1}`;
    let n = 2;
    while (seen.has(id)) id = `${id}-${n++}`;
    seen.add(id);
    out.push({
      id,
      label,
      prompt: typeof raw.prompt === "string" ? raw.prompt.trim() : "",
      enabled: raw.enabled !== false,
    });
  }
  return out;
}

interface HomeAiPromptsState {
  suggestions: HomeAiSuggestion[];
  /** 从持久化恢复（幂等） */
  hydrate: () => Promise<void>;
  setSuggestions: (list: HomeAiSuggestion[]) => void;
  resetDefaults: () => void;
}

/** 写盘门闩：hydrate 完成前不落盘，避免副窗启动瞬间覆盖主窗数据 */
let hydrated = false;

async function persist(suggestions: HomeAiSuggestion[]): Promise<void> {
  if (!hydrated) return;
  try {
    const store = await Store.load(STORE_FILE);
    await store.set(PERSIST_KEY, suggestions);
    await store.save();
  } catch {
    // 静默失败：偏好丢了顶多回到默认提示，不打断用户
  }
}

export const useHomeAiPromptsStore = create<HomeAiPromptsState>((set) => ({
  suggestions: cloneDefaults(),

  hydrate: async () => {
    if (hydrated) return;
    try {
      const store = await Store.load(STORE_FILE);
      const saved = await store.get<unknown>(PERSIST_KEY);
      const normalized = normalizeHomeAiSuggestions(saved);
      // 数组（包括用户主动清空的 []）都接受；非数组 / 损坏回退默认
      if (normalized !== null) {
        const migrated = normalized.map((s) =>
          LEGACY_LABELS[s.label] ? { ...s, label: LEGACY_LABELS[s.label] } : s,
        );
        set({ suggestions: migrated });
      }
    } catch {
      // 读不到就用默认提示
    } finally {
      hydrated = true;
    }
  },

  setSuggestions: (list) => {
    const next = normalizeHomeAiSuggestions(list) ?? [];
    set({ suggestions: next });
    void persist(next);
  },

  resetDefaults: () => {
    const defaults = cloneDefaults();
    set({ suggestions: defaults });
    void persist(defaults);
  },
}));
