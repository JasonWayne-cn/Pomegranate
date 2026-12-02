import { useEffect, useMemo, useState, type CSSProperties } from "react";
import { ChevronLeft, ChevronRight } from "lucide-react";
import type { DailyWritingStat } from "@/types";
import { buildMonthHeatmap, buildYearHeatmap } from "@/lib/writingHeatmap";

const WEEKDAY_LABELS = ["一", "", "三", "", "五", "", "日"];

/**
 * 首页「写作活力」热力图：支持「近一年（52 周）」与「按月」两种视图。
 *
 * 数据计算在 lib/writingHeatmap（有单测）；这里只负责画。
 * 格子用 CSS grid 等分宽度 + aspect-ratio 保持正方形，卡片变窄时整体等比缩小，不会横向溢出。
 *
 * 格子很小，单靠悬停气泡用户发现不了日期，所以悬停时在底栏左侧同步显示「日期 · 字数 · 篇数」；
 * 有记录的格子可点，交给 onSelectDay 列出当天的笔记。
 */
export function WritingHeatmap({
  trend,
  onSelectDay,
}: {
  trend: DailyWritingStat[];
  /** 点了有记录的格子：date = YYYY-MM-DD，el = 格子本身（宿主用来定位弹层） */
  onSelectDay?: (date: string, el: HTMLElement) => void;
}) {
  const today = useMemo(() => new Date(), []);
  const [mode, setMode] = useState<"year" | "month">("year");
  /** 月视图偏移：0 = 本月，-1 = 上个月 */
  const [monthOffset, setMonthOffset] = useState(0);

  const yearHm = useMemo(() => buildYearHeatmap(trend, today, 52), [trend, today]);
  const targetMonth = useMemo(
    () => new Date(today.getFullYear(), today.getMonth() + monthOffset, 1),
    [today, monthOffset],
  );
  const monthHm = useMemo(
    () =>
      buildMonthHeatmap(
        trend,
        targetMonth.getFullYear(),
        targetMonth.getMonth() + 1,
        today,
      ),
    [trend, targetMonth, today],
  );

  const hm = mode === "year" ? yearHm : monthHm;
  const noteCountByDate = useMemo(
    () => new Map(trend.map((d) => [d.date, d.note_count])),
    [trend],
  );
  const [hovered, setHovered] = useState<{ date: string; words: number } | null>(null);

  // 切换视图 / 月份后清掉旧的悬停读数，避免显示成另一个月的日期
  useEffect(() => {
    setHovered(null);
  }, [mode, monthOffset]);

  // 月视图前翻边界：回到 trend 覆盖到的最早月份为止
  const earliestMonth = useMemo(() => {
    if (trend.length === 0) return null;
    let min = trend[0].date;
    for (const d of trend) if (d.date < min) min = d.date;
    return min.slice(0, 7);
  }, [trend]);
  const targetMonthKey = `${targetMonth.getFullYear()}-${String(
    targetMonth.getMonth() + 1,
  ).padStart(2, "0")}`;
  const canPrevMonth = !!earliestMonth && targetMonthKey > earliestMonth;
  const canNextMonth = monthOffset < 0;

  const monthTitle = `${targetMonth.getFullYear()} 年 ${targetMonth.getMonth() + 1} 月`;

  return (
    <div
      className={mode === "month" ? "kb-heat is-month" : "kb-heat"}
      style={{ "--heat-weeks": hm.columns.length } as CSSProperties}
    >
      <div className="kb-heat-top">
        {mode === "year" ? (
          <div className="kb-heat-months">
            {hm.months.map((m) => (
              <span key={`${m.col}-${m.label}`} style={{ gridColumn: `${m.col + 1} / span 3` }}>
                {m.label}
              </span>
            ))}
          </div>
        ) : (
          <div className="kb-heat-monthnav">
            <button
              type="button"
              aria-label="上个月"
              disabled={!canPrevMonth}
              onClick={() => setMonthOffset((n) => n - 1)}
            >
              <ChevronLeft size={12} />
            </button>
            <b>{monthTitle}</b>
            <button
              type="button"
              aria-label="下个月"
              disabled={!canNextMonth}
              onClick={() => setMonthOffset((n) => n + 1)}
            >
              <ChevronRight size={12} />
            </button>
            {monthOffset !== 0 && (
              <button type="button" className="kb-heat-back" onClick={() => setMonthOffset(0)}>
                本月
              </button>
            )}
          </div>
        )}
        <div className="kb-heat-views">
          <button
            type="button"
            className={mode === "year" ? "is-on" : ""}
            onClick={() => setMode("year")}
          >
            近一年
          </button>
          <button
            type="button"
            className={mode === "month" ? "is-on" : ""}
            onClick={() => setMode("month")}
          >
            按月
          </button>
        </div>
      </div>

      <div className="kb-heat-body">
        <div className="kb-heat-weekdays" aria-hidden>
          {WEEKDAY_LABELS.map((l, i) => (
            <span key={i}>{l}</span>
          ))}
        </div>
        <div
          className="kb-heat-grid"
          role="img"
          aria-label={mode === "year" ? "近一年每日写作字数热力图" : `${monthTitle}每日写作字数热力图`}
          onMouseLeave={() => setHovered(null)}
        >
          {hm.columns.map((col, ci) => (
            <div className="kb-heat-col" key={ci}>
              {col.map((c) => {
                const blank = c.future || c.outside;
                const clickable = !blank && c.words > 0 && !!onSelectDay;
                return (
                  <i
                    key={c.date}
                    className={
                      (blank ? "kb-heat-cell is-future" : `kb-heat-cell l${c.level}`) +
                      (clickable ? " is-clickable" : "")
                    }
                    onMouseEnter={
                      blank ? undefined : () => setHovered({ date: c.date, words: c.words })
                    }
                    onClick={clickable ? (e) => onSelectDay!(c.date, e.currentTarget) : undefined}
                  />
                );
              })}
            </div>
          ))}
        </div>
      </div>

      <div className="kb-heat-foot">
        {hovered ? (
          <span className="kb-heat-read">
            <b>{hovered.date}</b>
            {hovered.words > 0
              ? ` · ${hovered.words.toLocaleString()} 字 · ${noteCountByDate.get(hovered.date) ?? 0} 篇${onSelectDay ? " · 点击查看" : ""}`
              : " · 没有记录"}
          </span>
        ) : (
          <span>
            {mode === "year"
              ? `近一年有 ${hm.activeDays} 天在写`
              : `${monthTitle}写了 ${hm.totalWords.toLocaleString()} 字 · ${hm.activeDays} 天在写`}
            {onSelectDay && " · 点格子查看当天写过的笔记"}
          </span>
        )}
        <span className="kb-heat-legend">
          少
          {[0, 1, 2, 3, 4].map((l) => (
            <i key={l} className={`kb-heat-cell l${l}`} />
          ))}
          多
        </span>
      </div>
    </div>
  );
}
