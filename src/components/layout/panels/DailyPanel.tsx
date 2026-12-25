import { useState, useEffect, useMemo } from "react";
import { useNavigate, useSearchParams } from "react-router-dom";
import { Button, Modal, Segmented, message, theme as antdTheme } from "antd";
import { Calendar, CalendarCheck, ChevronLeft, ChevronRight, Copy, Trash2 } from "lucide-react";
import { dailyApi, taskApi, trashApi } from "@/lib/api";
import { todayYmd } from "@/lib/utils";
import { prefetchDaily } from "@/lib/dailyPrefetch";
import { HOME_TODO_PAGE, isHomeTodoPageShape } from "@/lib/taskWidget";
import { PinToDesktopSwitch } from "@/components/tasks/PinToDesktopSwitch";
import type { DailyEntry } from "@/types";
import { useAppStore } from "@/store";
import { useContextMenu } from "@/hooks/useContextMenu";
import {
  ContextMenuOverlay,
  type ContextMenuEntry,
} from "@/components/ui/ContextMenuOverlay";
import { DailyMonthCalendar } from "./DailyMonthCalendar";
import { DailyTasksPanel } from "@/components/daily/DailyTasksPanel";
import { DailyNoteTasksPanel } from "@/components/daily/DailyNoteTasksPanel";

/**
 * DailyPanel —— Activity Bar 模式下"每日笔记"视图的主面板。
 *
 * 对齐参考 KB 版：
 *   · 顶部：视图标题 + 快速跳回今天
 *   · 视图切换：月历 / 全部（全部日记按年月折叠分组）
 *   · 月历卡片：月份切换 + 6×7 月视图（额外在右下角显示当日未完成待办数）
 *   · 日期列表：月历模式=本月有日记的日期；全部模式=全部日记
 *
 * URL 约定：
 *   · /daily           → 默认今天（由主区 pages/daily 处理重定向）
 *   · /daily?date=...  → 指定日期，selectedDate 从 URL 派生
 */

/** 今天的本地日期串 yyyy-mm-dd（勿用 UTC toISOString，凌晨会差一天，与日记页口径不一致）。 */
function todayStr(): string {
  return todayYmd();
}

/** 解析 yyyy-mm-dd → {year, month, day} */
function parseDate(d: string): { year: number; month: number; day: number } {
  const [y, m, day] = d.split("-").map(Number);
  return { year: y, month: m, day };
}

/** 对 {year, month} 做偏移（跨年自动进位） */
function shiftMonth(
  year: number,
  month: number,
  delta: number,
): { year: number; month: number } {
  const total = year * 12 + (month - 1) + delta;
  return { year: Math.floor(total / 12), month: (total % 12) + 1 };
}

/** 中文星期 */
const WEEKDAYS = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"];
function weekdayOf(d: string): string {
  return WEEKDAYS[new Date(d + "T00:00:00").getDay()];
}

/** localStorage：记住面板上次的视图模式（月历 / 全部） */
const VIEW_MODE_KEY = "kb.daily.panelViewMode";

/** YYYY-MM → "2026 年 5 月" */
function monthLabel(ym: string): string {
  const [y, m] = ym.split("-");
  return `${y} 年 ${Number(m)} 月`;
}

export function DailyPanel() {
  const navigate = useNavigate();
  const [searchParams] = useSearchParams();
  const { token } = antdTheme.useToken();
  const notesRefreshTick = useAppStore((s) => s.notesRefreshTick);
  const taskStatsTick = useAppStore((s) => s.taskStatsTick);
  const dueTodayTodoCount = useAppStore((s) => s.dueTodayTodoCount);

  const selectedDate = searchParams.get("date") ?? todayStr();
  const today = todayStr();

  // 当前浏览的月份（默认跟随 selectedDate 的月份）
  const [viewMonth, setViewMonth] = useState(() => {
    const { year, month } = parseDate(selectedDate);
    return { year, month };
  });

  // 当切换选中日期到别的月时，自动同步 viewMonth
  useEffect(() => {
    const { year, month } = parseDate(selectedDate);
    setViewMonth((prev) =>
      prev.year === year && prev.month === month ? prev : { year, month },
    );
  }, [selectedDate]);

  const [dates, setDates] = useState<string[]>([]);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const list = await dailyApi.listDates(viewMonth.year, viewMonth.month);
        if (!cancelled) setDates(list);
      } catch (e) {
        if (!cancelled) message.error(String(e));
      }
    })();
    return () => {
      cancelled = true;
    };
    // notesRefreshTick：主区新建日记后 bump，这里触发重拉
  }, [viewMonth.year, viewMonth.month, notesRefreshTick]);

  // ─── 各日期到期未完成的待办数量（月历格子右下角数字） ───
  const [taskCountsByDate, setTaskCountsByDate] = useState<Map<string, number>>(
    () => new Map(),
  );
  useEffect(() => {
    let cancelled = false;
    taskApi
      .list({ status: 0 })
      .then((list) => {
        if (cancelled) return;
        const map = new Map<string, number>();
        const addDay = (d: string) =>
          map.set(d, (map.get(d) ?? 0) + 1);
        const toUtc = (ymd: string) => {
          const [y, m, d] = ymd.split("-").map(Number);
          return Date.UTC(y, m - 1, d);
        };
        for (const t of list) {
          if (!t.due_date) continue;
          const dueDay = t.due_date.slice(0, 10);
          const startDay = t.start_date?.slice(0, 10);
          // 时间段任务：覆盖区间内每一天都计入
          if (startDay && startDay < dueDay) {
            const startMs = toUtc(startDay);
            const endMs = toUtc(dueDay);
            // 防御异常区间（如超过 366 天）只算结束日
            if (endMs - startMs <= 366 * 86400000) {
              for (let ms = startMs; ms <= endMs; ms += 86400000) {
                addDay(new Date(ms).toISOString().slice(0, 10));
              }
              continue;
            }
          }
          addDay(dueDay);
        }
        setTaskCountsByDate(map);
      })
      .catch(() => {
        if (!cancelled) setTaskCountsByDate(new Map());
      });
    return () => {
      cancelled = true;
    };
  }, [taskStatsTick]);

  // ─── 视图模式：月历 / 全部 ─────────────────────
  const [viewMode, setViewMode] = useState<"calendar" | "all">(
    () =>
      (localStorage.getItem(VIEW_MODE_KEY) as "calendar" | "all" | null) ??
      "calendar",
  );
  useEffect(() => {
    localStorage.setItem(VIEW_MODE_KEY, viewMode);
  }, [viewMode]);

  // 全部日记元数据：一次拉回（含标题），「全部」视图按年月分组，「月历」视图查标题。
  const [allEntries, setAllEntries] = useState<DailyEntry[]>([]);
  const [allLoading, setAllLoading] = useState(false);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      setAllLoading(true);
      try {
        const list = await dailyApi.listAll();
        if (!cancelled) setAllEntries(list);
      } catch (e) {
        if (!cancelled) message.error(String(e));
      } finally {
        if (!cancelled) setAllLoading(false);
      }
    })();
    return () => {
      cancelled = true;
    };
    // notesRefreshTick：新建/删除日记/改标题后重拉
  }, [notesRefreshTick]);

  // 按年月（YYYY-MM）分组；后端已按 daily_date DESC 排好，分组天然倒序
  const groupedAll = useMemo(() => {
    const map = new Map<string, DailyEntry[]>();
    for (const e of allEntries) {
      const ym = e.daily_date.slice(0, 7);
      const arr = map.get(ym);
      if (arr) arr.push(e);
      else map.set(ym, [e]);
    }
    return [...map.entries()];
  }, [allEntries]);

  // 倒序展示该月已有日记的日期
  const sortedDates = useMemo(() => [...dates].sort((a, b) => b.localeCompare(a)), [dates]);

  // 月历网格用，O(1) 查询某日是否已有日记
  const datesWithEntry = useMemo(() => new Set(dates), [dates]);

  /** 当前浏览月份的待办总数（月历底部提示「n 项」） */
  const monthTaskCount = useMemo(() => {
    const prefix = `${viewMonth.year}-${String(viewMonth.month).padStart(2, "0")}`;
    let sum = 0;
    for (const [d, count] of taskCountsByDate) {
      if (d.startsWith(prefix)) sum += count;
    }
    return sum;
  }, [taskCountsByDate, viewMonth.year, viewMonth.month]);

  function goToDate(date: string) {
    navigate(`/daily?date=${date}`);
  }

  function goToToday() {
    goToDate(today);
    const { year, month } = parseDate(today);
    setViewMonth({ year, month });
  }

  // ─── 右键菜单 ────────────────────────────────
  const ctx = useContextMenu<{ date: string; hasEntry: boolean }>();

  const menuItems: ContextMenuEntry[] = useMemo(() => {
    const p = ctx.state.payload;
    if (!p) return [];
    const list: ContextMenuEntry[] = [
      { key: "copy", label: "复制日期", icon: <Copy size={13} /> },
    ];
    if (p.hasEntry) {
      list.push({ type: "divider" });
      list.push({
        key: "delete",
        label: "删除日记",
        icon: <Trash2 size={13} />,
        danger: true,
      });
    }
    return list;
  }, [ctx.state.payload]);

  function onMenuClick(key: string, e: React.MouseEvent) {
    e.stopPropagation();
    const p = ctx.state.payload;
    if (!p) return;
    ctx.close();

    if (key === "copy") {
      navigator.clipboard
        .writeText(p.date)
        .then(() => message.success(`已复制日期：${p.date}`))
        .catch((err) => message.error(`复制失败：${err}`));
      return;
    }

    if (key === "delete") {
      Modal.confirm({
        title: `删除 ${p.date} 的日记？`,
        content: "会移到回收站，可以恢复。",
        okText: "删除",
        okButtonProps: { danger: true },
        async onOk() {
          try {
            const note = await dailyApi.get(p.date);
            if (!note) {
              message.warning("该日记已不存在");
              return;
            }
            await trashApi.softDelete(note.id);
            message.success("已移到回收站");
            useAppStore.getState().bumpNotesRefresh();
            if (selectedDate === p.date) {
              goToDate(today);
            }
          } catch (err) {
            message.error(`删除失败：${err}`);
          }
        },
      });
    }
  }

  return (
    <>
    <div
      className="flex flex-col h-full"
      style={{ overflow: "hidden" }}
      onContextMenu={(e) => e.preventDefault()}
    >
      {/* 视图标题栏（对齐 KB 面板头） */}
      <div className="kb-ph">
        <span className="kb-ph-title">日记</span>
        <PinToDesktopSwitch
          pageState={HOME_TODO_PAGE}
          belongs={isHomeTodoPageShape}
          label="桌面日历"
          title="在桌面显示待办日历常驻，再次点击关闭"
        />
        <Button
          type="text"
          className={`kb-ib kb-daily-today${selectedDate === today ? " is-on" : ""}`}
          icon={<CalendarCheck size={15} />}
          onClick={goToToday}
          title="跳到今天"
          aria-label="跳到今天"
        />
      </div>

      {/* 视图切换：月历 / 全部 */}
      <div className="shrink-0" style={{ padding: "2px 12px 8px" }}>
        <Segmented
          block
          size="small"
          className="kb-mode-seg kb-daily-seg"
          value={viewMode}
          onChange={(v) => setViewMode(v as "calendar" | "all")}
          options={[
            { label: "月历", value: "calendar" },
            { label: "全部", value: "all" },
          ]}
        />
      </div>

      {/* 月历 / 全部：内容都约束在月历卡片范围内 */}
      <div
        className="kb-cal-card"
        style={{ height: 292, display: "flex", flexDirection: "column" }}
      >
        {viewMode === "calendar" ? (
          <>
            {/* 月份切换 */}
            <div className="kb-cal-head">
              <span className="kb-cal-title">
                {viewMonth.year} 年 {viewMonth.month} 月
              </span>
              <Button
                type="text"
                size="small"
                icon={<ChevronLeft size={14} />}
                onClick={() =>
                  setViewMonth((m) => shiftMonth(m.year, m.month, -1))
                }
                style={{ width: 24, height: 24, padding: 0 }}
              />
              <Button
                type="text"
                size="small"
                icon={<ChevronRight size={14} />}
                onClick={() =>
                  setViewMonth((m) => shiftMonth(m.year, m.month, 1))
                }
                style={{ width: 24, height: 24, padding: 0 }}
              />
            </div>

            {/* 月历网格 */}
            <div>
              <DailyMonthCalendar
                year={viewMonth.year}
                month={viewMonth.month}
                selectedDate={selectedDate}
                today={today}
                datesWithEntry={datesWithEntry}
                taskCountsByDate={taskCountsByDate}
                onSelectDate={goToDate}
                onHoverDate={prefetchDaily}
                onContextMenuDate={(e, date, hasEntry) => {
                  e.preventDefault();
                  ctx.open(e.nativeEvent, { date, hasEntry });
                }}
              />
            </div>
            {/* 本月篇数 / 待办项数提示 */}
            <div
              className="kb-cal-foot"
              style={{ flexWrap: "wrap", rowGap: 2 }}
            >
              <span>本月 {sortedDates.length} 篇日记</span>
              <span>{monthTaskCount} 项待办</span>
              <span>今日到期待办 {dueTodayTodoCount} 项</span>
            </div>
          </>
        ) : (
          <>
            <div className="kb-cal-head">
              <span className="kb-cal-title">全部日记</span>
            </div>
            <div
              className="flex-1 overflow-auto"
              style={{ minHeight: 0, padding: "0 2px 4px" }}
            >
              {allLoading && allEntries.length === 0 ? (
                <div
                  className="text-center py-6"
                  style={{ color: token.colorTextQuaternary, fontSize: 12 }}
                >
                  加载中…
                </div>
              ) : allEntries.length === 0 ? (
                <div
                  className="text-center py-6"
                  style={{ color: token.colorTextQuaternary, fontSize: 12 }}
                >
                  还没有任何日记
                </div>
              ) : (
                groupedAll.map(([ym, entries], gi) => (
                  <MonthGroup
                    key={ym}
                    ym={ym}
                    count={entries.length}
                    defaultOpen={gi < 2}
                    token={token}
                  >
                    {entries.map((e) => (
                      <DateRow
                        key={e.daily_date}
                        date={e.daily_date}
                        title={e.title}
                        wordCount={e.word_count}
                        selected={selectedDate === e.daily_date}
                        isToday={e.daily_date === today}
                        hasEntry
                        contextActive={ctx.state.payload?.date === e.daily_date}
                        onClick={() => goToDate(e.daily_date)}
                        onContextMenu={(ev) => {
                          ev.preventDefault();
                          ctx.open(ev.nativeEvent, {
                            date: e.daily_date,
                            hasEntry: true,
                          });
                        }}
                      />
                    ))}
                  </MonthGroup>
                ))
              )}
            </div>
            <div className="kb-cal-foot">
              <span>共 {allEntries.length} 篇</span>
            </div>
          </>
        )}
      </div>

      {/* 底部区域：当日待办 + 当天日记分析出的任务列表 */}
      <div
        className="flex-1 overflow-auto"
        style={{ minHeight: 0, padding: "6px 10px 10px" }}
      >
        <DailyTasksPanel date={selectedDate} />
        <div style={{ marginTop: 10 }}>
          <DailyNoteTasksPanel date={selectedDate} />
        </div>
      </div>
    </div>
    <ContextMenuOverlay
      open={!!ctx.state.payload}
      x={ctx.state.x}
      y={ctx.state.y}
      items={menuItems}
      onClick={onMenuClick}
      onClose={ctx.close}
    />
    </>
  );
}

/** 单行日期渲染（KB 同款 .kb-day-row） */
function DateRow({
  date,
  title,
  wordCount,
  selected,
  isToday,
  hasEntry,
  contextActive,
  onClick,
  onContextMenu,
}: {
  date: string;
  title?: string;
  wordCount?: number;
  selected: boolean;
  isToday: boolean;
  hasEntry: boolean;
  contextActive?: boolean;
  onClick: () => void;
  onContextMenu?: (e: React.MouseEvent) => void;
}) {
  const trimmed = title?.trim();
  const shownTitle = trimmed && trimmed !== `${date} 的日记` ? trimmed : undefined;
  const label = `${date.slice(5)} · ${weekdayOf(date)}`;
  return (
    <div
      onClick={onClick}
      onContextMenu={onContextMenu}
      className={
        "kb-day-row" +
        (selected ? " is-on" : "") +
        (contextActive ? " is-ctx" : "") +
        (hasEntry ? "" : " is-empty")
      }
      title={shownTitle ? `${shownTitle}（${date}）` : date}
    >
      <Calendar size={14} className="kb-day-row-ic" />
      <span className="kb-day-row-lb">{label}</span>
      {isToday ? (
        <span className="kb-day-row-ct">今天</span>
      ) : wordCount ? (
        <span className="kb-day-row-ct">{wordCount.toLocaleString("en-US")} 字</span>
      ) : null}
    </div>
  );
}

/** 「全部」视图里的「年-月」可折叠分组 */
function MonthGroup({
  ym,
  count,
  defaultOpen,
  token,
  children,
}: {
  ym: string;
  count: number;
  defaultOpen: boolean;
  token: {
    colorTextSecondary: string;
    colorTextTertiary: string;
  };
  children: React.ReactNode;
}) {
  const [open, setOpen] = useState(defaultOpen);
  return (
    <div style={{ marginBottom: 2 }}>
      <div
        onClick={() => setOpen((o) => !o)}
        className="cursor-pointer select-none"
        style={{
          display: "flex",
          alignItems: "center",
          gap: 6,
          padding: "6px 6px",
          fontSize: 12,
          fontWeight: 600,
          color: token.colorTextSecondary,
        }}
      >
        <ChevronRight
          size={13}
          style={{
            transform: open ? "rotate(90deg)" : "none",
            transition: "transform .15s",
            flexShrink: 0,
          }}
        />
        <span>{monthLabel(ym)}</span>
        <span style={{ fontWeight: 400, color: token.colorTextTertiary }}>
          {count} 篇
        </span>
      </div>
      {open && <div>{children}</div>}
    </div>
  );
}
