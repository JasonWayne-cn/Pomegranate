import { useEffect, useState } from "react";
import { useNavigate } from "react-router-dom";
import {
  Button,
  Checkbox,
  DatePicker,
  Input,
  Popconfirm,
  Spin,
  message,
} from "antd";
import { Archive, ArchiveRestore, FolderKanban, Plus, Trash2, Edit3 } from "lucide-react";
import dayjs, { type Dayjs } from "dayjs";
import { projectApi, taskApi } from "@/lib/api";
import { useAppStore } from "@/store";
import { TagColorPicker } from "@/components/TagColorPicker";
import { EmptyState } from "@/components/ui/EmptyState";
import type { Project, Task } from "@/types";

interface Props {
  project: Project;
  onDeleted: () => void;
}

/** 计划起止日期的展示文案 */
function dateRangeText(p: Project): string {
  if (!p.startDate && !p.endDate) return "未设置计划时间";
  return `${p.startDate ?? "?"} ~ ${p.endDate ?? "?"}`;
}

/**
 * 标签页主区的「项目详情」视图（/tags?projectId=N）。
 *
 * 布局对齐标签详情：页头（色块图标 · 名称 · 计划时间与任务计数 ｜ 归档/删除）
 * + 左「项目任务」卡片 + 右「编辑项目」常驻表单。
 */
export function ProjectDetailPanel({ project, onDeleted }: Props) {
  const navigate = useNavigate();
  const tagsRefreshTick = useAppStore((s) => s.tagsRefreshTick);
  const tasksListRefreshTick = useAppStore((s) => s.tasksListRefreshTick);

  const [tasks, setTasks] = useState<Task[]>([]);
  const [tasksLoading, setTasksLoading] = useState(false);

  useEffect(() => {
    let cancelled = false;
    setTasksLoading(true);
    taskApi
      .list({ project_id: project.id })
      .then((list) => {
        if (!cancelled) setTasks(list);
      })
      .catch((e) => {
        if (!cancelled) message.error(`加载项目任务失败：${e}`);
      })
      .finally(() => {
        if (!cancelled) setTasksLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [project.id, tagsRefreshTick, tasksListRefreshTick]);

  async function handleToggle(task: Task) {
    try {
      await taskApi.toggleStatus(task.id);
      setTasks((prev) =>
        prev.map((t) =>
          t.id === task.id
            ? { ...t, status: t.status === 1 ? 0 : 1 }
            : t,
        ),
      );
      // 让项目计数 / 待办页跟着刷新
      useAppStore.getState().bumpTagsRefresh();
      useAppStore.getState().bumpTasksListRefresh();
    } catch (e) {
      message.error(`操作失败：${e}`);
    }
  }

  async function handleArchiveToggle() {
    try {
      await projectApi.update(project.id, { archived: !project.archived });
      message.success(project.archived ? "已恢复" : "已归档");
      useAppStore.getState().bumpTagsRefresh();
      useAppStore.getState().bumpTasksListRefresh();
    } catch (e) {
      message.error(`切换失败：${e}`);
    }
  }

  async function handleDelete() {
    try {
      await projectApi.delete(project.id);
      message.success("已删除");
      useAppStore.getState().bumpTagsRefresh();
      useAppStore.getState().bumpTasksListRefresh();
      onDeleted();
    } catch (e) {
      message.error(`删除失败：${e}`);
    }
  }

  const tint = project.color || "var(--kb-primary)";

  return (
    <div className="kb-tags-page">
      {/* 页头 */}
      <div className="kb-tag-head">
        <span
          className="kb-tag-ico"
          style={{
            color: tint,
            background: `color-mix(in srgb, ${tint} 14%, transparent)`,
          }}
        >
          <FolderKanban size={20} />
        </span>
        <div className="min-w-0">
          <h1>{project.name}</h1>
          <div className="kb-tag-sub">
            {dateRangeText(project)} · 进行中 {project.activeTaskCount} / 已完成{" "}
            {project.doneTaskCount}
            {project.archived ? " · 已归档" : ""}
          </div>
        </div>
        <span className="flex-1" />
        <Button
          className="kb-bar-btn-p"
          icon={
            project.archived ? <ArchiveRestore size={14} /> : <Archive size={14} />
          }
          onClick={() => void handleArchiveToggle()}
        >
          {project.archived ? "恢复" : "归档"}
        </Button>
        <Popconfirm
          title="确认删除此项目？"
          description="项目下的任务会落到「无项目」，不会被删除"
          onConfirm={() => void handleDelete()}
        >
          <Button
            className="kb-danger-soft kb-bar-btn-p"
            icon={<Trash2 size={14} />}
          >
            删除
          </Button>
        </Popconfirm>
      </div>

      <div className="kb-tags-main">
        {/* 项目任务 */}
        <section className="kb-cards-panel kb-tag-notes">
          <div className="kb-cl-head">
            <span className="kb-card-stat-ico">
              <FolderKanban size={14} />
            </span>
            <b>项目任务</b>
            <span className="kb-cl-count">{tasks.length}</span>
            <span className="flex-1" />
            <Button
              size="small"
              type="text"
              icon={<Plus size={13} />}
              autoInsertSpace={false}
              onClick={() =>
                navigate(`/tasks?new=1&projectId=${project.id}`)
              }
            >
              新建待办
            </Button>
          </div>
          {tasksLoading ? (
            <div className="flex justify-center py-8">
              <Spin />
            </div>
          ) : tasks.length > 0 ? (
            <div>
              {tasks.map((t) => (
                <div
                  key={t.id}
                  className="kb-sr-row"
                  onClick={() => navigate(`/tasks?taskId=${t.id}`)}
                >
                  <Checkbox
                    checked={t.status === 1}
                    onClick={(e) => e.stopPropagation()}
                    onChange={() => void handleToggle(t)}
                  />
                  <div className="kb-sr-main">
                    <div
                      className="kb-sr-title"
                      style={{
                        textDecoration: t.status === 1 ? "line-through" : undefined,
                        opacity: t.status === 1 ? 0.6 : 1,
                      }}
                    >
                      {t.title}
                    </div>
                    {t.due_date && (
                      <div className="kb-sr-snippet is-one">
                        截止 {t.due_date.slice(0, 10)}
                      </div>
                    )}
                  </div>
                </div>
              ))}
              <div className="flex justify-center pt-3">
                <Button
                  type="link"
                  size="small"
                  autoInsertSpace={false}
                  onClick={() => navigate(`/tasks?project=${project.id}`)}
                >
                  在待办中查看全部 →
                </Button>
              </div>
            </div>
          ) : (
            <EmptyState description="该项目下暂无任务" />
          )}
        </section>

        {/* 编辑项目 */}
        <ProjectEditPanel key={project.id} project={project} />
      </div>
    </div>
  );
}

function ProjectEditPanel({ project }: { project: Project }) {
  const [name, setName] = useState(project.name);
  const [description, setDescription] = useState(project.description ?? "");
  const [color, setColor] = useState<string | null>(
    project.color || "var(--kb-primary)",
  );
  const [range, setRange] = useState<[Dayjs | null, Dayjs | null] | null>(
    project.startDate || project.endDate
      ? [
          project.startDate ? dayjs(project.startDate) : null,
          project.endDate ? dayjs(project.endDate) : null,
        ]
      : null,
  );
  const [saving, setSaving] = useState(false);

  const startDate = range?.[0]?.format("YYYY-MM-DD") ?? null;
  const endDate = range?.[1]?.format("YYYY-MM-DD") ?? null;

  const dirty =
    name.trim() !== project.name ||
    description.trim() !== (project.description ?? "") ||
    (color || null) !== (project.color || null) ||
    (startDate ?? null) !== (project.startDate ?? null) ||
    (endDate ?? null) !== (project.endDate ?? null);

  async function save() {
    const n = name.trim();
    if (!n) {
      message.warning("请输入项目名称");
      return;
    }
    setSaving(true);
    try {
      await projectApi.update(project.id, {
        name: n,
        description: description.trim(),
        clearDescription: !description.trim(),
        color: color ?? "var(--kb-primary)",
        startDate: startDate ?? undefined,
        clearStartDate: !startDate,
        endDate: endDate ?? undefined,
        clearEndDate: !endDate,
      });
      message.success("已更新");
      useAppStore.getState().bumpTagsRefresh();
      useAppStore.getState().bumpTasksListRefresh();
    } catch (e) {
      message.error(String(e));
    } finally {
      setSaving(false);
    }
  }

  return (
    <section className="kb-cards-panel kb-qc kb-tag-edit">
      <div className="kb-qc-head">
        <span className="kb-qc-ico">
          <Edit3 size={14} />
        </span>
        编辑项目
      </div>
      <div className="kb-rv-lb">项目名称</div>
      <Input
        value={name}
        maxLength={64}
        onChange={(e) => setName(e.target.value)}
        onPressEnter={() => dirty && void save()}
      />
      <div className="kb-rv-lb">描述</div>
      <Input.TextArea
        value={description}
        rows={2}
        maxLength={200}
        placeholder="可选：项目目标 / 背景说明"
        onChange={(e) => setDescription(e.target.value)}
      />
      <div className="kb-rv-lb">颜色</div>
      <TagColorPicker value={color} onChange={setColor} />
      <div className="kb-rv-lb">计划时间</div>
      <DatePicker.RangePicker
        style={{ width: "100%" }}
        value={range}
        allowEmpty={[true, true]}
        placeholder={["开始日期", "结束日期"]}
        onChange={(v) =>
          setRange(v ? [v[0] ?? null, v[1] ?? null] : null)
        }
      />
      <Button
        type="primary"
        block
        autoInsertSpace={false}
        loading={saving}
        disabled={!dirty}
        onClick={() => void save()}
        style={{ marginTop: 6 }}
      >
        保存
      </Button>
    </section>
  );
}
