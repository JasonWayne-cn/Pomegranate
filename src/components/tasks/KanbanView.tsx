import { useState } from "react";
import { theme as antdTheme, App as AntdApp } from "antd";
import { Plus } from "lucide-react";
import type { Project, Tag, Task, TaskPriority } from "@/types";
import { taskApi } from "@/lib/api";
import { useKanbanOrder } from "@/lib/useKanbanOrder";
import { TaskCard } from "./TaskCard";

interface Props {
  tasks: Task[];
  /** 项目映射（卡片展示项目用） */
  projectMap?: Map<number, Project>;
  /** 标签映射（卡片展示标签用） */
  tagMap?: Map<number, Tag>;
  onRefresh: () => void;
  onEdit: (t: Task) => void;
  onNew: (presetPriority?: TaskPriority) => void;
}

/**
 * 看板视图。
 *
 * 按项目分列（每个项目一列 + 「无项目」列）；跨列拖动即修改任务归属项目
 * （拖到「无项目」清空 project_id）。卡片上展示任务标签。
 *
 * 列内排序与置顶（useKanbanOrder，存 app_config 的 `tasks.kanbanOrder`）：
 * - 拖卡片到列内任意位置即可调整上下顺序；跨列拖动会同时改归属并落在松手的位置
 * - 卡片右上角图钉可置顶，置顶条目固定排在列首，可以多条，置顶条目之间也能拖动排序
 * - 从没手动排过的卡片保持原来的 `updated_at DESC` 自然顺序，排在置顶区之下
 */
const ORDER_CONFIG_KEY = "tasks.kanbanOrder";
const NO_PROJECT_KEY = "__none";

interface ColDef {
  key: string;
  title: string;
  bg: string;
  border: string;
  color: string;
  items: Task[];
  /** 不传则不显示列头「+」 */
  onNewClick?: () => void;
  newTitle?: string;
  emptyText: string;
  hoverText: string;
}

/** 拖拽中的落点：列 key + 插入位置（按当前显示顺序） */
interface DropTarget {
  col: string;
  index: number;
}

export function KanbanView({
  tasks,
  projectMap,
  tagMap,
  onRefresh,
  onEdit,
  onNew,
}: Props) {
  const { token } = antdTheme.useToken();
  const { message } = AntdApp.useApp();
  const [draggingId, setDraggingId] = useState<number | null>(null);
  const [hoverCol, setHoverCol] = useState<string | null>(null);
  const [dropTarget, setDropTarget] = useState<DropTarget | null>(null);
  const { isPinned, togglePin, sortItems, moveItem } = useKanbanOrder(ORDER_CONFIG_KEY);

  function clearDrag() {
    setDraggingId(null);
    setHoverCol(null);
    setDropTarget(null);
  }

  async function handleToggle(task: Task) {
    try {
      if (task.status === 0 && task.repeat_kind !== "none") {
        await taskApi.completeOccurrence(task.id);
      } else {
        await taskApi.toggleStatus(task.id);
      }
      onRefresh();
    } catch (e) {
      message.error(`操作失败: ${e}`);
    }
  }

  /** 任务归列用的项目 id：不在当前项目表里的按「无项目」处理 */
  function projectIdOf(t: Task): number | null {
    return t.project_id != null && projectMap?.has(t.project_id)
      ? t.project_id
      : null;
  }

  /** 通用 drop：跨列时改任务归属项目，再把卡片放到落点位置 */
  async function handleDrop(e: React.DragEvent, col: ColDef) {
    e.preventDefault();
    const index = dropTarget?.col === col.key ? dropTarget.index : col.items.length;
    clearDrag();
    const id = Number(e.dataTransfer.getData("text/plain"));
    if (!id) return;
    const task = tasks.find((t) => t.id === id);
    if (!task) return;
    const colIds = col.items.map((t) => t.id);

    try {
      let changed = false;
      const oldProject = projectIdOf(task);
      if (col.key === NO_PROJECT_KEY) {
        if (task.project_id != null) {
          await taskApi.update(id, { clear_project_id: true });
          changed = true;
        }
      } else {
        const destProject = Number(col.key);
        if (oldProject !== destProject) {
          await taskApi.update(id, { project_id: destProject });
          changed = true;
        }
      }
      moveItem(colIds, id, index);
      if (changed) onRefresh();
    } catch (err) {
      message.error(`移动失败: ${err}`);
    }
  }

  const byId = (t: Task) => t.id;
  const projects = projectMap ? [...projectMap.values()] : [];
  const cols: ColDef[] = [
    ...projects.map((p) => ({
      key: String(p.id),
      title: p.name,
      bg: token.colorFillSecondary,
      border: token.colorBorderSecondary,
      color: p.color ?? token.colorTextSecondary,
      items: sortItems(
        tasks.filter((t) => projectIdOf(t) === p.id),
        byId,
      ),
      onNewClick: () => onNew(),
      newTitle: "新建待办",
      emptyText: "拖任务到此，或点 + 新建",
      hoverText: `松开鼠标移入「${p.name}」`,
    })),
    {
      key: NO_PROJECT_KEY,
      title: "无项目",
      bg: token.colorFillSecondary,
      border: token.colorBorderSecondary,
      color: token.colorTextTertiary,
      items: sortItems(
        tasks.filter((t) => projectIdOf(t) === null),
        byId,
      ),
      onNewClick: () => onNew(),
      newTitle: "新建待办",
      emptyText: "拖任务到此，或点 + 新建",
      hoverText: "松开鼠标移入「无项目」",
    },
  ];

  /** 落点指示线 */
  const dropLine = (col: ColDef) => (
    <div className="rounded-full" style={{ height: 2, margin: "-5px 0", background: col.color }} />
  );

  return (
    <div>
      <div className="overflow-x-auto pb-2">
      <div
        className="grid gap-3 items-stretch"
        style={{
          gridTemplateColumns: `repeat(${Math.max(1, Math.ceil(cols.length / 2))}, minmax(240px, 1fr))`,
        }}
      >
        {cols.map((col) => {
          const isHover = hoverCol === col.key;
          const lineAt = draggingId !== null && dropTarget?.col === col.key ? dropTarget.index : -1;
          return (
            <div
              key={col.key}
              className="rounded-lg border flex flex-col kb-surface-tint"
              style={{
                background: col.bg,
                // 自定义背景图下由 .kb-surface-tint 读这个变量，把列的语义色
                // 按全局面板不透明度稀释（而不是抹成中性灰，见 themes.css）
                ["--kb-tint" as string]: col.bg,
                borderColor: isHover ? col.color : col.border,
                borderWidth: isHover ? 1.5 : 1,
                minHeight: 260,
              }}
              onDragOver={(e) => {
                // 卡片自己的 onDragOver 会 stopPropagation；冒泡到这里说明在列的空白处 → 落到列尾
                e.preventDefault();
                e.dataTransfer.dropEffect = "move";
                setHoverCol(col.key);
                if (dropTarget?.col !== col.key || dropTarget.index !== col.items.length) {
                  setDropTarget({ col: col.key, index: col.items.length });
                }
              }}
              onDragLeave={(e) => {
                // 在子元素间移动也会触发 dragleave，只有真正离开列时才清掉
                if (!e.currentTarget.contains(e.relatedTarget as Node | null)) {
                  setHoverCol(null);
                  setDropTarget(null);
                }
              }}
              onDrop={(e) => handleDrop(e, col)}
            >
              <div
                className="flex items-center justify-between px-3 py-2"
                style={{ borderBottom: `1px solid ${col.border}` }}
              >
                <div className="flex items-center gap-1.5 text-xs font-semibold">
                  <span
                    className="inline-block"
                    style={{
                      width: 8,
                      height: 8,
                      borderRadius: col.key === NO_PROJECT_KEY ? 999 : 3,
                      background: col.color,
                    }}
                  />
                  <span className="truncate" style={{ color: col.color }}>{col.title}</span>
                  <span
                    className="text-[10px] px-1.5 py-0.5 rounded"
                    style={{
                      background: token.colorBgContainer,
                      color: token.colorTextSecondary,
                    }}
                  >
                    {col.items.length}
                  </span>
                </div>
                {col.onNewClick && (
                  <button
                    onClick={col.onNewClick}
                    className="cursor-pointer transition hover:opacity-80"
                    style={{ color: col.color }}
                    title={col.newTitle}
                  >
                    <Plus size={14} />
                  </button>
                )}
              </div>
              <div className="p-2 flex flex-col gap-2 overflow-y-auto flex-1">
                {col.items.length === 0 ? (
                  <div
                    className="flex items-center justify-center py-6 text-[11px] rounded border border-dashed"
                    style={{
                      borderColor: token.colorBorderSecondary,
                      color: token.colorTextTertiary,
                    }}
                  >
                    {isHover ? col.hoverText : col.emptyText}
                  </div>
                ) : (
                  <>
                    {col.items.map((t, i) => (
                      <div key={t.id} className="flex flex-col gap-2">
                        {lineAt === i && dropLine(col)}
                        <div
                          style={{
                            opacity: draggingId === t.id ? 0.4 : 1,
                            transition: "opacity .12s",
                          }}
                          onDragOver={(e) => {
                            e.preventDefault();
                            e.stopPropagation();
                            e.dataTransfer.dropEffect = "move";
                            const rect = e.currentTarget.getBoundingClientRect();
                            const index = e.clientY < rect.top + rect.height / 2 ? i : i + 1;
                            setHoverCol(col.key);
                            if (dropTarget?.col !== col.key || dropTarget.index !== index) {
                              setDropTarget({ col: col.key, index });
                            }
                          }}
                        >
                          <TaskCard
                            task={t}
                            tags={
                              t.tag_ids && t.tag_ids.length > 0
                                ? t.tag_ids
                                    .map((id) => tagMap?.get(id))
                                    .filter((x): x is Tag => !!x)
                                : undefined
                            }
                            onToggle={handleToggle}
                            onClick={onEdit}
                            onDragStart={(task) => setDraggingId(task.id)}
                            onDragEnd={clearDrag}
                            pinned={isPinned(t.id)}
                            onTogglePin={(task) => togglePin(task.id)}
                          />
                        </div>
                      </div>
                    ))}
                    {lineAt === col.items.length && dropLine(col)}
                  </>
                )}
              </div>
            </div>
          );
        })}
      </div>
      </div>
    </div>
  );
}
