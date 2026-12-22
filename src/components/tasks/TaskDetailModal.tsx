import { useEffect, useState } from "react";
import { useNavigate } from "react-router-dom";
import {
  App as AntdApp,
  Button,
  Tag,
  Typography,
  theme as antdTheme,
} from "antd";
import { Star, Edit3, NotebookText, Link as LinkIcon } from "lucide-react";
import { openUrl } from "@tauri-apps/plugin-opener";
import type { Project, Tag as TagItem, Task } from "@/types";
import { projectApi, tagApi, taskApi } from "@/lib/api";
import { taskTimeLines } from "@/lib/taskTimestamps";
import { describeRepeat } from "@/lib/taskRepeat";
import { DraggableModalContent } from "@/components/ui/DraggableModalContent";
import { ModalShell } from "@/components/ui/ModalShell";
import { TaskLinkFileItem } from "./TaskLinkFileItem";

const { Paragraph } = Typography;

const PRIORITY_LABEL: Record<number, string> = { 0: "紧急", 2: "不紧急" };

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
  /** 只渲染内容与底部按钮区（由统一 TaskModal 提供外壳） */
  bare?: boolean;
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
  /** 放弃 / 恢复后触发，由父级负责刷新列表 */
  onChanged?: () => void;
}

/**
 * 任务详情 Modal（只读视图）
 * - 首页今日待办、/tasks 列表点击行均使用此组件
 * - 布局与任务编辑弹窗（CreateTaskModal）保持一致：标题行含开始/结束日期，
 *   随后是描述、紧急度/重要性/标签/项目、重复执行/是否提醒/截止时间、关联
 * - 所有信息只读，不提供输入框；编辑走「编辑」按钮进 CreateTaskModal
 */
export function TaskDetailModal({
  bare,
  task,
  onClose,
  onToggleStatus,
  onEdit,
  onChanged,
}: Props) {
  const { token } = antdTheme.useToken();
  const { message, modal } = AntdApp.useApp();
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
    task?.priority === 0 ? token.colorError : token.colorTextQuaternary;

  const labelStyle = { fontSize: 11, color: token.colorTextSecondary, marginBottom: 4 };
  /** 对齐编辑弹窗中带 h-6 的 label 行（标题、开始/结束日期） */
  const lineLabelStyle = {
    ...labelStyle,
    display: "flex",
    alignItems: "center",
    height: 24,
  };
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
    <ModalShell
      bare={bare}
      open={task !== null}
      onCancel={onClose}
      title="待办详情"
      width={656}
      centered
      // 标题栏可拖拽移动弹窗；与待办编辑窗共享同一位置
      modalRender={(node: React.ReactNode) => (
        <DraggableModalContent
          resetKey={openTaskId}
          positionKey={openTaskId != null ? `task-modal-${openTaskId}` : undefined}
        >
          {node}
        </DraggableModalContent>
      )}
      styles={{
        body: { maxHeight: "calc(100vh - 240px)", overflowY: "auto", paddingRight: 12 },
      }}
      footer={
        <div className="grid grid-cols-[1fr_auto_1fr] items-center gap-2">
          <div />
          {/* 中间：放弃 / 恢复 + 标记完成 */}
          <div className="flex gap-2 justify-center">
            {task?.status === 2 ? (
              <Button
                type="primary"
                onClick={async () => {
                  if (!task) return;
                  try {
                    await taskApi.restoreAbandoned(task.id);
                    message.success("已恢复为未完成");
                    onChanged?.();
                    onClose();
                  } catch (e) {
                    message.error(`恢复失败：${e}`);
                  }
                }}
              >
                恢复为未完成
              </Button>
            ) : (
              <>
                <Button
                  danger
                  onClick={() => {
                    if (!task) return;
                    const t = task;
                    modal.confirm({
                      title: "放弃该任务？",
                      content: `「${t.title}」将标记为已放弃，不再进入待办列表与提醒，可在「已放弃」中恢复。`,
                      okText: "放弃",
                      okButtonProps: { danger: true },
                      cancelText: "取消",
                      onOk: async () => {
                        try {
                          await taskApi.abandon(t.id);
                          message.success("已放弃任务");
                          onChanged?.();
                          onClose();
                        } catch (e) {
                          message.error(`放弃失败：${e}`);
                        }
                      },
                    });
                  }}
                >
                  放弃任务
                </Button>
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
              </>
            )}
          </div>
          {/* 右侧：编辑在关闭前面 */}
          <div className="flex gap-2 justify-end">
            {onEdit && task && (
              <Button
                icon={<Edit3 size={13} />}
                onClick={() => {
                  onEdit(task);
                }}
              >
                编辑
              </Button>
            )}
            <Button onClick={onClose}>关闭</Button>
          </div>
        </div>
      }
    >
      {task && (
        <div className="flex flex-col gap-4 pt-1">
          {/* 标题 + 开始日期 + 结束日期：同一行（对齐编辑弹窗） */}
          <div className="flex items-start gap-3">
            <div className="flex-1 min-w-0">
              <div style={lineLabelStyle}>标题</div>
              <div
                className="flex items-center gap-2"
                style={{ minHeight: 32, flexWrap: "wrap" }}
              >
                <span
                  style={{
                    fontSize: 15,
                    fontWeight: 400,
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
                <Tag
                  color={
                    task.status === 2
                      ? "default"
                      : task.status === 1
                        ? "success"
                        : "processing"
                  }
                  style={{ marginInlineEnd: 0 }}
                >
                  {task.status === 2
                    ? "已放弃"
                    : task.status === 1
                      ? "已完成"
                      : "未完成"}
                </Tag>
                {taskTimeLines(task, true)
                  .filter((line) => line.label !== "创建")
                  .map((line) => (
                    <span
                      key={line.label}
                      style={{ fontSize: 11, color: token.colorTextTertiary }}
                    >
                      {line.label}于 {line.value}
                    </span>
                  ))}
              </div>
            </div>

            <div className="flex items-start gap-1 shrink-0">
              <div className="w-[124px] shrink-0 min-w-0">
                <div style={{ ...lineLabelStyle, justifyContent: "flex-end" }}>开始日期</div>
                <div style={task.start_date ? valueStyle : mutedValueStyle}>
                  {task.start_date ?? "—"}
                </div>
              </div>
              <div className="w-[124px] shrink-0 min-w-0">
                <div style={{ ...lineLabelStyle, justifyContent: "flex-end" }}>结束日期</div>
                <div style={dueDatePart ? valueStyle : mutedValueStyle}>
                  {dueDatePart ?? "—"}
                </div>
              </div>
            </div>
          </div>

          {/* 描述 + 截止时间（时间）：描述在左，截止时间在右 */}
          <div className="flex items-start gap-3">
            <div className="flex-1 min-w-0">
              <div
                className="flex items-center"
                style={{ ...labelStyle, minHeight: 24 }}
              >
                <span>描述（可选）</span>
              </div>
              <Paragraph
                style={{
                  marginTop: 0,
                  marginBottom: 0,
                  minHeight: 54,
                  padding: "4px 11px",
                  border: `1px solid ${token.colorBorder}`,
                  borderRadius: 6,
                  fontSize: 14,
                  lineHeight: 1.5714285714285714,
                  whiteSpace: "pre-wrap",
                  overflowWrap: "anywhere",
                  background: token.colorBgContainer,
                  color: task.description?.trim()
                    ? token.colorText
                    : token.colorTextQuaternary,
                }}
              >
                {task.description?.trim() || "暂无备注"}
              </Paragraph>
            </div>
            <div className="shrink-0 flex flex-col items-end w-[140px]">
              <div style={{ ...labelStyle, textAlign: "right" }}>截止时间</div>
              <div
                style={{
                  ...(dueTimePart ? valueStyle : mutedValueStyle),
                  width: 120,
                  paddingLeft: 11,
                  justifyContent: "flex-start",
                }}
              >
                {dueTimePart ?? "—"}
              </div>
            </div>
          </div>

          {/* 紧急度 + 重要性 + 重复执行 + 是否提醒：同一行（对齐编辑弹窗） */}
          <div className="flex items-start gap-3">
            <div className="shrink-0 w-[144px]">
              <div style={labelStyle}>紧急度</div>
              <div style={valueStyle}>
                <span
                  className="inline-block w-2 h-2 rounded-full"
                  style={{ background: priorityColor }}
                />
                {PRIORITY_LABEL[task.priority] ?? "不紧急"}
              </div>
            </div>
            <div className="shrink-0 w-[144px]">
              <div style={labelStyle}>重要性</div>
              <div style={valueStyle}>
                <span
                  className="inline-block w-2 h-2 rounded-full"
                  style={{
                    background: task.important
                      ? token.colorWarning
                      : token.colorTextQuaternary,
                  }}
                />
                {task.important ? "重要" : "不重要"}
              </div>
            </div>
            <div className="shrink-0 flex flex-col items-end w-[120px]">
              <div style={{ ...labelStyle, textAlign: "right" }}>重复执行</div>
              <div
                style={{
                  ...(repeatText ? valueStyle : mutedValueStyle),
                  justifyContent: "flex-end",
                }}
              >
                {repeatText || "不重复"}
              </div>
            </div>
            <div className="shrink-0 ml-auto w-[120px]">
              <div style={{ ...labelStyle, textAlign: "right" }}>是否提醒</div>
              <div style={{ ...valueStyle, justifyContent: "flex-end" }}>
                {remindLabel(task.remind_before_minutes)}
              </div>
            </div>
          </div>

          {/* 标签 + 项目：同一行（对齐编辑弹窗） */}
          <div className="flex items-start gap-3">
            <div className="flex-1 min-w-0">
              <div style={labelStyle}>标签（可选）</div>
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
              <div style={labelStyle}>项目（可选）</div>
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
              <div
                style={{
                  minHeight: 24,
                  display: "flex",
                  alignItems: "center",
                  fontSize: 13,
                  color: token.colorTextQuaternary,
                }}
              >
                暂无关联
              </div>
            )}
          </div>

        </div>
      )}
    </ModalShell>
  );
}
