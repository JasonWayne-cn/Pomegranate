/**
 * 思维导图独立页面（/mindmap?note=<id>）。
 *
 * 与「文档图谱 (/graph?note=)」「Archify 框图 (/archify?note=)」保持一致的独立视图入口：
 * 顶部统一工具栏（返回文档 / 刷新）+ 主体占满剩余区域。
 * 复用 MindMapView（variant=standalone，支持只读与编辑两种模式）。
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useNavigate, useSearchParams } from "react-router-dom";
import { Button, Empty, Spin, Tooltip, message, theme as antdTheme } from "antd";
import { ArrowLeft, RefreshCw } from "lucide-react";
import { noteApi } from "@/lib/api";
import type { Note } from "@/types";
import { MindMapView } from "@/components/notes/MindMapView";
import { useTabsStore } from "@/store/tabs";

export default function MindMapPage() {
  const { token } = antdTheme.useToken();
  const navigate = useNavigate();
  const [searchParams] = useSearchParams();

  const noteId = useMemo(() => {
    const raw = searchParams.get("note");
    if (!raw) return null;
    const id = Number(raw);
    return Number.isFinite(id) && id > 0 ? id : null;
  }, [searchParams]);

  const [note, setNote] = useState<Note | null>(null);
  const openTab = useTabsStore((s) => s.openTab);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [reloadKey, setReloadKey] = useState(0);

  // 编辑模式下的延迟落盘（600ms debounce）；离开页面前 flush
  const pendingDraftRef = useRef<{
    noteId: number;
    title: string;
    content: string;
    folder_id: number | null;
  } | null>(null);
  const saveTimerRef = useRef<number | null>(null);

  const persistDraft = useCallback(async () => {
    if (saveTimerRef.current != null) {
      window.clearTimeout(saveTimerRef.current);
      saveTimerRef.current = null;
    }
    const draft = pendingDraftRef.current;
    if (!draft) return;
    pendingDraftRef.current = null;
    try {
      await noteApi.update(draft.noteId, {
        title: draft.title,
        content: draft.content,
        folder_id: draft.folder_id,
      });
    } catch (e) {
      message.error(`保存思维导图失败: ${e}`);
    }
  }, []);

  const schedulePersist = useCallback(
    (next: Note) => {
      pendingDraftRef.current = {
        noteId: next.id,
        title: next.title,
        content: next.content,
        folder_id: next.folder_id,
      };
      if (saveTimerRef.current != null) window.clearTimeout(saveTimerRef.current);
      saveTimerRef.current = window.setTimeout(() => {
        void persistDraft();
      }, 600);
    },
    [persistDraft],
  );

  const handleMarkdownChange = useCallback(
    (markdown: string) => {
      setNote((prev) => {
        if (!prev) return prev;
        const next = { ...prev, content: markdown };
        schedulePersist(next);
        return next;
      });
    },
    [schedulePersist],
  );

  const handleTitleChange = useCallback(
    (nextTitle: string) => {
      setNote((prev) => {
        if (!prev) return prev;
        const next = { ...prev, title: nextTitle };
        schedulePersist(next);
        return next;
      });
    },
    [schedulePersist],
  );

  // 页面卸载时把未落盘的编辑刷出去
  useEffect(() => {
    return () => {
      void persistDraft();
    };
  }, [persistDraft]);

  /** 保存未落盘编辑后再跳转 */
  const flushAndGo = useCallback(
    async (target: string) => {
      await persistDraft();
      navigate(target);
    },
    [persistDraft, navigate],
  );

  useEffect(() => {
    if (noteId == null) {
      setNote(null);
      setError(null);
      return;
    }
    let cancelled = false;
    setLoading(true);
    setError(null);
    noteApi
      .get(noteId)
      .then((n) => {
        if (!cancelled) setNote(n);
      })
      .catch((e) => {
        if (!cancelled) {
          setNote(null);
          setError(String(e));
          message.error(`加载文档失败: ${e}`);
        }
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [noteId, reloadKey]);

  // 从文档列表直接进入思维导图时不会经过编辑器（编辑器才会 openTab），
  // 这里为当前文档登记并激活标签，保证顶部 TabBar（文档列表按钮 + 文档名 tab）可见。
  useEffect(() => {
    if (!note) return;
    openTab({
      id: note.id,
      title: note.title,
      sourceFileType: note.source_file_type,
      noteType: note.note_type,
    });
  }, [note, openTab]);

  return (
    <div className="flex flex-col h-full">
      <div
        className="flex items-center justify-between px-4 py-2 shrink-0 kb-surface"
        style={{
          borderBottom: `1px solid ${token.colorBorderSecondary}`,
          background: token.colorBgContainer,
        }}
      >
        <div className="flex items-center gap-3 min-w-0">
          <Button
            size="small"
            icon={<ArrowLeft size={14} />}
            onClick={() => {
              if (noteId != null) void flushAndGo(`/notes/${noteId}`);
              else navigate("/notes");
            }}
          >
            {noteId != null ? "返回文档" : "返回列表"}
          </Button>
          <span
            className="inline-flex items-center gap-1.5 text-sm font-semibold truncate"
            style={{ color: token.colorText }}
          >
            🧠 思维导图
            {note ? ` · ${note.title}` : ""}
          </span>
        </div>
        <div className="flex items-center gap-2 shrink-0">
          <Tooltip title="刷新">
            <Button
              size="small"
              icon={<RefreshCw size={14} />}
              onClick={async () => {
                await persistDraft();
                setReloadKey((k) => k + 1);
              }}
            />
          </Tooltip>
        </div>
      </div>

      <div className="flex-1" style={{ position: "relative", minHeight: 0 }}>
        {noteId == null ? (
          <div className="absolute inset-0 flex items-center justify-center">
            <Empty
              image={Empty.PRESENTED_IMAGE_SIMPLE}
              description="请从文档列表的「思维导图」列选择一篇文档"
            />
          </div>
        ) : loading ? (
          <div className="absolute inset-0 flex items-center justify-center">
            <Spin tip="加载文档..." />
          </div>
        ) : !note ? (
          <div className="absolute inset-0 flex items-center justify-center">
            <Empty
              image={Empty.PRESENTED_IMAGE_SIMPLE}
              description={error ?? "未找到该文档"}
            />
          </div>
        ) : (
          <div style={{ position: "absolute", inset: 0 }}>
            <MindMapView
              key={`${note.id}-${reloadKey}`}
              open
              onClose={() => {
                /* standalone 模式不会触发，保留 props 契约 */
              }}
              markdown={note.content}
              title={note.title}
              variant="standalone"
              // 独立全图默认使用自研编辑器（主节点两侧分布，而非窄侧栏风格的单侧分支）；
              // 纯大纲文档可直接编辑，非纯大纲仍由组件内部回退 markmap 只读视图
              defaultEditing
              preferLayoutMode="both"
              onMarkdownChange={handleMarkdownChange}
              onTitleChange={handleTitleChange}
              editBlockedReason={
                note.is_encrypted ? "加密文档不能编辑导图，先解锁" : undefined
              }
            />
          </div>
        )}
      </div>
    </div>
  );
}
