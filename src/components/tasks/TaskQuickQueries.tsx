import { useEffect, useMemo, useState } from "react";
import { useLocation, useNavigate, useSearchParams } from "react-router-dom";
import { Select, theme as antdTheme } from "antd";
import { projectApi, tagApi, taskApi } from "@/lib/api";
import { useAppStore } from "@/store";
import { subtreeCounts } from "@/lib/categoryTree";
import type { Project, Tag, Task, TaskStats } from "@/types";

interface Counts {
  todo: number;
  overdue: number;
  today: number;
  week: number;
  noDate: number;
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
  for (const t of todoTasks) {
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
    done: totalDone,
  };
}

/** 带数量的选项文案 */
function withCount(label: string, count?: number): string {
  return typeof count === "number" && count > 0 ? `${label} (${count})` : label;
}

function splitParam(raw: string | null): string[] {
  return (raw ?? "")
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);
}

/**
 * 待办查询快捷入口（下拉选择版）。
 *
 * 四个查询维度——日期 / 标签 / 项目 / 归档状态——各用一个下拉框；
 * 标签、项目、归档状态支持多选（复选），下拉底部带「清除选择」快捷按钮。
 * 日记页右侧栏竖向排列；待办查询内容区（embedded）横向排成一行置于搜索栏下方。
 */
export function TaskQuickQueries({
  layout = "column",
}: {
  layout?: "column" | "row";
}) {
  const navigate = useNavigate();
  const location = useLocation();
  const [searchParams] = useSearchParams();
  const { token } = antdTheme.useToken();
  const taskStatsTick = useAppStore((s) => s.taskStatsTick);
  const filterParam = searchParams.get("taskFilter");
  const categoryParts = splitParam(searchParams.get("taskCategory"));
  const projectParts = splitParam(searchParams.get("taskProject"));
  const archiveParts = splitParam(searchParams.get("taskArchive"));
  const dateValue = splitParam(filterParam).filter((v) =>
    ["overdue", "today", "week", "no-date"].includes(v),
  );
  const tagValue = categoryParts.map((v) => `cat:${v}`);
  const projectValue = projectParts.map((v) => `project:${v}`);
  const archiveValue = archiveParts;

  const [todoTasks, setTodoTasks] = useState<Task[]>([]);
  const [stats, setStats] = useState<TaskStats | null>(null);
  const [tags, setTags] = useState<Tag[]>([]);
  const [projects, setProjects] = useState<Project[]>([]);

  useEffect(() => {
    let cancelled = false;
    Promise.all([
      taskApi.list({ status: 0 }).catch(() => [] as Task[]),
      taskApi.stats().catch(() => null),
      tagApi.list("tag").catch(() => [] as Tag[]),
      projectApi.list(false).catch(() => [] as Project[]),
    ]).then(([list, s, tagList, projectList]) => {
      if (cancelled) return;
      setTodoTasks(list);
      setStats(s);
      setTags(tagList.filter((t) => t.kind !== "project"));
      setProjects(projectList);
    });
    return () => {
      cancelled = true;
    };
  }, [taskStatsTick]);

  const counts = useMemo(
    () => deriveCounts(todoTasks, stats?.totalDone ?? 0),
    [todoTasks, stats],
  );

  /** 标签子树计数 + 无标签 */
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

  function setMultiParam(key: string, values: string[]) {
    const next = new URLSearchParams(searchParams);
    if (values.length > 0) next.set(key, values.join(","));
    else next.delete(key);
    // 跟随当前路由：日记页是 /daily，桌面整页便签窗口是 /task-page-widget/:id
    const qs = next.toString();
    navigate(qs ? `${location.pathname}?${qs}` : location.pathname);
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
    { value: "overdue", label: withCount("逾期", counts.overdue) },
    { value: "today", label: withCount("今天", counts.today) },
    { value: "week", label: withCount("本周", counts.week) },
    { value: "no-date", label: withCount("无日期", counts.noDate) },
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
          {withCount("无标签", noneCount)}
        </span>
      ),
    },
  ];
  const projectOptions = projects.map((p) => ({
    value: `project:${p.id}`,
    label: (
      <span className="inline-flex items-center gap-1.5">
        <span
          style={{
            display: "inline-block",
            width: 8,
            height: 8,
            borderRadius: 3,
            background: p.color ?? "var(--kb-text-tertiary)",
            flexShrink: 0,
          }}
        />
        {p.name}
      </span>
    ),
  }));
  const archiveOptions = [
    { value: "todo", label: withCount("未完成", counts.todo) },
    { value: "done", label: withCount("已完成", counts.done) },
    { value: "abandoned", label: "已放弃" },
  ];

  /**
   * 日期筛选没有「全部」选项：清空选择时写入 taskFilter=all，
   * 既保持嵌入待办视图不退出，又表示不按日期过滤（显示全部）。
   */
  const setDateFilter = (vals: unknown) => {
    const next = ((vals as string[] | undefined) ?? []).map(String).filter(Boolean);
    setMultiParam("taskFilter", next.length > 0 ? next : ["all"]);
  };

  /** 下拉底部「清除选择」快捷按钮 */
  const withClear = (menu: React.ReactNode, onClear: () => void) => (
    <>
      {menu}
      <div
        style={{
          borderTop: `1px solid ${token.colorBorderSecondary}`,
          padding: 4,
        }}
      >
        <button
          type="button"
          onClick={(e) => {
            e.preventDefault();
            e.stopPropagation();
            onClear();
          }}
          className="w-full rounded px-2 py-1 text-xs cursor-pointer transition"
          style={{
            background: "transparent",
            color: token.colorTextSecondary,
            border: "none",
          }}
          onMouseEnter={(e) => {
            e.currentTarget.style.background = token.colorFillTertiary;
          }}
          onMouseLeave={(e) => {
            e.currentTarget.style.background = "transparent";
          }}
        >
          清除选择
        </button>
      </div>
    </>
  );

  if (layout === "row") {
    const selectStyle: React.CSSProperties = { flex: 1, minWidth: 0 };
    return (
      <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
        <Select
          mode="multiple"
          allowClear
          size="small"
          style={selectStyle}
          placeholder="全部"
          value={dateValue}
          options={dateOptions}
          maxTagCount="responsive"
          onChange={setDateFilter}
          dropdownRender={(menu) =>
            withClear(menu, () => setDateFilter([]))
          }
        />
        <Select
          mode="multiple"
          allowClear
          size="small"
          style={selectStyle}
          placeholder="标签"
          value={tagValue}
          options={tagOptions}
          maxTagCount="responsive"
          onChange={(vals) => setMultiParam("taskCategory", vals.map((v) => String(v).replace(/^cat:/, "")))}
          dropdownRender={(menu) =>
            withClear(menu, () => setMultiParam("taskCategory", []))
          }
        />
        <Select
          mode="multiple"
          allowClear
          size="small"
          style={selectStyle}
          placeholder="项目"
          value={projectValue}
          options={projectOptions}
          maxTagCount="responsive"
          onChange={(vals) => setMultiParam("taskProject", vals.map((v) => String(v).replace(/^project:/, "")))}
          dropdownRender={(menu) =>
            withClear(menu, () => setMultiParam("taskProject", []))
          }
        />
        <Select
          mode="multiple"
          allowClear
          size="small"
          style={selectStyle}
          placeholder="归档状态"
          value={archiveValue}
          options={archiveOptions}
          maxTagCount="responsive"
          onChange={(vals) => setMultiParam("taskArchive", vals.map(String))}
          dropdownRender={(menu) =>
            withClear(menu, () => setMultiParam("taskArchive", []))
          }
        />
      </div>
    );
  }

  return (
    <div>
      <div style={rowStyle}>
        <span style={labelStyle}>日期</span>
        <Select
          mode="multiple"
          allowClear
          size="small"
          style={{ flex: 1, minWidth: 0 }}
          placeholder="全部"
          value={dateValue}
          options={dateOptions}
          maxTagCount="responsive"
          onChange={setDateFilter}
          dropdownRender={(menu) =>
            withClear(menu, () => setDateFilter([]))
          }
        />
      </div>
      <div style={rowStyle}>
        <span style={labelStyle}>标签</span>
        <Select
          mode="multiple"
          allowClear
          size="small"
          style={{ flex: 1, minWidth: 0 }}
          placeholder="选择标签"
          value={tagValue}
          options={tagOptions}
          maxTagCount="responsive"
          onChange={(vals) => setMultiParam("taskCategory", vals.map((v) => String(v).replace(/^cat:/, "")))}
          dropdownRender={(menu) =>
            withClear(menu, () => setMultiParam("taskCategory", []))
          }
        />
      </div>
      <div style={rowStyle}>
        <span style={labelStyle}>项目</span>
        <Select
          mode="multiple"
          allowClear
          size="small"
          style={{ flex: 1, minWidth: 0 }}
          placeholder="选择项目"
          value={projectValue}
          options={projectOptions}
          maxTagCount="responsive"
          onChange={(vals) => setMultiParam("taskProject", vals.map((v) => String(v).replace(/^project:/, "")))}
          dropdownRender={(menu) =>
            withClear(menu, () => setMultiParam("taskProject", []))
          }
        />
      </div>
      <div style={rowStyle}>
        <span style={labelStyle}>归档状态</span>
        <Select
          mode="multiple"
          allowClear
          size="small"
          style={{ flex: 1, minWidth: 0 }}
          placeholder="选择状态"
          value={archiveValue}
          options={archiveOptions}
          maxTagCount="responsive"
          onChange={(vals) => setMultiParam("taskArchive", vals.map(String))}
          dropdownRender={(menu) =>
            withClear(menu, () => setMultiParam("taskArchive", []))
          }
        />
      </div>
    </div>
  );
}
