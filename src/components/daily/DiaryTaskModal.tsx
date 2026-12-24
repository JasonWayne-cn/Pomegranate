import { useCallback, useEffect, useRef, useState } from "react";
import { App as AntdApp, Button, Checkbox, Input, Modal, Spin, theme as antdTheme } from "antd";
import { dailyApi, noteTaskApi } from "@/lib/api";
import type { NoteTask } from "@/types";

/**
 * 某一天日记的任务弹窗：展示日记正文里的 `- [ ]` / `- [x]`，支持勾选与追加新任务。
 */
export function DiaryTaskModal({
  open,
  date,
  onClose,
}: {
  open: boolean;
  date: string | null;
  onClose: () => void;
}) {
  const { message } = AntdApp.useApp();
  const { token } = antdTheme.useToken();
  const [noteId, setNoteId] = useState<number | null>(null);
  const [tasks, setTasks] = useState<NoteTask[] | null>(null);
  const [pending, setPending] = useState<Set<string>>(new Set());
  const [input, setInput] = useState("");
  const [asTask, setAsTask] = useState(true);
  const [adding, setAdding] = useState(false);
  const seqRef = useRef(0);

  const load = useCallback(async () => {
    if (!date) return;
    const seq = ++seqRef.current;
    setTasks(null);
    try {
      const note = await dailyApi.get(date);
      if (seq !== seqRef.current) return;
      if (!note) {
        setNoteId(null);
        setTasks([]);
        return;
      }
      setNoteId(note.id);
      const all = await noteTaskApi.list(true);
      if (seq !== seqRef.current) return;
      setTasks(all.filter((t) => t.note_id === note.id));
    } catch (e) {
      if (seq !== seqRef.current) return;
      setTasks([]);
      message.error(`读取日记任务失败：${e}`);
    }
  }, [date, message]);

  useEffect(() => {
    if (open) {
      setInput("");
      setAsTask(true);
      void load();
    }
  }, [open, load]);

  async function toggle(t: NoteTask) {
    const key = `${t.note_id}:${t.line}`;
    if (pending.has(key)) return;
    const next = !t.checked;
    setPending((s) => new Set(s).add(key));
    setTasks(
      (xs) =>
        xs?.map((x) =>
          x.note_id === t.note_id && x.line === t.line ? { ...x, checked: next } : x,
        ) ?? xs,
    );
    try {
      const r = await noteTaskApi.toggle(t, next);
      const wb = r.writeback;
      if (wb?.kind === "conflict") {
        message.warning("已在应用里勾选，但外部 md 文件刚被别的软件改过，没有写回。");
      } else if (wb?.kind === "missing") {
        message.warning("已在应用里勾选，但找不到关联的外部 md 文件，没有写回。");
      }
    } catch (e) {
      message.error(String(e));
      setTasks(
        (xs) =>
          xs?.map((x) =>
            x.note_id === t.note_id && x.line === t.line
              ? { ...x, checked: t.checked }
              : x,
          ) ?? xs,
      );
    } finally {
      setPending((s) => {
        const n = new Set(s);
        n.delete(key);
        return n;
      });
    }
  }

  async function handleAdd() {
    const text = input.trim();
    if (!text || !date || adding) return;
    setAdding(true);
    try {
      const note = (await dailyApi.get(date)) ?? (await dailyApi.getOrCreate(date));
      const r = await noteTaskApi.append(note.id, text, asTask);
      const wb = r.writeback;
      if (wb?.kind === "conflict" || wb?.kind === "missing") {
        message.warning("内容已加入日记，但关联的外部 md 文件没有写回。");
      }
      setInput("");
      setNoteId(note.id);
      if (asTask) {
        const all = await noteTaskApi.list(true);
        setTasks(all.filter((t) => t.note_id === note.id));
      }
    } catch (e) {
      message.error(`添加任务失败：${e}`);
    } finally {
      setAdding(false);
    }
  }

  const total = tasks?.length ?? 0;
  const done = tasks?.filter((t) => t.checked).length ?? 0;

  return (
    <Modal
      open={open}
      title={date ? `${date} 日记任务${tasks ? `（${done}/${total}）` : ""}` : "日记任务"}
      footer={null}
      onCancel={onClose}
      width={480}
      destroyOnHidden
    >
      <div style={{ maxHeight: 360, overflowY: "auto", marginBottom: 16 }}>
        {tasks === null ? (
          <div style={{ padding: "12px 0" }}>
            <Spin size="small" />
          </div>
        ) : !noteId ? (
          <div style={{ color: token.colorTextTertiary, padding: "8px 0" }}>
            当天还没有日记
          </div>
        ) : tasks.length === 0 ? (
          <div style={{ color: token.colorTextTertiary, padding: "8px 0" }}>
            日记中暂无任务
          </div>
        ) : (
          <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
            {tasks.map((t) => {
              const key = `${t.note_id}:${t.line}`;
              return (
                <div
                  key={key}
                  style={{
                    display: "flex",
                    gap: 8,
                    alignItems: "flex-start",
                    paddingLeft: Math.min(t.depth, 6) * 14,
                  }}
                >
                  <Checkbox
                    checked={t.checked}
                    disabled={pending.has(key)}
                    onChange={() => void toggle(t)}
                    style={{ marginTop: 2 }}
                  />
                  <span
                    style={{
                      fontSize: 13,
                      lineHeight: 1.6,
                      wordBreak: "break-word",
                      color: t.checked ? token.colorTextTertiary : token.colorText,
                      textDecoration: t.checked ? "line-through" : undefined,
                    }}
                  >
                    {t.text}
                  </span>
                </div>
              );
            })}
          </div>
        )}
      </div>

      <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
        <Input
          placeholder={asTask ? "添加任务" : "随手添加到日记"}
          value={input}
          onChange={(e) => setInput(e.target.value)}
          onPressEnter={() => void handleAdd()}
          maxLength={200}
        />
        <Checkbox
          checked={asTask}
          onChange={(e) => setAsTask(e.target.checked)}
          style={{ whiteSpace: "nowrap" }}
        >
          作为任务
        </Checkbox>
        <Button
          type="primary"
          loading={adding}
          disabled={!input.trim()}
          onClick={() => void handleAdd()}
        >
          确认
        </Button>
      </div>
    </Modal>
  );
}
