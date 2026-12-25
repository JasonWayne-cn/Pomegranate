import { useEffect, useMemo, useState, type CSSProperties } from "react";
import type { DailyWritingStat } from "@/types";
import {
  buildCalendarYearHeatmap,
  buildMonthHeatmap,
  buildYearHeatmap,
} from "@/lib/writingHeatmap";

const WEEKDAY_LABELS = ["一", "", "三", "", "五", "", "日"];
const WEEKDAY_LABELS_FULL = ["一", "二", "三", "四", "五", "六", "日"];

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
  mode,
  monthOffset,
  yearOffset,
  onSelectDay,
}: {
  trend: DailyWritingStat[];
  /** 当前视图：按年 / 按月（切换控件在卡片标题栏右上角，由宿主传入） */
  mode: "year" | "month";
  /** 月视图偏移：0 = 本月，-1 = 上个月（由宿主控制，切换控件在统计行） */
  monthOffset: number;
  /** 年视图偏移：0 = 今年，-1 = 去年（由宿主控制，切换控件在统计行） */
  yearOffset: number;
  /** 点了有记录的格子：date = YYYY-MM-DD，el = 格子本身（宿主用来定位弹层） */
  onSelectDay?: (date: string, el: HTMLElement) => void;
}) {
  const today = useMemo(() => new Date(), []);
  const targetYear = today.getFullYear() + yearOffset;

  // 默认（今年）展示近一年滚动 52 周；切到历史年份时展示该自然年（1/1–12/31）
  const yearHm = useMemo(
    () =>
      yearOffset === 0
        ? buildYearHeatmap(trend, today, 52)
        : buildCalendarYearHeatmap(trend, targetYear, today),
    [trend, targetYear, today, yearOffset],
  );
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

  // 切换视图 / 月份 / 年份后清掉旧的悬停读数，避免显示成另一个时间的日期
  useEffect(() => {
    setHovered(null);
  }, [mode, monthOffset, yearOffset]);

  const monthTitle = `${targetMonth.getFullYear()} 年 ${targetMonth.getMonth() + 1} 月`;

  return (
    <div
      className={mode === "month" ? "kb-heat is-month" : "kb-heat"}
      style={{ "--heat-weeks": hm.columns.length } as CSSProperties}
    >
      {mode === "year" && (
        <div className="kb-heat-top">
          <div className="kb-heat-months">
            {hm.months.map((m) => (
              <span key={`${m.col}-${m.label}`} style={{ gridColumn: `${m.col + 1} / span 3` }}>
                {m.label}
              </span>
            ))}
          </div>
        </div>
      )}

      {mode === "year" ? (
        <div className="kb-heat-body">
          <div className="kb-heat-weekdays" aria-hidden>
            {WEEKDAY_LABELS.map((l, i) => (
              <span key={i}>{l}</span>
            ))}
          </div>
          <div
            className="kb-heat-grid"
            role="img"
            aria-label={
              yearOffset === 0
                ? "近一年每日写作字数热力图"
                : `${targetYear} 年每日写作字数热力图`
            }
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
      ) : (
        <div className="kb-heat-month">
          <div className="kb-heat-month-weekdays" aria-hidden>
            {WEEKDAY_LABELS_FULL.map((l) => (
              <span key={l}>{l}</span>
            ))}
          </div>
          <div
            className="kb-heat-grid kb-heat-month-grid"
            style={{ "--month-weeks": hm.columns.length } as CSSProperties}
            role="img"
            aria-label={`${monthTitle}每日写作字数热力图`}
            onMouseLeave={() => setHovered(null)}
          >
            {hm.columns.flatMap((col) =>
              col.map((c) => {
                const blank = c.future || c.outside;
                const clickable = !blank && c.words > 0 && !!onSelectDay;
                return (
                  <i
                    key={c.date}
                    className={
                      (blank ? "kb-heat-cell is-future" : `kb-heat-cell l${c.level}`) +
                      (clickable ? " is-clickable" : "")
                    }
                    title={
                      blank
                        ? undefined
                        : `${c.date} · ${c.notes} 篇文档 · ${c.words.toLocaleString()} 字`
                    }
                    onMouseEnter={
                      blank ? undefined : () => setHovered({ date: c.date, words: c.words })
                    }
                    onClick={clickable ? (e) => onSelectDay!(c.date, e.currentTarget) : undefined}
                  >
                    {!blank && c.notes > 0 ? c.notes : null}
                  </i>
                );
              }),
            )}
          </div>
        </div>
      )}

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
              ? yearOffset === 0
                ? `近一年有 ${hm.activeDays} 天在写`
                : `${targetYear} 年有 ${hm.activeDays} 天在写`
              : `${monthTitle}写了 ${hm.totalWords.toLocaleString()} 字 · ${hm.activeDays} 天在写`}
            {onSelectDay && " · 点格子查看当天写过的文档"}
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
