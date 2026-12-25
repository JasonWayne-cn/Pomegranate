import { describe, expect, it } from "vitest";
import {
  buildCalendarYearHeatmap,
  buildMonthHeatmap,
  buildYearHeatmap,
  heatLevel,
} from "./writingHeatmap";
import type { DailyWritingStat } from "@/types";

function stat(date: string, word_count: number, note_count = 1): DailyWritingStat {
  return { date, word_count, note_count } as DailyWritingStat;
}

describe("buildYearHeatmap", () => {
  const today = new Date(2026, 11, 2); // 2026-12-02 周三

  it("默认固定 52 周，最后一周包含今天", () => {
    const hm = buildYearHeatmap([], today);
    expect(hm.columns).toHaveLength(52);
    // 第一列是 51 周前的周一
    expect(hm.columns[0][0].date).toBe("2025-12-08");
    // 最后一列的周日是本周周日（未来格子只占位）
    expect(hm.columns[51][6].date).toBe("2026-12-06");
    expect(hm.columns[51][6].future).toBe(true);
    // 今天所在格不是未来（周三 = 第 3 列，索引 2）
    expect(hm.columns[51][2].date).toBe("2026-12-02");
    expect(hm.columns[51][2].future).toBe(false);
  });

  it("统计总字数 / 活跃天数 / 最大值，未来日期不计入", () => {
    const hm = buildYearHeatmap(
      [
        stat("2026-12-01", 1000),
        stat("2026-12-02", 500),
        stat("2026-12-05", 9999), // 未来，不应计入
      ],
      today,
    );
    expect(hm.totalWords).toBe(1500);
    expect(hm.activeDays).toBe(2);
    expect(hm.max).toBe(1000);
    expect(hm.columns[51][6].words).toBe(0);
  });
});

describe("buildCalendarYearHeatmap", () => {
  it("按自然年切周，年初/年末补齐格子标记 outside，并生成 12 个月标签", () => {
    const today = new Date(2026, 11, 2); // 2026-12-02 周三
    const hm = buildCalendarYearHeatmap([], 2026, today);
    expect(hm.columns).toHaveLength(53);
    expect(hm.columns[0][0].date).toBe("2025-12-29");
    expect(hm.columns[0][0].outside).toBe(true);
    expect(hm.columns[0][3].date).toBe("2026-01-01");
    expect(hm.columns[0][3].outside).toBe(false);
    expect(hm.columns[52][3].date).toBe("2026-12-31");
    expect(hm.columns[52][3].outside).toBe(false);
    expect(hm.columns[52][6].date).toBe("2027-01-03");
    expect(hm.columns[52][6].outside).toBe(true);
    expect(hm.months.map((m) => m.label)).toEqual([
      "1月", "2月", "3月", "4月", "5月", "6月",
      "7月", "8月", "9月", "10月", "11月", "12月",
    ]);
    expect(hm.months[0].col).toBe(0);
  });

  it("只统计目标年份内、今天之前的写作数据", () => {
    const today = new Date(2026, 11, 2);
    const hm = buildCalendarYearHeatmap(
      [
        stat("2025-12-31", 8888), // 去年，不计入
        stat("2026-01-01", 100),
        stat("2026-12-02", 300),
        stat("2026-12-03", 9999), // 未来，不计入
        stat("2027-01-01", 8888), // 明年，不计入
      ],
      2026,
      today,
    );
    expect(hm.totalWords).toBe(400);
    expect(hm.activeDays).toBe(2);
    expect(hm.max).toBe(300);
    const all = hm.columns.flat();
    expect(all.find((c) => c.date === "2026-12-03")?.future).toBe(true);
  });
});

describe("buildMonthHeatmap", () => {
  it("按自然周切列，月初/月末补齐的格子标记 outside", () => {
    // 2026 年 2 月：1 号周日，28 号周六 → 5 周
    const hm = buildMonthHeatmap([], 2026, 2, new Date(2026, 1, 15));
    expect(hm.columns).toHaveLength(5);
    // 第一列从 1 月 26 日（周一）开始
    expect(hm.columns[0][0].date).toBe("2026-01-26");
    expect(hm.columns[0][0].outside).toBe(true);
    expect(hm.columns[0][6].date).toBe("2026-02-01");
    expect(hm.columns[0][6].outside).toBe(false);
    // 最后一列的周日是 3 月 1 日，属于范围外
    expect(hm.columns[4][6].date).toBe("2026-03-01");
    expect(hm.columns[4][6].outside).toBe(true);
  });

  it("只统计当月字数，今天之后标记 future", () => {
    const hm = buildMonthHeatmap(
      [
        stat("2026-01-31", 8888), // 上个月，不应计入
        stat("2026-02-01", 100),
        stat("2026-02-10", 300),
        stat("2026-02-11", 700), // 未来
        stat("2026-03-01", 8888), // 下个月，不应计入
      ],
      2026,
      2,
      new Date(2026, 1, 10),
    );
    expect(hm.totalWords).toBe(400);
    expect(hm.activeDays).toBe(2);
    expect(hm.max).toBe(300);

    const all = hm.columns.flat();
    expect(all.find((c) => c.date === "2026-02-10")?.future).toBe(false);
    expect(all.find((c) => c.date === "2026-02-11")?.future).toBe(true);
  });

  it("2 月以外的 out-of-month 格子不在 max / activeDays 统计里", () => {
    const hm = buildMonthHeatmap([stat("2026-02-28", 1200)], 2026, 2, new Date(2026, 2, 1));
    expect(hm.max).toBe(1200);
    expect(hm.activeDays).toBe(1);
    expect(hm.totalWords).toBe(1200);
  });
});

describe("heatLevel", () => {
  it("按 sqrt 分四档", () => {
    expect(heatLevel(0, 100)).toBe(0);
    expect(heatLevel(1, 100)).toBe(1);
    expect(heatLevel(16, 100)).toBe(2); // sqrt = 0.4
    expect(heatLevel(49, 100)).toBe(3); // sqrt = 0.7
    expect(heatLevel(100, 100)).toBe(4);
    expect(heatLevel(10, 0)).toBe(0);
  });
});
