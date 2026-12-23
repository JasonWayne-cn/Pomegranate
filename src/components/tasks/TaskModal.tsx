import { useEffect, useState } from "react";
import { Modal, Tag, theme as antdTheme } from "antd";
import type { Task } from "@/types";
import { taskApi } from "@/lib/api";
import { formatTaskTime } from "@/lib/taskTimestamps";
import { DraggableModalContent } from "@/components/ui/DraggableModalContent";
import { CreateTaskModal } from "./CreateTaskModal";
import { TaskDetailModal } from "./TaskDetailModal";

interface Props {
  /** 当前打开的任务；null = 弹窗关闭 */
  task: Task | null;
  onClose: () => void;
  /** 点击「标记完成 / 重新开启」时触发，由父级负责切状态 + reload */
  onToggleStatus: (taskId: number) => void;
  /** 任务被编辑 / 放弃 / 恢复后触发，由父级刷新列表与统计 */
  onChanged?: () => void;
}

/**
 * 待办统一弹窗：同一个 Modal 承载「待办详情（只读）」与「待办编辑」两态。
 * - 默认只读详情，点「编辑」在同窗切为编辑表单，点「返回」切回详情；
 * - 因为始终是同一个弹窗实例，拖拽位置、尺寸与标题栏在切换时天然保持一致。
 */
export function TaskModal({ task, onClose, onToggleStatus, onChanged }: Props) {
  const { token } = antdTheme.useToken();
  const [current, setCurrent] = useState<Task | null>(task);
  const [mode, setMode] = useState<"view" | "edit">("view");

  // 父级传入新任务对象时同步到本地
  useEffect(() => {
    setCurrent(task);
  }, [task]);

  // 切换任务 / 关闭重新打开时回到只读详情态
  useEffect(() => {
    setMode("view");
  }, [task?.id]);

  const createdText = current ? formatTaskTime(current.created_at, true) : null;

  return (
    <Modal
      open={task !== null}
      title={
        mode === "edit" ? (
          "待办编辑"
        ) : (
          <span className="flex items-center gap-2">
            <span>待办详情</span>
            {createdText && (
              <span
                style={{
                  fontSize: 12,
                  fontWeight: 400,
                  color: token.colorTextTertiary,
                }}
              >
                创建于 {createdText}
              </span>
            )}
            {current && (
              <Tag
                color={
                  current.status === 2
                    ? "default"
                    : current.status === 1
                      ? "success"
                      : "processing"
                }
                style={{ marginInlineEnd: 0 }}
              >
                {current.status === 2
                  ? "已放弃"
                  : current.status === 1
                    ? "已完成"
                    : "未完成"}
              </Tag>
            )}
          </span>
        )
      }
      width={656}
      centered
      maskClosable={mode !== "edit"}
      onCancel={() => {
        if (mode === "edit") setMode("view");
        else onClose();
      }}
      footer={null}
      modalRender={(node) => (
        <DraggableModalContent resetKey={task?.id} resizable initialWidth={656}>
          {node}
        </DraggableModalContent>
      )}
      styles={{
        body: {
          // 内容区独立滚动、底部按钮固定为 bottom 行（见 ModalShell bare）
          display: "flex",
          flexDirection: "column",
          maxHeight: "calc(100vh - 240px)",
          overflow: "hidden",
          paddingRight: 12,
        },
      }}
    >
      {current && mode === "edit" ? (
        <CreateTaskModal
          bare
          open
          editing={current}
          onClose={() => setMode("view")}
          onSaved={() => {
            onChanged?.();
            const id = current.id;
            taskApi
              .get(id)
              .then((fresh) => {
                if (fresh) setCurrent(fresh);
              })
              .catch(() => {});
          }}
        />
      ) : current ? (
        <TaskDetailModal
          bare
          task={current}
          onClose={onClose}
          onToggleStatus={(id) => onToggleStatus(id)}
          onEdit={(t) => {
            setCurrent(t);
            setMode("edit");
          }}
          onChanged={onChanged}
        />
      ) : null}
    </Modal>
  );
}
