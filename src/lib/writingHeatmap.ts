/**
 * 首页「写作活力」年度热力图（gitee / GitHub 贡献图样式）的纯数据计算。
 *
 * 口径沿用 getWritingTrend：某天的字数 = 最后修改日期落在那天的笔记的字数之和
 * （含日记、排除外部索引文档），不是当天新增的字数——与旧 14 天柱状图一致。
 *
 * 布局：每列一周（周一 ~ 周日），最右一列是本周；本周今天之后的格子标记 future，不着色。
 */
import { localYmd } from "@/lib/utils";
import type { DailyWritingStat } from "@/types";

export type HeatLevel = 0 | 1 | 2 | 3 | 4;

export interface HeatCell {
  /** YYYY-MM-DD（本地时区） */
  date: string;
  words: number;
  /** 当天编辑过的文档数（按月视图格子上展示） */
  notes: number;
  level: HeatLevel;
  /** 今天之后的日子：只占位不着色 */
  future: boolean;
  /** 月视图里不属于当月的占位格（不交互、不着色） */
  outside?: boolean;
}

export interface YearHeatmap {
  /** columns[周][0..6]，0 = 周一 */
  columns: HeatCell[][];
  /** 月份标签：在该月第一次出现的那一列上方 */
  months: { col: number; label: string }[];
  /** 区间内单日最大字数（0 表示整段都没写） */
  max: number;
  /** 区间内有写作的天数 */
  activeDays: number;
  /** 区间内总字数 */
  totalWords: number;
}

/** 字数 → 色阶。按 sqrt(字数 / 最大值) 分四档：
 *  线性分档下一篇几万字的长文会把其余日子全压到第 1 档，sqrt 压缩动态范围后日常几百字也分得出深浅 */
export function heatLevel(words: number, max: number): HeatLevel {
  if (words <= 0 || max <= 0) return 0;
  const r = Math.sqrt(words / max);
  if (r < 0.25) return 1;
  if (r < 0.5) return 2;
  if (r < 0.75) return 3;
  return 4;
}

/**
 * 构建以 today 所在周为最后一列、共 weeks 列的热力图。
 * 默认 52 周（364 天）；调用方传 getWritingTrend(364) 即可。
 */
export function buildYearHeatmap(
  trend: DailyWritingStat[],
  today: Date = new Date(),
  weeks = 52,
): YearHeatmap {
  const byDate = new Map(trend.map((t) => [t.date, t]));
  const todayYmd = localYmd(today);

  // 本周周一（getDay：0 = 周日）
  const monday = new Date(today.getFullYear(), today.getMonth(), today.getDate());
  const dow = (monday.getDay() + 6) % 7;
  monday.setDate(monday.getDate() - dow);
  const start = new Date(monday);
  start.setDate(start.getDate() - (weeks - 1) * 7);

  // 先算区间内最大值，再分档
  let max = 0;
  let activeDays = 0;
  let totalWords = 0;
  const raw: { date: string; words: number; notes: number; future: boolean }[][] = [];
  const cursor = new Date(start);
  for (let w = 0; w < weeks; w++) {
    const col: { date: string; words: number; notes: number; future: boolean }[] = [];
    for (let d = 0; d < 7; d++) {
      const ymd = localYmd(cursor);
      const future = ymd > todayYmd;
      const stat = future ? undefined : byDate.get(ymd);
      const words = stat?.word_count ?? 0;
      const notes = stat?.note_count ?? 0;
      if (words > max) max = words;
      if (words > 0) {
        activeDays++;
        totalWords += words;
      }
      col.push({ date: ymd, words, notes, future });
      cursor.setDate(cursor.getDate() + 1);
    }
    raw.push(col);
  }

  const columns: HeatCell[][] = raw.map((col) =>
    col.map((c) => ({ ...c, level: heatLevel(c.words, max) })),
  );

  // 月份标签：某列包含当月 1 号就在这一列标月份；第一列若不含 1 号也标上它所在的月，
  // 但离下一个标签太近（< 3 列）时省掉，免得两个月份字叠在一起
  const months: { col: number; label: string }[] = [];
  columns.forEach((col, i) => {
    const first = col.find((c) => c.date.endsWith("-01"));
    if (first) {
      months.push({ col: i, label: `${Number(first.date.slice(5, 7))}月` });
    }
  });
  if (months.length === 0 || months[0].col >= 3) {
    months.unshift({ col: 0, label: `${Number(columns[0][0].date.slice(5, 7))}月` });
  }

  return { columns, months, max, activeDays, totalWords };
}

/**
 * 构建某个自然年的热力图（1 月 1 日 ~ 12 月 31 日），供「按年」视图使用。
 * 年初 / 年末补齐的相邻年份格子标记 `outside`（不交互、不着色）；今天之后标记 `future`。
 */
export function buildCalendarYearHeatmap(
  trend: DailyWritingStat[],
  year: number,
  today: Date = new Date(),
): YearHeatmap {
  const byDate = new Map(trend.map((t) => [t.date, t]));
  const todayYmd = localYmd(today);
  const first = new Date(year, 0, 1);
  const last = new Date(year, 11, 31);
  const firstYmd = localYmd(first);
  const lastYmd = localYmd(last);

  const start = new Date(first);
  const startDow = (start.getDay() + 6) % 7;
  start.setDate(start.getDate() - startDow);
  const end = new Date(last);
  const endDow = (end.getDay() + 6) % 7;
  end.setDate(end.getDate() + (6 - endDow));

  let weeks = 0;
  const probe = new Date(start);
  while (probe <= end) {
    weeks++;
    probe.setDate(probe.getDate() + 7);
  }

  let max = 0;
  let activeDays = 0;
  let totalWords = 0;
  const raw: { date: string; words: number; notes: number; future: boolean; outside: boolean }[][] = [];
  const cursor = new Date(start);
  for (let w = 0; w < weeks; w++) {
    const col: { date: string; words: number; notes: number; future: boolean; outside: boolean }[] = [];
    for (let d = 0; d < 7; d++) {
      const ymd = localYmd(cursor);
      const outside = ymd < firstYmd || ymd > lastYmd;
      const future = !outside && ymd > todayYmd;
      const stat = outside || future ? undefined : byDate.get(ymd);
      const words = stat?.word_count ?? 0;
      const notes = stat?.note_count ?? 0;
      if (!outside) {
        if (words > max) max = words;
        if (words > 0) {
          activeDays++;
          totalWords += words;
        }
      }
      col.push({ date: ymd, words, notes, future, outside });
      cursor.setDate(cursor.getDate() + 1);
    }
    raw.push(col);
  }

  const columns: HeatCell[][] = raw.map((col) =>
    col.map((c) => ({ ...c, level: heatLevel(c.words, max) })),
  );

  const months: { col: number; label: string }[] = [];
  columns.forEach((col, i) => {
    const firstDay = col.find((c) => !c.outside && c.date.endsWith("-01"));
    if (firstDay) {
      months.push({ col: i, label: `${Number(firstDay.date.slice(5, 7))}月` });
    }
  });

  return { columns, months, max, activeDays, totalWords };
}

/**
 * 构建某月的月历热力图（周一 ~ 周日为一行，列数 4~6 周）。
 *
 * 复用年图的 `columns[周][天]` 结构，只是把「周」当作列、月内的自然周数当作列数；
 * 月初 / 月末补齐的格子标记 `outside: true`，渲染时光标不交互、不着色。
 */
export function buildMonthHeatmap(
  trend: DailyWritingStat[],
  year: number,
  month: number,
  today: Date = new Date(),
): YearHeatmap {
  const byDate = new Map(trend.map((t) => [t.date, t]));
  const todayYmd = localYmd(today);

  const first = new Date(year, month - 1, 1);
  const last = new Date(year, month, 0);
  const firstYmd = localYmd(first);
  const lastYmd = localYmd(last);

  // 起点：当月 1 号所在周的周一；终点：当月最后一天所在周的周日
  const start = new Date(first);
  const startDow = (start.getDay() + 6) % 7;
  start.setDate(start.getDate() - startDow);
  const end = new Date(last);
  const endDow = (end.getDay() + 6) % 7;
  end.setDate(end.getDate() + (6 - endDow));

  // 列数（周数）
  let weeks = 0;
  const probe = new Date(start);
  while (probe <= end) {
    weeks++;
    probe.setDate(probe.getDate() + 7);
  }

  let max = 0;
  let activeDays = 0;
  let totalWords = 0;
  const raw: { date: string; words: number; notes: number; future: boolean; outside: boolean }[][] = [];
  const cursor = new Date(start);
  for (let w = 0; w < weeks; w++) {
    const col: { date: string; words: number; notes: number; future: boolean; outside: boolean }[] = [];
    for (let d = 0; d < 7; d++) {
      const ymd = localYmd(cursor);
      const outside = ymd < firstYmd || ymd > lastYmd;
      const future = !outside && ymd > todayYmd;
      const stat = outside || future ? undefined : byDate.get(ymd);
      const words = stat?.word_count ?? 0;
      const notes = stat?.note_count ?? 0;
      if (!outside) {
        if (words > max) max = words;
        if (words > 0) {
          activeDays++;
          totalWords += words;
        }
      }
      col.push({ date: ymd, words, notes, future, outside });
      cursor.setDate(cursor.getDate() + 1);
    }
    raw.push(col);
  }

  const columns: HeatCell[][] = raw.map((col) =>
    col.map((c) => ({ ...c, level: heatLevel(c.words, max) })),
  );

  return { columns, months: [], max, activeDays, totalWords };
}
