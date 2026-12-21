/**
 * 文档列表「任务」列的弹出层：显示该文档的 Markdown 任务（`- [ ]` / `- [x]`）。
 *
 * - 点击任务数（完成/总）弹出；勾选会同步改写文档正文（关联外部 .md 会写回文件）
 * - 数据不落库：每次打开现扫（与笔记任务 API 同口径）
 */
import { useCallback, useEffect, useRef, useState } from "react";
import {
  App as AntdApp,
  Checkbox,
  Empty,
  Popover,
  Spin,
  theme as antdTheme,
} from "antd";

import { noteTaskApi } from "@/lib/api";
import type { NoteTask } from "@/types";

interface Props {
  noteId: number;
  noteTitle: string;
  /** 勾选变化后通知父级刷新任务统计（完成任务数/总任务数） */
  onChanged?: () => void;
  children: React.ReactNode;
}

export function NoteDocTasksPopover({
  noteId,
  noteTitle,
  onChanged,
  children,
}: Props) {
  const { message } = AntdApp.useApp();
  const { token } = antdTheme.useToken();
  const [open, setOpen] = useState(false);
  /** null = 加载中 */
  const [tasks, setTasks] = useState<NoteTask[] | null>(null);
  const [pending, setPending] = useState<Set<string>>(new Set());
  const seqRef = useRef(0);

  const load = useCallback(async () => {
    const seq = ++seqRef.current;
    try {
      const all = await noteTaskApi.list(true);
      if (seq === seqRef.current) {
        setTasks(all.filter((t) => t.note_id === noteId));
      }
    } catch (e) {
      if (seq === seqRef.current) {
        setTasks([]);
        message.error(`读取文档任务失败：${e}`);
      }
    }
  }, [noteId, message]);

  useEffect(() => {
    if (!open) return;
    setTasks(null);
    void load();
  }, [open, load]);

  async function toggle(t: NoteTask) {
    const key = `${t.note_id}:${t.line}`;
    if (pending.has(key)) return;
    const next = !t.checked;
    setPending((s) => new Set(s).add(key));
    // 先改界面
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
          "已在应用里勾选，但外部 md 文件刚被别的软件改过，没有写回。打开文档保存一次即可处理冲突。",
        );
      } else if (wb?.kind === "missing") {
        message.warning("已在应用里勾选，但找不到关联的外部 md 文件，没有写回。");
      }
      onChanged?.();
    } catch (e) {
      message.error(String(e));
      // 回滚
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

  const content = (
    <div style={{ width: 380 }} onClick={(e) => e.stopPropagation()}>
      <div
        style={{
          display: "flex",
          alignItems: "baseline",
          gap: 8,
          padding: "2px 2px 8px",
          borderBottom: `1px solid ${token.colorBorderSecondary}`,
          marginBottom: 6,
        }}
      >
        <strong
          style={{
            fontSize: 13,
            color: token.colorText,
            flex: 1,
            minWidth: 0,
            overflow: "hidden",
            textOverflow: "ellipsis",
            whiteSpace: "nowrap",
          }}
          title={noteTitle}
        >
          {noteTitle || "未命名"}
        </strong>
        <span
          style={{
            color: token.colorTextTertiary,
            fontSize: 12,
            flexShrink: 0,
            fontVariantNumeric: "tabular-nums",
          }}
        >
          {done}/{total}
        </span>
      </div>
      {tasks === null ? (
        <div style={{ display: "flex", justifyContent: "center", padding: "16px 0" }}>
          <Spin size="small" />
        </div>
      ) : tasks.length === 0 ? (
        <Empty
          image={Empty.PRESENTED_IMAGE_SIMPLE}
          description="这篇文档没有任务"
          style={{ margin: "8px 0" }}
        />
      ) : (
        <div
          style={{
            maxHeight: 300,
            overflow: "auto",
            display: "flex",
            flexDirection: "column",
            gap: 4,
          }}
        >
          {tasks.map((t) => (
            <div
              key={`${t.note_id}:${t.line}`}
              style={{
                display: "flex",
                gap: 8,
                alignItems: "flex-start",
                paddingLeft: Math.min(t.depth, 6) * 16,
              }}
            >
              <Checkbox
                checked={t.checked}
                disabled={pending.has(`${t.note_id}:${t.line}`)}
                onChange={() => void toggle(t)}
                aria-label={`${t.checked ? "取消完成" : "完成"}：${t.text}`}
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
          ))}
        </div>
      )}
    </div>
  );

  return (
    <Popover
      content={content}
      trigger="click"
      open={open}
      onOpenChange={setOpen}
      placement="bottom"
    >
      {children}
    </Popover>
  );
}
