import { useRef, useState, useEffect, useCallback, lazy, Suspense } from "react";
import { Outlet, useNavigate, useLocation } from "react-router-dom";
import { Layout, Button, theme as antdTheme, Tooltip, Dropdown, message } from "antd";
import { PushpinOutlined, PushpinFilled } from "@ant-design/icons";
import { Search, Palette, ArrowLeft, ArrowRight, PanelLeftClose, PanelLeftOpen, MessageSquare } from "lucide-react";
import { getCurrentWindow, type Window } from "@tauri-apps/api/window";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { useAppStore } from "@/store";
import {
  SIDE_PANEL_MIN_WIDTH,
  SIDE_PANEL_MAX_WIDTH,
  SIDE_PANEL_DEFAULT_WIDTH,
} from "@/store";
import { getThemesByCategory } from "@/theme/tokens";
import type { ThemeMode } from "@/theme/tokens";
import { ActivityBar, deriveActiveViewFromPath } from "./ActivityBar";
import { SidePanel, viewHasPanel } from "./SidePanel";
import { DesktopNotesListHost } from "@/pages/notes";
import { ModuleActions } from "@/components/module/ModuleActions";
import { TabBar } from "./TabBar";
import { WindowControls } from "./WindowControls";
import { FocusModeExitDock } from "./FocusModeExitDock";
import { InstanceBadge } from "./InstanceBadge";
import { RibbonBar } from "./RibbonBar";
import { CommandPalette } from "@/components/ui/CommandPalette";
import { QuickCaptureAsrModal } from "@/components/QuickCaptureAsrModal";
import { AsrToggleController } from "@/components/AsrToggleController";
import { ShortcutsPanel } from "@/components/ui/ShortcutsPanel";
import { createBlankAndOpen } from "@/lib/noteCreator";
import { UpdateBadge } from "@/components/ui/UpdateBadge";
import { UpdateModal } from "@/components/ui/UpdateModal";
import { WhatsNewModal } from "@/components/ui/WhatsNewModal";
import { ExternalOpenPrompt } from "@/components/ExternalOpenPrompt";
import { useUpdater } from "@/components/updater/UpdaterProvider";
import { SyncStatusButton } from "./SyncStatusButton";
import { TourEntry } from "@/components/onboarding/TourEntry";
import { FeedbackModal } from "@/components/feedback/FeedbackModal";
import { syncV1Api } from "@/lib/api";

const { Header, Sider, Content } = Layout;

// 文档编辑器宿主（keep-alive）：懒加载，首次进入文档编辑页后才拉取编辑器 chunk
const DesktopEditorTabsHost = lazy(() =>
  import("@/pages/notes/editor").then((m) => ({ default: m.DesktopEditorTabsHost })),
);

// macOS 上使用 titleBarStyle: "Overlay" 保留原生红黄绿按钮（见 tauri.macos.conf.json）。
// 避免 `decorations: false` 触发 NSWindow setStyleMask 反复重建（2026-04-22 卡死根因）。
// 因此 Mac 下需隐藏自绘 WindowControls，并给 Header 左侧留出 ~80px 让位给系统按钮。
const IS_MAC =
  typeof navigator !== "undefined" && /Mac OS X|Macintosh/.test(navigator.userAgent);
const HEADER_LEFT_PADDING = IS_MAC ? 80 : 16;

function getAppWindow(): Window | null {
  try {
    return getCurrentWindow();
  } catch {
    return null;
  }
}

/** Header 中间的可拖拽空白区域 */
function DragRegion() {
  const windowRef = useRef<Window | null>(getAppWindow());

  function handleMouseDown(e: React.MouseEvent) {
    if (e.buttons === 1 && windowRef.current) {
      if (e.detail === 2) {
        windowRef.current.toggleMaximize();
      } else {
        windowRef.current.startDragging();
      }
    }
  }

  return (
    <div
      onMouseDown={handleMouseDown}
      style={{
        flex: 1,
        height: "100%",
        cursor: "default",
        userSelect: "none",
      }}
    />
  );
}

/** ActivityBar 固定宽度（与 ActivityBar.tsx 内硬编码保持一致） */
const ACTIVITY_BAR_WIDTH = 64;

/**
 * 跟踪 React Router history 栈位置，给 Header 后退/前进按钮提供 disabled 信号。
 * React Router v7 在 window.history.state 上挂了 `idx` 字段，配合 length 即可判断
 * 是否能前进/后退，不需要自己维护栈。location 变更（含 POP）都会触发刷新。
 */
function useHistoryNav() {
  const location = useLocation();
  const [state, setState] = useState(() => ({
    idx: (window.history.state as { idx?: number })?.idx ?? 0,
    len: window.history.length,
  }));
  useEffect(() => {
    setState({
      idx: (window.history.state as { idx?: number })?.idx ?? 0,
      len: window.history.length,
    });
  }, [location]);
  return {
    canGoBack: state.idx > 0,
    canGoForward: state.idx < state.len - 1,
  };
}

export function AppLayout() {
  const {
    themeCategory,
    lightTheme, darkTheme,
    setLightTheme, setDarkTheme,
    setThemeCategory,
    focusMode: focusModeRaw, setFocusMode,
    focusModeKeepTabs,
    alwaysOnTop, setAlwaysOnTop,
    activeView,
    sidePanelWidth, setSidePanelWidth,
    sidePanelVisible, toggleSidePanel,
  } = useAppStore();
  const activeTheme = themeCategory === "light" ? lightTheme : darkTheme;
  const { token } = antdTheme.useToken();

  // Pop-out 窗口：window label 以 `popout-` 开头则进精简模式（复用 focusMode 的隐藏逻辑：
  // 无侧边栏 / Header / Tabs，仅渲染 Outlet 的文档编辑器）。
  // Why label 而不是 URL query：`?` 在 Windows 路径里非法，会让 WebviewUrl::App 把 URL
  // 拼坏 → 白屏 + Win32 消息循环卡死（主窗冻结）。
  const isPopoutWindow = (() => {
    const w = getAppWindow();
    return !!w && w.label.startsWith("popout-");
  })();
  const focusMode = focusModeRaw || isPopoutWindow;

  const location = useLocation();

  // 外部 md 打开方式选择弹窗（资源管理器双击 / 单实例转交）
  const [externalOpenPath, setExternalOpenPath] = useState<string | null>(null);

  // 专注模式只属于「文档编辑页」：离开编辑器（返回列表 / 搜索 / 标签切到白板等）
  // 自动退出。否则 Header / 侧栏 / 标签栏全被隐藏，列表页变成一具没有出口的空壳。
  // 排除 /notes/opening、/notes/browse（外部 .md 过渡页 / 只读浏览页），它们不是编辑态。
  const isNoteEditorRoute = /^\/notes\/(?!opening$|browse$)[^/]+$/.test(location.pathname);

  useEffect(() => {
    if (focusModeRaw && !isNoteEditorRoute) setFocusMode(false);
  }, [focusModeRaw, isNoteEditorRoute, setFocusMode]);
  // 当前路由是否为"全页路由"（不属于任何 ActivityBar 视图，且本身有自己的左侧导航）。
  // 这类路由下 SidePanel 必须强制隐藏——否则用户从文档跳过来仍会看到文档面板（bug）
  const isStandalonePage =
    location.pathname === "/settings" ||
    location.pathname.startsWith("/settings/") ||
    location.pathname === "/about" ||
    location.pathname.startsWith("/about/");

  // 插件视图路由：Content 不应加 padding / overflow，由插件页面自行控制布局
  const isPluginViewRoute = location.pathname.startsWith("/plugin-view/");

  // 文档编辑页：滚动由编辑器内部的正文主列 / 大纲列各自负责，
  // Content 不能再作为滚动容器，否则窗口最右会出现“整页”滚动条。
  const isEditorRoute = /^\/notes\/\d+\/?$/.test(location.pathname);
  // 标签栏（文档列表按钮 + 文档标签）只在文档相关页面显示；
  // 日记 / 待办 / 设置等其它页面不应出现这一行。
  const isDocTabRoute =
    location.pathname === "/notes" ||
    location.pathname.startsWith("/notes/") ||
    location.pathname.startsWith("/whiteboard/") ||
    location.pathname === "/archify" ||
    location.pathname === "/graph" ||
    location.pathname === "/mindmap" ||
    location.pathname === "/office";
  // 编辑器宿主常驻：首次进入文档编辑页后一直挂载，切到文档列表/其他页面只隐藏，
  // 这样编辑器容器与文档列表容器互相独立，返回任何已打开文档 tab 都无需重新加载。
  const [editorHostActivated, setEditorHostActivated] = useState(isEditorRoute);
  useEffect(() => {
    if (isEditorRoute) setEditorHostActivated(true);
  }, [isEditorRoute]);
  // 文档列表同样作为独立常驻容器：首次进入 /notes 后保持挂载，切去文档编辑页只隐藏
  const isNotesListRoute = location.pathname === "/notes";
  const [notesListActivated, setNotesListActivated] = useState(isNotesListRoute);
  useEffect(() => {
    if (isNotesListRoute) setNotesListActivated(true);
  }, [isNotesListRoute]);
  // 记录文档列表页最后停留时的查询串（?folder=... 等），供「文档列表」入口返回时还原状态
  useEffect(() => {
    if (isNotesListRoute) {
      useAppStore.getState().setNotesListLastSearch(location.search);
    }
  }, [isNotesListRoute, location.search]);

  // SidePanel 是否最终可见：视图自身有 panel + 用户未手动折叠 + 不在 standalone/插件路由
  const panelShown =
    !isStandalonePage && !isPluginViewRoute && sidePanelVisible && viewHasPanel(activeView);
  // 折叠按钮是否值得显示：当前视图本身要有 panel，否则按钮没有作用对象
  const canTogglePanel = !isStandalonePage && !isPluginViewRoute && viewHasPanel(activeView);
  const { canGoBack, canGoForward } = useHistoryNav();
  // Sider 永远只占 ActivityBar 宽度（48px），SidePanel 走绝对定位浮层覆盖在主区上方，
  // 这样 panel 出现/消失不会让主内容横向 reflow，彻底消掉"home → notes"卡顿
  const siderWidth = ACTIVITY_BAR_WIDTH;

  // SidePanel 容器 DOM 引用：拖拽时直接改样式，避免 React 每 mousemove 重渲染
  const panelRef = useRef<HTMLDivElement>(null);
  const handleRef = useRef<HTMLDivElement>(null);

  const startPanelResize = useCallback(
    (e: React.MouseEvent) => {
      e.preventDefault();
      const startX = e.clientX;
      const startW = sidePanelWidth;
      let pendingWidth = startW;
      let rafId: number | null = null;

      function applyWidth(w: number) {
        const panel = panelRef.current;
        if (panel) {
          // 浮层模式下只需要改 width；不再依赖 flex（已脱离 Sider 内部 flex 容器）
          panel.style.width = `${w}px`;
        }
        if (handleRef.current) {
          handleRef.current.style.left = `${ACTIVITY_BAR_WIDTH + w - 2}px`;
        }
      }

      function onMove(ev: MouseEvent) {
        const next = Math.max(
          SIDE_PANEL_MIN_WIDTH,
          Math.min(SIDE_PANEL_MAX_WIDTH, startW + (ev.clientX - startX)),
        );
        pendingWidth = next;
        if (rafId == null) {
          rafId = requestAnimationFrame(() => {
            rafId = null;
            applyWidth(pendingWidth);
          });
        }
      }
      function onUp() {
        if (rafId != null) {
          cancelAnimationFrame(rafId);
          rafId = null;
        }
        document.removeEventListener("mousemove", onMove);
        document.removeEventListener("mouseup", onUp);
        document.body.style.userSelect = "";
        document.body.style.cursor = "";
        document.body.classList.remove("sidebar-resizing");
        // 松手时把最终宽度写入 store（触发一次渲染 + 持久化）
        setSidePanelWidth(pendingWidth);
      }
      document.addEventListener("mousemove", onMove);
      document.addEventListener("mouseup", onUp);
      document.body.style.userSelect = "none";
      document.body.style.cursor = "col-resize";
      document.body.classList.add("sidebar-resizing");
    },
    [sidePanelWidth, setSidePanelWidth],
  );
  const navigate = useNavigate();

  // URL → activeView 单向同步：任意来源的 navigate（ActivityBar / 命令面板 /
  // 快捷键 / 文档列表跳转等）都会更新 store.activeView，保证 SidePanel 正确分发
  useEffect(() => {
    const derived = deriveActiveViewFromPath(location.pathname);
    if (derived && derived !== useAppStore.getState().activeView) {
      useAppStore.getState().setActiveView(derived);
    }
  }, [location.pathname]);

  // 双击 md 打开本应用 / 应用内"打开 md"按钮后的系统级落点：
  // 1) 首次启动：后端把 argv 里的 md 路径存到 AppState，这里拉一次
  // 2) 已打开应用时：single-instance 插件把新 argv emit 成 "open-md-file" 事件
  useEffect(() => {
    let unlisten: UnlistenFn | null = null;

    function openByPath(path: string) {
      // 先询问「加入文档库 / 仅浏览」，由选择弹窗决定后续路由
      setExternalOpenPath(path);
    }

    // 启动时拉一次
    invoke<string | null>("take_pending_open_md_path")
      .then((path) => {
        if (path) openByPath(path);
      })
      .catch(() => {
        // 启动期没有 md 参数属于正常
      });

    // 监听"第二实例带来的 md 路径"
    listen<string>("open-md-file", (ev) => {
      if (ev.payload) openByPath(ev.payload);
    }).then((fn) => {
      unlisten = fn;
    });

    return () => {
      unlisten?.();
    };
    // 只在挂载时注册一次监听；setState 稳定，无需其它依赖
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // 托盘菜单事件（新建/今日/搜索/同步结果），在应用全局只注册一次
  useEffect(() => {
    const unlisteners: UnlistenFn[] = [];

    listen("tray:new-note", () => {
      createBlankAndOpen(null, navigate, { useDefaults: true });
    }).then((fn) => unlisteners.push(fn));

    listen("tray:open-daily", () => {
      navigate("/daily");
    }).then((fn) => unlisteners.push(fn));

    listen("tray:open-search", () => {
      setPaletteOpen(true);
    }).then((fn) => unlisteners.push(fn));

    // 应用内 ASR 控制器 fallback：当 Ctrl+Shift+Space 触发时焦点不在可注入输入框，
    // controller 会 dispatch window CustomEvent("asr:open_capture") → 这里打开 Modal
    const onAsrOpenCapture = () => setAsrCaptureOpen(true);
    window.addEventListener("asr:open_capture", onAsrOpenCapture);
    unlisteners.push(() => window.removeEventListener("asr:open_capture", onAsrOpenCapture));

    listen<{ success: boolean; error?: string; stats?: { notesCount?: number } }>(
      "sync:manual-push-result",
      (e) => {
        if (e.payload.success) {
          const n = e.payload.stats?.notesCount;
          message.success(
            typeof n === "number" ? `已同步 ${n} 条文档到云端` : "同步成功"
          );
        } else {
          message.error(`同步失败：${e.payload.error || "未知错误"}`);
        }
      }
    ).then((fn) => unlisteners.push(fn));

    // 全局快捷键「剪贴板 → 新文档」捕获成功后的事件：刷新文档列表 / 首页统计。
    // 后端已经走系统通知反馈，这里只负责让 UI 跟上。
    listen("quick_capture:note_created", () => {
      useAppStore.getState().bumpNotesRefresh();
    }).then((fn) => unlisteners.push(fn));

    listen("tray:check-update", async () => {
      const key = "tray-check-update";
      message.loading({ content: "正在检查更新…", key, duration: 0 });
      const r = await checkManually();
      if (r.error) {
        message.error({ content: `检查更新失败：${r.error}`, key });
      } else if (!r.hasUpdate) {
        message.success({ content: "已是最新版本", key });
      } else {
        // 有更新：checkManually 内部已自动打开 UpdateModal
        message.destroy(key);
      }
    }).then((fn) => unlisteners.push(fn));

    // 托盘 CheckMenuItem 切换"窗口置顶"后回传：skipEmit 避免再回流到 Rust
    listen<boolean>("rust:always-on-top-changed", (e) => {
      useAppStore.getState().setAlwaysOnTop(e.payload, { skipEmit: true });
    }).then((fn) => unlisteners.push(fn));

    return () => {
      unlisteners.forEach((fn) => fn());
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const [paletteOpen, setPaletteOpen] = useState(false);
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const [asrCaptureOpen, setAsrCaptureOpen] = useState(false);
  const [feedbackOpen, setFeedbackOpen] = useState(false);
  // 更新状态来自 App 顶层 UpdaterProvider 的单例（Rust 侧只有一份状态，多窗口共享）
  const updater = useUpdater();
  const update = updater?.update ?? null;
  const phase = updater?.phase ?? "idle";
  const progress = updater?.progress ?? 0;
  const modalOpen = updater?.modalOpen ?? false;
  const openModal = updater?.openModal ?? (() => {});
  const closeModal = updater?.closeModal ?? (() => {});
  const checkManually =
    updater?.checkManually ??
    (async (): Promise<{ hasUpdate: boolean; error?: string }> => ({
      hasUpdate: false,
    }));
  const installAndRelaunch = updater?.installAndRelaunch;

  // 桌面便签的「在主窗口打开 / 详情」；托盘更新状态项的「打开更新 / 立即安装」。
  useEffect(() => {
    let cancelled = false;
    const unlisteners: UnlistenFn[] = [];
    const keep = (fn: UnlistenFn) => (cancelled ? fn() : unlisteners.push(fn));
    listen<string>("task-widget:navigate", (e) => {
      if (typeof e.payload === "string" && e.payload) navigate(e.payload);
    }).then(keep);
    listen("tray:open-update", () => openModal()).then(keep);
    listen("tray:install-update", () => {
      if (installAndRelaunch) void installAndRelaunch();
    }).then(keep);
    return () => {
      cancelled = true;
      unlisteners.forEach((fn) => fn());
    };
  }, [navigate, openModal, installAndRelaunch]);

  // 启动时静默 pull：让用户从其他设备做的修改自动拉到本地，避免后续编辑产生冲突。
  // 只主窗（label === 'main'）跑一次：pop-out 子窗共用同一个 DB，没必要重复 pull。
  // 延迟 3s 让 UI 先就绪；失败用 message.warning 不打断当前页。
  useEffect(() => {
    const w = getAppWindow();
    if (w && w.label !== "main") return;
    const timer = setTimeout(async () => {
      try {
        const backends = await syncV1Api.listBackends();
        const enabled = backends.filter((b) => b.enabled);
        const errs: string[] = [];
        for (const b of enabled) {
          try {
            await syncV1Api.pull(b.id);
          } catch (e) {
            errs.push(`${b.name}: ${e}`);
          }
        }
        if (errs.length > 0) {
          message.warning(`启动同步：${errs.length} 个后端拉取失败（${errs.join("；")}）`);
        }
      } catch {
        // backends 列表读不到属于早期初始化阶段问题，静默
      }
    }, 3000);
    return () => clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const themeMenuItems = [
    { type: "group" as const, label: "亮色主题", children: getThemesByCategory("light").map(t => ({
      key: t.key,
      label: <span className="flex items-center gap-2">
        <span className="flex gap-1">{t.colors.slice(0,3).map((c,i) => <span key={i} style={{width:10,height:10,borderRadius:3,background:c,display:'inline-block'}} />)}</span>
        {t.label}
      </span>,
    }))},
    { type: "group" as const, label: "暗色主题", children: getThemesByCategory("dark").map(t => ({
      key: t.key,
      label: <span className="flex items-center gap-2">
        <span className="flex gap-1">{t.colors.slice(0,3).map((c,i) => <span key={i} style={{width:10,height:10,borderRadius:3,background:c,display:'inline-block'}} />)}</span>
        {t.label}
      </span>,
    }))},
  ];

  function handleThemeSelect({ key }: { key: string }) {
    const mode = key as ThemeMode;
    if (mode.startsWith("light")) {
      setLightTheme(mode);
      setThemeCategory("light");
    } else {
      setDarkTheme(mode);
      setThemeCategory("dark");
    }
  }

  const handleGlobalKeyDown = useCallback((e: KeyboardEvent) => {
    if ((e.ctrlKey || e.metaKey) && e.key === "k") {
      e.preventDefault();
      setPaletteOpen((prev) => !prev);
    }
    if (e.key === "F1") {
      e.preventDefault();
      setShortcutsOpen((prev) => !prev);
    }
    if (e.key === "Escape" && focusMode) {
      setFocusMode(false);
    }
    // F11 只在主窗的文档编辑页生效：专注模式已绑定编辑器路由；
    // popout 窗口天然是精简布局（无 Header），在里面再切专注只会切出
    // 一个没有退出胶囊的状态，所以一并排除。
    if (e.key === "F11" && isNoteEditorRoute && !isPopoutWindow) {
      e.preventDefault();
      setFocusMode(!focusMode);
    }
    // Alt + ←/→ 历史后退/前进
    if (e.altKey && e.key === "ArrowLeft") {
      e.preventDefault();
      navigate(-1);
    }
    if (e.altKey && e.key === "ArrowRight") {
      e.preventDefault();
      navigate(1);
    }
    // Ctrl/Cmd + N 新建文档
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "n") {
      e.preventDefault();
      createBlankAndOpen(null, navigate, { useDefaults: true });
    }
  }, [focusMode, setFocusMode, navigate, isNoteEditorRoute, isPopoutWindow]);

  useEffect(() => {
    window.addEventListener("keydown", handleGlobalKeyDown);
    return () => window.removeEventListener("keydown", handleGlobalKeyDown);
  }, [handleGlobalKeyDown]);

  return (
    <Layout
      className={focusModeRaw ? "app-focus-mode" : undefined}
      style={{ height: "100vh", position: "relative" }}
      // 全局右键守卫：input/textarea/[contenteditable=true] 白名单（搜索框 / Tiptap 编辑器
      // 内部仍走浏览器原生剪切/复制/粘贴菜单），其他位置吞 WebView 默认菜单。
      // 各 panel / 页面已接入的自定义菜单子级 onContextMenu 先跑 preventDefault + ctx.open，
      // 不影响。这相当于提前启用 #16 守卫的等效效果——P0/P1 已接入完，体验全局一致
      onContextMenu={(e) => {
        const t = e.target as HTMLElement | null;
        if (!t) return;
        if (t.closest("input, textarea, [contenteditable='true']")) return;
        e.preventDefault();
      }}
    >
      {!focusMode && (
        <Sider
          width={siderWidth}
          style={{
            borderRight: `1px solid ${token.colorBorderSecondary}`,
            // 顶部 Header 横跨窗口最左侧（对齐知识库 App 布局），侧栏从 Header 下方开始
            paddingTop: 48,
          }}
        >
          <ActivityBar />
        </Sider>
      )}
      {/*
        SidePanel 浮层：用 absolute 覆盖在主区上方而不是占布局位置。
        切到/离开有 panel 的 view 时，主区不会因 sider 宽度变化而回流，
        消除 home→notes 的卡顿。
      */}
      {!focusMode && panelShown && (
        <div
          ref={panelRef}
          className="side-panel-enter"
          style={{
            position: "absolute",
            top: 48,
            left: ACTIVITY_BAR_WIDTH,
            width: sidePanelWidth,
            bottom: 0,
            // 高透明度让主区背景自然透出，视觉融入主体不显"浮层卡片"
            // hex 后缀 80 ≈ 50% alpha；亮/暗色主题都能从 token.colorBgContainer 自动取
            background: `${token.colorBgContainer}80`,
            backdropFilter: "blur(10px) saturate(180%)",
            WebkitBackdropFilter: "blur(10px) saturate(180%)",
            borderRight: `1px solid ${token.colorBorderSecondary}`,
            overflow: "hidden",
            zIndex: 40,
          }}
        >
          <SidePanel />
        </div>
      )}
      {/* 可拖拽调节 SidePanel 宽度的手柄：绝对定位叠在 SidePanel 右边缘 */}
      {!focusMode && panelShown && (
        <div
          ref={handleRef}
          role="separator"
          aria-orientation="vertical"
          aria-label="拖动调整面板宽度"
          onMouseDown={startPanelResize}
          onDoubleClick={() => setSidePanelWidth(SIDE_PANEL_DEFAULT_WIDTH)}
          title="拖动调整宽度（双击恢复默认）"
          style={{
            position: "absolute",
            top: 48,
            left: ACTIVITY_BAR_WIDTH + sidePanelWidth - 2,
            width: 5,
            height: "calc(100% - 48px)",
            cursor: "col-resize",
            zIndex: 50,
            background: "transparent",
          }}
          className="hover:bg-blue-500/20 active:bg-blue-500/40 transition-colors"
        />
      )}
      <Layout
        style={{
          // 主区让出 SidePanel 的宽度，避免被浮层遮挡。
          // 浮层只做出现/消失的动画，主区用 transition 平滑过渡 margin，
          // 二者解耦：sider 宽度永远不变（无 reflow 卡顿），只有这个 margin 在变化。
          //
          // 专注模式下 SidePanel 浮层本身被隐藏，但若仍套用旧 margin 会在主区
          // 左侧留出 ~280px 空白，所以这里用 focusMode 一并清掉
          marginLeft: !focusMode && panelShown ? sidePanelWidth : 0,
          // Header 固定横跨整个窗口，主内容列让出 48px 标题栏高度
          paddingTop: focusMode ? 0 : 48,
          transition: "margin-left 180ms cubic-bezier(0.2, 0.8, 0.2, 1)",
        }}
      >
        {!focusMode && (
        <Header
          style={{
            position: "fixed",
            top: 0,
            left: 0,
            right: 0,
            zIndex: 60,
            padding: 0,
            height: 48,
            lineHeight: "48px",
            display: "flex",
            alignItems: "center",
            borderBottom: `1px solid ${token.colorBorderSecondary}`,
            boxSizing: "border-box",
          }}
        >
          {/* 左段：品牌 + 折叠面板 + 后退/前进 + 当前模块（对齐参考 KB 标题栏布局）。
              宽度在面板展开时跟随「活动栏 + 侧栏」，面板收起时按内容自适应（最小 250px 留拖拽空白），
              全部走正常文档流，避免绝对定位压住品牌文字。 */}
          <div
            style={{
              flex: "none",
              display: "flex",
              alignItems: "center",
              gap: 4,
              height: "100%",
              width: panelShown ? ACTIVITY_BAR_WIDTH + sidePanelWidth : undefined,
              minWidth: 250,
              paddingLeft: HEADER_LEFT_PADDING,
              paddingRight: 6,
              boxSizing: "border-box",
              transition: "width 180ms cubic-bezier(0.2, 0.8, 0.2, 1)",
            }}
          >
            <Tooltip title="石榴 Pom">
              <button
                type="button"
                onClick={() => navigate("/")}
                style={{
                  display: "flex",
                  alignItems: "center",
                  gap: 6,
                  padding: "4px 8px",
                  marginRight: "auto",
                  border: "none",
                  background: "transparent",
                  cursor: "pointer",
                  color: token.colorText,
                  borderRadius: 6,
                  lineHeight: 1,
                  flexShrink: 0,
                  whiteSpace: "nowrap",
                }}
              >
                <img
                  src="/icon.png"
                  alt="石榴 Pom"
                  style={{
                    width: 22,
                    height: 22,
                    borderRadius: 5,
                    objectFit: "cover",
                    display: "block",
                  }}
                />
                <span style={{ fontSize: 14, fontWeight: 600, letterSpacing: 0.2 }}>
                  石榴
                </span>
                <span
                  style={{
                    fontSize: 10,
                    fontWeight: 500,
                    color: token.colorTextTertiary,
                    letterSpacing: 0.2,
                  }}
                >
                  Pom
                </span>
              </button>
            </Tooltip>
            {canTogglePanel && (
              <Tooltip title={sidePanelVisible ? "折叠面板" : "展开面板"}>
                <Button
                  type="text"
                  icon={
                    sidePanelVisible ? (
                      <PanelLeftClose size={16} />
                    ) : (
                      <PanelLeftOpen size={16} />
                    )
                  }
                  onClick={toggleSidePanel}
                />
              </Tooltip>
            )}
            <Tooltip title="后退 (Alt+←)">
              <Button
                type="text"
                icon={<ArrowLeft size={16} />}
                disabled={!canGoBack}
                onClick={() => navigate(-1)}
              />
            </Tooltip>
            <Tooltip title="前进 (Alt+→)">
              <Button
                type="text"
                icon={<ArrowRight size={16} />}
                disabled={!canGoForward}
                onClick={() => navigate(1)}
              />
            </Tooltip>
          </div>
          {/* 模块名 + 帮助入口：放在左段之后，位于主文档区上方（左段宽度对齐侧栏右边界） */}
          <ModuleActions />
          <DragRegion />
          <InstanceBadge />
          <DragRegion />
          <div style={{ display: "flex", alignItems: "center" }}>
            <UpdateBadge
              update={update}
              phase={phase}
              progress={progress}
              onClick={openModal}
              onCheck={() => void checkManually()}
            />
            <TourEntry />
            <Tooltip title="问题反馈">
              <Button
                type="text"
                icon={<MessageSquare size={16} />}
                onClick={() => setFeedbackOpen(true)}
              />
            </Tooltip>
            <RibbonBar />
            <Tooltip title="搜索 (Ctrl+K)">
              <Button
                type="text"
                icon={<Search size={16} />}
                onClick={() => setPaletteOpen(true)}
              />
            </Tooltip>
            <Dropdown menu={{ items: themeMenuItems, onClick: handleThemeSelect, selectedKeys: [activeTheme] }} trigger={["click"]}>
              <Tooltip title="切换主题">
                <Button type="text" icon={<Palette size={16} />} />
              </Tooltip>
            </Dropdown>
            <SyncStatusButton />
            <Tooltip title={alwaysOnTop ? "取消置顶" : "窗口置顶"}>
              <Button
                type="text"
                icon={alwaysOnTop ? <PushpinFilled /> : <PushpinOutlined />}
                onClick={() => setAlwaysOnTop(!alwaysOnTop)}
                style={alwaysOnTop ? { color: token.colorPrimary } : undefined}
              />
            </Tooltip>
            {!IS_MAC && <WindowControls />}
          </div>
        </Header>
        )}
        {/* 专注模式默认保留标签栏（focusModeKeepTabs）：活动栏/侧栏/顶栏都隐藏后，
            标签栏是唯一还能切文档的入口，一并隐藏就成了「锁死」。
            popout 窗口复用 focusMode 的精简布局，但它本身不需要标签栏。 */}
        {!isPopoutWindow && (!focusModeRaw || focusModeKeepTabs) && isDocTabRoute && <TabBar />}
        <Content
          style={{
            padding: isPluginViewRoute ? 0 : (focusMode ? 0 : 24),
            // popout 窗口用 OS 原生标题栏（decorations:true），顶部 ~32px 被系统占用，
            // 给内容让位，否则编辑器 topbar 会被系统标题栏盖住
            paddingTop: isPluginViewRoute ? 0 : (isPopoutWindow ? 32 : (focusMode ? 0 : 24)),
            // 文档列表底部（分页条）贴近窗口下边框，对齐 KB 底部风格
            // 文档列表页白色卡片直接贴近窗口底边，不留缝隙
            paddingBottom: isPluginViewRoute ? 0 : (focusMode ? 0 : (isNotesListRoute ? 0 : 24)),
            // popout 模式下两侧给一点透气 padding，主窗有 SidePanel/Sider 视觉分隔，
            // popout 内容直接贴窗框看着挤
            paddingLeft: isPopoutWindow ? 16 : undefined,
            paddingRight: isPopoutWindow ? 16 : undefined,
            overflow:
              isPluginViewRoute || isEditorRoute || isNotesListRoute
                ? "hidden"
                : "auto",
            // 文档列表页：Content 作为纵向 flex 容器，让列表页根节点 flex-1 真正撑满剩余高度，
            // 分页条才能贴底（否则百分比高度链在 flex 项上不可靠）
            ...(isNotesListRoute && {
              display: "flex",
              flexDirection: "column" as const,
            }),
          }}
        >
          {(isEditorRoute || editorHostActivated) && (
            <div style={{ display: isEditorRoute ? undefined : "none" }}>
              <Suspense fallback={null}>
                <DesktopEditorTabsHost />
              </Suspense>
            </div>
          )}
          {(isNotesListRoute || notesListActivated) && (
            <DesktopNotesListHost active={isNotesListRoute} />
          )}
          <Outlet />
        </Content>
      </Layout>
      {/* 专注模式：Header 已隐藏，需要独立的退出入口与 Windows 窗口控制按钮 */}
      {focusModeRaw && !isPopoutWindow && (
        <>
          <FocusModeExitDock onExit={() => setFocusMode(false)} />
          {!IS_MAC && (
            // Header 是 Windows 下最小化/最大化/关闭按钮的唯一宿主；
            // 专注模式隐藏 Header 后，这里把它们悬浮回窗口右上角。
            <div className="app-focus-window-controls">
              <WindowControls />
            </div>
          )}
        </>
      )}
      <ExternalOpenPrompt
        path={externalOpenPath}
        onClose={() => setExternalOpenPath(null)}
      />
      <CommandPalette
        open={paletteOpen}
        onClose={() => setPaletteOpen(false)}
        onOpenShortcuts={() => { setPaletteOpen(false); setShortcutsOpen(true); }}
      />
      <ShortcutsPanel open={shortcutsOpen} onClose={() => setShortcutsOpen(false)} />
      <QuickCaptureAsrModal
        open={asrCaptureOpen}
        onClose={() => setAsrCaptureOpen(false)}
      />
      <UpdateModal open={modalOpen} onClose={closeModal} />
      {/* 更新后首次打开弹一次「新功能」 */}
      <WhatsNewModal />
      <FeedbackModal
        open={feedbackOpen}
        onClose={() => setFeedbackOpen(false)}
      />
      <AsrToggleController />
    </Layout>
  );
}
