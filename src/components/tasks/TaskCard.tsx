import { Tooltip, theme as antdTheme } from "antd";
import {
  NotebookText,
  Folder as FolderIcon,
  Link as LinkIcon,
  Pin,
  Star,
  Repeat,
  ListChecks,
  Tag as TagIcon,
} from "lucide-react";
import type { Tag, Task } from "@/types";

interface Props {
  task: Task;
  /** 任务标签（卡片展示用） */
  tags?: Tag[];
  onToggle: (t: Task) => void;
  onClick: (t: Task) => void;
  onDragStart?: (t: Task) => void;
  onDragEnd?: (t: Task) => void;
  compact?: boolean;
  /** 是否置顶（看板用）；传了 onTogglePin 才显示置顶按钮 */
  pinned?: boolean;
  onTogglePin?: (t: Task) => void;
}

function ymdLocal(d: Date): string {
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

/** 与列表行口径一致的到期时间描述 */
function describeDue(due: string | null): { text: string; overdue: boolean } {
  if (!due) return { text: "", overdue: false };
  const today = ymdLocal(new Date());
  const dueDay = due.slice(0, 10);
  const timeSuffix = due.length > 10 ? ` ${due.slice(11, 16)}` : "";
  if (dueDay === today) return { text: `今天${timeSuffix}`, overdue: false };
  if (dueDay < today) {
    const diff = Math.floor(
      (new Date(today).getTime() - new Date(dueDay).getTime()) / 86400000,
    );
    return { text: `逾期 ${diff} 天${timeSuffix}`, overdue: true };
  }
  const diff = Math.floor(
    (new Date(dueDay).getTime() - new Date(today).getTime()) / 86400000,
  );
  if (diff === 1) return { text: `明天${timeSuffix}`, overdue: false };
  return { text: `${dueDay}（${diff} 天后）${timeSuffix}`, overdue: false };
}

/** 看板 / 四象限 共用的任务卡片 */
export function TaskCard({
  task,
  tags,
  onToggle,
  onClick,
  onDragStart,
  onDragEnd,
  compact,
  pinned,
  onTogglePin,
}: Props) {
  const { token } = antdTheme.useToken();
  const done = task.status === 1;
  const due = describeDue(task.due_date);

  return (
    <div
      draggable
      onDragStart={(e) => {
        e.dataTransfer.effectAllowed = "move";
        e.dataTransfer.setData("text/plain", String(task.id));
        onDragStart?.(task);
      }}
      onDragEnd={() => onDragEnd?.(task)}
      onClick={() => onClick(task)}
      className="group relative rounded-md border p-2 cursor-pointer transition"
      style={{
        background: token.colorBgContainer,
        borderColor: token.colorBorderSecondary,
        opacity: done ? 0.5 : 1,
      }}
      onMouseEnter={(e) => {
        e.currentTarget.style.boxShadow = token.boxShadowTertiary;
      }}
      onMouseLeave={(e) => {
        e.currentTarget.style.boxShadow = "none";
      }}
    >
      <div className="flex items-start gap-1.5">
        <Tooltip title={done ? "标记为未完成" : "标记为已完成"}>
          <button
            onClick={(e) => {
              e.stopPropagation();
              onToggle(task);
            }}
            className="rounded-full shrink-0 cursor-pointer transition"
            style={{
              width: 14,
              height: 14,
              marginTop: 2,
              border: done
                ? `1.5px solid ${token.colorSuccess}`
                : `1.5px solid ${token.colorBorder}`,
              background: done ? token.colorSuccess : "transparent",
            }}
          />
        </Tooltip>
        <div className="flex-1 min-w-0">
          <div
            className="flex items-center gap-1.5 flex-wrap"
            style={{
              textDecoration: done ? "line-through" : "none",
              color: done ? token.colorTextTertiary : token.colorText,
            }}
          >
            <span
              className="text-[12px] leading-snug"
              style={{
                // 给右上角置顶按钮留位置，避免长标题被遮住
                paddingRight: onTogglePin ? 16 : 0,
              }}
            >
              {task.title}
            </span>
            {due.text && !compact && (
              <span
                className="text-[10px] px-1.5 py-0.5 rounded"
                style={{
                  background: due.overdue
                    ? token.colorErrorBg
                    : token.colorFillSecondary,
                  color: due.overdue
                    ? token.colorError
                    : token.colorTextSecondary,
                  textDecoration: "none",
                }}
              >
                {due.text}
              </span>
            )}
            {task.important && (
              <span
                className="shrink-0 inline-flex items-center"
                style={{ color: token.colorWarning }}
                title="重要"
              >
                <Star size={11} fill="currentColor" />
              </span>
            )}
            {task.repeat_kind !== "none" && (
              <span
                className="shrink-0 inline-flex items-center"
                style={{ color: token.colorInfoText ?? token.colorPrimary }}
                title="循环任务"
              >
                <Repeat size={11} />
              </span>
            )}
            {task.subtask_total > 0 && (
              <span
                className="shrink-0 inline-flex items-center gap-0.5 text-[10px]"
                style={{
                  color:
                    task.subtask_done === task.subtask_total
                      ? token.colorSuccess
                      : token.colorTextSecondary,
                }}
                title={`子任务进度：${task.subtask_done}/${task.subtask_total}`}
              >
                <ListChecks size={11} />
                {task.subtask_done}/{task.subtask_total}
              </span>
            )}
            {tags?.map((tag) => (
              <span
                key={tag.id}
                className="inline-flex items-center gap-0.5 text-[10px]"
                title={`标签：${tag.name}`}
              >
                <TagIcon
                  size={10}
                  style={{
                    color: tag.color ?? "var(--kb-text-tertiary)",
                    flexShrink: 0,
                  }}
                />
                <span
                  className="truncate max-w-[70px]"
                  style={{ color: token.colorTextTertiary }}
                >
                  {tag.name}
                </span>
              </span>
            ))}
          </div>
          {onTogglePin && (
            <Tooltip title={pinned ? "取消置顶" : "置顶到列首"}>
              <button
                onClick={(e) => {
                  e.stopPropagation();
                  onTogglePin(task);
                }}
                className={`absolute top-1 right-1 rounded p-0.5 cursor-pointer transition ${
                  pinned ? "opacity-100" : "opacity-0 group-hover:opacity-100"
                }`}
                style={{
                  color: pinned ? token.colorPrimary : token.colorTextTertiary,
                  background: token.colorBgContainer,
                }}
              >
                <Pin size={12} style={{ fill: pinned ? token.colorPrimary : "none" }} />
              </button>
            </Tooltip>
          )}
          {task.links.length > 0 && !compact && (
            <div className="flex flex-wrap items-center gap-1 mt-1">
              {task.links.slice(0, 2).map((l) => {
                const Icon = l.kind === "note" ? NotebookText : l.kind === "path" ? FolderIcon : LinkIcon;
                return (
                  <span
                    key={l.id}
                    className="flex items-center gap-0.5 px-1 py-0.5 rounded text-[10px]"
                    style={{
                      background: token.colorFillTertiary,
                      color: token.colorTextSecondary,
                    }}
                  >
                    <Icon size={9} />
                    <span className="truncate max-w-[120px]">{l.label || l.target}</span>
                  </span>
                );
              })}
              {task.links.length > 2 && (
                <span className="text-[10px]" style={{ color: token.colorTextTertiary }}>
                  +{task.links.length - 2}
                </span>
              )}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
