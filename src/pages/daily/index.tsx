import { useState, useEffect, useCallback, useRef } from "react";
import { useNavigate, useSearchParams } from "react-router-dom";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { listen } from "@tauri-apps/api/event";
import {
  Button,
  DatePicker,
  Input,
  Space,
  Divider,
  Badge,
  message,
  Spin,
  Tooltip,
  theme as antdTheme,
} from "antd";
import dayjs, { type Dayjs } from "dayjs";
import {
  Calendar,
  ChevronLeft,
  ChevronRight,
  Save,
  Sparkles,
  ListTree,
  CalendarCheck,
} from "lucide-react";
import { CloseCircleFilled } from "@ant-design/icons";
import { dailyApi, linkApi, noteApi, templateApi } from "@/lib/api";
import { useModuleConfig } from "@/hooks/useModuleConfig";
import { todayYmd } from "@/lib/utils";
import { prefetchDaily, takePrefetchedDaily, clearDailyPrefetch } from "@/lib/dailyPrefetch";
import { MicButton } from "@/components/MicButton";
import { TiptapEditor } from "@/components/editor";
import { EditorOutline } from "@/components/editor/EditorOutline";
import { DesktopTasksPage, type SmartFilter } from "@/pages/tasks";
import { useAutoSave } from "@/hooks/useAutoSave";
import { useAppStore } from "@/store";
import { useAllFeaturesEnabled } from "@/hooks/useFeatureEnabled";
import { PlanTodayModal } from "@/components/ai/PlanTodayModal";
import { DailyImportModal } from "@/components/DailyImportModal";
import { LinkStatusBar } from "@/components/editor/LinkStatusBar";
import { NoteAiDrawer } from "@/components/ai/NoteAiDrawer";
import type { Note } from "@/types";

/** 当前 webview 的 label（与 notes/editor 同口径，用于忽略自己保存触发的事件） */
const CURRENT_WINDOW_LABEL = (() => {
  try {
    return getCurrentWindow().label;
  } catch {
    return "";
  }
})();

/** 格式化日期为中文显示 */
function formatDateCN(dateStr: string): string {
  const d = new Date(dateStr + "T00:00:00");
  return `${d.getFullYear()}年${d.getMonth() + 1}月${d.getDate()}日`;
}

/** 获取今天日期字符串（本地时区；勿用 UTC 的 toISOString，凌晨会差一天导致重复建日记）。 */
function todayStr(): string {
  return todayYmd();
}

/**
 * 按模块配置生成新日记的默认标题。
 * 默认格式保持历史行为 `${date} 的日记`，避免已有用户体感突变。
 */
function buildDailyTitle(dateStr: string, format: string): string {
  const d = dayjs(dateStr);
  if (!d.isValid()) return `${dateStr} 的日记`;
  if (!format || format === "YYYY-MM-DD") return `${dateStr} 的日记`;
  return `${d.format(format)} 的日记`;
}

/** HH:mm 格式化保存时间 */
function formatSavedAt(d: Date): string {
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

function DesktopDailyPage() {
  const navigate = useNavigate();
  const [searchParams] = useSearchParams();
  // URL 是 date 的真相源；缺省时用今天，同时补写进 URL 让 SidePanel 高亮今天
  const urlDate = searchParams.get("date");
  const date = urlDate ?? todayStr();
  /** 待办查询（来自右侧待办查询下拉）：有参数时用待办右侧内容区替换日记编辑区 */
  const taskFilterParam = searchParams.get("taskFilter");
  const taskCategoryParam = searchParams.get("taskCategory");
  const taskProjectParam = searchParams.get("taskProject");
  const taskArchiveParam = searchParams.get("taskArchive");
  const embeddedTaskView =
    taskFilterParam != null ||
    taskCategoryParam != null ||
    taskProjectParam != null ||
    taskArchiveParam != null;

  useEffect(() => {
    if (!urlDate) {
      navigate(`/daily?date=${todayStr()}`, { replace: true });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [urlDate]);

  // 模块设置中心：自动创建、日期格式、默认模板
  const { values: dailyConfig, loaded: dailyConfigLoaded } = useModuleConfig(
    "daily",
    {
      auto_create_today: false,
      date_format: "YYYY-MM-DD",
      default_template_id: "",
    },
    { default_template_id: "daily.default_template_id" },
  );
  const dailyConfigRef = useRef(dailyConfig);
  dailyConfigRef.current = dailyConfig;

  const [note, setNote] = useState<Note | null>(null);
  const [title, setTitle] = useState("");
  const [content, setContent] = useState("");
  const [loading, setLoading] = useState(true);
  const [showPlanModal, setShowPlanModal] = useState(false);
  const [showImportModal, setShowImportModal] = useState(false);
  /** 底部链接状态条的刷新信号：保存完成（出链已同步）后自增 */
  const [linkRefreshTick, setLinkRefreshTick] = useState(0);
  // 与 notes/editor 一致：选段触发「问 AI」时打开伴生抽屉，把选段当引用挂上
  const [aiDrawerOpen, setAiDrawerOpen] = useState(false);
  const [aiSelection, setAiSelection] = useState<string | undefined>(undefined);
  // 相邻"真实存在"的日记日期（跳过空白日）；按当前 date 拉
  const [neighbors, setNeighbors] = useState<{ prev: string | null; next: string | null }>({
    prev: null,
    next: null,
  });
  // DatePicker 弹窗里"哪些天有日记"，按月缓存（key="YYYY-MM"）
  // 用 Map 而不是平铺 Set：避免跨月切换重复请求
  const [datesByMonth, setDatesByMonth] = useState<Map<string, Set<string>>>(
    () => new Map(),
  );
  // 正在加载的月份集合（去重并发请求；失败会从这里删除允许重试）
  const loadingMonthsRef = useRef<Set<string>>(new Set());
  const { token } = antdTheme.useToken();

  // ── 大纲 ──
  // 大纲面板在右侧栏（与左侧今日待办对调位置后回到这里）
  // editor 实例来自 TiptapEditor 的 onEditorReady；editorBodyRef 作 IntersectionObserver 的滚动根。
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const [editorInstance, setEditorInstance] = useState<any | null>(null);
  const editorBodyRef = useRef<HTMLDivElement | null>(null);
  const outlineVisible = useAppStore((s) => s.outlineVisible);
  const toggleOutline = useAppStore((s) => s.toggleOutline);

  const isToday = date === todayStr();
  // "AI 规划今日"按钮依赖 ai + tasks 两个模块同时启用（按钮产物是任务，靠 AI 生成）
  const planTodayAvailable = useAllFeaturesEnabled(["ai", "tasks"]);

  // 让自动保存的 save 闭包能拿到最新 note / date
  const noteRef = useRef<Note | null>(note);
  noteRef.current = note;
  const dateRef = useRef(date);
  dateRef.current = date;
  /** 当前已成功加载完成的日期；自动保存只在加载日期与 URL 日期一致时才允许落库 */
  const loadedDateRef = useRef<string | null>(null);
  /** 加载请求序号：快速切换日期时丢弃过期响应 */
  const loadSeqRef = useRef(0);

  // 套用模板后的"初始内容"指纹：autoSave 用它判断"用户是否真的动过笔"
  // —— 若 content 仍等于这份初始内容，说明只是程序灌入的模板骨架，不该建档落库。
  const templateInitialRef = useRef<string | null>(null);

  const loadDaily = useCallback(async (d: string) => {
    const seq = ++loadSeqRef.current;
    loadedDateRef.current = null;
    setLoading(true);
    try {
      // 悬停预取过的日期直接用缓存 Promise，点击后无需再等一次 IPC
      const prefetched = takePrefetchedDaily(d);
      const n = prefetched ? await prefetched : await dailyApi.get(d);
      if (seq !== loadSeqRef.current) return;
      if (n) {
        setNote(n);
        setTitle(n.title);
        setContent(n.content);
        templateInitialRef.current = null;
      } else {
        // 该日期还没有日记，仅设置默认标题，不创建数据库记录
        setNote(null);
        const defaultTitle = buildDailyTitle(d, dailyConfigRef.current.date_format);
        setTitle(defaultTitle);
        // 模块设置中心配过"日记默认模板" → 渲染后灌入编辑器（{{date}} 锁到 d）
        // 任一环节失败都静默回退到空白（模板已删 / 配置不存在等都是正常态）
        let initial = "";
        try {
          const tplId = Number(dailyConfigRef.current.default_template_id);
          if (Number.isFinite(tplId) && tplId > 0) {
            initial = await templateApi.renderContent(tplId, defaultTitle, d);
          }
        } catch {
          // ignore
        }
        if (seq !== loadSeqRef.current) return;
        templateInitialRef.current = initial || null;
        setContent(initial);
      }
    } catch (e) {
      if (seq === loadSeqRef.current) message.error(String(e));
    } finally {
      if (seq === loadSeqRef.current) {
        loadedDateRef.current = d;
        setLoading(false);
      }
    }
  }, []);

  useEffect(() => {
    loadDaily(date);
  }, [date, loadDaily]);

  // 左下角「日记任务」勾选会改写日记正文并广播 note:updated；
  // 同步回编辑器，避免界面正文与数据库不一致（自动保存还会把勾选结果覆盖掉）。
  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    listen<{ id: number; sourceLabel?: string }>("note:updated", async (e) => {
      if (cancelled) return;
      const payload = e.payload;
      const current = noteRef.current;
      if (!current || payload.id !== current.id) return;
      if (payload.sourceLabel === CURRENT_WINDOW_LABEL) return;
      try {
        const fresh = await noteApi.get(current.id);
        if (cancelled) return;
        // 勾选只改正文，标题保留编辑器里可能尚未保存的输入
        noteRef.current = { ...current, content: fresh.content };
        setNote((prev) => (prev ? { ...prev, content: fresh.content } : prev));
        setContent(fresh.content);
      } catch {
        // 拉取失败保留当前内容
      }
    }).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  // 模块设置中心：开启「自动创建今日日记」时，首次进入今天且没有记录就建一条。
  // 必须等配置加载完成再判断，否则默认值 true 会在用户关闭该选项后仍然触发。
  useEffect(() => {
    if (!dailyConfigLoaded || !dailyConfig.auto_create_today) return;
    if (date !== todayStr() || loading || note) return;
    // 用户已经开始输入时不再自动建档，交给自动保存处理，避免覆盖输入
    if (content.trim().length > 0) return;

    void dailyApi
      .getOrCreate(date)
      .then((n) => {
        setNote(n);
        setTitle(n.title);
        setContent(n.content);
        templateInitialRef.current = null;
      })
      .catch(() => {
        // 创建失败保持空白，用户可手动输入后由自动保存建记录
      });
  }, [dailyConfigLoaded, dailyConfig.auto_create_today, date, loading, note, content]);

  // 拉相邻日记日期：按真实存在的日记跳，跳过空白日
  useEffect(() => {
    let cancelled = false;
    dailyApi
      .getNeighbors(date)
      .then(([prev, next]) => {
        if (!cancelled) setNeighbors({ prev, next });
      })
      .catch(() => {
        if (!cancelled) setNeighbors({ prev: null, next: null });
      });
    return () => {
      cancelled = true;
    };
  }, [date]);

  /**
   * 加载某月有日记的日期集合（DatePicker 弹窗里的圆点标识）。
   * - 已加载 / 加载中 → 直接返回不重复请求
   * - 失败 → 从 loadingMonthsRef 里删除允许重试；不打扰用户（picker 仅缺圆点不影响选日）
   */
  const ensureMonthLoaded = useCallback(async (year: number, month: number) => {
    const key = `${year}-${String(month).padStart(2, "0")}`;
    if (loadingMonthsRef.current.has(key)) return;
    loadingMonthsRef.current.add(key);
    try {
      const list = await dailyApi.listDates(year, month);
      setDatesByMonth((prev) => {
        const next = new Map(prev);
        next.set(key, new Set(list));
        return next;
      });
    } catch (e) {
      console.warn("[daily] listDates 失败:", e);
      loadingMonthsRef.current.delete(key);
    }
  }, []);

  // 当前 date 改变 → 预加载该月，让 picker 一打开就能看到圆点
  // 同时也加载相邻月份的日期数据（用户翻月时常会看上下月，预热避免延迟）
  useEffect(() => {
    const d = dayjs(date);
    void ensureMonthLoaded(d.year(), d.month() + 1);
    // SidePanel / 自动保存创建新日记 后 bumpNotesRefresh 会触发本组件重渲染，
    // 但缓存仍在；用 notesRefresh 作 effect 触发器在新建日记后强制 reload 当前月
  }, [date, ensureMonthLoaded]);

  // 当 SidePanel 提示「文档列表需要刷新」时（自动保存新建了日记），
  // 清掉当前月份缓存让下一次 picker 打开重拉
  const notesRefreshTick = useAppStore((s) => s.notesRefreshTick);
  useEffect(() => {
    if (notesRefreshTick === 0) return; // 初始化跳过
    clearDailyPrefetch();
    setDatesByMonth(new Map());
    loadingMonthsRef.current.clear();
    const d = dayjs(date);
    void ensureMonthLoaded(d.year(), d.month() + 1);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [notesRefreshTick]);

  /**
   * 自动保存：内容变化后 1.2s 防抖入库。
   *
   * 创建策略：
   *  - 还没 DB 记录 & 内容为空 → 什么都不做（避免空草稿污染数据库）
   *  - 还没 DB 记录 & 内容仍是模板初始骨架 → 同样不建档（用户配了默认模板但今天没动笔）
   *  - 还没 DB 记录 & 内容非空且偏离模板骨架 → getOrCreate 建记录再 update
   *  - 已有记录 → 直接 update（包括删到空，允许保存）
   */
  const autoSave = useAutoSave({
    value: { title, content },
    enabled: !loading,
    save: async ({ title: t, content: c }) => {
      const d = dateRef.current;
      // 切换日期过程中（新日期还没加载完成）禁止落库，避免把上一个日期的内容
      // 误保存成新日期（未来日期）的日记。
      if (loadedDateRef.current !== d) return;
      let current = noteRef.current;
      let isNew = false;
      if (!current) {
        if (c.trim().length === 0) return;
        // 套了默认模板但用户一字未改 → 视作"路过"，不建档
        if (templateInitialRef.current !== null && c === templateInitialRef.current) {
          return;
        }
        current = await dailyApi.getOrCreate(d);
        setNote(current);
        noteRef.current = current;
        isNew = true;
      }
      // 标题是侧边栏「全部」列表的展示项；改了标题才需要让列表重拉（内容变化不影响列表）
      const titleChanged = current.title !== t;
      await noteApi.update(current.id, { title: t, content: c });
      // 同步本地缓存的 note，避免下次保存误判 titleChanged
      noteRef.current = { ...current, title: t, content: c };
      // 新建 或 标题变化 → 通知 SidePanel 重拉日期/标题列表
      if (isNew || titleChanged) {
        useAppStore.getState().bumpNotesRefresh();
      }
      // 同步日记的出链。日记此前**从不**同步出链 —— 写进日记的 [[X]] 不进
      // note_links，于是日记的链出永远是 0，X 的反链里也看不到这篇日记。
      // 走 Rust 侧的 rebuildLinks（解析 + 解析目标 + 写表一次完成），
      // 与同步拉取那条路径共用同一份判定，不会两处口径漂移。
      // 失败不阻断保存：正文已经落库了，链接是派生数据，下次保存会再试。
      await linkApi.rebuildLinks(current.id, c).catch(() => {});
      setLinkRefreshTick((n) => n + 1);
    },
  });

  // Ctrl/Cmd + S → 立即保存（跳过防抖）
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (
        (e.ctrlKey || e.metaKey) &&
        !e.shiftKey &&
        !e.altKey &&
        e.key.toLowerCase() === "s"
      ) {
        e.preventDefault();
        void autoSave.flush();
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [autoSave]);

  // 切日期前先把当前日期未保存的内容落库，避免跨日期丢失
  async function goToDate(d: string) {
    await autoSave.flush();
    navigate(`/daily?date=${d}`);
  }

  /**
   * 日记正文里点击 wiki 双链 → 跳到目标文档。
   *
   * 之前这里没给 TiptapEditor 传 onWikiLinkClick，扩展拿到的回调是 undefined：
   * handleClick 认出双链、preventDefault 吞掉事件后什么都不做 —— 日记里的双链
   * 点上去连光标都不动，看起来就是「双链点击完全没反应」。
   *
   * 与文档编辑器口径保持一致：ID 锚点优先 → 规范化精确匹配 → 模糊取最相近；
   * 跳走之前先 flush 未保存内容，避免日记草稿丢失。重名消歧的 Modal 是文档页
   * 特有的交互，日记这边不引入，直接取最近更新的一条。
   */
  async function handleWikiLinkClick(wikiTitle: string, wikiId?: number) {
    try {
      if (wikiId != null && Number.isFinite(wikiId)) {
        const target = await noteApi.get(wikiId).catch(() => null);
        if (target) {
          await autoSave.flush();
          navigate(`/notes/${target.id}`);
          return;
        }
        // ID 指向已删除文档 → 退回按标题找
      }
      // 走 title_normalized 精确匹配（不过滤隐藏文档）
      const exactId = await linkApi.findIdByTitle(wikiTitle);
      if (exactId != null) {
        await autoSave.flush();
        navigate(`/notes/${exactId}`);
        return;
      }
      const results = await linkApi.searchTargets(wikiTitle, 20);
      if (results.length > 0) {
        await autoSave.flush();
        navigate(`/notes/${results[0].id}`);
        message.info(`未找到同名文档，跳转到相近的「${results[0].title}」`);
        return;
      }
      message.warning(`未找到文档「${wikiTitle}」`);
    } catch (e) {
      message.error(`跳转失败: ${e}`);
    }
  }

  function renderStatus() {
    switch (autoSave.status) {
      case "saving":
        return <Badge status="processing" text="保存中..." />;
      case "dirty":
        return <Badge status="warning" text="编辑中" />;
      case "saved":
        return (
          <Badge
            status="success"
            text={
              autoSave.lastSavedAt
                ? `已保存 ${formatSavedAt(autoSave.lastSavedAt)}`
                : "已保存"
            }
          />
        );
      case "error":
        return (
          <span
            className="cursor-pointer"
            style={{ color: "#ff4d4f", fontSize: 13 }}
            onClick={() => void autoSave.flush()}
            title={autoSave.error ?? ""}
          >
            ⚠ 保存失败，点击重试
          </span>
        );
      default:
        return null;
    }
  }

  return (
    <div className="editor-page">
      {/* 顶部工具栏 */}
      <div className="editor-topbar" data-tour="daily-toolbar">
        <Space align="center">
          <Calendar size={18} />
          <span style={{ fontWeight: 600, fontSize: 15 }}>日记</span>
          <Divider
            type="vertical"
            style={{ height: 18, margin: "0 8px" }}
          />
          <Button
            size="small"
            icon={<ChevronLeft size={14} />}
            // 跳到上一篇真实存在的日记，跳过空白日（更符合"翻日记本"直觉）
            onClick={() => neighbors.prev && goToDate(neighbors.prev)}
            disabled={!neighbors.prev}
            title={neighbors.prev ? `上一篇：${formatDateCN(neighbors.prev)}` : "没有更早的日记"}
          />
          <DatePicker
            value={dayjs(date)}
            onChange={(d) => d && goToDate(d.format("YYYY-MM-DD"))}
            allowClear={false}
            variant="borderless"
            size="small"
            format={(v) => formatDateCN(v.format("YYYY-MM-DD"))}
            // 允许选未来日期：支持提前给某天规划 / 预写日记（后端 validate_date 只校验格式，不拦未来）
            style={{ fontWeight: 600, padding: "0 4px" }}
            // 用户在日选模式下翻月 → 拉新月份的"有日记"日期集合
            onPanelChange={(d, mode) => {
              if (mode === "date") {
                void ensureMonthLoaded(d.year(), d.month() + 1);
              }
            }}
            // 给"有日记"的日期单元格加底部圆点（与 Apple Calendar / Notion 一致）
            cellRender={(current, info) => {
              if (info.type !== "date") return info.originNode;
              const d = current as Dayjs;
              const monthKey = d.format("YYYY-MM");
              const dateStr = d.format("YYYY-MM-DD");
              const hasDaily =
                datesByMonth.get(monthKey)?.has(dateStr) ?? false;
              if (!hasDaily) {
                return (
                  <div onMouseEnter={() => prefetchDaily(dateStr)}>
                    {info.originNode}
                  </div>
                );
              }
              return (
                // paddingBottom 撑开外层给圆点专属空间；不依赖负 bottom（被 cell 容器裁切风险）
                <div
                  style={{ position: "relative", paddingBottom: 8 }}
                  onMouseEnter={() => prefetchDaily(dateStr)}
                >
                  {info.originNode}
                  <span
                    aria-hidden
                    style={{
                      position: "absolute",
                      left: "50%",
                      bottom: 1,
                      transform: "translateX(-50%)",
                      width: 4,
                      height: 4,
                      borderRadius: "50%",
                      background: token.colorPrimary,
                      pointerEvents: "none",
                    }}
                  />
                </div>
              );
            }}
          />
          <Button
            size="small"
            icon={<ChevronRight size={14} />}
            onClick={() => neighbors.next && goToDate(neighbors.next)}
            disabled={!neighbors.next}
            title={neighbors.next ? `下一篇：${formatDateCN(neighbors.next)}` : "没有更晚的日记"}
          />
          {!isToday && (
            <Button size="small" onClick={() => goToDate(todayStr())}>
              今天
            </Button>
          )}
          {renderStatus()}
        </Space>
        <Space align="center">
          {isToday && planTodayAvailable && (
            <Button
              icon={<Sparkles size={14} />}
              onClick={() => setShowPlanModal(true)}
              title="AI 根据今日/昨日文档 + 待办，给出 3~7 条今日建议"
            >
              AI 规划今日
            </Button>
          )}
          <Tooltip title="从「日期文件夹/文档.md」结构导入历史日记，或把已导入的普通文档认回日记">
            <Button
              icon={<CalendarCheck size={16} />}
              onClick={() => setShowImportModal(true)}
            >
              导入日记
            </Button>
          </Tooltip>
          <Tooltip title={outlineVisible ? "隐藏大纲" : "显示大纲"}>
            <Button
              type={outlineVisible ? "primary" : "default"}
              icon={<ListTree size={16} />}
              onClick={toggleOutline}
            />
          </Tooltip>
          <Button
            type="primary"
            icon={<Save size={16} />}
            onClick={() => void autoSave.flush()}
            loading={autoSave.status === "saving"}
            disabled={
              autoSave.status === "saved" || autoSave.status === "idle"
            }
          >
            保存
          </Button>
        </Space>
      </div>

      <DailyImportModal
        open={showImportModal}
        onClose={() => setShowImportModal(false)}
        onDone={() => {
          // 转换后日历圆点要跟着变：清掉按月缓存，让 ensureMonthLoaded 重新拉
          loadingMonthsRef.current.clear();
          setDatesByMonth(new Map());
        }}
      />

      <PlanTodayModal
        open={showPlanModal}
        onClose={() => setShowPlanModal(false)}
        onSaved={() => {
          // 有了新待办，刷一下侧边栏紧急待办计数
          useAppStore.getState().refreshTaskStats();
        }}
      />

      {/* 可滚动的编辑主体：日记编辑区 或 待办查询内容区 + 右侧栏 */}
      <div
        className="editor-body"
        ref={editorBodyRef}
        data-tasks="on"
        style={{
          gridTemplateColumns:
            embeddedTaskView || !outlineVisible
              ? "minmax(0, 1fr)"
              : "minmax(0, 1fr) 260px",
          ...(embeddedTaskView
            ? { overflow: "hidden", gridTemplateRows: "minmax(0, 1fr)" }
            : {}),
        }}
      >
        {embeddedTaskView ? (
          <div
            style={{
              height: "100%",
              minHeight: 0,
              overflow: "hidden",
              padding: "14px 20px",
            }}
          >
            <DesktopTasksPage
              embedded
              embeddedFilter={(taskFilterParam ?? "todo") as SmartFilter}
              embeddedCategory={taskCategoryParam}
              embeddedProject={taskProjectParam}
              embeddedArchive={taskArchiveParam}
              onExitEmbedded={() => {
                const next = new URLSearchParams(searchParams);
                next.delete("taskFilter");
                next.delete("taskCategory");
                next.delete("taskProject");
                next.delete("taskArchive");
                navigate(
                  `/daily${next.toString() ? `?${next.toString()}` : ""}`,
                );
              }}
            />
          </div>
        ) : (
        <div
          className="editor-content-area"
          data-tour="daily-editor"
          style={{ position: "relative" }}
        >
          {loading && (
            <div
              style={{
                position: "absolute",
                inset: 0,
                zIndex: 10,
                display: "flex",
                alignItems: "center",
                justifyContent: "center",
                background: token.colorBgContainer,
              }}
            >
              <Spin size="large" />
            </div>
          )}
          <>
              {/* 标题：用 position:relative 父级 + 绝对定位 mic / clear 模拟 suffix。
                  不直接用 antd Input.suffix / allowClear——两者都会包一层
                  .ant-input-affix-wrapper 把 borderless 大标题撑成白底大框。 */}
              <div
                data-tour="daily-title"
                style={{ position: "relative", marginBottom: 12 }}
              >
                <Input
                  value={title}
                  onChange={(e) => setTitle(e.target.value)}
                  placeholder="日记标题"
                  variant="borderless"
                  className="editor-title"
                  style={{ paddingRight: 64 }}
                />
                <div
                  style={{
                    position: "absolute",
                    right: 4,
                    top: "50%",
                    transform: "translateY(-50%)",
                    display: "flex",
                    alignItems: "center",
                    gap: 6,
                  }}
                >
                  {title && (
                    // 与 antd allowClear 视觉一致：CloseCircleFilled 灰色实心圆 ×，hover 加深
                    <CloseCircleFilled
                      onClick={() => setTitle("")}
                      title="清空"
                      style={{
                        cursor: "pointer",
                        fontSize: 14,
                        color: "rgba(0, 0, 0, 0.25)",
                        transition: "color 0.2s",
                      }}
                      onMouseEnter={(e) => {
                        (e.currentTarget as unknown as HTMLElement).style.color =
                          "rgba(0, 0, 0, 0.45)";
                      }}
                      onMouseLeave={(e) => {
                        (e.currentTarget as unknown as HTMLElement).style.color =
                          "rgba(0, 0, 0, 0.25)";
                      }}
                    />
                  )}
                  <MicButton
                    stripTrailingPunctuation
                    onTranscribed={(text) =>
                      setTitle((prev) => (prev ? `${prev} ${text}` : text))
                    }
                  />
                </div>
              </div>

              {/* 内容编辑区 */}
              <TiptapEditor
                content={content}
                onChange={setContent}
                placeholder="写点什么..."
                noteId={note?.id}
                // 拖/粘贴图片 / 问 AI 时若日记还没创建，按需建档（无需用户手动"保存"）
                ensureNoteId={async () => {
                  const n = await ensureDailyNote();
                  return n.id;
                }}
                onAskAi={async (selected) => {
                  // 与 notes/editor.tsx 行为一致：选段挂到抽屉的"引用 chip"，
                  // 输入框留空给用户写问题。日记还没建档时先按 date 懒建。
                  try {
                    await ensureDailyNote();
                    setAiSelection(selected);
                    setAiDrawerOpen(true);
                  } catch (e) {
                    message.error(`打开 AI 失败：${e}`);
                  }
                }}
                onWikiLinkClick={handleWikiLinkClick}
                onEditorReady={setEditorInstance}
              />
            </>
        </div>
        )}

        {/* 右侧栏：仅大纲（待办查询条件已从日记页移除） */}
        {!embeddedTaskView && outlineVisible && (
        <aside
          className="editor-outline-aside"
          style={{ display: "flex", flexDirection: "column", gap: 12 }}
        >
          <EditorOutline
            editor={editorInstance}
            scrollRoot={editorBodyRef.current}
            onHide={toggleOutline}
          />
        </aside>
        )}
      </div>

      {/* 链接状态条：与文档编辑器同款（底部通栏状态栏），常驻页面底部不随正文滚动。
          note 为空（当天还没落库）时组件仍渲染状态栏但链接计数为空。 */}
      <LinkStatusBar
        variant="statusbar"
        noteId={note?.id}
        refreshKey={linkRefreshTick}
        onNavigate={async (id) => {
          await autoSave.flush();
          navigate(`/notes/${id}`);
        }}
      />

      {/* 伴生 AI 抽屉：仅在日记 note 已存在时挂载（NoteAiDrawer 需要确切 noteId） */}
      {note && (
        <NoteAiDrawer
          noteId={note.id}
          open={aiDrawerOpen}
          onClose={() => setAiDrawerOpen(false)}
          pendingSelection={aiSelection}
        />
      )}
    </div>
  );

  /** 取或懒建当天日记（noteRef + state 双写，兼顾闭包内立即可见和 React 重渲染） */
  async function ensureDailyNote(): Promise<Note> {
    if (noteRef.current) return noteRef.current;
    const created = await dailyApi.getOrCreate(dateRef.current);
    setNote(created);
    noteRef.current = created;
    useAppStore.getState().bumpNotesRefresh();
    return created;
  }
}

import { useIsMobile } from "@/hooks/useIsMobile";
import { MobileDaily } from "./MobileDaily";

export default function DailyPage() {
  const isMobile = useIsMobile();
  return isMobile ? <MobileDaily /> : <DesktopDailyPage />;
}
