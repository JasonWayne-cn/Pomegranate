import { useCallback, useEffect, useRef, useState } from "react";
import { App as AntdApp, Button, Checkbox, Input, Modal, Segmented, Spin, theme as antdTheme } from "antd";
import { dailyApi, noteTaskApi } from "@/lib/api";
import type { NoteTask } from "@/types";

/**
 * 某一天日记的任务弹窗：展示日记正文里的 `- [ ]` / `- [x]`，支持勾选与追加新任务。
 */
export function DiaryTaskModal({
  open,
  date,
  anchor,
  onClose,
}: {
  open: boolean;
  date: string | null;
  /** 触发弹窗的日期任务数量元素位置；上半屏弹窗在其下方 5mm，否则在其上方 5mm */
  anchor?: { left: number; top: number; width: number; height: number } | null;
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

  // 5mm ≈ 18.9px（CSS 96dpi）；弹窗尺寸不超过待办桌面窗体
  const winW = window.innerWidth;
  const winH = window.innerHeight;
  const MODAL_WIDTH = Math.min(480, Math.max(260, winW - 16));
  const GAP_5MM_PX = (5 * 96) / 25.4;
  const anchorInUpperHalf =
    anchor ? anchor.top + anchor.height / 2 < winH / 2 : false;
  const anchoredStyle = anchor
    ? {
        position: "fixed" as const,
        left: Math.min(
          Math.max(8, anchor.left + anchor.width / 2 - MODAL_WIDTH / 2),
          Math.max(8, winW - MODAL_WIDTH - 8),
        ),
        margin: 0,
        paddingBottom: 0,
        maxHeight: winH - 8,
        // 上半屏：弹窗上边沿在触发元素下方 5mm；下半屏：用 bottom 定位到其上方 5mm
        //（不用 transform，避免与弹窗进入动画的 transform 冲突导致先显示后跳动）
        ...(anchorInUpperHalf
          ? { top: anchor.top + anchor.height + GAP_5MM_PX, bottom: "auto" as const }
          : {
              top: "auto" as const,
              bottom: winH - anchor.top + GAP_5MM_PX,
            }),
      }
    : undefined;
  // 弹窗标题栏 + 内边距约占 96px；内容区高度同时受窗口与锚点方向可用空间限制
  const aboveContentRoom = anchor ? anchor.top - GAP_5MM_PX - 96 : winH - 104;
  const belowContentRoom = anchor
    ? winH - (anchor.top + anchor.height + GAP_5MM_PX) - 96
    : winH - 104;
  const contentRoom = anchorInUpperHalf ? belowContentRoom : aboveContentRoom;
  const BODY_MAX_H = Math.max(88, Math.min(winH - 104, contentRoom));
  // 输入框最多占内容区约一半高度，剩余留给任务列表
  const textareaMaxRows = Math.max(2, Math.floor((BODY_MAX_H * 0.45) / 22));

  return (
    <Modal
      open={open}
      title={date ? `${date} 日记任务${tasks ? `（${done}/${total}）` : ""}` : "日记任务"}
      footer={null}
      onCancel={onClose}
      width={MODAL_WIDTH}
      style={anchoredStyle}
      transitionName=""
      maskTransitionName=""
      destroyOnHidden
    >
      <div style={{ display: "flex", flexDirection: "column", maxHeight: BODY_MAX_H }}>
      <div style={{ flex: "1 1 auto", minHeight: 0, overflowY: "auto", marginBottom: 12 }}>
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

      <div style={{ display: "flex", gap: 8, alignItems: "flex-end", flexShrink: 0 }}>
        <Segmented
          size="small"
          value={asTask ? "task" : "note"}
          onChange={(v) => setAsTask(v === "task")}
          options={[
            { label: "任务", value: "task" },
            { label: "随笔", value: "note" },
          ]}
          style={{ flexShrink: 0 }}
        />
        <div style={{ flex: 1, minWidth: 0 }}>
          <Input.TextArea
            placeholder={asTask ? "添加任务到日记（200字内）" : "添加内容到日记（200字内）"}
            value={input}
            onChange={(e) => setInput(e.target.value)}
            autoSize={{ minRows: 1, maxRows: textareaMaxRows }}
            onPressEnter={(e) => {
              if (!e.shiftKey) {
                e.preventDefault();
                void handleAdd();
              }
            }}
            maxLength={200}
            style={{ resize: "none" }}
          />
        </div>
        <Button
          type="primary"
          loading={adding}
          disabled={!input.trim()}
          onClick={() => void handleAdd()}
        >
          加入日记
        </Button>
      </div>
      </div>
    </Modal>
  );
}
