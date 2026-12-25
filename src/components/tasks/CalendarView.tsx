import { useEffect, useMemo, useState } from "react";
import {
  theme as antdTheme,
  App as AntdApp,
  Button,
  Segmented,
  Tooltip,
} from "antd";
import { listen } from "@tauri-apps/api/event";
import { ChevronDown, ChevronLeft, ChevronRight, Inbox } from "lucide-react";
import dayjs, { type Dayjs } from "dayjs";
import type { NoteTask, Tag, Task } from "@/types";
import { isAbandoned } from "@/types";
import { dailyApi, noteTaskApi, taskApi } from "@/lib/api";
import { useAppStore } from "@/store";
import {
  COMPACT_BAR_H,
  COMPACT_LANE_H,
  COMPACT_WEEK_MIN_H,
  MAX_LANES,
  NORMAL_BAR_H,
  NORMAL_LANE_H,
  NORMAL_WEEK_MIN_H,
  layoutWeek,
  shiftRangeTo,
  taskRange,
} from "@/lib/calendarLayout";
import { taskTimeLines } from "@/lib/taskTimestamps";
import { DiaryTaskModal } from "@/components/daily/DiaryTaskModal";

interface Props {
  tasks: Task[];
  onRefresh: () => void;
  onEdit: (t: Task) => void;
  onNewOnDate?: (dateYmd: string) => void;
  /**
   * 任务分类表（id → 分类）。用于「按分类配色」——只按紧急度上色时，
   * 同一天的几条任务看不出分属哪条线；分类色能一眼区分。
   * 不传时「按分类」模式回退成灰色，不会报错。
   */
  categoryMap?: Map<number, Tag>;
  /**
   * 月份紧凑模式（桌面整页便签窗口用）：只生成覆盖本月所需的周数（4-6 周），
   * 不补足 6 周，避免小窗口里多出下月一行导致出现纵向滚动条。
   */
  compactMonth?: boolean;
}

const WEEKDAY_LABELS = ["周一", "周二", "周三", "周四", "周五", "周六", "周日"];

/**
 * 「未安排日期」抽屉内容区的最大高度（px）。
 * 约合两行标签（每行 ~26px + gap 8px），超出后抽屉内部自己滚动，
 * 不再往上挤占日历网格的高度。
 */
const INBOX_MAX_HEIGHT = 76;

/** 构造月视图网格；默认 42 格（6 周），compact 时只取覆盖本月所需的周数 */
function buildGrid(anchor: Dayjs, compact = false): Dayjs[] {
  // 让周一在第一列；start = 当月第一天 - (isoWeekday - 1)
  const first = anchor.startOf("month");
  const offset = (first.day() + 6) % 7; // day: 0=Sun..6=Sat → 周一起算
  const gridStart = first.subtract(offset, "day");
  const cells = compact
    ? Math.ceil((offset + anchor.daysInMonth()) / 7) * 7
    : 42;
  return Array.from({ length: cells }, (_, i) => gridStart.add(i, "day"));
}

/** 由 priority + important 推导四象限（与 QuadrantView 口径一致） */
function quadrantOf(t: Task): 1 | 2 | 3 | 4 {
  const urgent = t.priority === 0;
  if (urgent && t.important) return 1;
  if (!urgent && t.important) return 2;
  if (urgent && !t.important) return 3;
  return 4;
}

const QUADRANT_META: Record<
  1 | 2 | 3 | 4,
  { label: string; hint: string; colorKey: "colorError" | "colorWarning" | "colorPrimary" | "colorTextTertiary" }
> = {
  1: { label: "立即做", hint: "重要 · 紧急", colorKey: "colorError" },
  2: { label: "计划做", hint: "重要 · 不紧急", colorKey: "colorWarning" },
  3: { label: "委派", hint: "不重要 · 紧急", colorKey: "colorPrimary" },
  4: { label: "延后", hint: "不重要 · 不紧急", colorKey: "colorTextTertiary" },
};

function quadrantColor(
  t: Task,
  token: ReturnType<typeof antdTheme.useToken>["token"],
) {
  return token[QUADRANT_META[quadrantOf(t)].colorKey];
}

/**
 * 给十六进制色拼上透明度后缀（用作任务条底色）。
 * 分类色是用户自定义的，万一存的不是 #rrggbb（如 rgba(...)），直接拼后缀会得到
 * 非法颜色值，这里退回原色而不是渲染出坏样式。
 */
function withAlpha(color: string, alphaHex: string) {
  if (/^#[0-9a-fA-F]{6}$/.test(color)) return `${color}${alphaHex}`;
  // 非 #rrggbb（如 rgb()/命名色/浅色主题色）：用 color-mix 生成半透明底，
  // 避免直接返回不透明浅色导致玻璃主题下白字看不清
  const pct = Math.round((parseInt(alphaHex, 16) / 255) * 100);
  return `color-mix(in srgb, ${color} ${pct}%, transparent)`;
}

/**
 * 按当前配色依据解析任务的展示色。
 * - priority：四象限划分（立即做 / 计划做 / 委派 / 延后）
 * - category：标签自定义色；无标签 / 标签表缺失时退回灰色
 */
function resolveTaskColor(
  t: Task,
  mode: "priority" | "category",
  categoryMap: Map<number, Tag> | undefined,
  token: ReturnType<typeof antdTheme.useToken>["token"],
) {
  if (mode === "category") {
    // v108：分类=统一标签；一条任务可能有多个标签，取第一个带颜色的画色条
    const c = t.tag_ids?.length
      ? [...t.tag_ids]
          .sort((a, b) => a - b)
          .map((id) => categoryMap?.get(id))
          .find((x) => x != null)
      : undefined;
    return c?.color || token.colorTextQuaternary;
  }
  return quadrantColor(t, token);
}

export function CalendarView({
  tasks,
  onRefresh,
  onEdit,
  onNewOnDate,
  categoryMap,
  compactMonth = false,
}: Props) {
  const { token } = antdTheme.useToken();
  const { message } = AntdApp.useApp();
  const [anchor, setAnchor] = useState<Dayjs>(dayjs());
  const [hoverCell, setHoverCell] = useState<string | null>(null);
  const colorBy = useAppStore((s) => s.tasksCalendarColorBy);
  // 桌面待办窗紧凑日历用更矮的行高/跑道，让整月（4-6 周）在窗口内放下，避免垂直滚动条
  const laneH = compactMonth ? COMPACT_LANE_H : NORMAL_LANE_H;
  const barH = compactMonth ? COMPACT_BAR_H : NORMAL_BAR_H;
  const weekMinH = compactMonth ? COMPACT_WEEK_MIN_H : NORMAL_WEEK_MIN_H;
  const setColorBy = useAppStore((s) => s.setTasksCalendarColorBy);

  const grid = useMemo(() => buildGrid(anchor, compactMonth), [anchor, compactMonth]);
  const gridStartYmd = grid[0].format("YYYY-MM-DD");
  const gridEndYmd = grid[grid.length - 1].format("YYYY-MM-DD");
  const todayYmd = dayjs().format("YYYY-MM-DD");

  // 6 周 × 7 天：条带按"周"布局，跨天任务在周内连成一条、跨周则在边界截断
  const weeks = useMemo(() => {
    const out: Dayjs[][] = [];
    for (let i = 0; i < grid.length; i += 7) out.push(grid.slice(i, i + 7));
    return out;
  }, [grid]);

  const weekBars = useMemo(
    () => weeks.map((w) => layoutWeek(w[0], tasks)),
    [weeks, tasks],
  );

  const notesRefreshTick = useAppStore((s) => s.notesRefreshTick);
  /** 日记正文中的 Markdown 任务（`- [ ]` / `- [x]`） */
  const [diaryTasks, setDiaryTasks] = useState<NoteTask[]>([]);
  /** 已有日记的日期集合 */
  const [diaryDates, setDiaryDates] = useState<Set<string>>(new Set());
  useEffect(() => {
    let cancelled = false;
    const load = async () => {
      try {
        const [all, entries] = await Promise.all([
          noteTaskApi.listDailyRange(true, gridStartYmd, gridEndYmd),
          dailyApi.listAll(),
        ]);
        if (cancelled) return;
        setDiaryTasks(all.filter((t) => t.is_daily && t.daily_date));
        setDiaryDates(new Set(entries.map((e) => e.daily_date)));
      } catch {
        // 读取失败保留上一次统计
      }
    };
    void load();
    let timer: number | undefined;
    let unlisten: (() => void) | undefined;
    listen<{ id: number }>("note:updated", () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        if (!cancelled) void load();
      }, 600);
    })
      .then((fn) => (cancelled ? fn() : (unlisten = fn)))
      .catch(() => {});
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
      unlisten?.();
    };
  }, [notesRefreshTick, gridStartYmd, gridEndYmd]);

  /** 每天日记中的任务完成情况（完成数 / 总数） */
  const dayStats = useMemo(() => {
    const map = new Map<string, { done: number; total: number }>();
    for (const t of diaryTasks) {
      if (!t.daily_date) continue;
      const s = map.get(t.daily_date) ?? { done: 0, total: 0 };
      s.total += 1;
      if (t.checked) s.done += 1;
      map.set(t.daily_date, s);
    }
    return map;
  }, [diaryTasks]);

  /** 每天日记中的任务列表（悬停展示用） */
  const dayTasks = useMemo(() => {
    const map = new Map<string, NoteTask[]>();
    for (const t of diaryTasks) {
      if (!t.daily_date) continue;
      const arr = map.get(t.daily_date) ?? [];
      arr.push(t);
      map.set(t.daily_date, arr);
    }
    return map;
  }, [diaryTasks]);

  /**
   * 拖拽中把条带层整体设为 pointer-events:none，否则横条会挡住下面日期格的
   * dragover/drop，任务永远拖不到"被条压住"的那一天。
   */
  const [dragging, setDragging] = useState(false);
  /** 日记任务弹窗对应的日期；null = 关闭 */
  const [taskModalDate, setTaskModalDate] = useState<string | null>(null);
  /** 触发弹窗的日期任务数元素位置：弹窗下边沿贴在其上方 5mm */
  const [taskModalAnchor, setTaskModalAnchor] = useState<{
    left: number;
    top: number;
    width: number;
    height: number;
  } | null>(null);

  /** 「未安排日期」抽屉是否收起。收起后日历能多拿一行高度。 */
  const [inboxCollapsed, setInboxCollapsed] = useState(false);

  // "未安排日期"抽屉只放进行中（已完成且无日期的没意义；放进来还会让抽屉很长）
  const undated = tasks.filter((t) => !t.due_date && t.status === 0);

  const stats = useMemo(() => {
    const active = tasks.filter((t) => t.status === 0);
    const quadCounts: Record<1 | 2 | 3 | 4, number> = { 1: 0, 2: 0, 3: 0, 4: 0 };
    for (const t of active) quadCounts[quadrantOf(t)]++;
    return {
      quads: quadCounts,
      done: tasks.filter((t) => t.status === 1).length,
    };
  }, [tasks]);

  // 标签图例：列出全部标签的名称与颜色（按未完成任务数降序），没有用过任务的标签也保留
  const categoryLegend = useMemo(() => {
    if (colorBy !== "category") return [];
    const counter = new Map<number, number>();
    for (const t of tasks) {
      if (t.status !== 0) continue; // 与四象限图例口径一致：只数未完成
      for (const id of new Set(t.tag_ids ?? [])) {
        counter.set(id, (counter.get(id) ?? 0) + 1);
      }
    }
    const tags = categoryMap ? [...categoryMap.values()] : [];
    return tags
      .map((c) => ({
        key: c.id,
        count: counter.get(c.id) ?? 0,
        name: c.name,
        color: c.color || token.colorTextQuaternary,
      }))
      .sort((a, b) => b.count - a.count || a.name.localeCompare(b.name));
  }, [colorBy, tasks, categoryMap, token]);

  async function handleDropOnDate(e: React.DragEvent, ymd: string) {
    e.preventDefault();
    setHoverCell(null);
    setDragging(false);
    const id = Number(e.dataTransfer.getData("text/plain"));
    if (!id) return;
    const task = tasks.find((t) => t.id === id);
    if (!task) return;
    // 保留原时分（若有），只改日期部分
    const timePart =
      task.due_date && task.due_date.length > 10 ? task.due_date.slice(10) : "";
    try {
      // 区间任务：拖动 = 整体平移（落点成为新的开始日），跨度保持不变。
      // 只改 due_date 会把区间越拖越短，甚至出现"结束早于开始"的脏数据。
      const shifted = shiftRangeTo(task, ymd);
      if (shifted) {
        await taskApi.update(id, {
          start_date: shifted.start_date,
          due_date: `${shifted.due_date}${timePart}`,
        });
      } else if (task.start_date) {
        // 是区间任务但落点没变 → 什么都不用做
        return;
      } else {
        if (task.due_date && task.due_date.slice(0, 10) === ymd) return;
        await taskApi.update(id, { due_date: `${ymd}${timePart}` });
      }
      onRefresh();
    } catch (err) {
      message.error(`更改日期失败: ${err}`);
    }
  }

  async function handleDropOnInbox(e: React.DragEvent) {
    e.preventDefault();
    // 与 handleDropOnDate 对称：drop 落定即解除条带层的 pointer-events:none。
    // 少了这一句，若 dragend 因故没触发（拖到窗口外松手等），条带层会一直
    // 处于不可点状态，表现为"日历上的任务突然点不动了"。
    setDragging(false);
    const id = Number(e.dataTransfer.getData("text/plain"));
    if (!id) return;
    const task = tasks.find((t) => t.id === id);
    // 已经是无日期的任务再拖回来 = 空操作，直接返回（不是错误）
    if (!task || !task.due_date) return;
    try {
      // 连区间左端一起清掉，否则任务会从日历上消失却仍在甘特图里挂着一条起始日
      await taskApi.update(id, { clear_due_date: true, clear_start_date: true });
      onRefresh();
    } catch (err) {
      message.error(`清空日期失败: ${err}`);
    }
  }

  return (
    <div className={`flex flex-col gap-3 h-full ${compactMonth ? "kb-tcal-compact" : ""}`}>
      {/* 月份导航 + 图例 */}
      <div
        className="flex items-center justify-between px-3 py-2 rounded-t-lg border kb-surface"
        style={{
          background: token.colorBgContainer,
          borderColor: token.colorBorderSecondary,
          justifyContent: compactMonth ? "flex-start" : "space-between",
        }}
      >
        {!compactMonth && (
          <div className="flex items-center gap-2">
            <Button size="small" onClick={() => setAnchor(dayjs())}>
              今天
            </Button>
            <Button
              size="small"
              icon={<ChevronLeft size={14} />}
              onClick={() => setAnchor(anchor.subtract(1, "month"))}
            />
            <Button
              size="small"
              icon={<ChevronRight size={14} />}
              onClick={() => setAnchor(anchor.add(1, "month"))}
            />
            <span className="ml-2 font-semibold text-sm">{anchor.format("YYYY 年 M 月")}</span>
          </div>
        )}
        <div
          className="flex items-center gap-2 text-[11px] flex-nowrap justify-end min-w-0 overflow-x-auto whitespace-nowrap"
          style={{ color: token.colorTextSecondary }}
        >
          <Segmented
            size="small"
            value={colorBy}
            onChange={(v) => setColorBy(v as "priority" | "category")}
            options={[
              { label: "四象限", value: "priority" },
              { label: "标签", value: "category" },
            ]}
            title="任务条的配色依据"
          />
          {colorBy === "priority" ? (
            ([1, 2, 3, 4] as const).map((q) => (
              <span
                key={q}
                className="flex items-center gap-1"
                title={QUADRANT_META[q].hint}
              >
                <Dot color={token[QUADRANT_META[q].colorKey]} /> {QUADRANT_META[q].label}{" "}
                {stats.quads[q]}
              </span>
            ))
          ) : categoryLegend.length === 0 ? (
            <span style={{ color: token.colorTextTertiary }}>暂无标签</span>
          ) : (
            categoryLegend.map((c) => (
              <span key={c.key} className="flex items-center gap-1">
                <Dot color={c.color} /> {c.name}
                {c.count > 0 ? ` ${c.count}` : ""}
              </span>
            ))
          )}
          <span style={{ color: token.colorSuccess }}>已完成 {stats.done}</span>
        </div>
      </div>

      {/* 日历网格
          🔴 必须 overflow-y:auto 而不是 hidden。周行有最小高度（桌面紧凑模式已压矮行高
          以尽量放下一整月），窗口不够高（或下方"未安排日期"抽屉变高）时 hidden 会
          **静默裁掉**底部整周 —— 用户反馈的"日历无法显示当月全部日期"（8 月只显示到 23 号）
          就是这么来的。宁可出现滚动条，也不能让日期凭空消失。 */}
      <div
        className="kb-tcal-grid rounded-b-lg border border-t-0 overflow-x-hidden overflow-y-auto flex-1 flex flex-col min-h-0 kb-surface"
        style={{
          background: token.colorBgContainer,
          borderColor: token.colorBorderSecondary,
        }}
      >
        {/* 星期表头：sticky + flex-shrink-0 —— 网格改成可滚动后，表头必须钉住，
            否则往下滚就看不到"周一…周日"了；不加 shrink-0 还会在 flex column 里被压扁 */}
        <div
          className="kb-tcal-weekday-head grid grid-cols-7 text-xs font-semibold flex-shrink-0 sticky top-0 z-10"
          style={{
            // 🔴 sticky 表头的背景**必须不透明**。
            // 原来直接用 token.colorFillSecondary，而它是半透明色（antd 默认
            // rgba(0,0,0,0.06)）—— 表头还没 sticky 时底下永远是网格顶部空白，
            // 透了也看不出来；改成 sticky 后滚动时任务条会滑到表头**下面**，
            // 半透明背景就把任务条直接透出来，表现为"往下滑周几和待办重叠"。
            //
            // 这里用 linear-gradient 把那层半透明灰「实心化」叠在不透明的
            // colorBgContainer 上：既保留表头与格子的灰度区分（视觉与改前一致），
            // 合成后又完全不透明。
            //
            // ⚠️ 取舍：开了自定义背景图时表头会比周围玻璃面板「实」一点。
            // 这是必要的 —— sticky 表头只要半透明，滚动内容就必然透出来。
            background: `linear-gradient(${token.colorFillSecondary}, ${token.colorFillSecondary}), ${token.colorBgContainer}`,
            color: token.colorTextSecondary,
            borderBottom: `1px solid ${token.colorBorderSecondary}`,
          }}
        >
          {WEEKDAY_LABELS.map((w, i) => (
            <div
              key={w}
              className="px-2 py-1"
              style={{
                color: i >= 5 ? token.colorTextTertiary : undefined,
              }}
            >
              {w}
            </div>
          ))}
        </div>
        <div className="flex-1 flex flex-col min-h-0">
          {weeks.map((week, wi) => {
            const bars = weekBars[wi];
            const visible = bars.filter((b) => b.lane < MAX_LANES);
            // 超出跑道上限的条：按天累计，落到对应格子底部显示 "+N"
            const overflowByCol = new Array<number>(7).fill(0);
            for (const b of bars) {
              if (b.lane < MAX_LANES) continue;
              for (let c = b.startCol; c <= b.endCol; c += 1) overflowByCol[c] += 1;
            }
            return (
              <div
                key={week[0].format("YYYY-MM-DD")}
                className="kb-tcal-week relative flex-1 flex"
                style={{ minHeight: weekMinH }}
              >
                {/* 背景层：日期格 + 拖放目标；flex-1 铺满整行高度，
                    行高随可用空间缩放时单元格边框也能延伸到底 */}
                <div className="grid grid-cols-7 flex-1 min-w-0">
                  {week.map((d, ci) => {
                    const ymd = d.format("YYYY-MM-DD");
                    const sameMonth = d.month() === anchor.month();
                    const isToday = ymd === todayYmd;
                    const isHover = hoverCell === ymd;
                    const stat = dayStats.get(ymd);
                    const hasDiary = diaryDates.has(ymd);
                    const cellTasks = dayTasks.get(ymd) ?? [];
                    return (
                      <div
                        key={ymd}
                        onDragOver={(e) => {
                          e.preventDefault();
                          e.dataTransfer.dropEffect = "move";
                          setHoverCell(ymd);
                        }}
                        onDragLeave={() => setHoverCell(null)}
                        onDrop={(e) => handleDropOnDate(e, ymd)}
                        onDoubleClick={() => onNewOnDate?.(ymd)}
                        className={`kb-tcal-cell p-1.5 transition cursor-pointer flex flex-col${
                          ci >= 5 ? " kb-tcal-weekend" : ""
                        }${!sameMonth ? " kb-tcal-out" : ""}${isToday ? " kb-tcal-today" : ""}`}
                        style={{
                          background: isToday
                            ? token.colorPrimaryBg
                            : sameMonth
                              ? "transparent"
                              : token.colorFillQuaternary,
                          borderRight: `1px solid ${token.colorBorderSecondary}`,
                          borderBottom: `1px solid ${token.colorBorderSecondary}`,
                          outline: isHover ? `1.5px solid ${token.colorPrimary}` : "none",
                          outlineOffset: -1,
                          justifyContent: "flex-start",
                          alignItems: "stretch",
                        }}
                        title="双击空白可在这一天新建待办"
                      >
                        <div
                          className="text-xs font-semibold flex items-center gap-1"
                          style={{
                            alignSelf: "stretch",
                            justifyContent: "space-between",
                            lineHeight: 1.3,
                            color: sameMonth ? token.colorText : token.colorTextQuaternary,
                          }}
                        >
                          <span className="flex items-center gap-1">
                            {d.date()}
                            {isToday && (
                              <span
                                className="text-[10px] leading-none px-1 py-0.5 rounded"
                                style={{ background: token.colorPrimary, color: "#fff" }}
                              >
                                今
                              </span>
                            )}
                          </span>
                          {(() => {
                            const statEl = (
                              <span
                                className="text-[10px] leading-none"
                                title={
                                  cellTasks.length > 0
                                    ? ""
                                    : hasDiary
                                      ? "当天日记暂无任务（点击查看/添加）"
                                      : "无日记（点击查看/添加）"
                                }
                                onClick={(e) => {
                                  e.stopPropagation();
                                  const r = e.currentTarget.getBoundingClientRect();
                                  setTaskModalAnchor({
                                    left: r.left,
                                    top: r.top,
                                    width: r.width,
                                    height: r.height,
                                  });
                                  setTaskModalDate(ymd);
                                }}
                                onDoubleClick={(e) => e.stopPropagation()}
                                style={{
                                  color: token.colorTextTertiary,
                                  fontWeight: 500,
                                  whiteSpace: "nowrap",
                                  cursor: "pointer",
                                  opacity: hasDiary && stat && stat.total > 0 ? 1 : 0.55,
                                }}
                              >
                                {hasDiary
                                  ? stat && stat.total > 0
                                    ? `${stat.done}/${stat.total}`
                                    : "0"
                                  : "-"}
                              </span>
                            );
                            if (cellTasks.length === 0) return statEl;
                            return (
                              <Tooltip
                                mouseEnterDelay={0.15}
                                title={
                                  <div style={{ maxWidth: 280 }}>
                                    <div style={{ fontWeight: 600, marginBottom: 4 }}>
                                      {ymd} 日记任务（{stat?.done ?? 0}/{stat?.total ?? 0}）
                                    </div>
                                    <div
                                      style={{
                                        display: "flex",
                                        flexDirection: "column",
                                        gap: 4,
                                        maxHeight: 220,
                                        overflowY: "auto",
                                      }}
                                    >
                                      {cellTasks.map((t) => (
                                        <div
                                          key={`${t.note_id}:${t.line}`}
                                          style={{
                                            display: "flex",
                                            gap: 6,
                                            alignItems: "flex-start",
                                          }}
                                        >
                                          <span style={{ flexShrink: 0 }}>
                                            {t.checked ? "☑" : "☐"}
                                          </span>
                                          <span
                                            style={{
                                              wordBreak: "break-word",
                                              textDecoration: t.checked
                                                ? "line-through"
                                                : undefined,
                                              opacity: t.checked ? 0.65 : 1,
                                            }}
                                          >
                                            {t.text}
                                          </span>
                                        </div>
                                      ))}
                                    </div>
                                  </div>
                                }
                              >
                                {statEl}
                              </Tooltip>
                            );
                          })()}
                        </div>
                        {overflowByCol[ci] > 0 && (
                          <div
                            className="text-[10px] mt-auto"
                            style={{ color: token.colorTextTertiary }}
                          >
                            +{overflowByCol[ci]}
                          </div>
                        )}
                      </div>
                    );
                  })}
                </div>

                {/* 条带层：绝对定位盖在格子上方。
                    整层 pointer-events:none，只有条本身可点；拖拽期间条也让位，
                    否则横条会挡住它压住那几天的 dragover/drop。
                    z-index 必须高于「今天」格（玻璃主题下 .kb-tcal-today 为 z-index:2
                    以让发光边框盖过相邻格），否则今天格会反过来盖住任务条，
                    导致悬停不显示任务信息、点击也点不中任务。 */}
                <div
                  className="absolute left-0 right-0"
                  style={{ top: 26, pointerEvents: "none", zIndex: 3 }}
                >
                  {visible.map((b) => {
                    const t = b.task;
                    // 已完成 / 已放弃都灰显：保留在日历上能看到"这段时间原本安排了什么"，
                    // 但不该继续用优先级/分类色抢视觉
                    const isDone = t.status === 1 || isAbandoned(t);
                    const color = resolveTaskColor(t, colorBy, categoryMap, token);
                    // 按分类配色时紧急度没法用颜色表达了，用左侧竖条加粗把它补回来
                    const barWidth = colorBy === "category" && t.priority === 0 ? 3 : 2;
                    const span = b.endCol - b.startCol + 1;
                    const r = taskRange(t);
                    const rangeText = r
                      ? r.from.isSame(r.to, "day")
                        ? r.from.format("M月D日")
                        : `${r.from.format("M月D日")} – ${r.to.format("M月D日")}`
                      : "";
                    // 提示用原生 title 属性而不是 <Tooltip> 包裹。
                    //
                    // 理由（项目既有规范 + 已知先例，不是本次实测结论）：
                    //  · ui-frontend 规范写明「新写交互提示直接给元素加 title 即可」，
                    //    全局 GlobalNativeTooltip 会把它升级成同款深色气泡，且只在元素
                    //    矩形上渲染受控浮层、**不包裹元素本身**。
                    //  · antd Tooltip 基于 rc-trigger，会克隆子元素并注入 ref/事件。
                    //    本项目已有先例：antd Tree 被 Dropdown（同为 rc-trigger）包裹后
                    //    拖不动，见 bug-detective 技能的「常见问题」表。给 draggable 元素
                    //    套 rc-trigger 属于已知风险写法，能避则避。
                    //
                    // ⚠️ 但这**没有**验证能解决用户反馈的「拖不回未安排栏」：
                    // 自动化（AgileShot / PowerShell 合成鼠标）都无法可靠模拟
                    // HTML5 DnD —— 对照实验里连本来成功过的方向也复现不出来，
                    // 所以那条 BUG 目前仍是未定位状态，需要人工实测。
                    const tipLines = [
                      `${t.title}${rangeText ? ` · ${rangeText}` : ""}${isDone ? "（已完成）" : ""}`,
                      ...taskTimeLines(t).map((l) => `${l.label} ${l.value}`),
                    ];
                    return (
                        <div
                          key={t.id}
                          title={tipLines.join("\n")}
                          draggable={!isDone}
                          onDragStart={
                            isDone
                              ? undefined
                              : (e) => {
                                  e.stopPropagation();
                                  e.dataTransfer.effectAllowed = "move";
                                  e.dataTransfer.setData("text/plain", String(t.id));
                                  setDragging(true);
                                }
                          }
                          onDragEnd={() => setDragging(false)}
                          onClick={(e) => {
                            e.stopPropagation();
                            onEdit(t);
                          }}
                          className="absolute truncate px-1.5 rounded text-xs cursor-pointer transition hover:opacity-80"
                          style={{
                            left: `calc(${(b.startCol / 7) * 100}% + 3px)`,
                            width: `calc(${(span / 7) * 100}% - 6px)`,
                            top: b.lane * laneH,
                            height: barH,
                            lineHeight: `${barH}px`,
                            pointerEvents: dragging ? "none" : "auto",
                            background: isDone
                              ? token.colorFillTertiary
                              : withAlpha(color, "1a"),
                            // 文字统一用正文高对比色：四象限配色（尤其玻璃主题）下
                            // 若直接用象限色做文字色，与半透明底色对比不足会看不清；
                            // 象限/标签色仍通过左侧竖条 + 底色体现。
                            color: isDone ? token.colorTextTertiary : token.colorText,
                            // 跨周截断的一侧不画左竖条 / 不倒圆角，视觉上"还没结束"
                            borderLeft: b.continuesLeft
                              ? "none"
                              : `${barWidth}px solid ${
                                  isDone ? token.colorTextQuaternary : color
                                }`,
                            borderTopLeftRadius: b.continuesLeft ? 0 : 4,
                            borderBottomLeftRadius: b.continuesLeft ? 0 : 4,
                            borderTopRightRadius: b.continuesRight ? 0 : 4,
                            borderBottomRightRadius: b.continuesRight ? 0 : 4,
                            textDecoration: isDone ? "line-through" : "none",
                            opacity: isDone ? 0.75 : 1,
                          }}
                        >
                          {b.continuesLeft ? "◀ " : ""}
                          {t.title}
                          {b.continuesRight ? " ▶" : ""}
                        </div>
                    );
                  })}
                </div>
              </div>
            );
          })}
        </div>
      </div>

      {/* 未安排日期 抽屉
          🔴 flex-shrink-0 + 内部限高：抽屉原来既不禁止收缩也没有高度上限，任务一多
          flex-wrap 就换行把自己撑高，反过来挤掉上方日历的可用高度（用户反馈的
          "未安排日期栏超过两栏后日历显示不全"）。现在固定不参与压缩，内容超过约两行
          就自己滚动，日历高度不再受它影响。 */}
      <div
        onDragOver={(e) => {
          e.preventDefault();
          e.dataTransfer.dropEffect = "move";
        }}
        onDrop={handleDropOnInbox}
        className="rounded-lg border p-3 kb-surface flex-shrink-0"
        style={{
          background: token.colorBgContainer,
          borderColor: token.colorBorderSecondary,
        }}
      >
        <div className="flex items-center justify-between mb-2">
          <button
            type="button"
            onClick={() => setInboxCollapsed((v) => !v)}
            className="text-xs font-semibold flex items-center gap-1 border-0 bg-transparent cursor-pointer p-0"
            style={{ color: token.colorTextSecondary }}
            title={inboxCollapsed ? "展开未安排任务" : "收起未安排任务（腾出日历高度）"}
          >
            {inboxCollapsed ? (
              <ChevronRight size={13} />
            ) : (
              <ChevronDown size={13} />
            )}
            <Inbox size={13} />
            未安排日期 · {undated.length}
          </button>
          <span className="text-[10px]" style={{ color: token.colorTextTertiary }}>
            拖日历里的任务到这里清空日期；或把这里的任务拖到某一天
          </span>
        </div>
        {inboxCollapsed ? null : undated.length === 0 ? (
          <div className="text-[11px]" style={{ color: token.colorTextTertiary }}>
            暂无
          </div>
        ) : (
          <div
            className="flex flex-wrap gap-2 overflow-y-auto"
            style={{ maxHeight: INBOX_MAX_HEIGHT }}
          >
            {undated.map((t) => (
              <div
                key={t.id}
                draggable
                onDragStart={(e) => {
                  e.dataTransfer.effectAllowed = "move";
                  e.dataTransfer.setData("text/plain", String(t.id));
                  // 🔴 必须与日历里任务条的 onDragStart 保持一致地置 dragging。
                  // 漏掉它 → 条带层仍是 pointer-events:auto → 挡住下面日期格的
                  // dragover/drop → 从这里拖出的任务**只能落到空白日期**，落到
                  // 已有任务条的那天就没反应（用户反馈的"拖不动/时灵时不灵"）。
                  setDragging(true);
                }}
                onDragEnd={() => setDragging(false)}
                onClick={() => onEdit(t)}
                className="px-2 py-1 rounded border text-[11px] cursor-pointer transition hover:opacity-80"
                style={{
                  background: token.colorFillSecondary,
                  borderColor: token.colorBorderSecondary,
                  borderLeft: `2px solid ${resolveTaskColor(t, colorBy, categoryMap, token)}`,
                }}
              >
                {t.title}
              </div>
            ))}
          </div>
        )}
      </div>

      <DiaryTaskModal
        open={taskModalDate !== null}
        date={taskModalDate}
        anchor={taskModalAnchor}
        onClose={() => {
          setTaskModalDate(null);
          setTaskModalAnchor(null);
        }}
      />
    </div>
  );
}

function Dot({ color }: { color: string }) {
  return (
    <span
      className="inline-block rounded-full"
      style={{ width: 6, height: 6, background: color }}
    />
  );
}
