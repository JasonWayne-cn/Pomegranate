import { create } from "zustand";
import { Store } from "@tauri-apps/plugin-store";

/**
 * 首页可排序 Widget 标识（6 个独立项）
 *
 * 旧版（v1）合并 widget：todo-recent / pinned-ai
 * v2 拆分独立：todo / recent / pinned / ai
 * v3（参考知识库新版）：置顶笔记并入「最近编辑 / 置顶」双标签卡，不再单独占位
 */
export type HomeWidgetId =
  | "quick-note"
  | "daily-tasks"
  | "todo"
  | "recent"
  | "ai"
  | "writing-stat";

/** 细网格倍率：当前网格在 12 列 / 150px 行高基础上细化 4 倍 */
export const GRID_FINE_FACTOR = 4;
/** 首页网格列数（12 × 4 = 48 列，拖动吸附粒度 1/48 宽） */
export const GRID_COLS = 12 * GRID_FINE_FACTOR;
/** 卡片之间的间距（与 Tailwind gap-3 一致，用于拖拽换算） */
export const GRID_GAP = 12;
/**
 * 细网格固定行高（px）。
 * 4 行 + 3 个间距 ≈ 原 150px（4R + 3×12 = 150 → R = 28.5），
 * 保证 4 倍细化后既有布局高度不变。
 */
export const WIDGET_ROW_HEIGHT = 28.5;
/** 最小/最大跨度：宽最小 1/4（12 细列），高最小 1 档（4 细行） */
export const MIN_COL_SPAN = 3 * GRID_FINE_FACTOR;
export const MAX_COL_SPAN = GRID_COLS;
export const MIN_ROW_SPAN = GRID_FINE_FACTOR;
export const MAX_ROW_SPAN = 6 * GRID_FINE_FACTOR;

/** 当前布局持久化版本：v2 = 4 倍细网格；缺失 / 旧版按宏网格 ×4 迁移 */
const LAYOUT_VERSION = 2;

/** 旧版档位 → 列数 / 行数（宏网格单位，用于迁移旧 home-layout.json） */
const LEGACY_SIZE_COLS: Record<string, number> = {
  sm: 4,
  md: 6,
  lg: 8,
  xl: 12,
};
const LEGACY_HEIGHT_ROWS: Record<string, number> = {
  compact: 1,
  normal: 2,
  tall: 3,
};

export interface WidgetLayout {
  id: HomeWidgetId;
  /** 12 列网格中的列数（MIN_COL_SPAN ~ GRID_COLS） */
  colSpan: number;
  /** 网格行数（MIN_ROW_SPAN ~ MAX_ROW_SPAN） */
  rowSpan: number;
}

function clamp(n: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, n));
}

/**
 * 默认布局（当前使用布局，重置布局时恢复到此）：
 *   ① 今日任务 16 列 + 随手记 32 列（均为 4 行高 ≈ 原 1 档）
 *   ② 最近编辑 24 列 + AI 助手 24 列（8 行高 ≈ 原 2 档）
 *   ③ 写作活力 32 列 + 待办 16 列（8 行高 ≈ 原 2 档）
 * （数值均为 48 列 / 4 倍细网格单位）
 */
export const DEFAULT_LAYOUT: WidgetLayout[] = [
  { id: "daily-tasks", colSpan: 16, rowSpan: 4 },
  { id: "quick-note", colSpan: 32, rowSpan: 4 },
  { id: "recent", colSpan: 24, rowSpan: 8 },
  { id: "ai", colSpan: 24, rowSpan: 8 },
  { id: "writing-stat", colSpan: 32, rowSpan: 8 },
  { id: "todo", colSpan: 16, rowSpan: 8 },
];

const STORE_FILE = "home-layout.json";

interface HomeLayoutState {
  /** Widget 布局列表（顺序 + 列数 + 行数） */
  widgets: WidgetLayout[];
  /** 折叠状态 */
  collapsed: Partial<Record<HomeWidgetId, boolean>>;

  /** 从持久化恢复（首次调用） */
  hydrate: () => Promise<void>;
  /** 拖拽结束更新顺序（保留列数 / 行数） */
  setOrder: (ids: HomeWidgetId[]) => void;
  /** 拖拽调整尺寸：列数 + 行数一起提交 */
  resizeWidget: (id: HomeWidgetId, colSpan: number, rowSpan: number) => void;
  /** 切换折叠 */
  toggleCollapse: (id: HomeWidgetId) => void;
  /** 重置为默认布局 */
  resetLayout: () => void;
}

type RawWidget = {
  id?: unknown;
  colSpan?: unknown;
  rowSpan?: unknown;
  heightLevel?: unknown;
};

function parseRawCols(raw: unknown): number | null {
  if (typeof raw === "number" && Number.isFinite(raw)) return Math.round(raw);
  if (typeof raw === "string" && raw in LEGACY_SIZE_COLS) return LEGACY_SIZE_COLS[raw];
  return null;
}

function parseRawRows(raw: RawWidget): number | null {
  if (typeof raw.rowSpan === "number" && Number.isFinite(raw.rowSpan)) {
    return Math.round(raw.rowSpan);
  }
  if (typeof raw.heightLevel === "string" && raw.heightLevel in LEGACY_HEIGHT_ROWS) {
    return LEGACY_HEIGHT_ROWS[raw.heightLevel];
  }
  return null;
}

export const useHomeLayoutStore = create<HomeLayoutState>((set, get) => {
  let storePromise: Promise<Store> | null = null;

  function getStore(): Promise<Store> {
    if (!storePromise) storePromise = Store.load(STORE_FILE);
    return storePromise;
  }

  async function persist() {
    const { widgets, collapsed } = get();
    const store = await getStore();
    await store.set("version", LAYOUT_VERSION);
    await store.set("widgets", widgets);
    await store.set("collapsed", collapsed);
    await store.save();
  }

  /** v1 → v2 迁移：把旧的合并 widget 拆为独立 widget */
  function migrateLegacyOrder(legacy: string[]): WidgetLayout[] {
    const expanded: HomeWidgetId[] = [];
    for (const id of legacy) {
      if (id === "todo-recent") {
        expanded.push("todo", "recent");
      } else if (id === "pinned-ai") {
        // 置顶笔记已并入 recent 卡，旧合并项只保留 ai
        expanded.push("ai");
      } else if (
        id === "quick-note" ||
        id === "daily-tasks" ||
        id === "writing-stat" ||
        id === "todo" ||
        id === "recent" ||
        id === "ai"
      ) {
        expanded.push(id);
      }
    }
    // 补齐缺失 widget，确保全部 widget 都存在；今日任务默认在随手记左侧
    for (const def of DEFAULT_LAYOUT) {
      if (expanded.includes(def.id)) continue;
      if (def.id === "daily-tasks") {
        const qi = expanded.indexOf("quick-note");
        if (qi >= 0) {
          expanded.splice(qi, 0, def.id);
          continue;
        }
      }
      expanded.push(def.id);
    }
    return expanded.map((id) => {
      const def = DEFAULT_LAYOUT.find((w) => w.id === id)!;
      return { id, colSpan: def.colSpan, rowSpan: def.rowSpan };
    });
  }

  /**
   * 校验 + 补齐：把旧版字符串档位 / 宏网格数值迁移为 4 倍细网格，去重、补缺失、处理旧布局迁移
   * @param scaleFromMacro 持久化版本缺失或旧版时为 true，所有数值按 GRID_FINE_FACTOR 放大
   */
  function normalizeWidgets(input: unknown, scaleFromMacro: boolean): WidgetLayout[] {
    if (!Array.isArray(input)) return DEFAULT_LAYOUT.map((w) => ({ ...w }));
    const scale = scaleFromMacro ? GRID_FINE_FACTOR : 1;
    const seen = new Set<HomeWidgetId>();
    const result: WidgetLayout[] = [];
    let legacyQuickNoteReset = false;
    for (const item of input) {
      if (!item || typeof item !== "object") continue;
      const raw = item as RawWidget;
      const id = raw.id;
      if (
        id !== "quick-note" &&
        id !== "daily-tasks" &&
        id !== "todo" &&
        id !== "recent" &&
        id !== "ai" &&
        id !== "writing-stat"
      )
        continue;
      if (seen.has(id)) continue;
      seen.add(id);
      const def = DEFAULT_LAYOUT.find((d) => d.id === id)!;
      if (
        scaleFromMacro &&
        id === "quick-note" &&
        (raw.colSpan === "xl" || raw.heightLevel === "normal")
      ) {
        legacyQuickNoteReset = true;
      }
      const rawCols = parseRawCols(raw.colSpan);
      const rawRows = parseRawRows(raw);
      result.push({
        id,
        colSpan:
          rawCols !== null
            ? clamp(rawCols * scale, MIN_COL_SPAN, MAX_COL_SPAN)
            : def.colSpan,
        rowSpan:
          rawRows !== null
            ? clamp(rawRows * scale, MIN_ROW_SPAN, MAX_ROW_SPAN)
            : def.rowSpan,
      });
    }
    if (scaleFromMacro) {
      // 旧版布局迁移：保证 今日任务(左 1/3) + 随手记(右 2/3, 1 行高)
      const qi = result.findIndex((w) => w.id === "quick-note");
      if (qi >= 0) {
        const di = result.findIndex((w) => w.id === "daily-tasks");
        if (di === -1) {
          // 之前合并进随手记 / 更老的布局：在随手记左侧补回独立今日任务卡
          const dailyDef = DEFAULT_LAYOUT.find((d) => d.id === "daily-tasks")!;
          result.splice(qi, 0, { ...dailyDef });
          seen.add("daily-tasks");
        } else if (di === qi + 1) {
          // 旧顺序（随手记在左、今日任务在右）→ 交换为参考布局
          [result[qi], result[di]] = [result[di], result[qi]];
        }
        if (legacyQuickNoteReset) {
          const qNow = result.findIndex((w) => w.id === "quick-note");
          if (qNow >= 0) {
            result[qNow] = { ...result[qNow], colSpan: 32, rowSpan: 4 };
          }
        }
      }
    }
    // 补齐缺失
    for (const def of DEFAULT_LAYOUT) {
      if (!seen.has(def.id)) result.push({ ...def });
    }
    return result;
  }

  return {
    widgets: DEFAULT_LAYOUT.map((w) => ({ ...w })),
    collapsed: {},

    hydrate: async () => {
      try {
        const store = await getStore();
        const savedWidgets = await store.get<unknown>("widgets");
        const savedVersion = await store.get<number>("version");
        const legacyOrder = await store.get<string[]>("order");
        const savedCollapsed = await store.get<Record<string, boolean>>(
          "collapsed",
        );

        let widgets: WidgetLayout[];
        if (savedWidgets) {
          // 版本缺失 / 旧版（宏网格或字符串档位）→ 按 4 倍细网格放大迁移
          widgets = normalizeWidgets(savedWidgets, savedVersion !== LAYOUT_VERSION);
        } else if (Array.isArray(legacyOrder)) {
          widgets = migrateLegacyOrder(legacyOrder);
        } else {
          widgets = DEFAULT_LAYOUT.map((w) => ({ ...w }));
        }

        set({
          widgets,
          collapsed:
            (savedCollapsed as Partial<Record<HomeWidgetId, boolean>>) ?? {},
        });
      } catch {
        // 文件不存在等，用默认值
      }
    },

    setOrder: (ids) => {
      set((s) => {
        const map = new Map(s.widgets.map((w) => [w.id, w]));
        const next = ids
          .map((id) => map.get(id))
          .filter((w): w is WidgetLayout => !!w);
        // 兜底：把未出现在 ids 里的 widget 追加到末尾，避免丢失
        for (const w of s.widgets) {
          if (!next.find((n) => n.id === w.id)) next.push(w);
        }
        return { widgets: next };
      });
      void persist();
    },

    resizeWidget: (id, colSpan, rowSpan) => {
      const cols = clamp(Math.round(colSpan), MIN_COL_SPAN, MAX_COL_SPAN);
      const rows = clamp(Math.round(rowSpan), MIN_ROW_SPAN, MAX_ROW_SPAN);
      set((s) => ({
        widgets: s.widgets.map((w) =>
          w.id === id ? { ...w, colSpan: cols, rowSpan: rows } : w,
        ),
      }));
      void persist();
    },

    toggleCollapse: (id) => {
      set((s) => ({
        collapsed: { ...s.collapsed, [id]: !s.collapsed[id] },
      }));
      void persist();
    },

    resetLayout: () => {
      set({ widgets: DEFAULT_LAYOUT.map((w) => ({ ...w })), collapsed: {} });
      void persist();
    },
  };
});
