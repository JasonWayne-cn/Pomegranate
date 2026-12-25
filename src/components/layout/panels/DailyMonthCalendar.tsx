import { useMemo } from "react";
import { theme as antdTheme } from "antd";
import dayjs, { type Dayjs } from "dayjs";

interface Props {
  /** 视图年份 */
  year: number;
  /** 视图月份 (1-12) */
  month: number;
  /** 当前选中日期 yyyy-mm-dd */
  selectedDate: string;
  /** 今天 yyyy-mm-dd */
  today: string;
  /** 当月已有日记的日期集合 yyyy-mm-dd */
  datesWithEntry: Set<string>;
  /** 各日期到期未完成的待办数量 yyyy-mm-dd → count */
  taskCountsByDate?: Map<string, number>;
  /** 点击格子（含未来日：支持提前规划 / 预写日记） */
  onSelectDate: (date: string) => void;
  /** 鼠标悬停日期格（用于预取日记内容） */
  onHoverDate?: (date: string) => void;
  /** 右键格子；hasEntry 用于决定外部菜单要不要显示「删除日记」 */
  onContextMenuDate?: (
    e: React.MouseEvent,
    date: string,
    hasEntry: boolean,
  ) => void;
}

const WEEKDAYS = ["一", "二", "三", "四", "五", "六", "日"];

/**
 * 构造 42 格（6 周）月视图。周一为列起点，与任务侧 CalendarView 保持一致。
 *
 * 算法：取目标月 1 号，往前补到本周的周一，作为网格起点。
 */
function buildGrid(year: number, month: number): Dayjs[] {
  const first = dayjs(`${year}-${String(month).padStart(2, "0")}-01`);
  // dayjs day(): 0=Sun..6=Sat → 周一为 0 的偏移
  const offset = (first.day() + 6) % 7;
  const start = first.subtract(offset, "day");
  return Array.from({ length: 42 }, (_, i) => start.add(i, "day"));
}

/**
 * DailyMonthCalendar —— 侧栏内嵌紧凑月视图（对齐参考 KB 样式）。
 *
 * 视觉状态优先级（从高到低）：
 *   1. 今天 → 主题渐变色块 + 白字
 *   2. 选中（且非今天） → 主色描边 + 主色字
 *   3. 有日记 → 日期下方小圆点
 *   4. 当月普通日 → 默认色
 *   5. 非当月（补齐 6 周网格的上月末/下月初） → 弱化色
 *
 * 额外：当天到期的未完成待办数量以数字显示在格子右下角。
 */
export function DailyMonthCalendar({
  year,
  month,
  selectedDate,
  today,
  datesWithEntry,
  taskCountsByDate,
  onSelectDate,
  onHoverDate,
  onContextMenuDate,
}: Props) {
  const { token } = antdTheme.useToken();
  const grid = useMemo(() => buildGrid(year, month), [year, month]);

  return (
    <div className="shrink-0">
      {/* 周标题 */}
      <div
        className="grid grid-cols-7"
        style={{
          fontSize: 11,
          color: token.colorTextTertiary,
          fontWeight: 500,
          marginBottom: 2,
        }}
      >
        {WEEKDAYS.map((w, i) => (
          <div
            key={w}
            className="text-center py-1"
            style={{
              color: i >= 5 ? token.colorTextQuaternary : undefined,
            }}
          >
            {w}
          </div>
        ))}
      </div>

      {/* 日期网格 */}
      <div className="grid grid-cols-7" style={{ gap: 2 }}>
        {grid.map((d) => {
          const ymd = d.format("YYYY-MM-DD");
          const sameMonth = d.month() === month - 1 && d.year() === year;
          const isToday = ymd === today;
          const isSelected = ymd === selectedDate;
          const hasEntry = datesWithEntry.has(ymd);
          const taskCount = taskCountsByDate?.get(ymd) ?? 0;

          let bg = "transparent";
          let color = !sameMonth
            ? token.colorTextQuaternary
            : ymd > today
              ? token.colorTextTertiary
              : "var(--kb-ink2)";
          let outline: string | undefined;
          let weight = 400;

          if (isToday) {
            bg = "var(--kb-grad, " + token.colorPrimary + ")";
            color = "#fff";
            weight = 700;
          } else if (isSelected) {
            outline = `1.5px solid ${token.colorPrimary}`;
            color = token.colorPrimary;
            weight = 600;
          }

          return (
            <button
              key={ymd}
              type="button"
              onClick={() => onSelectDate(ymd)}
              onMouseEnter={() => onHoverDate?.(ymd)}
              onContextMenu={(e) => onContextMenuDate?.(e, ymd, hasEntry)}
              title={
                taskCount > 0
                  ? `${ymd}${hasEntry ? " · 有日记" : ""} · ${taskCount} 条待办`
                  : ymd
              }
              className="flex items-center justify-center transition kb-cal-cell"
              style={{
                position: "relative",
                height: 30,
                fontSize: 12.5,
                fontWeight: weight,
                background: bg,
                color,
                outline,
                outlineOffset: -1,
                borderRadius: 8,
                border: "none",
                padding: 0,
                cursor: "pointer",
              }}
            >
              {d.date()}
              {/* 日记圆点始终固定在日期正下方居中 */}
              {hasEntry && (
                <span
                  aria-hidden
                  className="kb-cal-dot"
                  style={{ background: isToday ? "#fff" : token.colorPrimary }}
                />
              )}
              {/* 待办数量：紧挨圆点右侧；无圆点时自身居中在日期正下方 */}
              {taskCount > 0 && (
                <span
                  aria-label={`${taskCount} 条待办`}
                  style={{
                    position: "absolute",
                    bottom: 1,
                    ...(hasEntry
                      ? { left: "calc(50% + 5px)" }
                      : { left: "50%", transform: "translateX(-50%)" }),
                    fontSize: 8,
                    fontWeight: 600,
                    lineHeight: 1,
                    letterSpacing: -0.2,
                    opacity: isToday ? 0.92 : 0.9,
                    color: isToday ? "#fff" : token.colorPrimary,
                    pointerEvents: "none",
                    whiteSpace: "nowrap",
                  }}
                >
                  [{taskCount > 99 ? "99+" : taskCount}]
                </span>
              )}
            </button>
          );
        })}
      </div>
    </div>
  );
}
