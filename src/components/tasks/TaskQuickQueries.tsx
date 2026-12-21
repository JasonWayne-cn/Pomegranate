import { useEffect, useMemo, useState } from "react";
import { useNavigate, useSearchParams } from "react-router-dom";
import { Select, theme as antdTheme } from "antd";
import { tagApi, taskApi } from "@/lib/api";
import { useAppStore } from "@/store";
import { subtreeCounts } from "@/lib/categoryTree";
import type { Tag, Task, TaskStats } from "@/types";

type FilterKey =
  | "todo"
  | "overdue"
  | "today"
  | "week"
  | "no-date"
  | "urgent"
  | "normal"
  | "low"
  | "recurring"
  | "linked"
  | "done"
  | "abandoned";

interface Counts {
  todo: number;
  overdue: number;
  today: number;
  week: number;
  noDate: number;
  urgent: number;
  normal: number;
  low: number;
  recurring: number;
  linked: number;
  done: number;
}

function ymd(d: Date): string {
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

function deriveCounts(todoTasks: Task[], totalDone: number): Counts {
  const today = ymd(new Date());
  const weekEnd = ymd(new Date(Date.now() + 7 * 86400000));
  let overdue = 0;
  let dueToday = 0;
  let week = 0;
  let noDate = 0;
  let urgent = 0;
  let normal = 0;
  let low = 0;
  let recurring = 0;
  let linked = 0;
  for (const t of todoTasks) {
    if (t.priority === 0) urgent++;
    else if (t.priority === 1) normal++;
    else if (t.priority === 2) low++;
    if (t.repeat_kind && t.repeat_kind !== "none") recurring++;
    if (t.links && t.links.length > 0) linked++;
    const day = t.due_date ? t.due_date.slice(0, 10) : null;
    if (!day) noDate++;
    else if (day < today) overdue++;
    else if (day === today) dueToday++;
    else if (day <= weekEnd) week++;
  }
  return {
    todo: todoTasks.length,
    overdue,
    today: dueToday,
    week,
    noDate,
    urgent,
    normal,
    low,
    recurring,
    linked,
    done: totalDone,
  };
}

/** 带数量的选项文案 */
function withCount(label: string, count?: number): string {
  return typeof count === "number" && count > 0 ? `${label} (${count})` : label;
}

/**
 * 待办查询快捷入口（下拉选择版）。
 *
 * 五个查询维度——日期 / 优先级 / 属性 / 标签 / 归档状态——各用一个下拉框，
 * 放在日记页右侧栏。选中后直接跳转到 /tasks 对应筛选视图。
 */
export function TaskQuickQueries() {
  const navigate = useNavigate();
  const [searchParams] = useSearchParams();
  const { token } = antdTheme.useToken();
  const taskStatsTick = useAppStore((s) => s.taskStatsTick);

  const [todoTasks, setTodoTasks] = useState<Task[]>([]);
  const [stats, setStats] = useState<TaskStats | null>(null);
  const [tags, setTags] = useState<Tag[]>([]);

  useEffect(() => {
    let cancelled = false;
    Promise.all([
      taskApi.list({ status: 0 }).catch(() => [] as Task[]),
      taskApi.stats().catch(() => null),
      tagApi.list("tag").catch(() => [] as Tag[]),
    ]).then(([list, s, tagList]) => {
      if (cancelled) return;
      setTodoTasks(list);
      setStats(s);
      setTags(tagList.filter((t) => t.kind !== "project"));
    });
    return () => {
      cancelled = true;
    };
  }, [taskStatsTick]);

  const counts = useMemo(
    () => deriveCounts(todoTasks, stats?.totalDone ?? 0),
    [todoTasks, stats],
  );

  /** 标签子树计数 + 未分类（与待办面板口径一致） */
  const { tagCounts, noneCount } = useMemo(() => {
    const map = new Map<number, number>();
    let none = 0;
    for (const t of todoTasks) {
      if (!t.tag_ids || t.tag_ids.length === 0) {
        none++;
        continue;
      }
      for (const id of new Set(t.tag_ids)) {
        map.set(id, (map.get(id) ?? 0) + 1);
      }
    }
    return { tagCounts: subtreeCounts(tags, map), noneCount: none };
  }, [todoTasks, tags]);

  function goFilter(f: FilterKey) {
    const next = new URLSearchParams();
    const date = searchParams.get("date");
    if (date) next.set("date", date);
    next.set("taskFilter", f);
    navigate(`/daily?${next.toString()}`);
  }

  function goCategory(value: string) {
    const next = new URLSearchParams();
    const date = searchParams.get("date");
    if (date) next.set("date", date);
    next.set("taskCategory", value);
    navigate(`/daily?${next.toString()}`);
  }

  const rowStyle: React.CSSProperties = {
    display: "flex",
    alignItems: "center",
    gap: 8,
    marginTop: 6,
  };
  const labelStyle: React.CSSProperties = {
    fontSize: 11.5,
    color: token.colorTextSecondary,
    width: 54,
    flexShrink: 0,
  };

  const dateOptions = [
    { value: "todo", label: withCount("全部任务", counts.todo) },
    { value: "overdue", label: withCount("逾期", counts.overdue) },
    { value: "today", label: withCount("今天", counts.today) },
    { value: "week", label: withCount("本周", counts.week) },
    { value: "no-date", label: withCount("无日期", counts.noDate) },
  ];
  const priorityOptions = [
    { value: "urgent", label: withCount("紧急", counts.urgent) },
    { value: "normal", label: withCount("普通", counts.normal) },
    { value: "low", label: withCount("低", counts.low) },
  ];
  const attrOptions = [
    { value: "recurring", label: withCount("循环任务", counts.recurring) },
    { value: "linked", label: withCount("有关联", counts.linked) },
  ];
  const tagOptions = [
    ...tags.map((t) => ({
      value: `cat:${t.id}`,
      label: (
        <span className="inline-flex items-center gap-1.5">
          <span
            style={{
              display: "inline-block",
              width: 8,
              height: 8,
              borderRadius: 999,
              background: t.color ?? "var(--kb-text-tertiary)",
              flexShrink: 0,
            }}
          />
          {withCount(t.name, tagCounts.get(t.id) ?? 0)}
        </span>
      ),
    })),
    {
      value: "cat:none",
      label: (
        <span className="inline-flex items-center gap-1.5">
          <span
            style={{
              display: "inline-block",
              width: 8,
              height: 8,
              borderRadius: 999,
              background: token.colorTextQuaternary,
              flexShrink: 0,
            }}
          />
          {withCount("未分类", noneCount)}
        </span>
      ),
    },
  ];
  const archiveOptions = [
    { value: "done", label: withCount("已完成", counts.done) },
    { value: "abandoned", label: "已放弃" },
  ];

  return (
    <div>
      <div style={rowStyle}>
        <span style={labelStyle}>日期</span>
        <Select
          size="small"
          style={{ flex: 1, minWidth: 0 }}
          placeholder="全部任务"
          options={dateOptions}
          onChange={(v) => goFilter(v as FilterKey)}
        />
      </div>
      <div style={rowStyle}>
        <span style={labelStyle}>优先级</span>
        <Select
          size="small"
          style={{ flex: 1, minWidth: 0 }}
          placeholder="选择优先级"
          options={priorityOptions}
          onChange={(v) => goFilter(v as FilterKey)}
        />
      </div>
      <div style={rowStyle}>
        <span style={labelStyle}>属性</span>
        <Select
          size="small"
          style={{ flex: 1, minWidth: 0 }}
          placeholder="选择属性"
          options={attrOptions}
          onChange={(v) => goFilter(v as FilterKey)}
        />
      </div>
      <div style={rowStyle}>
        <span style={labelStyle}>标签</span>
        <Select
          size="small"
          style={{ flex: 1, minWidth: 0 }}
          placeholder="选择标签"
          options={tagOptions}
          onChange={(v) => goCategory(String(v).replace(/^cat:/, ""))}
        />
      </div>
      <div style={rowStyle}>
        <span style={labelStyle}>归档状态</span>
        <Select
          size="small"
          style={{ flex: 1, minWidth: 0 }}
          placeholder="选择状态"
          options={archiveOptions}
          onChange={(v) => goFilter(v as FilterKey)}
        />
      </div>
    </div>
  );
}
