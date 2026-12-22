import { useCallback, useEffect, useState } from "react";
import { useNavigate } from "react-router-dom";
import { Checkbox, Input, Modal, message, theme as antdTheme } from "antd";
import { ChevronRight, Plus, AlarmClock } from "lucide-react";
import { NewTodoButton } from "@/components/NewTodoButton";
import { TaskModal } from "@/components/tasks/TaskModal";
import { taskApi } from "@/lib/api";
import { todayYmd } from "@/lib/utils";
import { useAppStore } from "@/store";
import type { Task } from "@/types";

/**
 * 日记「今日待办」：当天到期 + 当天完成的任务。
 *
 * 复用任务服务（taskApi），失败只影响本面板，不阻断日记编辑。
 * 直接勾选完成任务；输入框可快速添加当天到期的新任务。
 * 组件放在 DailyPanel 左侧下方（与大纲对调位置后移到这里）。
 */
export function DailyTasksPanel({ date }: { date: string }) {
  const navigate = useNavigate();
  const { token } = antdTheme.useToken();
  const [tasks, setTasks] = useState<Task[]>([]);
  const [loading, setLoading] = useState(true);
  const [newTitle, setNewTitle] = useState("");
  const [adding, setAdding] = useState(false);
  /** 查看窗：点击待办标题打开只读详情，可在统一弹窗内切换编辑 */
  const [detailTask, setDetailTask] = useState<Task | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      setTasks(await taskApi.list());
    } catch (e) {
      console.warn("[daily] 加载待办失败:", e);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  // status: 0=未完成 / 1=已完成 / 2=已放弃（放弃的不再计入当日待办）
  // 时间段任务（start_date ~ due_date）只要覆盖 date，也算当日待办
  const dueTasks = tasks.filter((t) => {
    if (t.status !== 0 || !t.due_date) return false;
    const dueDay = t.due_date.slice(0, 10);
    if (dueDay === date) return true;
    const startDay = t.start_date?.slice(0, 10);
    return !!startDay && startDay <= date && date <= dueDay;
  });
  const doneTasks = tasks.filter(
    (t) => t.status === 1 && t.completed_at?.slice(0, 10) === date,
  );

  async function toggle(task: Task) {
    try {
      await taskApi.toggleStatus(task.id);
      useAppStore.getState().bumpTasksListRefresh();
      void load();
    } catch (e) {
      message.error(`更新待办失败: ${e}`);
    }
  }

  /** 勾选标记完成前弹窗确认；取消完成（已完成→未完成）直接生效 */
  function requestToggle(task: Task, nextChecked: boolean) {
    if (!nextChecked) {
      void toggle(task);
      return;
    }
    Modal.confirm({
      title: "标记为完成？",
      content: `确定将「${task.title}」标记为完成吗？`,
      okText: "标记完成",
      cancelText: "取消",
      onOk: () => toggle(task),
    });
  }

  async function addTask() {
    const title = newTitle.trim();
    if (!title) return;
    setAdding(true);
    try {
      await taskApi.create({ title, due_date: date });
      setNewTitle("");
      useAppStore.getState().bumpTasksListRefresh();
      void load();
    } catch (e) {
      message.error(`添加待办失败: ${e}`);
    } finally {
      setAdding(false);
    }
  }

  const isToday = date === todayYmd();
  const total = dueTasks.length + doneTasks.length;

  return (
    <>
    <div
      style={{
        border: `1px solid ${token.colorBorderSecondary}`,
        borderRadius: 8,
        background: token.colorBgContainer,
        padding: 12,
        fontSize: 12,
      }}
    >
      <div
        style={{
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          marginBottom: 8,
        }}
      >
        <span style={{ fontWeight: 600, fontSize: 13 }}>
          {isToday ? "今日待办" : "当日待办"}
        </span>
        <span style={{ display: "flex", alignItems: "center", gap: 8 }}>
          <span style={{ color: token.colorTextTertiary }}>
            {loading ? "…" : `${doneTasks.length}/${total}`}
          </span>
          <button
            type="button"
            className="kb-lnk"
            onClick={() => {
              const next = new URLSearchParams();
              next.set("date", date);
              next.set("taskFilter", "todo");
              navigate(`/daily?${next.toString()}`);
            }}
          >
            全部待办
            <ChevronRight size={12} />
          </button>
        </span>
      </div>

      {/* 添加当天待办：参考首页快速添加输入框样式，放在列表上方 */}
      <div className="kb-hm-add" style={{ margin: "0 0 8px" }}>
        <Input
          variant="borderless"
          size="small"
          prefix={<Plus size={14} />}
          placeholder="添加当天待办，回车保存"
          value={newTitle}
          disabled={adding}
          onChange={(e) => setNewTitle(e.target.value)}
          onPressEnter={(e) => {
            if (!e.nativeEvent.isComposing) void addTask();
          }}
        />
        <NewTodoButton
          variant="inline"
          onSaved={() => void load()}
        />
      </div>

      {loading ? (
        <div style={{ color: token.colorTextTertiary, padding: "4px 0" }}>
          加载中…
        </div>
      ) : total === 0 ? (
        <div style={{ color: token.colorTextTertiary, padding: "4px 0" }}>
          当天没有到期的待办
        </div>
      ) : (
        <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
          {dueTasks.map((t) => (
            <div
              key={t.id}
              style={{ display: "flex", alignItems: "flex-start", gap: 6 }}
            >
              <Checkbox
                checked={false}
                onChange={() => requestToggle(t, true)}
                style={{ marginTop: 2 }}
              />
              <span
                className="cursor-pointer"
                title="点击查看待办详情"
                style={{
                  fontSize: 12,
                  lineHeight: 1.6,
                  wordBreak: "break-word",
                  flex: 1,
                  minWidth: 0,
                }}
                onClick={() => setDetailTask(t)}
              >
                {t.title}
              </span>
              {t.due_date?.slice(0, 10) === date && (
                <span
                  title="今日到期"
                  style={{
                    display: "inline-flex",
                    alignItems: "center",
                    marginTop: 2,
                    color: token.colorWarning,
                    flexShrink: 0,
                  }}
                >
                  <AlarmClock size={12} />
                </span>
              )}
            </div>
          ))}
          {doneTasks.map((t) => (
            <div
              key={t.id}
              style={{ display: "flex", alignItems: "flex-start", gap: 6 }}
            >
              <Checkbox
                checked
                onChange={() => requestToggle(t, false)}
                style={{ marginTop: 2 }}
              />
              <span
                className="cursor-pointer"
                title="点击查看待办详情"
                style={{
                  fontSize: 12,
                  lineHeight: 1.6,
                  wordBreak: "break-word",
                  color: token.colorTextTertiary,
                  textDecoration: "line-through",
                }}
                onClick={() => setDetailTask(t)}
              >
                {t.title}
              </span>
            </div>
          ))}
        </div>
      )}
    </div>
    <TaskModal
      task={detailTask}
      onClose={() => setDetailTask(null)}
      onToggleStatus={(id) => {
        const t = tasks.find((x) => x.id === id);
        if (t) void toggle(t);
      }}
      onChanged={() => {
        useAppStore.getState().bumpTasksListRefresh();
        void load();
      }}
    />
    </>
  );
}
