import { useEffect, useState } from "react";
import { useNavigate } from "react-router-dom";
import {
  App as AntdApp,
  Modal,
  Button,
  Tag,
  Typography,
  theme as antdTheme,
} from "antd";
import { Star, Edit3, NotebookText, Link as LinkIcon } from "lucide-react";
import { openUrl } from "@tauri-apps/plugin-opener";
import type { Project, Tag as TagItem, Task } from "@/types";
import { projectApi, tagApi } from "@/lib/api";
import { taskTimeLines } from "@/lib/taskTimestamps";
import { describeRepeat } from "@/lib/taskRepeat";
import { CopyButton } from "@/components/ui/CopyButton";
import { DraggableModalContent } from "@/components/ui/DraggableModalContent";
import { TaskLinkFileItem } from "./TaskLinkFileItem";

const { Text, Paragraph } = Typography;

const PRIORITY_LABEL: Record<number, string> = { 0: "紧急", 1: "一般", 2: "不急" };

const REMIND_LABELS: Record<number, string> = {
  0: "准时提醒",
  15: "提前 15 分钟",
  30: "提前 30 分钟",
  60: "提前 1 小时",
  180: "提前 3 小时",
  1440: "提前 1 天",
  10080: "提前 1 周",
};

function remindLabel(v: number | null): string {
  if (v == null) return "不提醒";
  return REMIND_LABELS[v] ?? `提前 ${v} 分钟`;
}

interface Props {
  /** 当前查看的任务；为 null 时 Modal 关闭 */
  task: Task | null;
  onClose: () => void;
  /** 点击「标记完成 / 重新开启」时触发，由父级负责切状态 + reload */
  onToggleStatus: (taskId: number) => void;
  /**
   * 点击「编辑」按钮触发；父级负责打开 CreateTaskModal 编辑态。
   * 未传时不渲染编辑按钮。
   */
  onEdit?: (task: Task) => void;
}

/**
 * 任务详情 Modal（只读视图）
 * - 首页今日待办、/tasks 列表点击行均使用此组件
 * - 布局与任务编辑弹窗（CreateTaskModal）保持一致：标题行含开始/结束日期，
 *   随后是描述、紧急度/重要性/标签/项目、循环执行/是否提醒/提醒时间、关联
 * - 所有信息只读，不提供输入框；编辑走「编辑」按钮进 CreateTaskModal
 */
export function TaskDetailModal({
  task,
  onClose,
  onToggleStatus,
  onEdit,
}: Props) {
  const { token } = antdTheme.useToken();
  const { message } = AntdApp.useApp();
  const navigate = useNavigate();
  const openTaskId = task?.id ?? null;

  function handleOpenLink(link: Task["links"][number]) {
    if (link.kind === "note") {
      onClose();
      navigate(`/notes/${link.target}`);
    } else if (link.kind === "url") {
      void openUrl(link.target).catch((e) => message.error(`打开链接失败：${e}`));
    }
  }

  const [projects, setProjects] = useState<Project[]>([]);
  const [tags, setTags] = useState<TagItem[]>([]);

  useEffect(() => {
    if (openTaskId == null) return;
    projectApi.list(true).then(setProjects).catch(() => setProjects([]));
    tagApi.list("tag").then(setTags).catch(() => setTags([]));
  }, [openTaskId]);

  const project =
    task?.project_id != null
      ? projects.find((p) => p.id === task.project_id) ?? null
      : null;
  const taskTags = task
    ? (task.tag_ids ?? [])
        .map((id) => tags.find((t) => t.id === id))
        .filter((t): t is TagItem => !!t)
    : [];

  const priorityColor =
    task?.priority === 0
      ? token.colorError
      : task?.priority === 1
        ? token.colorPrimary
        : token.colorTextQuaternary;

  const labelStyle = { fontSize: 11, color: token.colorTextSecondary, marginBottom: 4 };
  const valueStyle = {
    minHeight: 32,
    display: "flex",
    alignItems: "center",
    fontSize: 13,
    color: token.colorText,
    gap: 6,
  };
  const mutedValueStyle = { ...valueStyle, color: token.colorTextQuaternary };

  const dueDatePart = task?.due_date ? task.due_date.slice(0, 10) : null;
  const dueTimePart = task?.due_date
    ? task.due_date.length > 10
      ? task.due_date.slice(11, 16)
      : "全天"
    : null;
  const repeatText = task ? describeRepeat(task) : "";

  return (
    <Modal
      open={task !== null}
      onCancel={onClose}
      title="待办详情"
      width={820}
      // 标题栏可拖拽移动弹窗；切换查看的任务时重置回初始位置
      modalRender={(node) => (
        <DraggableModalContent resetKey={openTaskId}>
          {node}
        </DraggableModalContent>
      )}
      styles={{
        body: { maxHeight: "calc(100vh - 240px)", overflowY: "auto", paddingRight: 12 },
      }}
      footer={
        <div className="flex justify-between items-center gap-2">
          <div>
            {onEdit && task && (
              <Button
                icon={<Edit3 size={13} />}
                onClick={() => {
                  const t = task;
                  onClose();
                  onEdit(t);
                }}
              >
                编辑
              </Button>
            )}
          </div>
          <div className="flex gap-2">
            <Button onClick={onClose}>关闭</Button>
            <Button
              type="primary"
              onClick={() => {
                if (task) {
                  onToggleStatus(task.id);
                }
                onClose();
              }}
            >
              {task?.status === 1 ? "重新开启" : "标记完成"}
            </Button>
          </div>
        </div>
      }
    >
      {task && (
        <div className="flex flex-col gap-4">
          {/* 标题 + 开始日期 + 结束日期：同一行（对齐编辑弹窗） */}
          <div className="flex items-start gap-3">
            <div className="flex-1 min-w-0">
              <div style={labelStyle}>标题</div>
              <div
                className="flex items-center gap-2"
                style={{ minHeight: 32, flexWrap: "wrap" }}
              >
                <span
                  style={{
                    fontSize: 15,
                    fontWeight: 600,
                    color:
                      task.status === 1 ? token.colorTextTertiary : token.colorText,
                    textDecoration: task.status === 1 ? "line-through" : "none",
                    whiteSpace: "pre-wrap",
                    overflowWrap: "anywhere",
                  }}
                >
                  {task.title}
                </span>
                {task.important && (
                  <Star
                    size={14}
                    style={{ color: token.colorWarning }}
                    fill={token.colorWarning}
                  />
                )}
                <Tag color={task.status === 0 ? "processing" : "success"} style={{ marginInlineEnd: 0 }}>
                  {task.status === 0 ? "未完成" : "已完成"}
                </Tag>
              </div>
            </div>

            <div className="w-[150px] shrink-0 min-w-0">
              <div style={labelStyle}>开始日期</div>
              <div style={task.start_date ? valueStyle : mutedValueStyle}>
                {task.start_date ?? "—"}
              </div>
            </div>
            <div className="w-[150px] shrink-0 min-w-0">
              <div style={labelStyle}>结束日期</div>
              <div style={dueDatePart ? valueStyle : mutedValueStyle}>
                {dueDatePart ?? "—"}
              </div>
            </div>
          </div>

          {/* 描述 */}
          <div>
            <div
              className="flex items-center justify-between"
              style={labelStyle}
            >
              <span>描述（可选）</span>
              {task.description?.trim() && (
                <CopyButton text={task.description} title="复制描述" />
              )}
            </div>
            <Paragraph
              style={{
                marginTop: 0,
                marginBottom: 0,
                minHeight: 44,
                padding: "6px 11px",
                border: `1px solid ${token.colorBorder}`,
                borderRadius: 6,
                fontSize: 13,
                whiteSpace: "pre-wrap",
                overflowWrap: "anywhere",
                background: token.colorFillQuaternary,
                color: task.description?.trim()
                  ? token.colorText
                  : token.colorTextQuaternary,
              }}
            >
              {task.description?.trim() || "暂无备注"}
            </Paragraph>
          </div>

          {/* 紧急度 + 重要性 + 标签 + 项目：同一行（对齐编辑弹窗） */}
          <div className="flex items-start gap-3">
            <div className="shrink-0">
              <div style={labelStyle}>紧急度</div>
              <div style={valueStyle}>
                <span
                  className="inline-block w-2 h-2 rounded-full"
                  style={{ background: priorityColor }}
                />
                {PRIORITY_LABEL[task.priority] ?? "一般"}
              </div>
            </div>
            <div className="shrink-0">
              <div style={labelStyle}>重要性</div>
              <div
                style={{
                  ...valueStyle,
                  color: task.important ? token.colorWarning : token.colorTextSecondary,
                }}
              >
                {task.important ? "重要" : "一般"}
              </div>
            </div>
            <div className="flex-1 min-w-0">
              <div style={labelStyle}>标签（可选，可多选）</div>
              <div style={{ ...valueStyle, flexWrap: "wrap" }}>
                {taskTags.length > 0 ? (
                  taskTags.map((t) => (
                    <Tag
                      key={t.id}
                      style={{
                        display: "inline-flex",
                        alignItems: "center",
                        gap: 4,
                        marginInlineEnd: 0,
                      }}
                    >
                      <span
                        style={{
                          display: "inline-block",
                          width: 10,
                          height: 10,
                          borderRadius: 999,
                          background: t.color ?? "var(--kb-text-tertiary)",
                        }}
                      />
                      {t.name}
                    </Tag>
                  ))
                ) : (
                  <span style={{ color: token.colorTextQuaternary, fontSize: 13 }}>
                    未分类
                  </span>
                )}
              </div>
            </div>
            <div className="flex-1 min-w-0">
              <div style={labelStyle}>项目（可选，配合甘特图）</div>
              <div style={project ? valueStyle : mutedValueStyle}>
                {project ? (
                  <>
                    <span
                      style={{
                        display: "inline-block",
                        width: 10,
                        height: 10,
                        borderRadius: 2,
                        background: project.color,
                      }}
                    />
                    {project.name}
                  </>
                ) : (
                  "无项目"
                )}
              </div>
            </div>
          </div>

          {/* 循环执行 + 是否提醒 + 提醒时间：同一行（对齐编辑弹窗） */}
          <div className="flex items-start gap-3">
            <div className="flex-1 min-w-0">
              <div style={labelStyle}>循环执行</div>
              <div style={repeatText ? valueStyle : mutedValueStyle}>
                {repeatText || "不重复"}
              </div>
            </div>
            <div className="shrink-0 w-[150px]">
              <div style={labelStyle}>是否提醒</div>
              <div style={valueStyle}>{remindLabel(task.remind_before_minutes)}</div>
            </div>
            <div className="flex-1 min-w-0">
              <div style={labelStyle}>提醒时间</div>
              <div style={dueTimePart ? valueStyle : mutedValueStyle}>
                {dueTimePart ?? "—"}
              </div>
            </div>
          </div>

          {/* 关联 */}
          <div>
            <div style={labelStyle}>关联</div>
            {task.links.length > 0 ? (
              <div className="flex flex-wrap items-center gap-2">
                {task.links.map((l, idx) =>
                  l.kind === "path" ? (
                    <TaskLinkFileItem
                      key={`${l.kind}-${l.target}-${idx}`}
                      link={l}
                    />
                  ) : (
                    <Tag
                      key={idx}
                      color={l.kind === "note" ? "blue" : "green"}
                      onClick={() => handleOpenLink(l)}
                      title={l.kind === "note" ? "打开文档" : "打开链接"}
                      style={{
                        display: "inline-flex",
                        alignItems: "center",
                        gap: 4,
                        cursor: "pointer",
                      }}
                    >
                      {l.kind === "note" ? (
                        <NotebookText size={10} />
                      ) : (
                        <LinkIcon size={10} />
                      )}
                      <span className="truncate max-w-[240px]">
                        {l.label || l.target}
                      </span>
                    </Tag>
                  ),
                )}
              </div>
            ) : (
              <div style={{ fontSize: 13, color: token.colorTextQuaternary }}>
                暂无关联
              </div>
            )}
          </div>

          {/* 创建 / 完成时间 */}
          {taskTimeLines(task, true).length > 0 && (
            <div
              style={{
                paddingTop: 10,
                borderTop: `1px solid ${token.colorBorderSecondary}`,
                display: "flex",
                gap: 16,
                flexWrap: "wrap",
              }}
            >
              {taskTimeLines(task, true).map((line) => (
                <Text
                  key={line.label}
                  type="secondary"
                  style={{ fontSize: 12 }}
                >
                  {line.label}于 {line.value}
                </Text>
              ))}
            </div>
          )}
        </div>
      )}
    </Modal>
  );
}
