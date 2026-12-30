import { useState, useEffect, useCallback, useMemo, useRef, Fragment } from "react";
import { useNavigate } from "react-router-dom";
import {
  Input,
  Typography,
  Button,
  Modal,
  Popover,
  Radio,
  Segmented,
  App as AntdApp,
  theme as antdTheme,
} from "antd";
import {
  NotebookText,
  CalendarDays,
  Pin,
  Bot,
  CheckSquare,
  PencilLine,
  Send,
  Flame,
  MessageCircle,
  Check,
  Star,
  Copy,
  Edit3,
  Trash2,
  ExternalLink,
  ChevronRight,
  ChevronLeft,
  CornerDownRight,
  PenTool,
  Eye,
  EyeOff,
  FilePenLine,
  Plus,
  X,
  RotateCcw,
  ListChecks,
  Settings,
} from "lucide-react";
import { Tooltip as AntTooltip } from "antd";
import { listen } from "@tauri-apps/api/event";
import rehypeRaw from "rehype-raw";
import { MarkdownContent } from "@/components/ai/MarkdownContent";
import {
  noteApi,
  dailyApi,
  systemApi,
  taskApi,
  trashApi,
  aiChatApi,
  imageApi,
  noteTaskApi,
  sourceWritebackApi,
} from "@/lib/api";
import { useContextMenu } from "@/hooks/useContextMenu";
import {
  ContextMenuOverlay,
  type ContextMenuEntry,
} from "@/components/ui/ContextMenuOverlay";
import { relativeTime, localYmd, todayYmd } from "@/lib/utils";
import { HOME_TODO_PAGE, isHomeTodoPageShape } from "@/lib/taskWidget";
import { EmptyState } from "@/components/ui/EmptyState";
import { NewNoteButton } from "@/components/NewNoteButton";
import { NewTodoButton } from "@/components/NewTodoButton";
import { MicButton } from "@/components/MicButton";
import { HomeSearchInput } from "@/components/HomeSearchInput";
import { useAppStore } from "@/store";
import { useHomeWidgetsStore } from "@/store/homeWidgets";
import { useHomeAiPromptsStore } from "@/store/homeAiPrompts";
import { HomeAiPromptsModal } from "@/components/home/HomeAiPromptsModal";
import {
  useHomeLayoutStore,
  type HomeWidgetId,
  GRID_COLS,
  GRID_GAP,
  GRID_FINE_FACTOR,
  WIDGET_ROW_HEIGHT,
  MIN_COL_SPAN,
  MAX_COL_SPAN,
  MIN_ROW_SPAN,
  MAX_ROW_SPAN,
} from "@/store/homeLayout";
import {
  DndContext,
  closestCenter,
  PointerSensor,
  useSensor,
  useSensors,
  type DragEndEvent,
} from "@dnd-kit/core";
import {
  SortableContext,
  rectSortingStrategy,
  arrayMove,
} from "@dnd-kit/sortable";
import { SortableWidget } from "@/components/home/SortableWidget";
import { HomeWidget } from "@/components/home/HomeWidget";
import { WritingHeatmap } from "@/components/home/WritingHeatmap";
import { useFeatureEnabled } from "@/hooks/useFeatureEnabled";
import type {
  Note,
  DashboardStats,
  DailyWritingStat,
  Task,
  AiConversation,
  NotesOnDay,
  NoteTask,
} from "@/types";
import { SubtaskList } from "@/components/tasks/SubtaskList";
import { TaskModal } from "@/components/tasks/TaskModal";
import { CreateTaskModal } from "@/components/tasks/CreateTaskModal";
import { PinToDesktopSwitch } from "@/components/tasks/PinToDesktopSwitch";
import {
  escapeHtml,
  fileToBase64,
  imageFilesFrom,
  quickImagesHtml,
  quickTextToNote,
} from "@/lib/quickNote";

const { Text } = Typography;

/** 待办速览的四个分组 */
type TodoTab = "overdue" | "today" | "upcoming" | "noDue";

/** 卡片缩放手柄方向：e=右边缘调宽，s=下边缘调高，se=右下角同时调 */
type ResizeDir = "e" | "s" | "se";

interface ResizeSession {
  id: HomeWidgetId;
  dir: ResizeDir;
  startX: number;
  startY: number;
  startCols: number;
  startRows: number;
  lastCols: number;
  lastRows: number;
  stepX: number;
  stepY: number;
}

/** 日记正文是否有实际内容（忽略编辑器空文档占位 `<p></p>`、纯空白） */
function diaryHasContent(content: string | null | undefined): boolean {
  if (!content) return false;
  const plain = content
    .replace(/<[^>]*>/g, "")
    .replace(/&nbsp;/gi, " ")
    .trim();
  return plain.length > 0;
}

/** 按小时给问候语 */
function greetingFor(hour: number): string {
  if (hour < 5) return "夜深了";
  if (hour < 9) return "早上好";
  if (hour < 12) return "上午好";
  if (hour < 14) return "中午好";
  if (hour < 18) return "下午好";
  return "晚上好";
}

/** 「11 月 3 日 · 星期二」 */
function homeDateLabel(d: Date): string {
  const wk = ["日", "一", "二", "三", "四", "五", "六"][d.getDay()];
  return `${d.getMonth() + 1} 月 ${d.getDate()} 日 · 星期${wk}`;
}

/** 笔记类型图标块：日记橙、白板蓝、普通笔记主色 */
function NoteTypeIcon({ isDaily, noteType }: { isDaily: boolean; noteType: string }) {
  const { token } = antdTheme.useToken();
  const whiteboard = noteType === "whiteboard";
  return (
    <span
      className="kb-cico sm"
      title={isDaily ? "日记" : whiteboard ? "白板" : "笔记"}
      style={{ color: isDaily ? token.colorWarning : whiteboard ? token.colorInfo : token.colorPrimary }}
    >
      {isDaily ? <CalendarDays size={14} /> : whiteboard ? <PenTool size={14} /> : <NotebookText size={14} />}
    </span>
  );
}

/** 观测元素高度：返回 [高度, 回调 ref]。折叠/展开导致挂载变化时自动重连。 */
function useMeasuredHeight(fallback: number): [number, (node: HTMLDivElement | null) => void] {
  const [height, setHeight] = useState(fallback);
  const roRef = useRef<ResizeObserver | null>(null);
  const observe = useCallback((node: HTMLDivElement | null) => {
    roRef.current?.disconnect();
    if (!node) return;
    const ro = new ResizeObserver(() => setHeight(node.clientHeight));
    ro.observe(node);
    setHeight(node.clientHeight);
    roRef.current = ro;
  }, []);
  useEffect(() => () => roRef.current?.disconnect(), []);
  return [height, observe];
}

/**
 * 桌面端首页（对齐知识库新版）：
 *   ① 页头：日期 + 问候 + 搜索 + 新建笔记 + 重置布局 + 隐私模式
 *   ② 今日任务（左 1/3 · 简化列表，1 行高）｜ 随手记（右 2/3 · 1 行高，支持粘贴图片）
 *   ③ 待办（快速添加 + 分组胶囊）｜ 笔记（最近编辑 / 置顶）
 *   ④ 写作活力（5 指标 + 年度热力图）｜ 问 AI
 *
 * 保留原工作台的拖拽排序、列宽/行高调整、折叠、「重置布局」。
 */
function DesktopHomePage() {
  const navigate = useNavigate();
  const { token } = antdTheme.useToken();
  const { message } = AntdApp.useApp();
  const refreshTaskStats = useAppStore((s) => s.refreshTaskStats);
  const notesRefreshTick = useAppStore((s) => s.notesRefreshTick);
  const privacyMode = useHomeWidgetsStore((s) => s.privacyMode);
  const aiSuggestions = useHomeAiPromptsStore((s) => s.suggestions);
  const hydrateAiPrompts = useHomeAiPromptsStore((s) => s.hydrate);

  // 功能模块开关：用户在设置里关闭某模块时，首页相关的卡片/按钮也要联动隐藏
  const tasksEnabled = useFeatureEnabled("tasks");
  const dailyEnabled = useFeatureEnabled("daily");
  const aiEnabled = useFeatureEnabled("ai");

  // ─── 数据状态 ─────────────────────────────────────
  const [recentNotes, setRecentNotes] = useState<Note[]>([]);
  const [pinnedNotes, setPinnedNotes] = useState<Note[]>([]);
  /** 笔记总数（笔记列表口径：不含日记 / 隐藏） */
  const [notesTotal, setNotesTotal] = useState(0);
  const [stats, setStats] = useState<DashboardStats | null>(null);
  const [trend, setTrend] = useState<DailyWritingStat[]>([]);
  /** 今日待办速览(今天 + 逾期,前端筛 / 切片) */
  const [todayTasks, setTodayTasks] = useState<Task[]>([]);
  /** 即将到期速览(今天之后,按 due 升序) */
  const [upcomingTasks, setUpcomingTasks] = useState<Task[]>([]);
  /** 无截止日期速览 */
  const [noDueTasks, setNoDueTasks] = useState<Task[]>([]);
  /** 最近 AI 会话(用于"问 AI"卡 fallback 列表) */
  const [recentChats, setRecentChats] = useState<AiConversation[]>([]);
  /** 今日日记字数；null = 今天还没有日记（用只读 get，不能凭空建日记） */
  const [todayDailyWords, setTodayDailyWords] = useState<number | null>(null);
  /** 今日日记里的任务（解析日记正文 - [ ] / - [x]）；null = 加载中 */
  const [diaryTasks, setDiaryTasks] = useState<NoteTask[] | null>(null);
  const [hasTodayDiary, setHasTodayDiary] = useState(false);
  /** 今天日记是否有实际内容（决定「好记性不如烂笔头」颜色） */
  const [hasTodayDiaryContent, setHasTodayDiaryContent] = useState(false);
  const [pendingDiaryTaskKeys, setPendingDiaryTaskKeys] = useState<Set<string>>(new Set());
  const todayDailyIdRef = useRef<number | null>(null);
  const [loading, setLoading] = useState(true);

  // ─── 首页布局（可拖拽排序 + 拖拽调整宽高） ────────────
  const {
    widgets,
    hydrate: hydrateLayout,
    setOrder,
    resizeWidget,
    resetLayout,
  } = useHomeLayoutStore();
  const gridRef = useRef<HTMLDivElement | null>(null);
  const resizeSessionRef = useRef<ResizeSession | null>(null);
  const [resizePreview, setResizePreview] = useState<{
    id: HomeWidgetId;
    colSpan: number;
    rowSpan: number;
  } | null>(null);

  const dndSensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 8 } }),
  );

  /** 根据功能开关过滤可见 widget */
  const visibleWidgets = useMemo(() => {
    return widgets.filter((w) => {
      switch (w.id) {
        // 随手记不随日记模块开关消失：关掉日记仍可「存为新笔记」
        case "quick-note":
          return true;
        case "daily-tasks":
          // 今日任务来自今天的日记；日记模块关闭时不显示
          return dailyEnabled;
        case "todo":
          return tasksEnabled;
        case "ai":
          return aiEnabled;
        default:
          return true;
      }
    });
  }, [widgets, dailyEnabled, tasksEnabled, aiEnabled]);

  const visibleWidgetIds = useMemo(
    () => visibleWidgets.map((w) => w.id),
    [visibleWidgets],
  );

  // ─── 输入态 ───────────────────────────────────────
  const [searchKeyword, setSearchKeyword] = useState("");
  const [quickNote, setQuickNote] = useState("");
  const [quickNoteSaving, setQuickNoteSaving] = useState(false);
  /** 随手记写入今天日记的方式：task = `- [ ]` 任务 / note = 带时间戳的随笔（默认随笔） */
  const [quickMode, setQuickMode] = useState<"task" | "note">("note");
  const [aiQuestion, setAiQuestion] = useState("");
  const [aiPromptsOpen, setAiPromptsOpen] = useState(false);
  /** 随手记里粘贴的图片（保存时才存进对应笔记的素材目录）；url 是预览用的 blob 地址 */
  const [quickImages, setQuickImages] = useState<{ file: File; url: string }[]>([]);
  /** 待办卡顶部的快速添加 */
  const [quickTodo, setQuickTodo] = useState("");
  /** 往快速添加框里粘了截图：打开完整新建弹窗，带上已打的字和截图 */
  const [todoPasteDraft, setTodoPasteDraft] = useState<{ title: string; files: File[] } | null>(null);
  const [quickTodoSaving, setQuickTodoSaving] = useState(false);
  /** 笔记卡当前看哪个标签 */
  const [noteTab, setNoteTab] = useState<"recent" | "pinned">("recent");
  /** 文档卡单选中的文档：随笔「加入文档」时若有选中则追加到该文档 */
  const [selectedDoc, setSelectedDoc] = useState<{ id: number; title: string } | null>(null);
  /** 待办卡当前看哪个分组；null = 还没手动选过 */
  const [todoTab, setTodoTab] = useState<TodoTab | null>(null);
  /** 热力图点开的那天 */
  const [dayPick, setDayPick] = useState<{ date: string; rect: DOMRect } | null>(null);
  const [dayNotes, setDayNotes] = useState<NotesOnDay | null>(null);
  /** 写作活力热力图视图：按年 / 按月（切换在卡片标题栏右上角） */
  const [heatmapMode, setHeatmapMode] = useState<"year" | "month">("year");
  /** 按月视图的月份偏移：0 = 本月，-1 = 上个月（切换控件在统计信息行） */
  const [heatmapMonthOffset, setHeatmapMonthOffset] = useState(0);
  /** 按年视图的年份偏移：0 = 今年，-1 = 去年（切换控件在统计信息行） */
  const [heatmapYearOffset, setHeatmapYearOffset] = useState(0);
  /** 已按需加载过的写作品份，避免重复请求 */
  const trendLoadedYearsRef = useRef<Set<number>>(new Set());
  /** 「好记性不如烂笔头」点击弹出的今日日记预览 */
  const [diaryPopOpen, setDiaryPopOpen] = useState(false);
  const [diaryPopContent, setDiaryPopContent] = useState<string | null>(null);
  const [diaryPopLoading, setDiaryPopLoading] = useState(false);
  /** 待办统一弹窗（详情/编辑同窗） */
  const [taskDetail, setTaskDetail] = useState<Task | null>(null);
  const [expandedTodoIds, setExpandedTodoIds] = useState<Set<number>>(new Set());

  // 待办 / 笔记卡片内容区高度 → 能放几行（随高度档位 / 窗口自适应）
  const [todoBodyHeight, todoBodyRef] = useMeasuredHeight(240);
  const [notesBodyHeight, notesBodyRef] = useMeasuredHeight(240);
  const todoRows = useMemo(
    () => Math.max(1, Math.floor((todoBodyHeight - 24) / 40) - 2),
    [todoBodyHeight],
  );
  const noteRows = useMemo(
    () => Math.max(2, Math.floor((notesBodyHeight - 24) / 40)),
    [notesBodyHeight],
  );

  // ─── 数据加载 ─────────────────────────────────────
  const loadDashboard = useCallback(async () => {
    setLoading(true);
    try {
      const [notesResult, dashStats, trendData, allTodos, chats, todayDaily] =
        await Promise.all([
          // 拉 24 条：要拆成「最近」和「置顶」两组，窗口高时每组最多能放十几条
          noteApi.list({ page: 1, page_size: 24 }),
          systemApi.getDashboardStats(),
          // 初始只拉最近 364 天（覆盖当前自然年）；切换年份时再按需加载对应年份
          systemApi.getWritingTrend(364),
          taskApi.list({ status: 0 }).catch(() => [] as Task[]),
          aiChatApi.listConversations().catch(() => [] as AiConversation[]),
          dailyApi.get(todayYmd()).catch(() => null),
        ]);
      setRecentNotes(notesResult.items.filter((n) => !n.is_pinned));
      setNotesTotal(notesResult.total);
      setPinnedNotes(notesResult.items.filter((n) => n.is_pinned));
      setStats(dashStats);
      setTrend(trendData);
      // 初始 364 天已覆盖当前自然年
      trendLoadedYearsRef.current.add(new Date().getFullYear());
      // 四段筛：逾期+今日 / 今天之后（不卡 7 天）/ 无截止日期
      const todayEnd = new Date();
      todayEnd.setHours(23, 59, 59, 999);
      const open = allTodos.filter((t) => t.status === 0);
      const allWithDue = open.filter((t) => t.due_date);
      const noDue = open.filter((t) => !t.due_date);
      const sortByDue = (a: Task, b: Task) =>
        new Date(a.due_date!).getTime() - new Date(b.due_date!).getTime();
      const todayOrOverdue = allWithDue
        .filter((t) => new Date(t.due_date!).getTime() <= todayEnd.getTime())
        .sort(sortByDue);
      const upcoming = allWithDue
        .filter((t) => new Date(t.due_date!).getTime() > todayEnd.getTime())
        .sort(sortByDue);
      const noDueSorted = [...noDue].sort((a, b) => {
        if (a.important !== b.important) return a.important ? -1 : 1;
        return new Date(b.created_at).getTime() - new Date(a.created_at).getTime();
      });
      setTodayTasks(todayOrOverdue);
      setUpcomingTasks(upcoming);
      setNoDueTasks(noDueSorted);
      setRecentChats(chats.slice(0, 3));
      setTodayDailyWords(todayDaily ? todayDaily.word_count : null);
    } catch (e) {
      console.error("加载首页数据失败:", e);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    loadDashboard();
    void hydrateLayout();
    void hydrateAiPrompts();
  }, [loadDashboard, hydrateLayout, hydrateAiPrompts]);

  /** 按需加载指定年份的写作趋势（切换年份时调用，合并进现有 trend 缓存） */
  const ensureTrendYear = useCallback(async (year: number) => {
    if (trendLoadedYearsRef.current.has(year)) return;
    trendLoadedYearsRef.current.add(year);
    const now = new Date();
    const start = new Date(year, 0, 1);
    if (start.getTime() > now.getTime()) return;
    const days = Math.ceil((now.getTime() - start.getTime()) / 86400000) + 1;
    try {
      const data = await systemApi.getWritingTrend(days);
      setTrend((prev) => {
        const map = new Map(prev.map((d) => [d.date, d]));
        for (const d of data) map.set(d.date, d);
        return [...map.values()].sort((a, b) => a.date.localeCompare(b.date));
      });
    } catch (e) {
      trendLoadedYearsRef.current.delete(year);
      console.warn("加载年份写作趋势失败:", e);
    }
  }, []);

  // ─── 今日任务卡：读取今天日记正文里的 - [ ] / - [x] ───────────
  const loadDiaryTasks = useCallback(async () => {
    const today = todayYmd();
    try {
      const [note, all] = await Promise.all([
        dailyApi.get(today).catch(() => null),
        noteTaskApi.listDaily(true, today).catch(() => [] as NoteTask[]),
      ]);
      todayDailyIdRef.current = note?.id ?? null;
      setHasTodayDiary(!!note);
      setHasTodayDiaryContent(diaryHasContent(note?.content));
      setDiaryTasks(all);
    } catch (e) {
      console.warn("加载今日任务失败:", e);
      setDiaryTasks([]);
    }
  }, []);

  useEffect(() => {
    void loadDiaryTasks();
  }, [loadDiaryTasks]);

  // 别处（如文档/外部）触发刷新
  useEffect(() => {
    if (notesRefreshTick === 0) return;
    void loadDiaryTasks();
  }, [notesRefreshTick, loadDiaryTasks]);

  // 日记自动保存 / 勾选写回后防抖刷新（只关心今天这篇日记）
  useEffect(() => {
    let cancelled = false;
    let timer: number | undefined;
    let unlisten: (() => void) | undefined;
    listen<{ id?: number }>("note:updated", (ev) => {
      if (cancelled) return;
      const id = ev.payload?.id;
      if (
        id != null &&
        todayDailyIdRef.current != null &&
        id !== todayDailyIdRef.current
      ) {
        return;
      }
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        if (!cancelled) void loadDiaryTasks();
      }, 600);
    })
      .then((fn) => (cancelled ? fn() : (unlisten = fn)))
      .catch(() => {});
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
      unlisten?.();
    };
  }, [loadDiaryTasks]);

  // 勾选 / 取消今日任务：与日记页「今日任务」一致，直接改写日记正文
  const handleToggleDiaryTask = useCallback(
    async (t: NoteTask) => {
      const key = `${t.note_id}:${t.line}`;
      if (pendingDiaryTaskKeys.has(key)) return;
      const next = !t.checked;
      setPendingDiaryTaskKeys((s) => new Set(s).add(key));
      setDiaryTasks(
        (xs) =>
          xs?.map((x) =>
            x.note_id === t.note_id && x.line === t.line
              ? { ...x, checked: next }
              : x,
          ) ?? xs,
      );
      try {
        const r = await noteTaskApi.toggle(t, next);
        const wb = r.writeback;
        if (wb?.kind === "conflict") {
          message.warning(
            "已在应用里勾选，但外部 md 文件刚被别的软件改过，没有写回。打开日记保存一次即可处理冲突。",
          );
        } else if (wb?.kind === "missing") {
          message.warning("已在应用里勾选，但找不到关联的外部 md 文件，没有写回。");
        }
      } catch (e) {
        message.error(String(e));
        setDiaryTasks(
          (xs) =>
            xs?.map((x) =>
              x.note_id === t.note_id && x.line === t.line
                ? { ...x, checked: t.checked }
                : x,
            ) ?? xs,
        );
      } finally {
        setPendingDiaryTaskKeys((s) => {
          const n = new Set(s);
          n.delete(key);
          return n;
        });
      }
    },
    [pendingDiaryTaskKeys, message],
  );

  const handleDragEnd = useCallback(
    (event: DragEndEvent) => {
      const { active, over } = event;
      if (!over || active.id === over.id) return;
      const allIds = widgets.map((w) => w.id);
      const oldIdx = allIds.indexOf(active.id as HomeWidgetId);
      const newIdx = allIds.indexOf(over.id as HomeWidgetId);
      if (oldIdx === -1 || newIdx === -1) return;
      setOrder(arrayMove(allIds, oldIdx, newIdx));
    },
    [widgets, setOrder],
  );

  // ─── 拖拽调整卡片宽高（吸附 12 列网格 + 固定行高） ────────────
  const startResize = useCallback(
    (e: React.PointerEvent<HTMLDivElement>, id: HomeWidgetId, dir: ResizeDir) => {
      if (e.button !== 0) return;
      const grid = gridRef.current;
      const w = widgets.find((x) => x.id === id);
      if (!grid || !w) return;
      e.preventDefault();
      e.stopPropagation();
      try {
        e.currentTarget.setPointerCapture(e.pointerId);
      } catch {
        /* 某些环境不支持 pointer capture，退回 window 监听 */
      }
      const cellW = (() => {
        const cs = getComputedStyle(grid);
        const innerW =
          grid.clientWidth -
          (parseFloat(cs.paddingLeft) || 0) -
          (parseFloat(cs.paddingRight) || 0);
        return (innerW - (GRID_COLS - 1) * GRID_GAP) / GRID_COLS;
      })();
      resizeSessionRef.current = {
        id,
        dir,
        startX: e.clientX,
        startY: e.clientY,
        startCols: w.colSpan,
        startRows: w.rowSpan,
        lastCols: w.colSpan,
        lastRows: w.rowSpan,
        stepX: cellW + GRID_GAP,
        stepY: WIDGET_ROW_HEIGHT + GRID_GAP,
      };
      setResizePreview({ id, colSpan: w.colSpan, rowSpan: w.rowSpan });
      document.body.style.cursor =
        dir === "e" ? "ew-resize" : dir === "s" ? "ns-resize" : "nwse-resize";
      document.body.style.userSelect = "none";
    },
    [widgets],
  );

  useEffect(() => {
    const onMove = (e: PointerEvent) => {
      const s = resizeSessionRef.current;
      if (!s) return;
      const dCols = Math.round((e.clientX - s.startX) / s.stepX);
      const dRows = Math.round((e.clientY - s.startY) / s.stepY);
      const colSpan =
        s.dir === "s"
          ? s.startCols
          : Math.min(MAX_COL_SPAN, Math.max(MIN_COL_SPAN, s.startCols + dCols));
      const rowSpan =
        s.dir === "e"
          ? s.startRows
          : Math.min(MAX_ROW_SPAN, Math.max(MIN_ROW_SPAN, s.startRows + dRows));
      if (colSpan === s.lastCols && rowSpan === s.lastRows) return;
      s.lastCols = colSpan;
      s.lastRows = rowSpan;
      setResizePreview({ id: s.id, colSpan, rowSpan });
    };
    const finish = () => {
      const s = resizeSessionRef.current;
      if (!s) return;
      resizeSessionRef.current = null;
      document.body.style.cursor = "";
      document.body.style.userSelect = "";
      setResizePreview(null);
      if (s.lastCols !== s.startCols || s.lastRows !== s.startRows) {
        resizeWidget(s.id, s.lastCols, s.lastRows);
      }
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", finish);
    window.addEventListener("pointercancel", finish);
    return () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", finish);
      window.removeEventListener("pointercancel", finish);
      document.body.style.cursor = "";
      document.body.style.userSelect = "";
    };
  }, [resizeWidget]);

  const handleResetLayout = useCallback(() => {
    Modal.confirm({
      title: "重置首页布局",
      content: "将所有 Widget 的位置、宽度和高度恢复为默认。",
      okText: "重置",
      cancelText: "取消",
      onOk: () => {
        resetLayout();
        message.success("已重置为默认布局");
      },
    });
  }, [resetLayout, message]);

  // ─── 搜索 ─────────────────────────────────────────
  const handleSearch = useCallback(() => {
    if (searchKeyword.trim()) {
      navigate(`/search?q=${encodeURIComponent(searchKeyword.trim())}`);
    }
  }, [searchKeyword, navigate]);

  // ─── 今天的日记跳转 ────────────────────────────────
  const handleTodayNote = useCallback(async () => {
    try {
      const today = todayYmd();
      await dailyApi.getOrCreate(today);
      navigate(`/daily?date=${today}`);
    } catch (e) {
      message.error(`打开今天的日记失败: ${e}`);
    }
  }, [navigate, message]);

  /** 读取今天的日记内容（「好记性不如烂笔头」点击预览用） */
  const loadDiaryPreview = useCallback(async () => {
    setDiaryPopLoading(true);
    try {
      const note = await dailyApi.get(todayYmd());
      setDiaryPopContent(note?.content ?? "");
      setHasTodayDiaryContent(diaryHasContent(note?.content));
    } catch (e) {
      setDiaryPopContent("");
      message.error(`读取今天的日记失败：${e}`);
    } finally {
      setDiaryPopLoading(false);
    }
  }, [message]);

  // ─── 随手记的图片：粘贴进来先只做预览，保存时才存进目标笔记 ───────────
  const addQuickImages = useCallback((files: File[]) => {
    setQuickImages((prev) => [...prev, ...files.map((file) => ({ file, url: URL.createObjectURL(file) }))]);
  }, []);
  const removeQuickImage = useCallback((url: string) => {
    URL.revokeObjectURL(url);
    setQuickImages((prev) => prev.filter((i) => i.url !== url));
  }, []);
  const clearQuickImages = useCallback(() => {
    setQuickImages((prev) => {
      prev.forEach((i) => URL.revokeObjectURL(i.url));
      return [];
    });
  }, []);
  /** 把随手记里的图片存进这篇笔记的素材目录，返回正文里要追加的片段 */
  const saveQuickImagesTo = useCallback(
    async (noteId: number) => {
      const rels: string[] = [];
      for (const { file } of quickImages) {
        const ext = (file.type.split("/")[1] || "png").replace("jpeg", "jpg");
        rels.push(await imageApi.save(noteId, file.name || `image.${ext}`, await fileToBase64(file)));
      }
      return quickImagesHtml(rels);
    },
    [quickImages],
  );
  const quickHasContent = quickNote.trim() !== "" || quickImages.length > 0;

  // ─── 随手记：记到今天的日记（任务 / 随笔） ────────────
  const handleQuickSaveNote = useCallback(async () => {
    const text = quickNote.trim();
    if (!text && quickImages.length === 0) return;
    if (quickMode === "task" && !text) return;
    setQuickNoteSaving(true);
    try {
      const today = todayYmd();
      const daily = await dailyApi.getOrCreate(today);
      let appendBlock: string;
      let okMsg: string;
      if (quickMode === "task") {
        // 任务：一行一个 `- [ ]`；多行输入 / 粘贴了带列表符号的文本也逐行拆成任务
        const taskLines = text
          .split(/[\r\n]+/)
          .map((raw) =>
            raw
              .replace(/^\s*(?:[-*+]|\d+[.)])\s+\[[ xX]\]\s*/, "")
              .replace(/^\s*(?:[-*+]|\d+[.)])\s+/, "")
              .replace(/^\s*\[[ xX]\]\s*/, "")
              .trim(),
          )
          .filter(Boolean)
          .map((line) => `- [ ] ${line}`);
        if (taskLines.length === 0) return;
        const imgs = quickImages.length > 0 ? await saveQuickImagesTo(daily.id) : "";
        appendBlock = taskLines.join("\n") + "\n" + imgs;
        okMsg =
          taskLines.length > 1
            ? `已添加 ${taskLines.length} 条任务到今天的日记`
            : "已添加到今天的日记任务";
      } else {
        const now = new Date();
        const hhmm = `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`;
        // 用时间戳前缀分隔多条快速记录,内容追加到 content 末尾(content 是 HTML)
        appendBlock =
          `<p><strong>[${hhmm}]</strong>${text ? " " + escapeHtml(text).replace(/\n/g, "<br>") : ""}</p>` +
          (await saveQuickImagesTo(daily.id));
        okMsg = "已加入今天的日记";
      }
      const rawBase = daily.content || "";
      // 编辑器空文档会存成 <p></p>，先视为无正文；否则紧跟单换行的 - [ ] 会被 HTML 块吞成普通文字
      const base =
        quickMode === "task" &&
        /^(?:\s*<p>\s*(?:<br\s*\/?>)?\s*<\/p>\s*)+$/.test(rawBase)
          ? ""
          : rawBase;
      let newContent: string;
      if (quickMode === "task") {
        const trimmed = base.replace(/[ \t]+$/, "");
        const trailingNewlines = (trimmed.match(/\n+$/) ?? [""])[0].length;
        const lastLine = trimmed.trimEnd().split(/\r?\n/).pop() ?? "";
        const continuesTaskList = /^\s*(?:[-*+]|\d+[.)])\s+\[[ xX]\]/.test(lastLine);
        // 接在任务列表后只需一个换行；否则空一行，避免被 HTML 块 / 段落吞并
        const needed = continuesTaskList ? 1 : 2;
        const sep = trimmed ? "\n".repeat(Math.max(0, needed - trailingNewlines)) : "";
        newContent = trimmed + sep + appendBlock;
      } else {
        newContent = rawBase + appendBlock;
      }
      await noteApi.update(daily.id, {
        title: daily.title,
        content: newContent,
        folder_id: daily.folder_id,
      });
      message.success(okMsg);
      setQuickNote("");
      clearQuickImages();
      loadDashboard();
      useAppStore.getState().bumpNotesRefresh();
    } catch (e) {
      message.error(`保存失败: ${e}`);
    } finally {
      setQuickNoteSaving(false);
    }
  }, [quickNote, quickImages.length, quickMode, message, loadDashboard, saveQuickImagesTo, clearQuickImages]);

  // ─── 随手记：追加到选中文档末尾（带时间戳） ────────────
  const handleQuickAppendToDoc = useCallback(
    async (doc: { id: number; title: string }) => {
      const text = quickNote.trim();
      if (!text && quickImages.length === 0) return;
      setQuickNoteSaving(true);
      try {
        const note = await noteApi.get(doc.id);
        if (note.is_encrypted) {
          message.error("该文档已加密，暂不支持追加");
          return;
        }
        const now = new Date();
        const hhmm = `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`;
        // 外部 .md 文档正文是 Markdown（写回磁盘），追加纯 Markdown 段落；
        // 站内文档正文是编辑器 HTML，追加 HTML 段落。
        const isExternalMd = note.source_file_type === "md";
        const imagesHtml = await saveQuickImagesTo(note.id);
        const base = note.content || "";
        let newContent: string;
        if (isExternalMd) {
          const line = text
            ? text
                .split(/\r?\n/)
                .map((l) => l.trimEnd())
                .join("  \n")
            : "";
          const mdBlock = `**[${hhmm}]**${line ? " " + line : ""}`;
          newContent = (base.trimEnd() ? base.trimEnd() + "\n\n" : "") + mdBlock + "\n" + imagesHtml;
        } else {
          const appendBlock =
            `<p><strong>[${hhmm}]</strong>${text ? " " + escapeHtml(text).replace(/\n/g, "<br>") : ""}</p>` +
            imagesHtml;
          newContent = base + appendBlock;
        }
        await noteApi.update(note.id, {
          title: note.title,
          content: newContent,
          folder_id: note.folder_id,
        });
        // 外部文档正文唯一真相在磁盘：写回原 .md 文件，否则编辑器/其他软件看不到追加内容
        if (isExternalMd) {
          const wb = await sourceWritebackApi.writeBack(note.id, false);
          if (wb.kind === "conflict") {
            message.warning(
              `已加入本地副本，但《${note.title}》对应的外部文件被其他软件修改过，未写回磁盘。`,
            );
          } else if (wb.kind === "missing") {
            message.warning(`已加入本地副本，但找不到《${note.title}》对应的外部文件，未写回磁盘。`);
          } else {
            message.success(`已加入文档「${note.title}」`);
          }
        } else {
          message.success(`已加入文档「${note.title}」`);
        }
        setQuickNote("");
        clearQuickImages();
        loadDashboard();
        useAppStore.getState().bumpNotesRefresh();
      } catch (e) {
        message.error(`保存失败: ${e}`);
      } finally {
        setQuickNoteSaving(false);
      }
    },
    [quickNote, quickImages.length, message, loadDashboard, saveQuickImagesTo, clearQuickImages],
  );

  // ─── 随手记：存为新笔记（第一行当标题） ─────────────
  const handleQuickSaveAsNote = useCallback(async () => {
    const text = quickNote.trim();
    if (!text && quickImages.length === 0) return;
    setQuickNoteSaving(true);
    try {
      const { title, content } = text
        ? quickTextToNote(text)
        : { title: `日记 ${todayYmd()}`, content: "" };
      const note = await noteApi.create({ title, content, folder_id: null });
      // 图片要存在这篇笔记的目录下，所以先建笔记、再存图、再补进正文
      if (quickImages.length > 0) {
        const imagesHtml = await saveQuickImagesTo(note.id);
        await noteApi.update(note.id, { title, content: content + imagesHtml, folder_id: null });
      }
      message.success(`已加入文档「${title}」`);
      setQuickNote("");
      clearQuickImages();
      loadDashboard();
      useAppStore.getState().bumpNotesRefresh();
    } catch (e) {
      message.error(`保存失败: ${e}`);
    } finally {
      setQuickNoteSaving(false);
    }
  }, [quickNote, quickImages.length, message, loadDashboard, saveQuickImagesTo, clearQuickImages]);

  /** 随笔「加入文档」：有选中文档则确认追加，否则确认新建文档 */
  const handleQuickAddToDoc = useCallback(() => {
    if (!quickNote.trim() && quickImages.length === 0) return;
    const target = selectedDoc;
    Modal.confirm({
      title: target ? `是否将随笔加入《${target.title}》？` : "是否创建新文档？",
      okText: target ? "加入" : "创建",
      cancelText: "取消",
      onOk: async () => {
        if (target) await handleQuickAppendToDoc(target);
        else await handleQuickSaveAsNote();
      },
    });
  }, [quickNote, quickImages.length, selectedDoc, handleQuickAppendToDoc, handleQuickSaveAsNote]);

  // ─── 待办卡顶部快速添加：默认今天到期 ───────────────
  const handleQuickAddTodo = useCallback(async () => {
    const title = quickTodo.trim();
    if (!title) return;
    setQuickTodoSaving(true);
    try {
      await taskApi.create({ title, due_date: `${todayYmd()} 00:00:00` });
      setQuickTodo("");
      setTodoTab("today");
      refreshTaskStats();
      loadDashboard();
    } catch (e) {
      message.error(`添加待办失败: ${e}`);
    } finally {
      setQuickTodoSaving(false);
    }
  }, [quickTodo, message, refreshTaskStats, loadDashboard]);

  // ─── 热力图：点某天列出当天写过的笔记 ─────────────────
  const handleSelectDay = useCallback(
    (date: string, el: HTMLElement) => {
      setDayPick({ date, rect: el.getBoundingClientRect() });
      setDayNotes(null);
      systemApi
        .listNotesWrittenOn(date)
        .then(setDayNotes)
        .catch((e) => {
          setDayPick(null);
          message.error(`读取 ${date} 的笔记失败: ${e}`);
        });
    },
    [message],
  );

  // ─── 完成 / 切换待办状态 ──────────────────────────
  const handleToggleTask = useCallback(
    async (id: number) => {
      try {
        await taskApi.toggleStatus(id);
        refreshTaskStats();
        loadDashboard();
      } catch (e) {
        message.error(`操作失败: ${e}`);
      }
    },
    [message, refreshTaskStats, loadDashboard],
  );

  /** 首页待办勾选框：标记完成前弹窗确认；已完成的恢复未完成直接生效 */
  const requestToggleTask = useCallback(
    (task: Task) => {
      if (task.status === 1) {
        void handleToggleTask(task.id);
        return;
      }
      Modal.confirm({
        title: "标记为完成？",
        content: `确定将「${task.title}」标记为完成吗？`,
        okText: "标记完成",
        cancelText: "取消",
        onOk: () => handleToggleTask(task.id),
      });
    },
    [handleToggleTask],
  );

  /** 同时 patch todayTasks / upcomingTasks / noDueTasks */
  const patchTask = useCallback((id: number, patch: Partial<Task>) => {
    setTodayTasks((prev) =>
      prev.map((t) => (t.id === id ? { ...t, ...patch } : t)),
    );
    setUpcomingTasks((prev) =>
      prev.map((t) => (t.id === id ? { ...t, ...patch } : t)),
    );
    setNoDueTasks((prev) =>
      prev.map((t) => (t.id === id ? { ...t, ...patch } : t)),
    );
  }, []);

  // ─── 右键菜单（笔记 + 待办两个 widget） ─────────────
  const noteCtx = useContextMenu<Note>();
  const taskCtx = useContextMenu<Task>();

  const noteMenuItems: ContextMenuEntry[] = useMemo(() => {
    const p = noteCtx.state.payload;
    if (!p) return [];
    return [
      {
        key: "open",
        label: "打开笔记",
        icon: <ExternalLink size={13} />,
        onClick: () => {
          noteCtx.close();
          navigate(`/notes/${p.id}`);
        },
      },
      {
        key: "copy-wiki",
        label: "复制为 wiki 链接",
        icon: <Copy size={13} />,
        onClick: () => {
          noteCtx.close();
          const link = `[[${p.title || "无标题"}]]`;
          navigator.clipboard
            .writeText(link)
            .then(() => message.success(`已复制：${link}`))
            .catch((e) => message.error(`复制失败：${e}`));
        },
      },
      { type: "divider" },
      {
        key: "trash",
        label: "移到回收站",
        icon: <Trash2 size={13} />,
        danger: true,
        onClick: () => {
          noteCtx.close();
          Modal.confirm({
            title: `把「${p.title || "(无标题)"}」移到回收站？`,
            content: "可以在回收站恢复。",
            okText: "移入回收站",
            okButtonProps: { danger: true },
            async onOk() {
              try {
                await trashApi.softDelete(p.id);
                message.success("已移到回收站");
                loadDashboard();
              } catch (e) {
                message.error(`删除失败：${e}`);
              }
            },
          });
        },
      },
    ];
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [noteCtx.state.payload]);

  const taskMenuItems: ContextMenuEntry[] = useMemo(() => {
    const p = taskCtx.state.payload;
    if (!p) return [];
    const done = p.status === 1;
    return [
      {
        key: "toggle",
        label: done ? "标记为未完成" : "标记已完成",
        icon: <Check size={13} />,
        onClick: () => {
          taskCtx.close();
          void handleToggleTask(p.id);
        },
      },
      {
        key: "edit",
        label: "在待办页打开",
        icon: <Edit3 size={13} />,
        onClick: () => {
          taskCtx.close();
          navigate(`/tasks?taskId=${p.id}`);
        },
      },
      { type: "divider" },
      {
        key: "delete",
        label: "删除任务",
        icon: <Trash2 size={13} />,
        danger: true,
        onClick: () => {
          taskCtx.close();
          Modal.confirm({
            title: `删除任务「${p.title || "(无标题)"}」？`,
            content: "此操作不可恢复。",
            okText: "删除",
            okButtonProps: { danger: true },
            async onOk() {
              try {
                await taskApi.delete(p.id);
                message.success("已删除");
                refreshTaskStats();
                loadDashboard();
              } catch (e) {
                message.error(`删除失败：${e}`);
              }
            },
          });
        },
      },
    ];
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [taskCtx.state.payload]);

  // ─── 问 AI 直接发送 ───────────────────────────────
  const handleAskAi = useCallback(async () => {
    const q = aiQuestion.trim();
    if (!q) return;
    try {
      const conv = await aiChatApi.createConversation(q.slice(0, 30));
      navigate("/ai", {
        state: { activeConvId: conv.id, pendingPrompt: q },
      });
      setAiQuestion("");
    } catch (e) {
      message.error(`新建会话失败: ${e}`);
    }
  }, [aiQuestion, navigate, message]);

  // ─── 派生指标(纯前端从 trend 计算) ────────────────
  const vitalityMetrics = useMemo(() => {
    // trend 是按日期升序,只含有笔记的日期（后端已含日记、排除外部索引）
    const todayStr = localYmd(new Date());
    const trendByDate = new Map(trend.map((d) => [d.date, d]));

    // 连续写作天数:从今天往前数,直到某天没写作
    let streak = 0;
    const cursor = new Date();
    for (let i = 0; i < 365; i++) {
      const ymd = localYmd(cursor);
      const d = trendByDate.get(ymd);
      if (d && d.word_count > 0) {
        streak++;
        cursor.setDate(cursor.getDate() - 1);
      } else {
        // 如果今天还没写,允许从昨天起算(避免一进首页就 = 0)
        if (i === 0) {
          cursor.setDate(cursor.getDate() - 1);
          continue;
        }
        break;
      }
    }

    // 距上次写作:用后端 last_written_at（含日记、排除导入）
    const lastWritingAt = stats?.last_written_at ?? undefined;
    const lastSinceLabel = lastWritingAt ? relativeTime(lastWritingAt) : "—";

    // 本周字数(最近 7 天) + 上周字数(8-14 天)对比
    let thisWeek = 0;
    let lastWeek = 0;
    const now = new Date();
    for (let i = 0; i < 14; i++) {
      const d = new Date(now);
      d.setDate(now.getDate() - i);
      const ymd = localYmd(d);
      const stat = trendByDate.get(ymd);
      if (!stat) continue;
      if (i < 7) thisWeek += stat.word_count;
      else lastWeek += stat.word_count;
    }
    const weekDelta = lastWeek > 0
      ? Math.round(((thisWeek - lastWeek) / lastWeek) * 100)
      : null;

    return {
      totalNotes: stats?.total_notes ?? 0,
      totalWords: stats?.total_words ?? 0,
      streak,
      lastSinceLabel,
      thisWeekWords: thisWeek,
      weekDelta,
      todayStr,
      trendByDate,
    };
  }, [trend, stats]);

  // 待办速览四段：逾期（昨天及更早）/ 今日 / 即将到期 / 无截止日期
  const todoGroups = useMemo(() => {
    const todayStart = new Date();
    todayStart.setHours(0, 0, 0, 0);
    const todayStartMs = todayStart.getTime();
    const overdue: Task[] = [];
    const today: Task[] = [];
    for (const t of todayTasks) {
      // todayTasks 已经是 due ≤ 今天结束 的，按 todayStart 切：早于今天 0:00 = 逾期
      if (new Date(t.due_date!).getTime() < todayStartMs) overdue.push(t);
      else today.push(t);
    }
    return {
      overdue: overdue.slice(0, todoRows),
      overdueTotal: overdue.length,
      today: today.slice(0, todoRows),
      todayTotal: today.length,
      upcoming: upcomingTasks.slice(0, todoRows),
      upcomingTotal: upcomingTasks.length,
      noDue: noDueTasks.slice(0, todoRows),
      noDueTotal: noDueTasks.length,
    };
  }, [todayTasks, upcomingTasks, noDueTasks, todoRows]);
  const totalTodoCount =
    todoGroups.overdueTotal +
    todoGroups.todayTotal +
    todoGroups.upcomingTotal +
    todoGroups.noDueTotal;
  const displayedRecent = useMemo(() => recentNotes.slice(0, noteRows), [recentNotes, noteRows]);

  // 全局隐私模式快捷键（Ctrl/⌘+Shift+H）
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (
        (e.ctrlKey || e.metaKey) &&
        e.shiftKey &&
        !e.altKey &&
        e.key.toLowerCase() === "h"
      ) {
        e.preventDefault();
        useHomeWidgetsStore.getState().togglePrivacyMode();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  // ─── 各 widget 的内容 ──────────────────────────────
  // 今日任务：简化列表（独立卡片，默认位于随手记左侧，1 行高）
  const renderDailyTasks = () => {
    if (diaryTasks === null) {
      return <div className="kb-hm-empty">加载中…</div>;
    }
    if (diaryTasks.length === 0) {
      return (
        <div className="kb-hm-empty">
          {hasTodayDiary ? "今天的日记里暂无任务" : "今天还没有日记"}
          <br />
          在日记正文写 - [ ] 可添加任务
        </div>
      );
    }
    return (
      <ul className="kb-hm-list kb-hm-dtask-grid" style={{ height: "100%", overflowY: "auto" }}>
        {diaryTasks.map((t) => {
          const key = `${t.note_id}:${t.line}`;
          return (
            <li
              key={key}
              className="kb-hm-td kb-hm-dtask"
              style={{ paddingLeft: 6 + Math.min(t.depth, 2) * 10 }}
              title={t.text}
              onClick={() => navigate(`/daily?date=${todayYmd()}`)}
            >
              <button
                type="button"
                className={"kb-task-ck" + (t.checked ? " is-done" : "")}
                aria-label={t.checked ? "取消完成" : "标记完成"}
                disabled={pendingDiaryTaskKeys.has(key)}
                onClick={(e) => {
                  e.stopPropagation();
                  void handleToggleDiaryTask(t);
                }}
              >
                {t.checked && <Check size={11} strokeWidth={3} />}
              </button>
              <span className={"kb-hm-td-tx" + (t.checked ? " is-done" : "")}>
                {t.text}
              </span>
            </li>
          );
        })}
      </ul>
    );
  };

  const renderQuickNote = () => (
    // flex 纵向布局：输入区在上，底栏按钮用 margin-top:auto 始终贴内容框右下角
    <div style={{ height: "100%", overflowY: "auto", display: "flex", flexDirection: "column" }}>
      <Input.TextArea
        variant="borderless"
        className="kb-quick-input"
        rows={2}
        placeholder={
          dailyEnabled
            ? "事情可先记录为今日任务，冒出来的想法随时记录到日记或文件……"
            : "想到什么先记下来…"
        }
        value={quickNote}
        onChange={(e) => setQuickNote(e.target.value)}
        // 粘贴截图 / 图片：进下面的缩略图条，保存时存进目标笔记；图文混合时文字照常粘进来
        onPaste={(e) => {
          const files = imageFilesFrom(e.clipboardData);
          if (files.length === 0) return;
          if (!e.clipboardData.getData("text/plain").trim()) e.preventDefault();
          addQuickImages(files);
        }}
        onKeyDown={(e) => {
          if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
            e.preventDefault();
            if (dailyEnabled) handleQuickSaveNote();
            else handleQuickSaveAsNote();
          }
        }}
        autoSize={{ minRows: 2, maxRows: 5 }}
      />
      {quickImages.length > 0 && (
        <div className="kb-quick-imgs">
          {quickImages.map((img) => (
            <span key={img.url} className="kb-quick-img">
              <img src={img.url} alt="" />
              <button type="button" title="移除" onClick={() => removeQuickImage(img.url)}>
                <X size={12} />
              </button>
            </span>
          ))}
        </div>
      )}
      <div className="kb-quick-foot" style={{ marginTop: "auto", flexShrink: 0 }}>
        <Text type="secondary" style={{ fontSize: 12 }}>
          Ctrl / ⌘ + Enter{" "}
          {dailyEnabled
            ? quickMode === "task"
              ? "以任务加入日记"
              : "加入日记"
            : "保存"}{" "}
          · 可粘贴图片
        </Text>
        <span className="flex-1" />
        {quickNote.trim() && (
          <Text type="secondary" style={{ fontSize: 12 }}>
            {quickNote.trim().length} 字
          </Text>
        )}
        <MicButton
          onTranscribed={(text) =>
            setQuickNote((prev) => (prev ? `${prev}\n${text}` : text))
          }
        />
        {dailyEnabled && (
          <Segmented
            size="small"
            value={quickMode}
            onChange={(v) => setQuickMode(v as "task" | "note")}
            options={[
              { label: "任务", value: "task" },
              { label: "随笔", value: "note" },
            ]}
          />
        )}
        <Button
          type={dailyEnabled ? "default" : "primary"}
          icon={<FilePenLine size={14} />}
          loading={quickNoteSaving}
          disabled={!quickHasContent}
          onClick={handleQuickAddToDoc}
          title={
            selectedDoc
              ? `追加到选中文档《${selectedDoc.title}》`
              : "单独建一篇文档，第一行作标题"
          }
        >
          选择&amp;加入文档
        </Button>
        {dailyEnabled && (
          <Button
            type="primary"
            icon={<CalendarDays size={14} />}
            loading={quickNoteSaving}
            disabled={quickMode === "task" ? !quickNote.trim() : !quickHasContent}
            onClick={handleQuickSaveNote}
            title={
              quickMode === "task"
                ? "作为任务（- [ ]）加入今天的日记末尾"
                : "带上时间加入今天的日记末尾"
            }
          >
            加入日记
          </Button>
        )}
      </div>
    </div>
  );

  const renderTodo = () => {
    const sections: Array<{ key: TodoTab; items: Task[]; total: number; label: string }> = [
      { key: "overdue", items: todoGroups.overdue, total: todoGroups.overdueTotal, label: "逾期" },
      { key: "today", items: todoGroups.today, total: todoGroups.todayTotal, label: "今日" },
      { key: "upcoming", items: todoGroups.upcoming, total: todoGroups.upcomingTotal, label: "即将到期" },
      { key: "noDue", items: todoGroups.noDue, total: todoGroups.noDueTotal, label: "无截止日期" },
    ];
    const activeKey: TodoTab =
      todoTab ??
      (todoGroups.todayTotal > 0
        ? "today"
        : (sections.find((s) => s.total > 0)?.key ?? "today"));
    const active = sections.find((s) => s.key === activeKey)!;

    const renderTaskRow = (task: Task, sectionKey: TodoTab) => {
      const due = new Date(task.due_date ?? Date.now());
      const dueMs = due.getTime();
      const desc = task.description?.trim();
      const ctxActive = taskCtx.state.payload?.id === task.id;
      const hasSubtasks = task.subtask_total > 0;
      const expanded = expandedTodoIds.has(task.id);

      let dueText: string;
      let dueBad = false;
      if (sectionKey === "overdue") {
        const todayStart = new Date();
        todayStart.setHours(0, 0, 0, 0);
        const days = Math.max(1, Math.round((todayStart.getTime() - dueMs) / 86400000));
        dueText = days === 1 ? "昨天" : `${days} 天前`;
        dueBad = true;
      } else if (sectionKey === "today") {
        const hh = String(due.getHours()).padStart(2, "0");
        const mm = String(due.getMinutes()).padStart(2, "0");
        const allDay = hh === "00" && mm === "00";
        dueText = allDay ? "今天" : `${hh}:${mm}`;
        dueBad = !allDay && dueMs < Date.now();
      } else if (sectionKey === "upcoming") {
        const todayStart = new Date();
        todayStart.setHours(0, 0, 0, 0);
        dueText = `+${Math.max(1, Math.ceil((dueMs - todayStart.getTime()) / 86400000))} 天`;
      } else {
        dueText = "无期限";
      }

      return (
        <Fragment key={task.id}>
          <li
            className={"kb-hm-td" + (ctxActive ? " is-ctx" : "")}
            title={desc || undefined}
            onClick={() => setTaskDetail(task)}
            onContextMenu={(e) => {
              e.preventDefault();
              taskCtx.open(e.nativeEvent, task);
            }}
          >
            <button
              type="button"
              className="kb-task-ck"
              aria-label="标记完成"
              onClick={(e) => {
                e.stopPropagation();
                requestToggleTask(task);
              }}
            />
            <span className="kb-hm-td-tx">{task.title}</span>
            {task.important && (
              <Star size={12} style={{ color: token.colorPrimary, flexShrink: 0 }} fill={token.colorPrimary} />
            )}
            {hasSubtasks && (
              <button
                type="button"
                className="kb-hm-badge is-btn"
                title={expanded ? "折叠子任务" : "展开子任务"}
                onClick={(e) => {
                  e.stopPropagation();
                  setExpandedTodoIds((prev) => {
                    const next = new Set(prev);
                    if (next.has(task.id)) next.delete(task.id);
                    else next.add(task.id);
                    return next;
                  });
                }}
              >
                <CornerDownRight size={11} />
                {task.subtask_done}/{task.subtask_total}
              </button>
            )}
            {task.priority === 0 && <span className="kb-hm-badge is-r">紧急</span>}
            {task.priority === 2 && <span className="kb-hm-badge">低</span>}
            <span className={"kb-hm-due" + (dueBad ? " is-bad" : "")}>{dueText}</span>
          </li>
          {expanded && hasSubtasks && (
            <li className="kb-hm-sub" onClick={(e) => e.stopPropagation()}>
              <SubtaskList
                parentTaskId={task.id}
                compact
                onChanged={(done, total) =>
                  patchTask(task.id, { subtask_done: done, subtask_total: total })
                }
              />
            </li>
          )}
        </Fragment>
      );
    };

    return (
      <div ref={todoBodyRef} style={{ height: "100%", overflowY: "auto" }}>
        <div className="kb-hm-add">
          <Input
            variant="borderless"
            size="small"
            prefix={<Plus size={14} />}
            placeholder="添加今天的待办，回车保存"
            value={quickTodo}
            disabled={quickTodoSaving}
            onChange={(e) => setQuickTodo(e.target.value)}
            onPressEnter={handleQuickAddTodo}
            onPaste={(e) => {
              const files = imageFilesFrom(e.clipboardData);
              if (files.length === 0) return;
              e.preventDefault();
              const text = e.clipboardData.getData("text/plain").trim();
              setTodoPasteDraft({ title: [quickTodo.trim(), text].filter(Boolean).join(" "), files });
            }}
          />
          <NewTodoButton
            variant="inline"
            onSaved={() => {
              loadDashboard();
              refreshTaskStats();
            }}
          />
        </div>
        <div className="kb-hm-pills">
          {sections.map((s) => (
            <button
              key={s.key}
              type="button"
              className={s.key === activeKey ? "is-on" : undefined}
              onClick={() => setTodoTab(s.key)}
            >
              {s.label}
              <b className={s.key === "overdue" && s.total > 0 ? "is-bad" : undefined}>{s.total}</b>
            </button>
          ))}
        </div>
        {active.items.length === 0 ? (
          <div className="kb-hm-empty">
            {loading ? "加载中…" : totalTodoCount === 0 ? "暂无待办，享受当下 ✨" : `「${active.label}」里没有待办`}
          </div>
        ) : (
          <ul className="kb-hm-list">
            {active.items.map((t) => renderTaskRow(t, active.key))}
            {active.total > active.items.length && (
              <li className="kb-hm-more">
                <button type="button" onClick={() => navigate("/tasks")}>
                  + 还有 {active.total - active.items.length} 条…
                </button>
              </li>
            )}
          </ul>
        )}
      </div>
    );
  };

  const renderNotes = () => {
    const list = noteTab === "recent" ? displayedRecent : pinnedNotes.slice(0, noteRows);
    const tabTotal =
      noteTab === "recent" ? Math.max(0, notesTotal - pinnedNotes.length) : pinnedNotes.length;
    const remaining = tabTotal - list.length;
    if (list.length === 0) {
      return noteTab === "recent" ? (
        <EmptyState description={loading ? "加载中…" : "还没有笔记"} />
      ) : (
        <div className="kb-hm-empty">在笔记编辑器右上角可置顶</div>
      );
    }
    return (
      <div ref={notesBodyRef} className="kb-hm-list" role="list" style={{ height: "100%", overflowY: "auto" }}>
        {list.map((note) => {
          const ctxActive = noteCtx.state.payload?.id === note.id;
          const isSelected = selectedDoc?.id === note.id;
          return (
            <div
              key={note.id}
              role="listitem"
              className={
                "kb-hm-nr" + (ctxActive ? " is-ctx" : "") + (isSelected ? " is-selected" : "")
              }
              title={`${note.title} · ${note.word_count} 字`}
              onClick={() => navigate(`/notes/${note.id}`)}
              onContextMenu={(e) => {
                e.preventDefault();
                noteCtx.open(e.nativeEvent, note);
              }}
            >
              <div className="kb-nr">
                <span
                  className="kb-hm-note-pick"
                  title={isSelected ? "已选为随笔目标（再次点击取消）" : "选为随笔「加入文档」的目标"}
                  onClick={(e) => {
                    e.stopPropagation();
                    setSelectedDoc((prev) =>
                      prev?.id === note.id ? null : { id: note.id, title: note.title },
                    );
                  }}
                >
                  <Radio
                    className="kb-hm-note-radio"
                    checked={isSelected}
                    onChange={() => {}}
                  />
                </span>
                {noteTab === "pinned" ? (
                  <Pin size={14} style={{ color: token.colorPrimary, flexShrink: 0 }} />
                ) : (
                  <NoteTypeIcon isDaily={note.is_daily} noteType={note.note_type} />
                )}
                <Text ellipsis style={{ fontSize: 13.5, flex: 1, minWidth: 0 }}>
                  {note.title}
                </Text>
                <time className="kb-hm-time">{relativeTime(note.updated_at)}</time>
              </div>
            </div>
          );
        })}
        {remaining > 0 && (
          <div className="kb-hm-more">
            <button type="button" onClick={() => navigate("/notes")}>
              + 还有 {remaining} 篇…
            </button>
          </div>
        )}
      </div>
    );
  };

  const renderWriting = () => {
    const wordsShort =
      vitalityMetrics.totalWords >= 10000
        ? (vitalityMetrics.totalWords / 10000).toFixed(1)
        : vitalityMetrics.totalWords.toLocaleString();
    const wordsSuffix = vitalityMetrics.totalWords >= 10000 ? "万字" : "字";
    const now = new Date();
    const targetMonth = new Date(
      now.getFullYear(),
      now.getMonth() + heatmapMonthOffset,
      1,
    );
    const targetMonthKey = `${targetMonth.getFullYear()}-${String(
      targetMonth.getMonth() + 1,
    ).padStart(2, "0")}`;
    const currentYear = now.getFullYear();
    const targetYear = currentYear + heatmapYearOffset;
    const earliestMonth = trend.length
      ? trend.reduce((min, d) => (d.date.slice(0, 7) < min ? d.date.slice(0, 7) : min), trend[0].date.slice(0, 7))
      : null;
    const canPrevMonth = !!earliestMonth && targetMonthKey > earliestMonth;
    const canNextMonth = heatmapMonthOffset < 0;
    /** 与旧「预取 10 年」保持同一可回看范围，但改为切换年份时按需加载 */
    const canPrevYear = targetYear > currentYear - 9;
    const canNextYear = heatmapYearOffset < 0;
    const goYear = (offset: number) => {
      setHeatmapYearOffset(offset);
      if (offset !== 0) void ensureTrendYear(currentYear + offset);
    };
    return (
    <div
      style={{
        height: "100%",
        overflowY: "auto",
        display: "flex",
        flexDirection: "column",
      }}
    >
      {/* 统计指标（参考 KB：大号数字 + 小字说明，5 列）；固定占 70% 宽，切换年月时位置不变 */}
      <div className="flex items-center" style={{ flexShrink: 0 }}>
        <div
          className="grid grid-cols-5 gap-3 min-w-0"
          style={{ flex: "0 0 70%", width: "70%" }}
        >
          <MetricItem value={vitalityMetrics.totalNotes} label="文档总数" />
          <MetricItem
            value={wordsShort}
            suffix={wordsSuffix}
            label="总字数"
            title={`${vitalityMetrics.totalWords.toLocaleString()} 字`}
          />
          <MetricItem value={vitalityMetrics.streak} suffix="天" label="连续写作" />
          <MetricItem value={vitalityMetrics.lastSinceLabel} label="距上次写作" />
          <MetricItem
            value={vitalityMetrics.thisWeekWords.toLocaleString()}
            suffix="字"
            label="本周字数"
            extra={
              vitalityMetrics.weekDelta != null && (
                <span
                  className="text-[11px]"
                  style={{
                    color:
                      vitalityMetrics.weekDelta >= 0
                        ? token.colorSuccess
                        : token.colorError,
                  }}
                >
                  {vitalityMetrics.weekDelta >= 0 ? "▲" : "▼"} {Math.abs(vitalityMetrics.weekDelta)}%
                </span>
              )
            }
          />
        </div>
        {/* 统计值与年月切换条之间留空格，右侧控件宽度变化不影响统计值位置 */}
        <span className="flex-1" style={{ minWidth: 12 }} />
        {heatmapMode === "year" ? (
          <div className="kb-write-monthnav">
            <button
              type="button"
              aria-label="上一年"
              disabled={!canPrevYear}
              onClick={() => goYear(heatmapYearOffset - 1)}
            >
              <ChevronLeft size={12} />
            </button>
            <b>{targetYear} 年</b>
            <button
              type="button"
              aria-label="下一年"
              disabled={!canNextYear}
              onClick={() => goYear(heatmapYearOffset + 1)}
            >
              <ChevronRight size={12} />
            </button>
            {heatmapYearOffset !== 0 && (
              <button
                type="button"
                className="kb-heat-back"
                onClick={() => setHeatmapYearOffset(0)}
              >
                今年
              </button>
            )}
          </div>
        ) : (
          <div className="kb-write-monthnav">
            <button
              type="button"
              aria-label="上个月"
              disabled={!canPrevMonth}
              onClick={() => setHeatmapMonthOffset((n) => n - 1)}
            >
              <ChevronLeft size={12} />
            </button>
            <b>{targetMonth.getFullYear()} 年 {targetMonth.getMonth() + 1} 月</b>
            <button
              type="button"
              aria-label="下个月"
              disabled={!canNextMonth}
              onClick={() => setHeatmapMonthOffset((n) => n + 1)}
            >
              <ChevronRight size={12} />
            </button>
            {heatmapMonthOffset !== 0 && (
              <button
                type="button"
                className="kb-heat-back"
                onClick={() => setHeatmapMonthOffset(0)}
              >
                本月
              </button>
            )}
          </div>
        )}
      </div>
      <div
        className="mt-2 pt-2 flex-1 min-h-0 flex flex-col"
        style={{ borderTop: `1px solid ${token.colorBorderSecondary}` }}
      >
        <WritingHeatmap
          trend={trend}
          mode={heatmapMode}
          monthOffset={heatmapMonthOffset}
          yearOffset={heatmapYearOffset}
          onSelectDay={handleSelectDay}
        />
      </div>
      <Popover
        open={!!dayPick}
        onOpenChange={(o) => {
          if (!o) setDayPick(null);
        }}
        trigger="click"
        placement="top"
        title={dayPick ? `${dayPick.date} 写过的文档` : ""}
        content={
          <div className="kb-day-notes">
            {!dayNotes ? (
              <div className="kb-hm-empty">加载中…</div>
            ) : dayNotes.notes.length === 0 ? (
              <div className="kb-hm-empty">
                {dayNotes.hidden_count > 0 ? "这天只编辑过隐藏笔记" : "这天的笔记后来又改过，已算到更晚的日期"}
              </div>
            ) : (
              <ul className="kb-hm-list">
                {dayNotes.notes.map((n) => (
                  <li
                    key={n.id}
                    className="kb-hm-nr"
                    onClick={() => {
                      setDayPick(null);
                      navigate(`/notes/${n.id}`);
                    }}
                  >
                    <NoteTypeIcon isDaily={n.is_daily} noteType={n.note_type} />
                    <Text ellipsis style={{ fontSize: 13, flex: 1, minWidth: 0 }}>
                      {n.title || "无标题"}
                    </Text>
                    <time className="kb-hm-time">{n.word_count.toLocaleString()} 字</time>
                  </li>
                ))}
              </ul>
            )}
            {dayNotes && dayNotes.hidden_count > 0 && dayNotes.notes.length > 0 && (
              <div className="kb-day-notes-foot">另有 {dayNotes.hidden_count} 篇隐藏笔记</div>
            )}
          </div>
        }
      >
        <span
          aria-hidden
          style={{
            position: "fixed",
            left: dayPick?.rect.left ?? 0,
            top: dayPick?.rect.top ?? 0,
            width: dayPick?.rect.width ?? 0,
            height: dayPick?.rect.height ?? 0,
            pointerEvents: "none",
          }}
        />
      </Popover>
    </div>
    );
  };

  const renderAi = () => (
    <div>
      <Input
        className="kb-ask-in"
        placeholder="基于你的笔记回答，回答附出处…"
        value={aiQuestion}
        onChange={(e) => setAiQuestion(e.target.value)}
        onPressEnter={handleAskAi}
        suffix={
          <Button
            type="primary"
            size="small"
            className="kb-ask-send"
            icon={<Send size={13} />}
            disabled={!aiQuestion.trim()}
            onClick={handleAskAi}
          />
        }
      />
      <div className="kb-ask-sugs">
        {aiSuggestions
          .filter((s) => s.enabled && s.label.trim())
          .map((s) => (
            <button
              key={s.id}
              type="button"
              title={s.prompt.trim() || s.label}
              onClick={() => setAiQuestion(s.prompt.trim() || s.label)}
            >
              {s.label}
            </button>
          ))}
        <button
          type="button"
          className="kb-ask-sugs-set"
          title="自定义 AI 提示"
          aria-label="自定义 AI 提示"
          onClick={() => setAiPromptsOpen(true)}
        >
          <Settings size={13} />
        </button>
      </div>
      {recentChats.length > 0 ? (
        <ul className="kb-hm-list kb-ask-chats">
          {recentChats.map((chat) => (
            <li
              key={chat.id}
              className="kb-hm-nr is-sm"
              onClick={() => navigate("/ai", { state: { activeConvId: chat.id } })}
            >
              <MessageCircle size={13} style={{ flexShrink: 0, color: "var(--kb-text-tertiary)" }} />
              <span className="kb-hm-td-tx">{chat.title || "未命名会话"}</span>
              <time className="kb-hm-time">{relativeTime(chat.updated_at)}</time>
            </li>
          ))}
        </ul>
      ) : (
        <Text type="secondary" style={{ fontSize: 11 }}>
          输入问题回车直接发送,自动新建对话
        </Text>
      )}
    </div>
  );

  const renderWidgetContent = (id: HomeWidgetId) => {
    switch (id) {
      case "quick-note":
        return renderQuickNote();
      case "daily-tasks":
        return renderDailyTasks();
      case "todo":
        return renderTodo();
      case "recent":
        return renderNotes();
      case "writing-stat":
        return renderWriting();
      case "ai":
        return renderAi();
      default:
        return null;
    }
  };

  const widgetBodyStyle = (id: HomeWidgetId) => {
    switch (id) {
      case "quick-note":
        return { padding: "8px 16px 10px" };
      case "daily-tasks":
      case "todo":
      case "recent":
        return { padding: "0 8px 8px" };
      case "writing-stat":
        // 指标已进标题栏，正文只剩热力图，上下收紧
        return { padding: "8px 14px 10px" };
      case "ai":
        return { padding: "12px 14px" };
      default:
        return undefined;
    }
  };

  /** 「好记性不如烂笔头」点击弹出的今日日记预览（样式对齐热力图点格子弹层） */
  const renderDiaryPreviewContent = () => (
    <div className="kb-diary-pop">
      {diaryPopLoading || diaryPopContent === null ? (
        <div className="kb-diary-pop-empty">加载中…</div>
      ) : diaryHasContent(diaryPopContent) ? (
        <div className="kb-diary-pop-body">
          <MarkdownContent rehypePlugins={[rehypeRaw]}>
            {diaryPopContent}
          </MarkdownContent>
        </div>
      ) : (
        <div className="kb-diary-pop-empty">今天还没有写日记</div>
      )}
      <div className="kb-diary-pop-foot">
        <button
          type="button"
          className="kb-lnk"
          onClick={() => {
            setDiaryPopOpen(false);
            void handleTodayNote();
          }}
        >
          打开今天的日记
          <ChevronRight size={12} />
        </button>
      </div>
    </div>
  );

  const renderWidgetHeader = (id: HomeWidgetId) => {
    switch (id) {
      case "daily-tasks": {
        const doneCount = diaryTasks?.filter((t) => t.checked).length ?? 0;
        const totalCount = diaryTasks?.length ?? 0;
        return {
          title: (
            <span className="flex items-center gap-2">
              <ListChecks size={14} style={{ color: token.colorSuccess }} />
              今日任务
              {totalCount > 0 && (
                <span className="kb-card-n">
                  {doneCount}/{totalCount}
                </span>
              )}
            </span>
          ),
          extra: undefined,
        };
      }
      case "quick-note":
        return {
          title: (
            <span className="flex items-center gap-2">
              <span className="kb-cico sm" style={{ color: token.colorPrimary }}>
                <PencilLine size={14} />
              </span>
              <b style={{ fontSize: 14 }}>随笔</b>
              {dailyEnabled ? (
                <Popover
                  open={diaryPopOpen}
                  onOpenChange={(open) => {
                    setDiaryPopOpen(open);
                    if (open) void loadDiaryPreview();
                  }}
                  trigger="click"
                  placement="bottomLeft"
                  title={`${todayYmd()} · 今天的日记`}
                  content={renderDiaryPreviewContent()}
                >
                  <button
                    type="button"
                    className={
                      "kb-quick-quote" + (hasTodayDiaryContent ? " is-on" : "")
                    }
                    title="点击查看今天的日记"
                    onPointerDown={(e) => e.stopPropagation()}
                  >
                    好记性不如烂笔头
                  </button>
                </Popover>
              ) : (
                <Text type="secondary" style={{ fontSize: 12, fontWeight: 400 }}>
                  第一行作标题，存成一篇新笔记
                </Text>
              )}
            </span>
          ),
          extra: (
            <span className="flex items-center gap-3">
              <PinToDesktopSwitch
                pageState={HOME_TODO_PAGE}
                belongs={isHomeTodoPageShape}
                label="桌面日历"
                title="在桌面显示待办日历常驻，再次点击关闭"
              />
              {dailyEnabled && (
                <button type="button" className="kb-lnk kb-quick-daily" onClick={handleTodayNote}>
                  <CalendarDays size={12} />
                  今天的日记 · {todayDailyWords == null ? "未开始" : `${todayDailyWords.toLocaleString()} 字`}
                  <ChevronRight size={12} />
                </button>
              )}
            </span>
          ),
        };
      case "todo":
        return {
          title: (
            <span className="flex items-center gap-2">
              <CheckSquare size={14} style={{ color: token.colorSuccess }} />
              待办
              {totalTodoCount > 0 && <span className="kb-card-n">共 {totalTodoCount} 条</span>}
            </span>
          ),
          extra: (
            <button
              type="button"
              className="kb-lnk"
              onClick={() =>
                navigate(`/daily?date=${todayYmd()}&taskFilter=todo`)
              }
            >
              全部待办
              <ChevronRight size={12} />
            </button>
          ),
        };
      case "recent":
        return {
          title: (
            <span className="flex items-center gap-2">
              <NotebookText size={14} style={{ color: token.colorPrimary }} />
              <Segmented
                size="small"
                value={noteTab}
                onChange={(v) => setNoteTab(v as "recent" | "pinned")}
                options={[
                  { label: "最近编辑", value: "recent" },
                  {
                    label: (
                      <span className="inline-flex items-center gap-1">
                        <Pin size={12} />
                        置顶{pinnedNotes.length > 0 ? ` ${pinnedNotes.length}` : ""}
                      </span>
                    ),
                    value: "pinned",
                  },
                ]}
              />
              {notesTotal > 0 && <span className="kb-card-n">共 {notesTotal} 篇</span>}
            </span>
          ),
          extra: (
            <button type="button" className="kb-lnk" onClick={() => navigate("/notes")}>
              全部文档
              <ChevronRight size={12} />
            </button>
          ),
        };
      case "writing-stat":
        return {
          title: (
            <span className="kb-write-title">
              <span className="kb-cico sm is-warn">
                <Flame size={14} />
              </span>
              <b style={{ fontSize: 14 }}>写作活力</b>
            </span>
          ),
          extra: (
            <Segmented
              size="small"
              className="kb-write-seg"
              value={heatmapMode}
              onChange={(v) => setHeatmapMode(v as "year" | "month")}
              options={[
                { label: "按年", value: "year" },
                { label: "按月", value: "month" },
              ]}
            />
          ),
        };
      case "ai":
        return {
          title: (
            <span className="flex items-center gap-2">
              <Bot size={14} style={{ color: token.colorPrimary }} />
              AI 助手
            </span>
          ),
          extra: (
            <button type="button" className="kb-lnk" onClick={() => navigate("/ai")}>
              所有会话
              <ChevronRight size={12} />
            </button>
          ),
        };
      default:
        return { title: null, extra: undefined };
    }
  };

  return (
    <div
      className="kb-home"
      style={{
        width: "100%",
        height: "100%",
        overflow: "hidden",
        display: "flex",
        flexDirection: "column",
      }}
      onContextMenu={(e) => {
        const t = e.target as HTMLElement;
        if (t.closest("input, textarea, [contenteditable='true']")) return;
        e.preventDefault();
      }}
    >
      <div
        style={{
          display: "flex",
          flexDirection: "column",
          gap: 10,
          flex: 1,
          minHeight: 0,
        }}
      >
        {/* ① 页头：日期 + 问候 ｜ 搜索 + 新建笔记 + 重置布局 + 隐私模式 */}
        <div className="kb-home-head" style={{ flexShrink: 0 }}>
          <div className="kb-home-greet">
            <div className="kb-home-date">{homeDateLabel(new Date())}</div>
            <h1>
              {greetingFor(new Date().getHours())}，今天有{" "}
              <span className="kb-home-num">{todayTasks.length.toLocaleString()}</span> 个待办
            </h1>
          </div>
          <div className="kb-home-tools" data-tour="home-search">
            <div className="kb-home-search">
              <HomeSearchInput
                value={searchKeyword}
                onChange={setSearchKeyword}
                onPressEnter={handleSearch}
              />
            </div>
            <NewNoteButton size="large" />
            <AntTooltip title="重置为默认布局" mouseEnterDelay={0.4}>
              <Button
                size="large"
                type="text"
                className="kb-home-privacy"
                icon={<RotateCcw size={17} />}
                onClick={handleResetLayout}
              />
            </AntTooltip>
            <AntTooltip
              title={privacyMode ? "退出隐私模式 (Ctrl+Shift+H)" : "隐私模式：遮住首页卡片 (Ctrl+Shift+H)"}
            >
              <Button
                size="large"
                type="text"
                className={privacyMode ? "kb-home-privacy is-on" : "kb-home-privacy"}
                icon={privacyMode ? <EyeOff size={17} /> : <Eye size={17} />}
                onClick={() => useHomeWidgetsStore.getState().togglePrivacyMode()}
              />
            </AntTooltip>
          </div>
        </div>

        {/* ②-⑤ 可拖拽排序 + 边框拖拽调整宽高 + 可折叠的 Widget 区 */}
        <DndContext
          sensors={dndSensors}
          collisionDetection={closestCenter}
          onDragEnd={handleDragEnd}
        >
          <SortableContext items={visibleWidgetIds} strategy={rectSortingStrategy}>
            <div
              ref={gridRef}
              className="grid gap-3"
              style={{
                flex: 1,
                minHeight: 0,
                overflowY: "auto",
                alignContent: "start",
                gridTemplateColumns: `repeat(${GRID_COLS}, minmax(0, 1fr))`,
                // 细网格固定行高：拖拽高度按网格精准吸附；内容超出视口时网格内纵向滚动
                gridAutoRows: `${WIDGET_ROW_HEIGHT}px`,
                // 给卡片外侧的缩放手柄留出空间
                paddingRight: 10,
                paddingBottom: 10,
              }}
            >
              {visibleWidgets.map((w) => {
                const preview = resizePreview?.id === w.id ? resizePreview : null;
                const colSpan = Math.min(
                  GRID_COLS,
                  preview ? preview.colSpan : w.colSpan,
                );
                const rowSpan = preview ? preview.rowSpan : w.rowSpan;
                const header = renderWidgetHeader(w.id);

                return (
                  <div
                    key={w.id}
                    className="kb-widget-cell"
                    data-tour={`home-widget-${w.id}`}
                    style={{
                      gridColumn: `span ${colSpan}`,
                      gridRow: `span ${rowSpan}`,
                      position: "relative",
                      minWidth: 0,
                      zIndex: preview ? 5 : undefined,
                    }}
                  >
                    <SortableWidget id={w.id}>
                      {({ dragHandleProps }) => (
                        <HomeWidget
                          id={w.id}
                          title={header.title}
                          extra={header.extra}
                          bodyStyle={widgetBodyStyle(w.id)}
                          dragHandleProps={dragHandleProps}
                        >
                          {renderWidgetContent(w.id)}
                        </HomeWidget>
                      )}
                    </SortableWidget>
                    <div
                      className="kb-home-resize-handle kb-home-resize-e"
                      title="拖动调整宽度"
                      onPointerDown={(e) => startResize(e, w.id, "e")}
                    />
                    <div
                      className="kb-home-resize-handle kb-home-resize-s"
                      title="拖动调整高度"
                      onPointerDown={(e) => startResize(e, w.id, "s")}
                    />
                    <div
                      className="kb-home-resize-handle kb-home-resize-se"
                      title="拖动调整宽高"
                      onPointerDown={(e) => startResize(e, w.id, "se")}
                    />
                    {preview && (
                      <div className="kb-resize-badge">
                        宽 {Math.round((preview.colSpan / GRID_COLS) * 100)}% · 高{" "}
                        {(preview.rowSpan / GRID_FINE_FACTOR).toFixed(1)} 行
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          </SortableContext>
        </DndContext>
      </div>

      {/* 自定义 AI 提示配置弹窗 */}
      <HomeAiPromptsModal
        open={aiPromptsOpen}
        onClose={() => setAiPromptsOpen(false)}
      />
      {/* 待办统一弹窗：默认只读详情，点「编辑」同窗切换为待办编辑 */}
      <TaskModal
        task={taskDetail}
        onClose={() => setTaskDetail(null)}
        onToggleStatus={(id) => void handleToggleTask(id)}
        onChanged={() => {
          refreshTaskStats();
          void loadDashboard();
        }}
      />
      {/* 待办快速添加里粘了截图 → 完整新建弹窗（带上已打的字） */}
      <CreateTaskModal
        open={!!todoPasteDraft}
        presetTitle={todoPasteDraft?.title}
        presetDueDate={todayYmd()}
        onClose={() => setTodoPasteDraft(null)}
        onSaved={() => {
          setTodoPasteDraft(null);
          setQuickTodo("");
          setTodoTab("today");
          refreshTaskStats();
          void loadDashboard();
        }}
      />
      {/* 最近笔记右键菜单 */}
      <ContextMenuOverlay
        open={!!noteCtx.state.payload}
        x={noteCtx.state.x}
        y={noteCtx.state.y}
        items={noteMenuItems}
        onClose={noteCtx.close}
      />

      {/* 今日待办右键菜单 */}
      <ContextMenuOverlay
        open={!!taskCtx.state.payload}
        x={taskCtx.state.x}
        y={taskCtx.state.y}
        items={taskMenuItems}
        onClose={taskCtx.close}
      />
    </div>
  );
}

/** 写作活力卡内的单指标小项（参考 KB：大号数字 + 小字说明） */
function MetricItem({
  value,
  suffix,
  label,
  extra,
  title,
}: {
  value: React.ReactNode;
  suffix?: string;
  label: string;
  extra?: React.ReactNode;
  /** 悬停提示：数字被换算（如「万字」）时放原值 */
  title?: string;
}) {
  return (
    <div className="kb-metric">
      <div className="min-w-0">
        <div className="kb-metric-v" title={title}>
          {value}
          {suffix && <small>{suffix}</small>}
          {extra && <span className="ml-1.5">{extra}</span>}
        </div>
        <div className="kb-metric-l">{label}</div>
      </div>
    </div>
  );
}

// ─── 移动端 Wrapper（T-M008）─────────────────────────
import { useIsMobile } from "@/hooks/useIsMobile";
import { MobileHome } from "./MobileHome";

/**
 * Wrapper：根据视口/平台决定渲染桌面版 or 移动版。
 * 注意：必须用 wrapper 模式而不是函数体内 early-return，
 * 否则 React Hooks 顺序会因平台不同而变化（违反 Hooks 规则）。
 */
export default function HomePage() {
  const isMobile = useIsMobile();
  return isMobile ? <MobileHome /> : <DesktopHomePage />;
}
