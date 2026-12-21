import { useCallback, useEffect, useRef, useState } from "react";
import { App as AntdApp, Checkbox, Spin, theme as antdTheme } from "antd";
import { listen } from "@tauri-apps/api/event";
import { dailyApi, noteTaskApi } from "@/lib/api";
import { todayYmd } from "@/lib/utils";
import { useAppStore } from "@/store";
import type { NoteTask } from "@/types";

/**
 * 「日记任务」：分析当天日记正文里的 `- [ ]` / `- [x]`，以任务列表展示。
 *
 * 复用文档任务（笔记任务）的解析与勾选写回逻辑：勾选直接改写当天日记正文。
 * 放在日记左侧「当日待办」下方，类似文档列表的「任务」列。
 */
export function DailyNoteTasksPanel({ date }: { date: string }) {
  const { message } = AntdApp.useApp();
  const { token } = antdTheme.useToken();
  const notesRefreshTick = useAppStore((s) => s.notesRefreshTick);

  /** null = 加载中；数组为空可能是当天无日记或无任务 */
  const [tasks, setTasks] = useState<NoteTask[] | null>(null);
  const [hasNote, setHasNote] = useState(true);
  const [pending, setPending] = useState<Set<string>>(new Set());
  const noteIdRef = useRef<number | null>(null);
  const seqRef = useRef(0);

  const load = useCallback(async () => {
    const seq = ++seqRef.current;
    try {
      const note = await dailyApi.get(date);
      if (seq !== seqRef.current) return;
      if (!note) {
        noteIdRef.current = null;
        setHasNote(false);
        setTasks([]);
        return;
      }
      noteIdRef.current = note.id;
      setHasNote(true);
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
    setTasks(null);
    void load();
  }, [load, notesRefreshTick]);

  // 日记自动保存 / 别处保存后防抖刷新（仅关心当前这篇）
  useEffect(() => {
    let cancelled = false;
    let timer: number | undefined;
    let unlisten: (() => void) | undefined;
    listen<{ id: number }>("note:updated", (ev) => {
      if (cancelled) return;
      if (noteIdRef.current != null && ev.payload?.id !== noteIdRef.current) return;
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        if (!cancelled) void load();
      }, 600);
    })
      .then((fn) => (cancelled ? fn() : (unlisten = fn)))
      .catch(() => {});
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
      unlisten?.();
    };
  }, [load]);

  async function toggle(t: NoteTask) {
    const key = `${t.note_id}:${t.line}`;
    if (pending.has(key)) return;
    const next = !t.checked;
    setPending((s) => new Set(s).add(key));
    setTasks(
      (xs) =>
        xs?.map((x) =>
          x.note_id === t.note_id && x.line === t.line
            ? { ...x, checked: next }
            : x,
        ) ?? xs,
    );
    try {
      const r = await noteTaskApi.toggle(t, next);
      const wb = r.writeback;
      if (wb?.kind === "conflict") {
        message.warning(
          "已在应用里勾选，但外部 md 文件刚被别的软件改过，没有写回。打开日记保存一次即可处理冲突。",
        );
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

  const total = tasks?.length ?? 0;
  const done = tasks?.filter((t) => t.checked).length ?? 0;
  const isToday = date === todayYmd();

  return (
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
          {isToday ? "今日任务" : "当天任务"}
        </span>
        <span style={{ color: token.colorTextTertiary }}>
          {tasks === null ? "…" : `${done}/${total}`}
        </span>
      </div>

      {tasks === null ? (
        <div style={{ padding: "4px 0" }}>
          <Spin size="small" />
        </div>
      ) : !hasNote ? (
        <div style={{ color: token.colorTextTertiary, padding: "4px 0" }}>
          当天还没有日记
        </div>
      ) : tasks.length === 0 ? (
        <div style={{ color: token.colorTextTertiary, padding: "4px 0" }}>
          日记中暂无任务
          <br />
          （正文使用 - [ ] 添加 或选择 任务列表）
        </div>
      ) : (
        <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
          {tasks.map((t) => {
            const key = `${t.note_id}:${t.line}`;
            return (
              <div
                key={key}
                style={{
                  display: "flex",
                  gap: 8,
                  alignItems: "flex-start",
                  paddingLeft: Math.min(t.depth, 6) * 12,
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
                    fontSize: 12,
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
  );
}
