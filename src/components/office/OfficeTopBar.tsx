/** Office 工作台顶栏：文件信息、保存状态、撤销/重做与文件操作。 */
import { Button, Space, Tag, Tooltip, theme as antdTheme } from "antd";
import {
  ArrowLeft,
  ExternalLink,
  GitBranch,
  History,
  Network,
  Pencil,
  Redo2,
  Save,
  SaveAll,
  Sparkles,
  Undo2,
} from "lucide-react";
import { FORMAT_LABEL } from "@/lib/office/formats";
import type { OfficeSessionMeta } from "@/store/office";

interface OfficeTopBarProps {
  session: OfficeSessionMeta | null;
  canUndo: boolean;
  canRedo: boolean;
  busy: boolean;
  noteId?: number;
  onBack: () => void;
  onSave: () => void;
  onSaveAs: () => void;
  onUndo: () => void;
  onRedo: () => void;
  onExternal: () => void;
  onOpenMindMap: () => void;
  onOpenGraph: () => void;
  onOpenArchify: () => void;
  /** 未进入编辑态时点击“开始编辑” */
  onStartEdit?: () => void;
  /** 打开备份历史 */
  onShowBackups?: () => void;
  /** 预览锁定态：不可编辑/保存 */
  locked?: boolean;
}

function saveStateTag(session: OfficeSessionMeta): { text: string; color: string } {
  if (session.format === "doc") return { text: "格式不支持", color: "warning" };
  if (session.status === "loading") return { text: "打开中", color: "processing" };
  if (session.status === "error") return { text: "打开失败", color: "error" };
  if (session.saving) return { text: "保存中", color: "processing" };
  if (session.dirty) return { text: "未保存", color: "warning" };
  return { text: "已保存", color: "success" };
}

export function OfficeTopBar({
  session,
  canUndo,
  canRedo,
  busy,
  noteId,
  onBack,
  onSave,
  onSaveAs,
  onUndo,
  onRedo,
  onExternal,
  onOpenMindMap,
  onOpenGraph,
  onOpenArchify,
  onStartEdit,
  onShowBackups,
  locked = false,
}: OfficeTopBarProps) {
  const { token } = antdTheme.useToken();
  const state = session ? saveStateTag(session) : null;
  const editable =
    session &&
    session.status === "ready" &&
    !session.readOnly &&
    (session.format === "pptx" || session.format === "docx");
  const canEditFormats =
    !!session &&
    session.status === "ready" &&
    !session.readOnly &&
    (session.format === "pptx" ||
      session.format === "docx" ||
      session.format === "xlsx");
  const saveDisabled = !editable || locked || session?.status !== "ready";
  const hasHistory =
    session?.format === "pptx" || session?.format === "docx" || session?.format === "xlsx";

  return (
    <div
      className="flex h-12 shrink-0 items-center gap-3 px-3"
      style={{
        background: token.colorBgContainer,
        borderBottom: `1px solid ${token.colorBorderSecondary}`,
      }}
    >
      <Button icon={<ArrowLeft size={16} />} onClick={onBack}>
        返回
      </Button>

      {session ? (
        <div className="flex min-w-0 items-center gap-2">
          <span className="truncate text-sm font-medium" title={session.path}>
            {session.name}
          </span>
          <Tag className="m-0">{FORMAT_LABEL[session.format]}</Tag>
          {session.readOnly && (
            <Tag className="m-0" color="default">
              只读挂载
            </Tag>
          )}
          {!session.readOnly && locked && canEditFormats && (
            <Tag className="m-0" color="default">
              预览模式
            </Tag>
          )}
          {state && (
            <Tag className="m-0" color={state.color}>
              {state.text}
            </Tag>
          )}
        </div>
      ) : (
        <span className="text-sm" style={{ color: token.colorTextSecondary }}>
          Office 工作台
        </span>
      )}

      <div className="flex-1" />

      {session && (
        <Space size={4}>
          <Tooltip title={noteId != null ? "思维导图" : "从文档库打开后可查看思维导图"}>
            <Button
              icon={<Sparkles size={16} />}
              disabled={noteId == null}
              onClick={onOpenMindMap}
            />
          </Tooltip>
          <Tooltip title={noteId != null ? "文档图谱" : "从文档库打开后可查看文档图谱"}>
            <Button
              icon={<GitBranch size={16} />}
              disabled={noteId == null}
              onClick={onOpenGraph}
            />
          </Tooltip>
          <Tooltip title={noteId != null ? "框图" : "从文档库打开后可查看框图"}>
            <Button
              icon={<Network size={16} />}
              disabled={noteId == null}
              onClick={onOpenArchify}
            />
          </Tooltip>
          {hasHistory && (
            <>
              <Tooltip title="撤销 (Ctrl+Z)">
                <Button
                  icon={<Undo2 size={16} />}
                  disabled={!canUndo || busy}
                  onClick={onUndo}
                />
              </Tooltip>
              <Tooltip title="重做 (Ctrl+Y)">
                <Button
                  icon={<Redo2 size={16} />}
                  disabled={!canRedo || busy}
                  onClick={onRedo}
                />
              </Tooltip>
            </>
          )}
          {canEditFormats && locked && onStartEdit && (
            <Tooltip title="进入编辑态后可修改文件">
              <Button
                type="primary"
                icon={<Pencil size={16} />}
                onClick={onStartEdit}
              >
                开始编辑
              </Button>
            </Tooltip>
          )}
          {hasHistory && session.status === "ready" && onShowBackups && (
            <Tooltip title="查看备份历史 / 恢复">
              <Button icon={<History size={16} />} onClick={onShowBackups} />
            </Tooltip>
          )}
          <Tooltip
            title={
              session.readOnly
                ? "只读挂载，无法保存"
                : locked
                  ? "预览模式，请先点击“开始编辑”"
                  : "保存 (Ctrl+S)"
            }
          >
            <Button
              type="primary"
              icon={<Save size={16} />}
              loading={session.saving}
              disabled={saveDisabled}
              onClick={onSave}
            >
              保存
            </Button>
          </Tooltip>
          <Tooltip
            title={
              session.readOnly
                ? "只读挂载，无法另存为"
                : locked
                  ? "预览模式，请先点击“开始编辑”"
                  : "另存为 (Ctrl+Shift+S)"
            }
          >
            <Button
              icon={<SaveAll size={16} />}
              disabled={saveDisabled}
              onClick={onSaveAs}
            >
              另存为
            </Button>
          </Tooltip>
          <Tooltip title="用系统默认程序打开">
            <Button icon={<ExternalLink size={16} />} onClick={onExternal} />
          </Tooltip>
        </Space>
      )}
    </div>
  );
}
