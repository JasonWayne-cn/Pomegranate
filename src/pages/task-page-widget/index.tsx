/**
 * 待办整页桌面窗口（方案 C）：把待办页整体（筛选 / 搜索 / 视图模式）贴到桌面。
 *
 * 窗口由 Rust `services::task_widget` 建（label `task-widget-{id}`，无边框、可拖动 / 缩放、
 * 记忆位置与贴边隐藏）。页面内直接渲染 `DesktopTasksPage` 的嵌入模式：
 *   - 筛选条件走 URL query（taskFilter / taskCategory / taskProject / taskArchive），
 *     与 `TaskQuickQueries` 共用同一套参数；
 *   - 视图模式与搜索词由本页持有并持久化到便签配置（`task_widget_update({ page })`）；
 *   - 顶部 32px 自定义标题栏负责拖动窗口 / 在主窗口打开 / 关闭。
 */
import { useCallback, useEffect, useMemo, useRef, useState, type MouseEvent } from "react";
import { useLocation, useNavigate, useParams, useSearchParams } from "react-router-dom";
import {
  App as AntdApp,
  Button,
  ConfigProvider,
  Input,
  Popover,
  Segmented,
  Slider,
  Spin,
  theme as antdTheme,
} from "antd";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { listen } from "@tauri-apps/api/event";
import { ExternalLink, Search, Settings, X } from "lucide-react";

import { taskWidgetApi } from "@/lib/api";
import { taskPagePath } from "@/lib/taskWidget";
import { COMPACT_WEEK_MIN_H } from "@/lib/calendarLayout";
import { useTaskWidgetWindowOpacity } from "@/hooks/useTaskWidgetWindowOpacity";
import { EdgeDockPicker } from "@/components/tasks/EdgeDockPicker";
import { DesktopTasksPage, type SmartFilter } from "@/pages/tasks";
import { useAppStore } from "@/store";
import type {
  TaskWidget,
  TaskWidgetEdgeSide,
  TaskWidgetPage,
  TaskWidgetPatch,
  TaskWidgetStyle,
  TaskWidgetTheme,
  TaskWidgetViewMode,
} from "@/types";

const POLL_MS = 60_000;
const TITLE_BAR_H = 34;

function splitList(raw: string | null): string[] {
  return (raw ?? "")
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);
}

/** 玻璃主题：统一柔和的语义色，避免高饱和色块让窗口配色显乱 */
const GLASS_THEMES: Record<
  TaskWidgetTheme,
  { label: string; primary: string; primaryBg: string; primaryBorder: string }
> = {
  blue: {
    label: "静蓝",
    primary: "#8fb4ff",
    primaryBg: "rgba(120, 160, 255, 0.16)",
    primaryBorder: "rgba(143, 180, 255, 0.34)",
  },
  midnight: {
    label: "墨黑",
    primary: "#b5c2d8",
    primaryBg: "rgba(170, 185, 210, 0.14)",
    primaryBorder: "rgba(181, 194, 216, 0.30)",
  },
  teal: {
    label: "青雾",
    primary: "#7fded2",
    primaryBg: "rgba(110, 220, 205, 0.14)",
    primaryBorder: "rgba(127, 222, 210, 0.32)",
  },
  violet: {
    label: "紫夜",
    primary: "#b79cff",
    primaryBg: "rgba(160, 130, 255, 0.16)",
    primaryBorder: "rgba(183, 156, 255, 0.34)",
  },
};

export default function TaskPageWidget() {
  const { id: idParam } = useParams();
  const id = Number(idParam);
  const navigate = useNavigate();
  const location = useLocation();
  const [searchParams] = useSearchParams();
  const { token: appToken } = antdTheme.useToken();
  const { message } = AntdApp.useApp();

  const [widget, setWidget] = useState<TaskWidget | null>(null);
  const [loaded, setLoaded] = useState(false);
  const [urlReady, setUrlReady] = useState(false);
  const [viewMode, setViewMode] = useState<TaskWidgetViewMode>("list");
  const [keyword, setKeyword] = useState("");
  const [settingsOpen, setSettingsOpen] = useState(false);
  const lastSavedRef = useRef<string>("");
  const shownRef = useRef(false);
  const bodyRef = useRef<HTMLDivElement>(null);
  const lastAutoSizeRef = useRef<{ w: number; h: number } | null>(null);

  const styleKey: TaskWidgetStyle = widget?.style === "classic" ? "classic" : "glass";
  const isGlass = styleKey === "glass";
  // antd 弹出层（Select 下拉、树选择、日期面板等）挂在 body 下，非页面子树；
  // 给 html 打标记以便全局 CSS 只在本窗口的玻璃模式下覆盖弹出层配色。
  useEffect(() => {
    const root = document.documentElement;
    const cls = `kb-widget-style-${styleKey}`;
    root.classList.add(cls);
    return () => root.classList.remove(cls);
  }, [styleKey]);
  const themeKey: TaskWidgetTheme =
    widget?.theme && widget.theme in GLASS_THEMES ? widget.theme : "blue";
  const themeMeta = GLASS_THEMES[themeKey];
  /** 玻璃主题：深色算法 + 半透明容器 / 柔和语义色 / 白色文字阶梯 */
  const glassTheme = useMemo(
    () => ({
      algorithm: antdTheme.darkAlgorithm,
      token: {
        colorPrimary: themeMeta.primary,
        colorPrimaryBg: themeMeta.primaryBg,
        colorPrimaryBorder: themeMeta.primaryBorder,
        colorInfo: themeMeta.primary,
        colorInfoBg: themeMeta.primaryBg,
        colorInfoBorder: themeMeta.primaryBorder,
        colorError: "#f0938f",
        colorErrorBg: "rgba(220, 96, 90, 0.14)",
        colorErrorBorder: "rgba(240, 140, 130, 0.30)",
        colorWarning: "#e8bf7a",
        colorWarningBg: "rgba(220, 166, 80, 0.12)",
        colorWarningBorder: "rgba(235, 185, 110, 0.30)",
        colorSuccess: "#7fd0a8",
        colorSuccessBg: "rgba(100, 190, 145, 0.12)",
        colorSuccessBorder: "rgba(130, 210, 170, 0.28)",
        colorBgContainer: "rgba(20, 26, 38, 0.38)",
        colorBgElevated: "rgba(16, 20, 30, 0.84)",
        colorBgLayout: "transparent",
        colorFill: "rgba(255, 255, 255, 0.14)",
        colorFillSecondary: "rgba(255, 255, 255, 0.10)",
        colorFillTertiary: "rgba(255, 255, 255, 0.07)",
        colorFillQuaternary: "rgba(255, 255, 255, 0.04)",
        colorBorder: "rgba(255, 255, 255, 0.22)",
        colorBorderSecondary: "rgba(255, 255, 255, 0.14)",
        colorText: "rgba(255, 255, 255, 0.96)",
        colorTextSecondary: "rgba(255, 255, 255, 0.78)",
        colorTextTertiary: "rgba(255, 255, 255, 0.6)",
        colorTextQuaternary: "rgba(255, 255, 255, 0.4)",
      },
    }),
    [themeMeta],
  );
  const glassToken = useMemo(() => antdTheme.getDesignToken(glassTheme), [glassTheme]);
  const token = isGlass ? glassToken : appToken;

  useTaskWidgetWindowOpacity(widget?.opacity ?? 1, "glass");

  // 首次：读便签配置，并用配置里的 page 快照初始化 URL（无 query 时）
  useEffect(() => {
    if (!Number.isFinite(id)) return;
    let cancelled = false;
    taskWidgetApi
      .get(id)
      .then((w) => {
        if (cancelled) return;
        const page: TaskWidgetPage = w.page ?? {
          filters: ["all"],
          category: null,
          project: null,
          archive: null,
          keyword: "",
          viewMode: "quadrant",
        };
        setWidget(w);
        // 标题栏只提供 四象限 / 日历 / 甘特图；旧的「列表 / 看板」配置回退到四象限
        setViewMode(
          page.viewMode === "calendar" || page.viewMode === "gantt"
            ? page.viewMode
            : "quadrant",
        );
        setKeyword(page.keyword ?? "");
        const hasTaskParams = [
          "taskFilter",
          "taskCategory",
          "taskProject",
          "taskArchive",
        ].some((k) => searchParams.has(k));
        if (!hasTaskParams) {
          const next = new URLSearchParams(searchParams);
          next.set("taskFilter", page.filters.length ? page.filters.join(",") : "all");
          if (page.category) next.set("taskCategory", page.category);
          if (page.project) next.set("taskProject", page.project);
          if (page.archive) next.set("taskArchive", page.archive);
          navigate(`${location.pathname}?${next.toString()}`, { replace: true });
        }
        setUrlReady(true);
        setLoaded(true);
      })
      .catch((e) => {
        if (cancelled) return;
        message.error(`加载待办窗口失败：${e}`);
        setLoaded(true);
      });
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [id]);

  // 首帧画完再显示窗口（Rust 侧 visible:false 建窗，避免白屏闪一下）
  useEffect(() => {
    if (!loaded || shownRef.current) return;
    let raf2 = 0;
    const raf1 = requestAnimationFrame(() => {
      raf2 = requestAnimationFrame(() => {
        shownRef.current = true;
        void getCurrentWindow().show();
      });
    });
    return () => {
      cancelAnimationFrame(raf1);
      cancelAnimationFrame(raf2);
    };
  }, [loaded]);

  // 拖动 / 改大小后防抖回写位置（逻辑像素）
  useEffect(() => {
    if (!Number.isFinite(id)) return;
    const win = getCurrentWindow();
    let cancelled = false;
    const unlisteners: (() => void)[] = [];
    const keep = (fn: () => void) => (cancelled ? fn() : unlisteners.push(fn));
    let timer: number | undefined;
    const save = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(async () => {
        try {
          const sf = await win.scaleFactor();
          const pos = (await win.outerPosition()).toLogical(sf);
          const size = (await win.innerSize()).toLogical(sf);
          await taskWidgetApi.saveBounds(id, pos.x, pos.y, size.width, size.height);
        } catch (e) {
          console.warn("[task-page-widget] 保存位置失败", e);
        }
      }, 600);
    };
    win.onMoved(save).then(keep);
    win.onResized(save).then(keep);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
      unlisteners.forEach((fn) => fn());
    };
  }, [id]);

  // 正在输入 / 开着设置面板时告诉 Rust：贴边状态下先别自动收起。
  // 只把「文本类输入」算作 busy（勾选框 / 按钮不算）；WebView2 里窗口失去系统焦点时
  // 不会给已聚焦元素派发 focusout，所以窗口 blur 时必须主动清除，
  // 否则点过一次输入框后 busy 会卡在 true，窗口从此不再自动隐藏。
  const [editingFocused, setEditingFocused] = useState(false);
  useEffect(() => {
    if (!Number.isFinite(id)) return;
    const TEXT_INPUT_TYPES = new Set([
      "text",
      "search",
      "email",
      "url",
      "tel",
      "password",
      "number",
      "date",
      "datetime-local",
      "month",
      "time",
      "week",
    ]);
    const isTextEditing = (el: Element | null) => {
      if (!(el instanceof HTMLElement)) return false;
      if (el.isContentEditable) return true;
      if (el.tagName === "TEXTAREA") return true;
      if (el.tagName === "INPUT") {
        const type = (el as HTMLInputElement).type;
        return type === "" || TEXT_INPUT_TYPES.has(type);
      }
      return false;
    };
    let timer: number | undefined;
    const sync = () => setEditingFocused(isTextEditing(document.activeElement));
    const deferSync = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(sync, 0);
    };
    const clear = () => setEditingFocused(false);
    document.addEventListener("focusin", sync);
    document.addEventListener("focusout", deferSync);
    window.addEventListener("focus", sync);
    window.addEventListener("blur", clear);
    return () => {
      window.clearTimeout(timer);
      document.removeEventListener("focusin", sync);
      document.removeEventListener("focusout", deferSync);
      window.removeEventListener("focus", sync);
      window.removeEventListener("blur", clear);
      setEditingFocused(false);
    };
  }, [id]);

  // 刷新来源：待办变更事件（防抖）/ 窗口获得焦点 / 定时兜底
  useEffect(() => {
    const win = getCurrentWindow();
    let cancelled = false;
    const unlisteners: (() => void)[] = [];
    const keep = (fn: () => void) => (cancelled ? fn() : unlisteners.push(fn));
    let timer: number | undefined;
    const soon = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        const s = useAppStore.getState();
        s.bumpTasksListRefresh();
        void s.refreshTaskStats();
      }, 300);
    };
    listen("tasks:changed", soon).then(keep);
    win
      .onFocusChanged(({ payload: focused }) => {
        if (focused) soon();
      })
      .then(keep);
    const poll = window.setInterval(soon, POLL_MS);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
      window.clearInterval(poll);
      unlisteners.forEach((fn) => fn());
    };
  }, []);

  /** 当前窗口内的页面状态快照（URL 筛选 + 视图模式 + 搜索词） */
  const pageState = useMemo<TaskWidgetPage>(
    () => ({
      filters: splitList(searchParams.get("taskFilter") ?? "all"),
      category: searchParams.get("taskCategory") || null,
      project: searchParams.get("taskProject") || null,
      archive: searchParams.get("taskArchive") || null,
      keyword,
      viewMode,
    }),
    [searchParams, keyword, viewMode],
  );

  // 筛选 / 视图 / 搜索变化后防抖写回便签配置，重启或恢复窗口时还原
  useEffect(() => {
    if (!widget || !urlReady) return;
    const key = JSON.stringify(pageState);
    if (key === lastSavedRef.current) return;
    const timer = window.setTimeout(() => {
      lastSavedRef.current = key;
      taskWidgetApi.update(id, { page: pageState }).catch(() => {});
    }, 500);
    return () => window.clearTimeout(timer);
  }, [widget, urlReady, pageState, id]);

  /** 按当前内容所需尺寸测量并通知 Rust 调整窗口大小（无横向/纵向滚动条） */
  const runAutoSize = useCallback(() => {
    const bodyEl = bodyRef.current;
    if (!bodyEl) return;
    const pageRoot = bodyEl.firstElementChild as HTMLElement | null;
    if (!pageRoot) return;
    const scroll = bodyEl.querySelector<HTMLElement>('[data-widget-scroll="1"]');
    const cs = getComputedStyle(bodyEl);
    const padX = parseFloat(cs.paddingLeft) + parseFloat(cs.paddingRight);
    const padY = parseFloat(cs.paddingTop) + parseFloat(cs.paddingBottom);
    let desiredW: number;
    let desiredH: number;
    if (scroll) {
      // 日历紧凑视图会撑满可视高度（行高可随窗口缩放），scrollHeight/子元素底边
      // 都恒等于可视高度，无法反映内容最小高度；这里按其固有最小高度计算：
      // 星期表头 + 周数 × 行最小高度 + 其余块（图例条 / 未安排抽屉）+ 间距。
      let scrollContentH = 0;
      const compactCal = scroll.querySelector<HTMLElement>(".kb-tcal-compact");
      if (compactCal) {
        const gap = parseFloat(getComputedStyle(compactCal).rowGap || "0") || 0;
        const kids = Array.from(compactCal.children) as HTMLElement[];
        let total = 0;
        for (const kid of kids) {
          if (kid.classList.contains("kb-tcal-grid")) {
            const head = kid.querySelector<HTMLElement>(".kb-tcal-weekday-head");
            const weeks = kid.querySelectorAll(".kb-tcal-week").length;
            total += (head?.offsetHeight ?? 28) + weeks * COMPACT_WEEK_MIN_H;
          } else {
            total += kid.offsetHeight;
          }
        }
        total += gap * Math.max(0, kids.length - 1);
        scrollContentH = total;
      } else {
        // 用子元素底边计算真实内容高度：内容被 h-full 撑满时 scrollHeight
        // 恒等于可视高度，无法反映内容实际需要的高度。
        const scrollRect = scroll.getBoundingClientRect();
        let contentBottom = 0;
        for (const child of Array.from(scroll.children)) {
          const r = (child as HTMLElement).getBoundingClientRect();
          contentBottom = Math.max(contentBottom, r.bottom - scrollRect.top + scroll.scrollTop);
        }
        scrollContentH = contentBottom > 0 ? contentBottom : scroll.scrollHeight;
      }
      const naturalH =
        pageRoot.offsetHeight - scroll.clientHeight + scrollContentH;
      desiredW = Math.max(scroll.scrollWidth, pageRoot.scrollWidth) + padX + 2;
      desiredH = TITLE_BAR_H + padY + naturalH + 2;
    } else {
      desiredW = pageRoot.scrollWidth + padX + 2;
      desiredH = TITLE_BAR_H + padY + pageRoot.scrollHeight + 2;
    }
    desiredW = Math.max(360, Math.ceil(desiredW));
    desiredH = Math.max(220, Math.ceil(desiredH));
    const last = lastAutoSizeRef.current;
    if (last && Math.abs(last.w - desiredW) <= 2 && Math.abs(last.h - desiredH) <= 2) {
      return;
    }
    lastAutoSizeRef.current = { w: desiredW, h: desiredH };
    taskWidgetApi.autoSize(id, desiredW, desiredH).catch(() => {});
  }, [id]);

  // 自动调整窗体大小：内容变化（数据/筛选/视图）或窗口重建后重新测量
  useEffect(() => {
    if (!widget?.autoSize || widget?.fullHeight || !urlReady) {
      lastAutoSizeRef.current = null;
      return;
    }
    const bodyEl = bodyRef.current;
    if (!bodyEl) return;
    let cancelled = false;
    let timer: number | undefined;
    const schedule = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        if (!cancelled) runAutoSize();
      }, 180);
    };
    schedule();
    const mo = new MutationObserver(schedule);
    mo.observe(bodyEl, {
      childList: true,
      subtree: true,
      characterData: true,
      attributes: true,
      attributeFilter: ["style", "class"],
    });
    const ro = new ResizeObserver(schedule);
    const scroll = bodyEl.querySelector<HTMLElement>('[data-widget-scroll="1"]');
    if (scroll) ro.observe(scroll);
    window.addEventListener("focus", schedule);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
      mo.disconnect();
      ro.disconnect();
      window.removeEventListener("focus", schedule);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [widget?.autoSize, widget?.fullHeight, urlReady, viewMode, keyword, searchParams, runAutoSize]);

  // 满高：开启后把窗口高度铺满当前显示器工作区；重新获得焦点时再次贴合
  useEffect(() => {
    if (!widget?.fullHeight || !urlReady) return;
    let timer: number | undefined;
    const apply = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        taskWidgetApi.fullHeight(id).catch(() => {});
      }, 120);
    };
    apply();
    window.addEventListener("focus", apply);
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener("focus", apply);
    };
  }, [widget?.fullHeight, urlReady, id]);

  // 设置面板打开 / 正在输入时不让贴边隐藏把窗口收起（统一由一处上报，避免两处互相覆盖）
  useEffect(() => {
    if (!Number.isFinite(id)) return;
    taskWidgetApi.setDockBusy(id, settingsOpen || editingFocused).catch(() => {});
  }, [id, settingsOpen, editingFocused]);

  /** 乐观更新窗口设置（层级 / 贴边隐藏 / 透明度），失败回滚 */
  async function patchWidget(p: TaskWidgetPatch) {
    const prev = widget;
    setWidget((w) => (w ? { ...w, ...p } : w));
    try {
      setWidget(await taskWidgetApi.update(id, p));
    } catch (e) {
      message.error(`设置失败：${e}`);
      setWidget(prev);
    }
  }

  const openInMain = useCallback(async () => {
    try {
      await taskWidgetApi.openMain(taskPagePath(pageState));
    } catch (e) {
      message.error(String(e));
    }
  }, [pageState, message]);

  const closeWindow = useCallback(async () => {
    try {
      await taskWidgetApi.close(id);
    } catch (e) {
      message.error(String(e));
    }
  }, [id, message]);

  function onTitleBarMouseDown(e: MouseEvent) {
    if (e.button !== 0) return;
    const target = e.target as HTMLElement;
    // 标题栏里的交互控件不触发拖动：按钮、输入框、Segmented（含 label/radio 结构）
    if (
      target.closest(
        "button, input, a, textarea, select, label, .ant-segmented, [role='radiogroup'], [role='radio']",
      )
    ) {
      return;
    }
    void getCurrentWindow().startDragging();
  }

  if (!widget) {
    return (
      <div
        className="flex h-screen w-screen items-center justify-center"
        style={{ background: "transparent" }}
      >
        <Spin />
      </div>
    );
  }

  const opacityPct = Math.round((widget.opacity ?? 1) * 100);
  const settingsContent = (
    <div style={{ width: 260, display: "flex", flexDirection: "column", gap: 10 }}>
      <strong style={{ fontSize: 13 }}>显示设置</strong>
      <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between" }}>
        <span style={{ fontSize: 12, color: token.colorTextSecondary }}>风格</span>
        <Segmented
          size="small"
          value={styleKey}
          onChange={(v) => void patchWidget({ style: v as TaskWidgetStyle })}
          options={[
            { label: "透明玻璃", value: "glass" },
            { label: "跟随系统", value: "classic" },
          ]}
        />
      </div>
      <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between" }}>
        <span style={{ fontSize: 12, color: token.colorTextSecondary }}>主题</span>
        <Segmented
          size="small"
          disabled={!isGlass}
          value={themeKey}
          onChange={(v) => void patchWidget({ theme: v as TaskWidgetTheme })}
          options={(Object.keys(GLASS_THEMES) as TaskWidgetTheme[]).map((k) => ({
            label: GLASS_THEMES[k].label,
            value: k,
          }))}
        />
      </div>
      <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between" }}>
        <span style={{ fontSize: 12, color: token.colorTextSecondary }}>窗体大小</span>
        <Segmented
          size="small"
          value={widget.fullHeight ? "full" : widget.autoSize ? "auto" : "manual"}
          onChange={(v) => {
            lastAutoSizeRef.current = null;
            if (v === "full") {
              void patchWidget({ autoSize: false, fullHeight: true });
            } else if (v === "auto") {
              void patchWidget({ autoSize: true, fullHeight: false });
            } else {
              void patchWidget({ autoSize: false, fullHeight: false });
            }
          }}
          options={[
            { label: "手动", value: "manual" },
            { label: "自动", value: "auto" },
            { label: "满高", value: "full" },
          ]}
        />
      </div>
      <div style={{ fontSize: 11, color: token.colorTextTertiary, lineHeight: 1.5, marginTop: -6 }}>
        {widget.fullHeight
          ? "满高：窗体高度铺满当前屏幕工作区高度，宽度保持当前值。"
          : "自动：按内容所需高度 / 宽度自动调整窗体大小（最大不超过当前屏幕工作区）。"}
      </div>
      <div>
        <div
          style={{
            display: "flex",
            justifyContent: "space-between",
            fontSize: 12,
            color: token.colorTextSecondary,
            marginBottom: 2,
          }}
        >
          <span>透明度</span>
          <span>{opacityPct}%</span>
        </div>
        <Slider
          min={0}
          max={100}
          step={5}
          value={opacityPct}
          // 玻璃窗口里 antd 默认 tooltip 是白底白字看不清，且旁边已有实时百分比，直接关掉
          tooltip={{ open: false }}
          onChange={(v) =>
            setWidget((w) => (w ? { ...w, opacity: (v as number) / 100 } : w))
          }
          onChangeComplete={(v) => void patchWidget({ opacity: (v as number) / 100 })}
          style={{ margin: "4px 2px" }}
        />
      </div>
      <div>
        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between" }}>
          <span style={{ fontSize: 12, color: token.colorTextSecondary }}>
            贴边自动隐藏 / 固定桌面
          </span>
        </div>
        <EdgeDockPicker
          value={
            widget.layer === "bottom"
              ? null
              : widget.edgeHide
                ? ((widget.edgeSide ?? null) as TaskWidgetEdgeSide | null)
                : null
          }
          edgesDisabled={widget.layer === "bottom"}
          onChange={(side) =>
            void patchWidget(
              side ? { edgeHide: true, edgeSide: side } : { edgeHide: false },
            )
          }
          pinned={widget.layer === "bottom"}
          onTogglePinned={(pinned) =>
            void patchWidget({ layer: pinned ? "bottom" : "normal" })
          }
        />
        <div style={{ fontSize: 11, color: token.colorTextTertiary, lineHeight: 1.5, marginTop: 4 }}>
          点击四边：窗口立即贴到该边并自动置顶，鼠标移开自动缩进去；点击中心钉子高亮：固定在桌面（始终位于普通窗口下方，此时不再贴边隐藏）。再次点击可取消。
        </div>
      </div>
    </div>
  );

  const pageBody = (
    <div
      className={`kb-task-page-widget ${isGlass ? `kb-glass kb-theme-${themeKey}` : "kb-classic"} flex h-screen w-screen flex-col overflow-hidden`}
      style={{
        color: token.colorText,
        background: isGlass ? undefined : token.colorBgContainer,
        // 经典风格背景 alpha 由 CSS 用 --kb-widget-alpha 合成（见 global.css），
        // 这里把主程序主题底色传给 CSS 变量
        ["--kb-classic-bg" as string]: token.colorBgContainer,
      }}
    >
      <div
        onMouseDown={onTitleBarMouseDown}
        style={{
          height: TITLE_BAR_H,
          flexShrink: 0,
          display: "flex",
          alignItems: "center",
          gap: 4,
          padding: "0 6px 0 12px",
          borderBottom: isGlass
            ? "1px solid rgba(255, 255, 255, 0.14)"
            : `1px solid ${token.colorBorderSecondary}`,
          background: isGlass ? "rgba(255, 255, 255, 0.06)" : token.colorFillQuaternary,
          backdropFilter: isGlass ? "blur(8px)" : undefined,
          userSelect: "none",
        }}
      >
        <div
          style={{
            flex: 1,
            minWidth: 0,
            display: "flex",
            alignItems: "center",
            // 与右侧视图切换栏保持至少 0.5cm 间距（标题栏本身还有 gap: 4）
            marginRight: "0.5cm",
          }}
        >
          <Input
            size="small"
            variant="borderless"
            placeholder="搜索待办"
            prefix={<Search size={13} style={{ color: token.colorTextQuaternary }} />}
            value={keyword}
            onChange={(e) => setKeyword(e.target.value)}
            allowClear
            style={{ maxWidth: 260 }}
          />
        </div>
        <Segmented
          size="small"
          value={viewMode}
          onChange={(v) => setViewMode(v as TaskWidgetViewMode)}
          options={[
            { label: "四象限", value: "quadrant" },
            { label: "日历", value: "calendar" },
            { label: "甘特图", value: "gantt" },
          ]}
        />
        <Button
          size="small"
          type="text"
          icon={<ExternalLink size={13} />}
          onClick={() => void openInMain()}
          aria-label="在主窗口打开当前列表"
          title="在主窗口打开当前列表"
        />
        <Popover
          trigger="click"
          placement="bottomRight"
          arrow={false}
          open={settingsOpen}
          onOpenChange={setSettingsOpen}
          content={settingsContent}
        >
          <Button
            size="small"
            type="text"
            icon={<Settings size={14} />}
            aria-label="窗口设置"
            title="窗口设置"
          />
        </Popover>
        <Button
          size="small"
          type="text"
          icon={<X size={14} />}
          onClick={() => void closeWindow()}
          aria-label="关闭待办窗口"
          title="关闭"
        />
      </div>
      <div
        ref={bodyRef}
        className="flex-1 min-h-0 overflow-hidden"
        style={{ padding: "10px 12px" }}
      >
        {urlReady && (
          <DesktopTasksPage
            embedded
            embeddedFilter={(searchParams.get("taskFilter") ?? "all") as SmartFilter}
            embeddedCategory={searchParams.get("taskCategory")}
            embeddedProject={searchParams.get("taskProject")}
            embeddedArchive={searchParams.get("taskArchive")}
            initialViewMode={viewMode}
            onViewModeChange={(v) => setViewMode(v as TaskWidgetViewMode)}
            initialKeyword={keyword}
            onKeywordChange={setKeyword}
            hideExitButton
            inWidget
          />
        )}
      </div>
    </div>
  );
  return isGlass ? (
    <ConfigProvider theme={glassTheme}>{pageBody}</ConfigProvider>
  ) : (
    pageBody
  );
}
