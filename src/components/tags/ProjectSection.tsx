import { useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import { Button, Input, Modal, message, theme as antdTheme } from "antd";
import {
  Archive,
  ArchiveRestore,
  Edit3,
  FolderKanban,
  Plus,
  SquarePen,
  Trash2,
  CheckSquare,
} from "lucide-react";
import { projectApi } from "@/lib/api";
import { useAppStore } from "@/store";
import type { Project } from "@/types";
import { useContextMenu } from "@/hooks/useContextMenu";
import {
  ContextMenuOverlay,
  type ContextMenuEntry,
} from "@/components/ui/ContextMenuOverlay";

interface Props {
  projects: Project[];
  /** 搜索框筛选词（小写） */
  filterLower: string;
  /** 当前选中的项目 id（来自 URL ?projectId=） */
  selectedProjectId: number | null;
}

/**
 * 左侧标签面板下方的「项目」分区。
 *
 * 项目 = tags 表中 kind='project' 的标签（v109），但 UI 上与普通标签分开展示：
 * 标签树只放普通标签，项目以扁平列表独立管理（不嵌套、不拖拽）。
 *
 * 交互：
 *   · 单击项目 → /tags?projectId=N（主区项目详情）
 *   · 右键 → 编辑详情 / 重命名 / 新建任务 / 归档(恢复) / 删除
 *   · 头部 + → 新建项目（名称）
 *   · 已归档项目折叠在底部
 */
export function ProjectSection({ projects, filterLower, selectedProjectId }: Props) {
  const navigate = useNavigate();
  const { token } = antdTheme.useToken();
  const [showArchived, setShowArchived] = useState(false);
  const [createOpen, setCreateOpen] = useState(false);
  const [newName, setNewName] = useState("");
  const [renaming, setRenaming] = useState<Project | null>(null);
  const [renameName, setRenameName] = useState("");

  const filtered = useMemo(() => {
    if (!filterLower) return projects;
    return projects.filter((p) => p.name.toLowerCase().includes(filterLower));
  }, [projects, filterLower]);
  const active = filtered.filter((p) => !p.archived);
  const archived = filtered.filter((p) => p.archived);

  const ctx = useContextMenu<Project>();

  function refreshAll() {
    useAppStore.getState().bumpTagsRefresh();
    useAppStore.getState().bumpTasksListRefresh();
  }

  async function submitCreate() {
    const name = newName.trim();
    if (!name) {
      message.warning("请输入项目名称");
      return;
    }
    try {
      const id = await projectApi.create({ name });
      message.success("已创建");
      setCreateOpen(false);
      setNewName("");
      useAppStore.getState().bumpTagsRefresh();
      navigate(`/tags?projectId=${id}`);
    } catch (e) {
      message.error(String(e));
    }
  }

  async function submitRename() {
    if (!renaming) return;
    const name = renameName.trim();
    if (!name) {
      message.warning("项目名称不能为空");
      return;
    }
    if (name === renaming.name) {
      setRenaming(null);
      return;
    }
    try {
      await projectApi.update(renaming.id, { name });
      message.success("已重命名");
      setRenaming(null);
      refreshAll();
    } catch (e) {
      message.error(`重命名失败：${e}`);
    }
  }

  async function toggleArchive(p: Project) {
    try {
      await projectApi.update(p.id, { archived: !p.archived });
      message.success(p.archived ? "已恢复" : "已归档");
      refreshAll();
    } catch (e) {
      message.error(`切换失败：${e}`);
    }
  }

  function confirmDelete(p: Project) {
    Modal.confirm({
      title: `删除项目「${p.name}」？`,
      content: "项目下的任务会落到「无项目」，不会被删除。",
      okText: "删除",
      okButtonProps: { danger: true },
      async onOk() {
        try {
          await projectApi.delete(p.id);
          message.success("已删除");
          if (selectedProjectId === p.id) navigate("/tags");
          refreshAll();
        } catch (e) {
          message.error(`删除失败：${e}`);
        }
      },
    });
  }

  const menuItems: ContextMenuEntry[] = useMemo(() => {
    const p = ctx.state.payload;
    if (!p) return [];
    return [
      {
        key: "open",
        label: "编辑详情",
        icon: <SquarePen size={13} />,
        onClick: () => {
          ctx.close();
          navigate(`/tags?projectId=${p.id}`);
        },
      },
      {
        key: "rename",
        label: "重命名",
        icon: <Edit3 size={13} />,
        onClick: () => {
          ctx.close();
          setRenaming(p);
          setRenameName(p.name);
        },
      },
      {
        key: "new-task",
        label: "新建待办",
        icon: <CheckSquare size={13} />,
        onClick: () => {
          ctx.close();
          navigate(`/tasks?new=1&projectId=${p.id}`);
        },
      },
      { type: "divider" },
      {
        key: "archive",
        label: p.archived ? "恢复项目" : "归档项目",
        icon: p.archived ? <ArchiveRestore size={13} /> : <Archive size={13} />,
        onClick: () => {
          ctx.close();
          void toggleArchive(p);
        },
      },
      { type: "divider" },
      {
        key: "delete",
        label: "删除项目",
        icon: <Trash2 size={13} />,
        danger: true,
        onClick: () => {
          ctx.close();
          confirmDelete(p);
        },
      },
    ];
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ctx, selectedProjectId, navigate]);

  function renderRow(p: Project) {
    const activeSel = selectedProjectId === p.id;
    const ctxActive = ctx.state.payload?.id === p.id;
    return (
      <div
        key={p.id}
        className={[
          "tag-row",
          activeSel && "is-active",
          ctxActive && "is-ctx-active",
        ]
          .filter(Boolean)
          .join(" ")}
        onClick={() => navigate(`/tags?projectId=${p.id}`)}
        onContextMenu={(e) => {
          e.preventDefault();
          e.stopPropagation();
          ctx.open(e.nativeEvent, p);
        }}
        style={{
          display: "flex",
          alignItems: "center",
          gap: 8,
          padding: "3px 6px",
          fontSize: 13,
          minHeight: 24,
          opacity: p.archived ? 0.55 : 1,
        }}
      >
        <span
          aria-hidden
          style={{
            width: 10,
            height: 10,
            borderRadius: 2,
            background: p.color || token.colorTextQuaternary,
            flexShrink: 0,
            border: `1px solid ${token.colorBorderSecondary}`,
          }}
        />
        <span className="truncate" style={{ flex: 1, minWidth: 0 }} title={p.name}>
          {p.name}
        </span>
        <span
          style={{
            fontSize: 11,
            color: token.colorTextTertiary,
            flexShrink: 0,
          }}
          title={`未完成 ${p.activeTaskCount} / 已完成 ${p.doneTaskCount}`}
        >
          {p.activeTaskCount}/{p.activeTaskCount + p.doneTaskCount}
        </span>
      </div>
    );
  }

  return (
    <div
      className="flex flex-col shrink-0"
      style={{
        maxHeight: "45%",
        borderTop: `1px solid ${token.colorBorderSecondary}`,
      }}
      onContextMenu={(e) => {
        const t = e.target as HTMLElement;
        if (t.closest("input, textarea, [contenteditable='true']")) return;
        e.preventDefault();
      }}
    >
      {/* 分区标题 */}
      <div
        className="flex items-center gap-2 shrink-0"
        style={{ padding: "8px 12px 4px" }}
      >
        <FolderKanban size={13} style={{ color: token.colorPrimary }} />
        <span
          style={{
            fontSize: 11,
            fontWeight: 600,
            color: token.colorTextSecondary,
            letterSpacing: 0.3,
          }}
        >
          项目
        </span>
        <span style={{ fontSize: 11, color: token.colorTextTertiary }}>
          · {projects.length}
        </span>
        <div style={{ flex: 1 }} />
        <Button
          type="text"
          size="small"
          icon={<Plus size={13} />}
          onClick={() => {
            setNewName("");
            setCreateOpen(true);
          }}
          style={{ width: 22, height: 22, padding: 0 }}
          title="新建项目"
        />
      </div>

      {/* 项目列表 */}
      <div
        className="flex-1 overflow-auto"
        style={{ minHeight: 0, padding: "2px 8px 8px" }}
      >
        {active.length === 0 && archived.length === 0 ? (
          <div
            className="text-center py-3"
            style={{ color: token.colorTextQuaternary, fontSize: 12 }}
          >
            {projects.length === 0 ? (
              <>
                暂无项目
                <br />
                <span
                  className="cursor-pointer"
                  style={{ color: token.colorPrimary, fontSize: 11 }}
                  onClick={() => {
                    setNewName("");
                    setCreateOpen(true);
                  }}
                >
                  + 新建项目
                </span>
              </>
            ) : (
              "无匹配项目"
            )}
          </div>
        ) : (
          <>
            {active.map(renderRow)}
            {active.length === 0 && filterLower && (
              <div
                className="text-center py-2"
                style={{ color: token.colorTextQuaternary, fontSize: 12 }}
              >
                无匹配项目
              </div>
            )}
            {archived.length > 0 && (
              <>
                <div
                  className="cursor-pointer flex items-center gap-1"
                  style={{
                    fontSize: 11,
                    color: token.colorTextTertiary,
                    padding: "6px 6px 2px",
                  }}
                  onClick={() => setShowArchived((v) => !v)}
                >
                  <Archive size={11} />
                  <span>
                    已归档 ({archived.length}) {showArchived ? "▾" : "▸"}
                  </span>
                </div>
                {showArchived && archived.map(renderRow)}
              </>
            )}
          </>
        )}
      </div>

      {/* 新建项目 */}
      <Modal
        title="新建项目"
        open={createOpen}
        okText="创建"
        cancelText="取消"
        onCancel={() => {
          setCreateOpen(false);
          setNewName("");
        }}
        onOk={() => void submitCreate()}
        destroyOnHidden
      >
        <Input
          value={newName}
          onChange={(e) => setNewName(e.target.value)}
          onPressEnter={() => void submitCreate()}
          placeholder="项目名称"
          maxLength={64}
          autoFocus
        />
      </Modal>

      {/* 重命名项目 */}
      <Modal
        title="重命名项目"
        open={!!renaming}
        okText="保存"
        cancelText="取消"
        onCancel={() => setRenaming(null)}
        onOk={() => void submitRename()}
        destroyOnHidden
      >
        <Input
          value={renameName}
          onChange={(e) => setRenameName(e.target.value)}
          onPressEnter={() => void submitRename()}
          placeholder="新项目名称"
          maxLength={64}
          autoFocus
        />
      </Modal>

      <ContextMenuOverlay
        open={!!ctx.state.payload}
        x={ctx.state.x}
        y={ctx.state.y}
        items={menuItems}
        onClose={ctx.close}
      />
    </div>
  );
}
