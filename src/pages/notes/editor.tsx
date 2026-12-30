import { useState, useEffect, useCallback, useRef, useMemo, type ReactNode } from "react";
import { useParams, useNavigate, useLocation } from "react-router-dom";
import {
  Input,
  Button,
  Space,
  Typography,
  Spin,
  Popconfirm,
  Select,
  Tag as AntTag,
  Divider,
  Tooltip,
  Modal,
  List,
  Popover,
  Tree,
  Badge,
  Dropdown,
  Segmented,
  App as AntdApp,
  theme as antdTheme,
} from "antd";
import { Save, Trash2, Pin, FolderOpen, Tags, Link2, Share, Maximize2, Minimize2, FileText as FileTextIcon, ChevronRight, ChevronDown, CornerUpLeft, Folder as FolderIcon, Eye, EyeOff, Lock, Unlock, Bot, ListTree, Network, ExternalLink, Printer, GitBranch, History, Presentation, Pencil, BookOpen, Code, Sparkles } from "lucide-react";
import { CloseCircleFilled } from "@ant-design/icons";
import { useAppStore, EDITOR_FONT_DEFAULTS } from "@/store";
import { useTabsStore } from "@/store/tabs";
import { useAttachmentPreviewStore } from "@/store/attachmentPreview";
import { noteApi, tagApi, folderApi, linkApi, exportApi, sourceFileApi, vaultApi, sourceWritebackApi, mountApi, importApi } from "@/lib/api";
import { VaultModal } from "@/components/vault/VaultModal";
import { open as openDialog, save } from "@tauri-apps/plugin-dialog";
import { convertFileSrc } from "@tauri-apps/api/core";
import { openPath, revealItemInDir } from "@tauri-apps/plugin-opener";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { listen } from "@tauri-apps/api/event";
import { relativeTime, stripHtml } from "@/lib/utils";
import { buildTagPathMap } from "@/lib/tagTree";
import { calcTextStats } from "@/lib/textStats";
import {
  copyEditorContentForWord,
  editorDomToSelfContainedHtml,
  printEditorContent,
} from "@/lib/printNote";
import { printHtmlAsPdf } from "@/lib/exportPdf";
import { useModuleConfig } from "@/hooks/useModuleConfig";
import { officePathForNote } from "@/lib/office/resolveOffice";
import { useCtrlWheelZoom } from "@/hooks/useCtrlWheelZoom";
import { TiptapEditor } from "@/components/editor";
import { MarkdownSourceEditor } from "@/components/editor/MarkdownSourceEditor";
import { getHeadingNumberEntries } from "@/components/editor/HeadingNumber";
import { EditorOutline } from "@/components/editor/EditorOutline";
import { EditorStats } from "@/components/editor/EditorStats";
import { SlideshowView } from "@/components/notes/SlideshowView";
import { LinkStatusBar } from "@/components/editor/LinkStatusBar";
import { isMarkdownLikeFile } from "@/lib/localFileLink";
import NoteSnapshotDrawer from "@/components/notes/NoteSnapshotDrawer";
import { TagColorPicker } from "@/components/TagColorPicker";
import { MicButton } from "@/components/MicButton";
import { NoteAiDrawer } from "@/components/ai/NoteAiDrawer";
import { AttachmentPreviewModal } from "@/components/preview/AttachmentPreviewModal";
import type { Note, Tag, Folder, NoteLink, MountNoteStatus, WordExportResult } from "@/types";

const { Text } = Typography;

/**
 * 交给系统默认应用打开前去掉 Windows 扩展路径前缀（`\\?\`，UNC 为 `\\?\UNC\`）。
 * 挂载文档的 source_file_path 是 canonicalize 后的路径，ShellExecute 不认该前缀。
 */
function shellOpenablePath(path: string): string {
  if (path.startsWith("\\\\?\\UNC\\")) return "\\\\" + path.slice(8);
  return path.replace(/^\\\\\?\\/, "");
}

// 当前 webview 的 label。同一 webview 内不变，模块级常量即可。
// popout 窗口的 label 形如 `popout-note-{id}`（由 popout_window.rs 创建），主窗口是 "main"。
const CURRENT_WINDOW_LABEL = (() => {
  try { return getCurrentWindow().label; }
  catch { return ""; }
})();
const IS_POPOUT_WINDOW = CURRENT_WINDOW_LABEL.startsWith("popout-");

/**
 * 每篇文档上次的阅读滚动位置（按 noteId 索引，仅本次运行内存）。
 *
 * 切 tab 时编辑器会先进入 loading 早返回，整个滚动容器被卸载再重建，
 * scrollTop 自然归零。这里在滚动/卸载时把位置记下来，重新挂载后恢复。
 */
const NOTE_SCROLL_MEMORY = new Map<number, number>();

/**
 * 文档加载结果的内存缓存（按 noteId 索引，仅本次运行）。
 *
 * 目的：切 tab 时不必每次重新发起 5 个 IPC 请求 + 全屏 loading 重建编辑器。
 * 命中缓存时先同步套用快照（编辑器不卸载），再后台拉一次数据库校验/刷新元数据。
 * 注意缓存里的 note 始终是「已落库」基线，未保存改动仍走 drafts。
 */
interface EditorNoteSnapshot {
  note: Note;
  allTags: Tag[];
  noteTags: Tag[];
  folders: Folder[];
  backlinks: NoteLink[];
  encLocked: boolean;
}
const NOTE_DATA_CACHE = new Map<number, EditorNoteSnapshot>();
const NOTE_DATA_CACHE_MAX = 24;
function cacheNoteSnapshot(id: number, snapshot: EditorNoteSnapshot): void {
  if (NOTE_DATA_CACHE.has(id)) NOTE_DATA_CACHE.delete(id);
  NOTE_DATA_CACHE.set(id, snapshot);
  while (NOTE_DATA_CACHE.size > NOTE_DATA_CACHE_MAX) {
    const oldest = NOTE_DATA_CACHE.keys().next().value;
    if (oldest === undefined) break;
    NOTE_DATA_CACHE.delete(oldest);
  }
}
/** 落库/同步后同步更新缓存里的已保存基线，避免再切回来先闪一下旧内容 */
function patchCachedNote(id: number, patch: Partial<Note>): void {
  const entry = NOTE_DATA_CACHE.get(id);
  if (!entry) return;
  NOTE_DATA_CACHE.set(id, { ...entry, note: { ...entry.note, ...patch } });
}

/**
 * 直接读编辑器里"此刻"的 Markdown。
 *
 * 保存时不能只信父组件的 `content` state：点击保存按钮会先让编辑器失焦，
 * onBlur 里的 flush 走的是异步 setState，本次 handleSave 闭包读到的还是旧值，
 * 于是最后几个字/最后一次拖拽调整可能被漏存（表现为"点了保存但没保存上"）。
 */
function readEditorMarkdown(editor: unknown): string | null {
  const storage = (editor as {
    storage?: { markdown?: { getMarkdown?: () => string } };
  } | null)?.storage;
  try {
    const md = storage?.markdown?.getMarkdown?.();
    return typeof md === "string" ? md : null;
  } catch {
    return null;
  }
}

/** 从 HTML 内容中提取 [[文档标题]] 链接 */
function extractWikiLinks(html: string): string[] {
  const text = stripHtml(html);
  const regex = /\[\[([^\]]+)\]\]/g;
  const titles: string[] = [];
  let match;
  while ((match = regex.exec(text)) !== null) {
    titles.push(match[1].trim());
  }
  return [...new Set(titles)]; // 去重
}

/** 未匹配 wiki 链接告警的通知内容（保存时首次提示与关闭标签页时再提示共用） */
function wikiMissingDescription(missing: string[]) {
  return (
    <div>
      <ul style={{ margin: "4px 0 8px", paddingLeft: 20, maxHeight: 160, overflow: "auto" }}>
        {missing.map((t) => (
          <li key={t} style={{ fontSize: 12, wordBreak: "break-all" }}>
            <code>[[{t}]]</code>
          </li>
        ))}
      </ul>
      <div style={{ fontSize: 12, opacity: 0.75 }}>
        <code>[[标题]]</code> 必须是<strong>完整且精确</strong>的文档标题（忽略首尾空白和大小写），不支持通配符 / 省略号。建议正文里输入 <code>[[</code> 从自动补全菜单选择。
      </div>
    </div>
  );
}

/** 反向链接面板
 *
 * T-B08: 即使 0 条也显示空态卡片，让用户知道这个区域存在；用 id 锚定，
 * 顶部 Link2 按钮可滚动定位到此处。
 */
function BacklinksPanel({
  backlinks,
  onNavigate,
}: {
  backlinks: NoteLink[];
  onNavigate: (id: number) => void;
}) {
  return (
    <div id="backlinks-panel" className="mt-6 pt-4 border-t border-gray-100">
      <div className="flex items-center gap-2 mb-2">
        <Link2 size={14} className="text-gray-400" />
        <Text type="secondary" style={{ fontSize: 13 }}>
          反向链接 ({backlinks.length})
        </Text>
      </div>
      {backlinks.length === 0 ? (
        <Text type="secondary" style={{ fontSize: 12 }}>
          暂无其他文档链接到这里。在其他文档中输入 <Text code style={{ fontSize: 11 }}>[[本文档标题]]</Text> 即可建立反向链接。
        </Text>
      ) : (
        <div className="flex flex-col gap-1">
          {backlinks.map((link) => (
            <div
              key={link.source_id}
              className="flex items-center justify-between px-3 py-2 rounded-md cursor-pointer hover:bg-gray-50"
              onClick={() => onNavigate(link.source_id)}
            >
              <Text style={{ fontSize: 13 }}>{link.source_title}</Text>
              <Text type="secondary" style={{ fontSize: 11 }}>
                {relativeTime(link.updated_at)}
              </Text>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

/** 把树形文件夹映射为 antd Tree 的节点（key = 文件夹 id） */
type FolderTreeNode = {
  key: number;
  title: ReactNode;
  rawTitle: string;
  children?: FolderTreeNode[];
};
function foldersToAntTree(folders: Folder[]): FolderTreeNode[] {
  return folders.map((f) => ({
    key: f.id,
    rawTitle: f.name,
    title: (
      <span className="inline-flex items-center gap-1.5" style={{ fontSize: 13 }}>
        <FolderIcon size={13} style={{ opacity: 0.6 }} />
        {f.name}
      </span>
    ),
    children: f.children?.length ? foldersToAntTree(f.children) : undefined,
  }));
}

/** 收集树里所有节点 id，供 defaultExpandAll 用（antd Tree 的 defaultExpandAll
 *  只在首次挂载生效；这里直接算出全部 key 给 expandedKeys 便于受控展开） */
function collectAllKeys(nodes: FolderTreeNode[]): number[] {
  const out: number[] = [];
  for (const n of nodes) {
    out.push(n.key);
    if (n.children?.length) out.push(...collectAllKeys(n.children));
  }
  return out;
}

/** 根据目标 folderId 从树中回溯，得到祖先链（根 → 子 → … → 目标）
 *  返回 `[{id, name}]` 数组；找不到返回空数组。 */
function buildFolderPath(
  folders: Folder[],
  targetId: number,
): { id: number; name: string }[] {
  for (const f of folders) {
    if (f.id === targetId) {
      return [{ id: f.id, name: f.name }];
    }
    if (f.children?.length) {
      const sub = buildFolderPath(f.children, targetId);
      if (sub.length > 0) {
        return [{ id: f.id, name: f.name }, ...sub];
      }
    }
  }
  return [];
}

/** 面包屑路径 + Popover 里 TreeSelect 编辑的文件夹切换器
 *
 *  - 展示态：`🗂 工作 › 项目A`（未分类则显示"未分类"）
 *  - 点击 → Popover，含 TreeSelect（原生树形展开 + 搜索）和"移到根目录"快捷按钮
 *  - 选中即 onChange + 自动关闭 Popover */
function FolderPathEditor({
  folders,
  folderId,
  onChange,
}: {
  folders: Folder[];
  folderId: number | null;
  onChange: (folderId: number | null) => void;
}) {
  const { token } = antdTheme.useToken();
  const [open, setOpen] = useState(false);
  const path = useMemo(
    () => (folderId != null ? buildFolderPath(folders, folderId) : []),
    [folders, folderId],
  );
  const treeData = useMemo(() => foldersToAntTree(folders), [folders]);
  // 打开时默认展开所有节点，用户进来就能看全
  const [expandedKeys, setExpandedKeys] = useState<React.Key[]>([]);
  useEffect(() => {
    if (open) {
      setExpandedKeys(collectAllKeys(treeData));
    }
  }, [open, treeData]);

  // 默认文件夹偏好（"全局新建文档"时套用）
  const defaultFolderId = useAppStore((s) => s.defaultFolderId);
  const setDefaultFolderId = useAppStore((s) => s.setDefaultFolderId);
  const defaultFolderName = useMemo(
    () =>
      defaultFolderId != null
        ? buildFolderPath(folders, defaultFolderId)
            .map((f) => f.name)
            .join(" › ")
        : null,
    [folders, defaultFolderId],
  );

  // antd Tree titleRender：标题右侧 hover 出图钉，已默认时常亮主题色
  const renderTreeTitle = (nodeData: { key: React.Key; title?: ReactNode }) => {
    const id = Number(nodeData.key);
    const isDefault = defaultFolderId === id;
    return (
      <div className="kb-folder-tree-row flex items-center justify-between w-full pr-1">
        <span className="truncate">{nodeData.title}</span>
        <Tooltip
          title={isDefault ? "取消默认（新建文档不再自动归此处）" : "设为默认（新建文档自动归此处）"}
          mouseEnterDelay={0.4}
        >
          <button
            className={`kb-folder-pin ${isDefault ? "active" : ""}`}
            onClick={(e) => {
              e.stopPropagation();
              void setDefaultFolderId(isDefault ? null : id);
            }}
            aria-label="设为默认文件夹"
          >
            <Pin
              size={12}
              fill={isDefault ? "currentColor" : "none"}
            />
          </button>
        </Tooltip>
      </div>
    );
  };

  const popoverContent = (
    <div style={{ width: 260 }}>
      <div
        style={{
          fontSize: 11,
          color: token.colorTextTertiary,
          padding: "2px 4px 6px",
          letterSpacing: 0.3,
        }}
      >
        移动到
      </div>
      <div
        style={{
          maxHeight: 280,
          overflowY: "auto",
          margin: "0 -4px",
          padding: "0 4px",
        }}
      >
        {treeData.length === 0 ? (
          <div
            style={{
              textAlign: "center",
              padding: "16px 8px",
              color: token.colorTextTertiary,
              fontSize: 12,
            }}
          >
            还没有文件夹
            <br />
            <span style={{ fontSize: 11 }}>到侧边栏的"文件夹"里新建</span>
          </div>
        ) : (
          <Tree
            blockNode
            treeData={treeData}
            selectedKeys={folderId != null ? [folderId] : []}
            expandedKeys={expandedKeys}
            onExpand={(keys) => setExpandedKeys(keys)}
            onSelect={(keys) => {
              if (keys.length > 0) {
                onChange(keys[0] as number);
                setOpen(false);
              }
            }}
            titleRender={renderTreeTitle}
          />
        )}
      </div>
      <Divider style={{ margin: "8px 0" }} />
      <Button
        size="small"
        type="text"
        block
        disabled={folderId == null}
        icon={<CornerUpLeft size={13} />}
        onClick={() => {
          onChange(null);
          setOpen(false);
        }}
        style={{ textAlign: "left", justifyContent: "flex-start" }}
      >
        移到根目录
      </Button>
      {/* 底部脚条：当前默认文件夹 + 一键清除 */}
      <div
        style={{
          marginTop: 6,
          padding: "6px 4px 2px",
          borderTop: `1px dashed ${token.colorBorderSecondary}`,
          fontSize: 11,
          color: token.colorTextTertiary,
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          gap: 6,
        }}
      >
        <span className="truncate flex items-center gap-1">
          <Pin size={11} style={{ color: token.colorPrimary, flexShrink: 0 }} />
          <span className="truncate">
            默认：
            {defaultFolderName ?? <span style={{ opacity: 0.7 }}>未设置</span>}
          </span>
        </span>
        {defaultFolderId != null && (
          <Button
            type="link"
            size="small"
            style={{ padding: 0, fontSize: 11, height: "auto" }}
            onClick={() => void setDefaultFolderId(null)}
          >
            清除
          </Button>
        )}
      </div>
    </div>
  );

  return (
    <Popover
      trigger="click"
      open={open}
      onOpenChange={setOpen}
      placement="bottomLeft"
      content={popoverContent}
      destroyOnHidden
    >
      <div
        className="inline-flex items-center gap-1 cursor-pointer select-none"
        style={{
          padding: "2px 8px",
          borderRadius: 6,
          fontSize: 13,
          color: token.colorText,
          background: open ? token.colorFillTertiary : "transparent",
          transition: "background-color .15s",
        }}
        onMouseEnter={(e) =>
          (e.currentTarget.style.background = token.colorFillQuaternary)
        }
        onMouseLeave={(e) =>
          (e.currentTarget.style.background = open
            ? token.colorFillTertiary
            : "transparent")
        }
      >
        <FolderOpen size={14} style={{ color: token.colorTextTertiary }} />
        {path.length === 0 ? (
          <span style={{ color: token.colorTextTertiary }}>未分类</span>
        ) : (
          path.map((seg, idx) => (
            <span key={seg.id} className="inline-flex items-center">
              {idx > 0 && (
                <ChevronRight
                  size={12}
                  style={{ color: token.colorTextQuaternary, margin: "0 2px" }}
                />
              )}
              <span>{seg.name}</span>
            </span>
          ))
        )}
      </div>
    </Popover>
  );
}

/** 标签与文件夹元数据区域 */
function MetaBar({
  noteTags,
  allTags,
  folders,
  folderId,
  onTagsChange,
  onFolderChange,
  onCreateTag,
  onChangeTagColor,
  tagsReadOnly,
  tagsReadOnlyHint,
}: {
  noteTags: Tag[];
  allTags: Tag[];
  folders: Folder[];
  folderId: number | null;
  onTagsChange: (tagIds: number[]) => void;
  onFolderChange: (folderId: number | null) => void;
  onCreateTag: (name: string) => Promise<void>;
  onChangeTagColor: (tagId: number, color: string | null) => Promise<void>;
  /** 挂载的非 Markdown / 只读文档：标签仅展示，不可增删 */
  tagsReadOnly?: boolean;
  tagsReadOnlyHint?: string;
}) {
  const [tagSearch, setTagSearch] = useState("");
  // 标签选择器显示完整路径（工作/周报），避免层级不同时同名标签难以区分
  const tagPathMap = useMemo(() => buildTagPathMap(allTags), [allTags]);
  const tagOptions = allTags.map((t) => ({
    label: tagPathMap.get(t.id) ?? t.name,
    value: t.id,
  }));

  const selectedTagIds = noteTags.map((t) => t.id);
  const trimmedSearch = tagSearch.trim();
  const exactExists = allTags.some((t) => t.name === trimmedSearch);
  const showCreate = trimmedSearch.length > 0 && !exactExists;

  // 默认标签偏好（"全局新建文档"自动附加）
  const defaultTagIds = useAppStore((s) => s.defaultTagIds);
  const setDefaultTagIds = useAppStore((s) => s.setDefaultTagIds);
  const defaultTagNames = useMemo(
    () =>
      defaultTagIds
        .map((id) => allTags.find((t) => t.id === id)?.name)
        .filter((n): n is string => !!n),
    [defaultTagIds, allTags],
  );
  // 当前选中和默认是否一致——决定"设为默认"按钮是否可用
  const sameAsDefault = useMemo(() => {
    if (selectedTagIds.length !== defaultTagIds.length) return false;
    const a = [...selectedTagIds].sort();
    const b = [...defaultTagIds].sort();
    return a.every((v, i) => v === b[i]);
  }, [selectedTagIds, defaultTagIds]);

  return (
    <div className="flex items-center gap-3 py-2 flex-wrap">
      {/* 文件夹路径面包屑（点击切换目录） */}
      <FolderPathEditor
        folders={folders}
        folderId={folderId}
        onChange={onFolderChange}
      />

      <Divider orientation="vertical" style={{ height: 20 }} />

      {/* 标签管理 */}
      <div className="flex items-center gap-1 flex-1 min-w-0">
        <Tags size={14} className="text-gray-400 shrink-0" />
        <div className="flex items-center gap-1 flex-wrap flex-1">
          {noteTags.map((tag) => (
            <Popover
              key={tag.id}
              trigger="click"
              placement="bottom"
              title="调整颜色"
              content={
                <TagColorPicker
                  value={tag.color}
                  allowClear
                  onChange={(c) => onChangeTagColor(tag.id, c)}
                />
              }
            >
              <AntTag
                closable={!tagsReadOnly}
                color={tag.color ?? undefined}
                style={{ cursor: "pointer" }}
                onClose={(e) => {
                  // 阻止 Popover 触发 + close 走 onTagsChange
                  e.stopPropagation();
                  onTagsChange(selectedTagIds.filter((id) => id !== tag.id));
                }}
              >
                {tag.name}
              </AntTag>
            </Popover>
          ))}
          {tagsReadOnly ? (
            <span
              style={{
                fontSize: 12,
                color: "var(--ant-color-text-tertiary, var(--kb-text-tertiary))",
              }}
            >
              {tagsReadOnlyHint ?? "标签只读"}
            </span>
          ) : (
          <Select
            mode="multiple"
            size="small"
            placeholder="+ 标签"
            style={{ minWidth: 96, maxWidth: 140 }}
            value={selectedTagIds}
            onChange={onTagsChange}
            options={tagOptions}
            maxTagCount={0}
            maxTagPlaceholder="+ 标签"
            popupMatchSelectWidth={240}
            notFoundContent={
              trimmedSearch
                ? null
                : <div style={{ padding: "8px 12px", fontSize: 12, color: "var(--kb-text-tertiary)" }}>
                    输入标签名后从下方点击创建
                  </div>
            }
            showSearch
            // searchValue 受控，便于在创建标签后清空输入框
            searchValue={tagSearch}
            onSearch={setTagSearch}
            filterOption={(input, option) =>
              String(option?.label ?? "")
                .toLowerCase()
                .includes(input.toLowerCase())
            }
            onInputKeyDown={async (e) => {
              // 回车直接创建（当输入不存在时）
              if (e.key === "Enter" && showCreate) {
                e.preventDefault();
                e.stopPropagation();
                await onCreateTag(trimmedSearch);
                setTagSearch("");
              }
            }}
            popupRender={(menu) => (
              <>
                {menu}
                {showCreate && (
                  <>
                    <Divider style={{ margin: "4px 0" }} />
                    <div
                      onMouseDown={(e) => {
                        // 阻止 Select 抢走焦点 + 关闭
                        e.preventDefault();
                        e.stopPropagation();
                        onCreateTag(trimmedSearch);
                        setTagSearch("");
                      }}
                      style={{
                        padding: "6px 12px",
                        cursor: "pointer",
                        fontSize: 13,
                        color: "var(--ant-color-primary, var(--kb-primary))",
                      }}
                      onMouseEnter={(e) =>
                        (e.currentTarget.style.background =
                          "var(--ant-control-item-bg-hover, var(--kb-bg-hover))")
                      }
                      onMouseLeave={(e) =>
                        (e.currentTarget.style.background = "transparent")
                      }
                    >
                      + 创建标签「{trimmedSearch}」
                    </div>
                  </>
                )}
                {/* 默认标签管理脚条：把当前选中保存为默认 / 清除 */}
                <Divider style={{ margin: "4px 0" }} />
                <div
                  onMouseDown={(e) => e.preventDefault()}
                  style={{
                    padding: "6px 12px 8px",
                    fontSize: 11,
                    color: "var(--ant-color-text-tertiary, var(--kb-text-tertiary))",
                    display: "flex",
                    flexDirection: "column",
                    gap: 4,
                  }}
                >
                  <div className="flex items-center gap-1 truncate">
                    <Pin size={11} style={{ flexShrink: 0 }} />
                    <span className="truncate">
                      默认：
                      {defaultTagNames.length > 0
                        ? defaultTagNames.join("、")
                        : <span style={{ opacity: 0.7 }}>未设置</span>}
                    </span>
                  </div>
                  <div className="flex items-center gap-2">
                    <Button
                      type="link"
                      size="small"
                      style={{ padding: 0, fontSize: 11, height: "auto" }}
                      disabled={selectedTagIds.length === 0 || sameAsDefault}
                      onClick={() => void setDefaultTagIds(selectedTagIds)}
                    >
                      把当前选中设为默认
                    </Button>
                    {defaultTagIds.length > 0 && (
                      <Button
                        type="link"
                        size="small"
                        style={{ padding: 0, fontSize: 11, height: "auto" }}
                        onClick={() => void setDefaultTagIds([])}
                      >
                        清除
                      </Button>
                    )}
                  </div>
                </div>
              </>
            )}
          />
          )}
        </div>
      </div>

      {/* 字数统计已挪到页面底部状态栏（与字符 / 阅读时长同一行），
          顶部元数据栏只保留文件夹与标签，避免与底部重复 */}
    </div>
  );
}

function DesktopNoteEditorPage({
  noteIdOverride,
  active = true,
}: {
  /** keep-alive 宿主传入的固定文档 ID（未传时取路由参数） */
  noteIdOverride?: number;
  /** 是否为当前激活可见的 tab；后台实例保留状态但不响应全局快捷键 */
  active?: boolean;
}) {
  const { id } = useParams<{ id: string }>();
  const navigate = useNavigate();
  const location = useLocation();
  // 上下文感知的 message / notification（避免静态方法丢主题、偶发不显示）
  const { message, notification } = AntdApp.useApp();
  const { token } = antdTheme.useToken();
  const { focusMode, setFocusMode } = useAppStore();
  const { openTab, updateTabTitle, setTabDirty, setDraft, getDraft, clearDraft } = useTabsStore();
  const [note, setNote] = useState<Note | null>(null);
  const [title, setTitle] = useState("");
  const [content, setContent] = useState("");
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [dirty, setDirty] = useState(false);
  /** 最近一次保存失败的原始错误；顶栏状态胶囊据此显示「保存失败 · 重试」 */
  const [saveError, setSaveError] = useState<string | null>(null);
  /** 编辑器统计（字符 / 阅读时长）；字数由 EditorStats 自己订阅 transaction 刷新 */
  const [editorStats, setEditorStats] = useState<{ words: number; chars: number; readingTime: string } | null>(null);
  /** 保存完成后自增：出链是保存时才同步进 note_links 的，状态栏据此重拉计数 */
  const [linkRefreshTick, setLinkRefreshTick] = useState(0);
  /** 历史版本抽屉：开过一次才挂载，没点过不加载快照列表 */
  const [historyOpen, setHistoryOpen] = useState(false);
  /** 幻灯片演示：按水平分割线 --- 分页 */
  const [slideshowOpen, setSlideshowOpen] = useState(false);
  /** 视图模式：富文本编辑 / 阅读（只读）/ 源码（Markdown） */
  type EditorViewMode = "edit" | "read" | "source";
  const [viewMode, setViewMode] = useState<EditorViewMode>(() => {
    const saved = localStorage.getItem("editor.viewMode");
    return saved === "read" || saved === "source" ? saved : "edit";
  });
  /** 切换模式：离开编辑态前把编辑器里最新内容刷进 content，避免防抖窗口内丢字 */
  function changeViewMode(mode: EditorViewMode) {
    if (mode === viewMode) return;
    if (viewMode === "edit" && editorInstance) {
      const latest = readEditorMarkdown(editorInstance);
      if (latest != null && latest !== content) setContent(latest);
    }
    setViewMode(mode);
    localStorage.setItem("editor.viewMode", mode);
  }
  /**
   * 最后一次真正落库的版本。
   *
   * 用途：区分"内容真的改了"和"编辑器 blur / 打开思维导图时把 Markdown
   * 重新序列化了一遍"。后者字符串可能因换行/空列表等规范化而与原文不完全相同，
   * 但它不是用户修改——不能因此把状态标成未保存，否则会自动保存并反复刷写。
   */
  const savedRef = useRef<{ title: string; content: string }>({
    title: "",
    content: "",
  });
  /**
   * 未匹配 wiki 链接告警状态：
   * - wikiWarnedRef：本标签页打开期间是否已弹过（自动/手动保存统一只弹一次，列表变化也不再弹）
   * - unmatchedWikiRef：最近一次保存时仍未匹配的标题，关闭标签页时若仍非空则再提醒一次
   */
  const wikiWarnedRef = useRef(false);
  const unmatchedWikiRef = useRef<string[]>([]);
  // 模块设置中心：自动保存延迟 / 字数统计开关
  const { values: notesConfig } = useModuleConfig("notes", {
    auto_save_enabled: true,
    auto_save_delay: 1.2,
    show_word_count: true,
  });
  /** 右侧大纲宽度（像素，持久化到 localStorage；双击分隔条还原到默认） */
  const OUTLINE_DEFAULT_WIDTH = 200;
  const [outlineWidth, setOutlineWidth] = useState<number>(() => {
    const saved = Number(localStorage.getItem("editor.outlineWidth"));
    return Number.isFinite(saved) && saved >= 160 ? saved : OUTLINE_DEFAULT_WIDTH;
  });
  const outlineDragRef = useRef<{ startX: number; startWidth: number; latest: number } | null>(null);

  // 标签状态
  const [noteTags, setNoteTags] = useState<Tag[]>([]);
  const [allTags, setAllTags] = useState<Tag[]>([]);

  // 文件夹状态（保留原始树形结构供 FolderPathEditor 的面包屑 / TreeSelect 使用）
  const [folders, setFolders] = useState<Folder[]>([]);

  // 反向链接状态
  const [backlinks, setBacklinks] = useState<NoteLink[]>([]);

  // 大纲：editor 实例（来自 TiptapEditor 的 onEditorReady 回调）+ 滚动容器 ref
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const [editorInstance, setEditorInstance] = useState<any | null>(null);
  const editorBodyRef = useRef<HTMLDivElement | null>(null);
  // 大纲需要"滚动容器 DOM"；useCtrlWheelZoom 也需要真实元素作为滚轮监听目标。
  // 用 callback ref 同步一份到 state，挂载即拿到，避免渲染期读 ref.current 为 null。
  const [editorBodyEl, setEditorBodyEl] = useState<HTMLDivElement | null>(null);
  const bindEditorBody = useCallback((el: HTMLDivElement | null) => {
    editorBodyRef.current = el;
    setEditorBodyEl(el);
  }, []);
  // 真正的滚动容器（正文主列）：大纲打开时滚动条应停在大纲左侧，
  // 而不是整页最右缘。大纲的 scrollspy / 跳转都以它为 root。
  const [editorScrollEl, setEditorScrollEl] = useState<HTMLDivElement | null>(null);
  const editorScrollElRef = useRef<HTMLDivElement | null>(null);
  const bindEditorScroll = useCallback((el: HTMLDivElement | null) => {
    editorScrollElRef.current = el;
    setEditorScrollEl(el);
  }, []);
  /** 当前编辑器内容真正属于哪篇文档（渲染态，驱动滚动位置恢复） */
  const [appliedNoteId, setAppliedNoteId] = useState<number | null>(null);
  /** 每次套用文档内容都自增，保证同一篇重载也能重新触发滚动恢复 */
  const [scrollRestoreTick, setScrollRestoreTick] = useState(0);
  /** loadData 请求序号：快速连续切 tab 时丢弃过期响应 */
  const loadSeqRef = useRef(0);

  // 工具栏独立吸顶槽位：TiptapEditor 通过 portal 把工具栏渲染到这里，
  // 让「工具栏」贴在页面上方，标题 + 正文保持在同一张完整页面里一起滚动。
  const [toolbarSlotEl, setToolbarSlotEl] = useState<HTMLDivElement | null>(null);
  const bindToolbarSlot = useCallback((el: HTMLDivElement | null) => {
    setToolbarSlotEl(el);
  }, []);

  // Ctrl/⌘ + 滚轮缩放编辑区字号（Ctrl/⌘+0 复位）——缩放的是 editorFontSize，
  // 不是 uiScale：用户要的是"编辑区"变大，整个应用 UI 跟着放大属于误伤。
  const editorFontSize = useAppStore((s) => s.editorFontSize);
  const setEditorFontSize = useAppStore((s) => s.setEditorFontSize);
  const editorFontSizeRef = useRef(editorFontSize);
  editorFontSizeRef.current = editorFontSize;
  const showZoomHint = useCallback(
    (size: number) => {
      message.open({
        key: "editor-zoom",
        type: "info",
        content: `编辑区字号 ${size}px`,
        duration: 1.2,
      });
    },
    [message],
  );
  useCtrlWheelZoom({
    target: editorBodyEl,
    onStep: useCallback(
      (delta: number) => {
        setEditorFontSize(editorFontSizeRef.current + delta);
        // setEditorFontSize 内部 clamp 过，回读真实值再提示，避免到边界还一直报数
        showZoomHint(useAppStore.getState().editorFontSize);
      },
      [setEditorFontSize, showZoomHint],
    ),
    onReset: useCallback(() => {
      setEditorFontSize(EDITOR_FONT_DEFAULTS.size);
      showZoomHint(EDITOR_FONT_DEFAULTS.size);
    }, [setEditorFontSize, showZoomHint]),
  });

  // Ctrl/Cmd+A 全选文档内容。
  // 默认情况下焦点未落到 ProseMirror 编辑器时（比如刚打开文档还没点入正文），
  // WebView 会触发原生"选中整个文档"行为，把侧栏 / 工具栏 / 元属性区都选上。
  // 这里仅在事件来源是 body 或编辑器主体内部（且不在 input/textarea/contenteditable
  // 上）时拦截，转发到 editor.commands.selectAll —— 弹窗 / Modal / Select 等
  // 由 Ant Design portal 挂到 body 末尾的元素不会被 editorBodyRef.contains 命中,
  // 仍走原生默认行为，互不干扰。
  useEffect(() => {
    if (!editorInstance) return;
    function handleKeyDown(e: KeyboardEvent) {
      if (!activeRef.current) return;
      if (!(e.ctrlKey || e.metaKey) || e.shiftKey || e.altKey) return;
      if (e.key !== "a" && e.key !== "A") return;

      const target = e.target as HTMLElement | null;
      if (!target) return;

      const tag = target.tagName?.toLowerCase();
      if (tag === "input" || tag === "textarea") return;
      if (target.isContentEditable) return; // ProseMirror 自身已在 PM keymap 处理

      const insideEditorBody = !!editorBodyRef.current?.contains(target);
      if (target !== document.body && !insideEditorBody) return;

      e.preventDefault();
      editorInstance.chain().focus().selectAll().run();
    }
    window.addEventListener("keydown", handleKeyDown, true);
    return () => window.removeEventListener("keydown", handleKeyDown, true);
  }, [editorInstance]);
  const outlineVisible = useAppStore((s) => s.outlineVisible);
  const toggleOutline = useAppStore((s) => s.toggleOutline);
  const outlinePosition = useAppStore((s) => s.outlinePosition);
  const effectiveOutlineVisible = outlineVisible && viewMode !== "source";
  // 源码模式没有 Editor 实例，统计直接按 Markdown 原文算
  const sourceStats = useMemo(
    () => (viewMode === "source" ? calcTextStats(content) : null),
    [viewMode, content],
  );

  // 同名消歧 Modal 状态
  const [disambigOpen, setDisambigOpen] = useState(false);
  const [disambigItems, setDisambigItems] = useState<Note[]>([]);
  const [disambigTitle, setDisambigTitle] = useState("");

  // 右侧 AI 抽屉（方案 A：编辑文档时不离页问 AI；伴生对话存到 ai_conversations）
  const [aiDrawerOpen, setAiDrawerOpen] = useState(false);
  // 选段触发（方案 C）：携带的选中文本，抽屉里展示为引用 chip 而不是塞输入框
  const [aiSelection, setAiSelection] = useState<string | undefined>(undefined);

  // PDF 预览 Modal 状态
  const [pdfPreviewOpen, setPdfPreviewOpen] = useState(false);
  const [pdfPreviewUrl, setPdfPreviewUrl] = useState<string>("");
  /** PDF 原文件绝对路径（供 Modal 里"用系统应用打开"兜底按钮调 openPath） */
  const [pdfPreviewAbsPath, setPdfPreviewAbsPath] = useState<string>("");
  /** PDF 预览 Modal 是否最大化（全屏铺满） */
  const [pdfPreviewMaximized, setPdfPreviewMaximized] = useState(false);

  const routeNoteId = Number(id);
  const noteId = noteIdOverride ?? routeNoteId;
  /** 当前实例是否处于激活态（后台 keep-alive 实例不抢快捷键、不主动跳路由） */
  const activeRef = useRef(active);
  activeRef.current = active;

  // 兼容旧入口（「新建思维导图」/列表旧状态）：落到编辑页后直接跳转独立全图思维导图页
  useEffect(() => {
    const st = location.state as { openMindMap?: string } | null;
    if (st?.openMindMap === "edit" || st?.openMindMap === "view") {
      const editQuery = st.openMindMap === "edit" ? "&edit=1" : "";
      navigate(`/mindmap?note=${noteId}${editQuery}`, { replace: true });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [noteId]);

  /** 外部挂载状态：决定标签是否可编辑（仅可写 Markdown 可写回） */
  const [mountStatus, setMountStatus] = useState<MountNoteStatus | null>(null);
  const mountExt = (
    mountStatus?.sourceExt ??
    mountStatus?.sourceType ??
    ""
  ).toLowerCase();
  const mountIsMarkdown = mountExt === "md" || mountExt === "markdown";
  const tagsReadOnly =
    !!mountStatus?.external && (mountStatus.readOnly || !mountIsMarkdown);
  const tagsReadOnlyHint = mountStatus?.readOnly
    ? "该挂载点为只读，标签不可编辑"
    : "挂载文档的标签来自源文件解析，仅 Markdown 文件可写回";

  /**
   * 当前 title/content 状态实际属于哪条文档。
   *
   * 路由切到新 noteId 时，React 复用同一个编辑器实例，title/content 仍是上一篇的，
   * 直到 loadData 落定才更新。这段时间里自动保存 / 草稿 effect 若按新 noteId 写入，
   * 就会把上一篇内容覆盖到新文档（白板被写成 Markdown 就是这么发生的）。
   * 所有"写"路径都先校验归属，未对齐则跳过。
   */
  const ownedNoteIdRef = useRef<number | null>(null);

  // 阅读位置记忆：滚动中持续记录到当前所属文档名下（编辑器保持挂载后，
  // 容器不再随切文档重建，归属由 ownedNoteIdRef 决定）。
  useEffect(() => {
    const el = editorScrollEl;
    if (!el) return;
    let raf = 0;
    const onScroll = () => {
      cancelAnimationFrame(raf);
      raf = requestAnimationFrame(() => {
        // 后台隐藏实例的容器可能被 display:none 清零 scrollTop，不能覆盖记忆值
        if (!activeRef.current) return;
        const owner = ownedNoteIdRef.current;
        if (owner != null) NOTE_SCROLL_MEMORY.set(owner, el.scrollTop);
      });
    };
    el.addEventListener("scroll", onScroll, { passive: true });
    return () => {
      cancelAnimationFrame(raf);
      if (activeRef.current) {
        const owner = ownedNoteIdRef.current;
        if (owner != null) NOTE_SCROLL_MEMORY.set(owner, el.scrollTop);
      }
      el.removeEventListener("scroll", onScroll);
    };
  }, [editorScrollEl]);

  // 阅读位置恢复：每次套用新文档内容（含同一篇重载）后，把 scrollTop 设回
  // 该文档上次的位置；没有记录则归零，避免沿用上一篇的滚动位置。
  // 图片 / 异步块会继续撑高内容，第一帧可能被 clamp，所以逐帧重试直到
  // 真正落到目标位置（最多约 1s）；用户一旦自己操作滚动条立即放弃。
  useEffect(() => {
    if (!active) return;
    const el = editorScrollEl;
    if (!el) return;
    if (appliedNoteId == null || ownedNoteIdRef.current !== appliedNoteId) return;
    const target = NOTE_SCROLL_MEMORY.get(appliedNoteId) ?? 0;
    if (target <= 0) {
      el.scrollTop = 0;
      return;
    }

    let cancelled = false;
    let raf = 0;
    let frames = 0;
    const stop = () => {
      cancelled = true;
      cancelAnimationFrame(raf);
      el.removeEventListener("wheel", stop);
      el.removeEventListener("touchstart", stop);
      el.removeEventListener("pointerdown", stop);
      window.removeEventListener("keydown", stop);
    };
    el.addEventListener("wheel", stop, { passive: true });
    el.addEventListener("touchstart", stop, { passive: true });
    el.addEventListener("pointerdown", stop);
    window.addEventListener("keydown", stop);

    const apply = () => {
      if (cancelled) return;
      el.scrollTop = target;
      frames += 1;
      const reached = Math.abs(el.scrollTop - target) <= 1;
      if (reached || frames >= 60) {
        stop();
        return;
      }
      raf = requestAnimationFrame(apply);
    };
    raf = requestAnimationFrame(apply);
    return stop;
  }, [active, editorScrollEl, appliedNoteId, scrollRestoreTick]);

  /** 把一份已加载快照套用到编辑器状态（同步，不触发 loading 卸载） */
  const applyLoadedNote = useCallback(
    (snapshot: EditorNoteSnapshot) => {
      const noteData = snapshot.note;
      // 先把正在看的上一篇的滚动位置落账，再切换归属
      const leavingId = ownedNoteIdRef.current;
      const scrollEl = editorScrollElRef.current;
      if (leavingId != null && leavingId !== noteData.id && scrollEl) {
        NOTE_SCROLL_MEMORY.set(leavingId, scrollEl.scrollTop);
      }
      setEncLocked(snapshot.encLocked);
      ownedNoteIdRef.current = noteData.id;
      setNote(noteData);
      setAllTags(snapshot.allTags);
      setNoteTags(snapshot.noteTags);
      setFolders(snapshot.folders);
      setBacklinks(snapshot.backlinks);
      openTab(
        {
          id: noteData.id,
          title: noteData.title,
          sourceFileType: noteData.source_file_type,
          noteType: noteData.note_type,
        },
        // 后台 keep-alive 实例加载时不要抢 activeId
        { background: !activeRef.current },
      );

      // 如果 store 里有未保存的草稿（上次切 tab/跳转 wiki 时缓存），优先恢复
      const draft = getDraft(noteData.id);
      // 数据库里的版本始终是"已保存"基准，用于判断草稿/编辑是否真的偏离
      savedRef.current = {
        title: noteData.title,
        content: noteData.content,
      };
      if (
        !snapshot.encLocked &&
        draft &&
        (draft.title !== noteData.title || draft.content !== noteData.content)
      ) {
        setTitle(draft.title);
        setContent(draft.content);
        setDirty(true);
        // store dirty 保持 true（关闭 tab / 退出时确认提示能命中）
        setTabDirty(noteData.id, true);
      } else {
        setTitle(noteData.title);
        setContent(noteData.content);
        setDirty(false);
        // 干净加载：同时复位标签脏标记，避免标签残留 true 导致"打开未改却提示未保存"
        setTabDirty(noteData.id, false);
        // 草稿已和 DB 一致（其他场景 clear 漏了），主动清掉
        if (draft) clearDraft(noteData.id);
      }
      setAppliedNoteId(noteData.id);
      setScrollRestoreTick((n) => n + 1);
    },
    [openTab, getDraft, clearDraft, setTabDirty],
  );

  const loadData = useCallback(async () => {
    const seq = ++loadSeqRef.current;
    const cached = NOTE_DATA_CACHE.get(noteId);
    if (cached) {
      // 命中快照：立即可见，不进入全屏 loading、编辑器不卸载
      applyLoadedNote(cached);
      setLoading(false);
    } else {
      setLoading(true);
    }
    try {
      const [rawNote, tags, folderTree, existingTags, links] = await Promise.all([
        noteApi.get(noteId),
        tagApi.list("tag"),
        folderApi.list(),
        tagApi.getNoteTags(noteId).then((list) =>
          list.filter((t) => t.kind !== "project"),
        ),
        linkApi.getBacklinks(noteId),
      ]);
      if (seq !== loadSeqRef.current) return;
      let noteData = rawNote;
      // 白板本质是 note_type='whiteboard' 的文档：直接替换到画布页，
      // 否则会把 Excalidraw 场景 JSON 当 Markdown 正文渲染出来。
      // 必须发生在 openTab 之前，避免给白板留下一个"文档编辑器"标签页。
      if (noteData.note_type === "whiteboard") {
        if (activeRef.current) navigate(`/whiteboard/${noteData.id}`, { replace: true });
        return;
      }
      // Office / PDF 文档（含挂载索引的影子文档、导入时附带的原文件）不进编辑器显示抽取文本，
      // 统一转到 Office 工作台以只读方式打开原文件（与文档列表点击行为一致）。
      const officeTarget = await officePathForNote(noteData);
      if (seq !== loadSeqRef.current) return;
      if (officeTarget) {
        if (activeRef.current) navigate(officeTarget, { replace: true });
        return;
      }
      // 加密文档：解锁状态下直接解密显示、照常编辑（保存时后端自动重新加密）；
      // 锁着就显示解锁面板，绝不让占位符进入编辑器。
      let locked = false;
      if (noteData.is_encrypted) {
        try {
          noteData = { ...noteData, content: await vaultApi.decryptNote(noteId) };
        } catch {
          locked = true;
        }
        if (seq !== loadSeqRef.current) return;
      }
      const fresh: EditorNoteSnapshot = {
        note: noteData,
        allTags: tags,
        noteTags: existingTags,
        folders: folderTree,
        backlinks: links,
        encLocked: locked,
      };
      cacheNoteSnapshot(noteId, fresh);
      if (!cached) {
        applyLoadedNote(fresh);
      } else if (ownedNoteIdRef.current === noteId) {
        // 命中缓存后的后台校验：正文基线没变（或本地正在编辑）时只刷
        // 元数据/标签/链接，不打断阅读和输入；确实变了才整体换新。
        const baselineChanged =
          noteData.title !== savedRef.current.title ||
          noteData.content !== savedRef.current.content;
        if (baselineChanged && !dirtyRef.current) {
          applyLoadedNote(fresh);
        } else {
          setNote(noteData);
          setAllTags(tags);
          setNoteTags(existingTags);
          setFolders(folderTree);
          setBacklinks(links);
        }
      }
    } catch (e) {
      if (seq !== loadSeqRef.current) return;
      message.error(String(e));
      if (activeRef.current) navigate("/notes");
    } finally {
      if (seq === loadSeqRef.current) setLoading(false);
    }
  }, [noteId, navigate, applyLoadedNote, message]);

  useEffect(() => {
    if (Number.isFinite(noteId)) loadData();
  }, [noteId, loadData]);

  // 外部挂载的 PDF / Word / Excel 影子文档：检测原文件是否已更新。
  // 未编辑时可安全重抽；已编辑时提示会覆盖本地修改。
  useEffect(() => {
    if (!noteId) return;
    let cancelled = false;
    setMountStatus(null);
    mountApi
      .noteStatus(noteId)
      .then((s) => {
        if (cancelled) return;
        setMountStatus(s.external ? s : null);
        if (!s.external) return;
        // 只对二进制文档提示；文本文件的写回/重抽是常规同步，不需要打扰
        const ext = (s.sourceExt ?? s.sourceType ?? "").toLowerCase();
        // 旧版 .doc 由 Office 工作台展示空白 Word + 不支持提示，编辑器内不再弹抽取失败
        if (ext === "doc") return;
        const binary = !!ext &&
          !["md", "markdown", "txt", "text"].includes(ext);
        if (!binary) return;
        if (!s.stale && s.status !== "failed") return;
        const failed = s.status === "failed";
        notification.warning({
          key: `mount-stale-${noteId}`,
          message: failed ? "原文件抽取失败" : "原文件已更新",
          description: (
            <div style={{ fontSize: 12 }}>
              <div>{s.error || "影子文档已落后于原文件。"}</div>
              <div style={{ marginTop: 6, opacity: 0.75 }}>
                {s.userEdited
                  ? "你对影子文档的编辑不会写回原文件；重新抽取会覆盖当前编辑。"
                  : "影子文档尚未编辑，可以安全重新抽取。"}
              </div>
            </div>
          ),
          duration: 0,
          actions: (
            <Space size={8}>
              <Button
                size="small"
                onClick={async () => {
                  try {
                    const abs = await sourceFileApi.getAbsolutePath(noteId);
                    if (!abs) {
                      message.warning("原始文件丢失或未关联");
                      return;
                    }
                    await openPath(shellOpenablePath(abs));
                  } catch (e) {
                    message.error(`打开失败: ${e}`);
                  }
                }}
              >
                用系统程序打开原文件
              </Button>
              <Button
                size="small"
                type="primary"
                onClick={async () => {
                  try {
                    await mountApi.reextract(noteId);
                    notification.destroy(`mount-stale-${noteId}`);
                    message.success("已重新抽取原文件");
                    await loadData();
                  } catch (e) {
                    message.error(`重新抽取失败: ${e}`);
                  }
                }}
              >
                重新抽取
              </Button>
            </Space>
          ),
        });
      })
      .catch(() => {
        // 非外部文档 / 状态查询失败不打扰用户
      });
    return () => {
      cancelled = true;
    };
  }, [noteId, notification, message, loadData]);

  // 订阅全局 folders/tags tick：侧边栏/标签页 CRUD 后局部刷新下拉选项，
  // 无需关闭重开 tab。用 ref 跳过首次渲染，避免与 loadData 重复请求。
  const foldersTick = useAppStore((s) => s.foldersRefreshTick);
  const tagsTick = useAppStore((s) => s.tagsRefreshTick);
  const notesTick = useAppStore((s) => s.notesRefreshTick);
  const skipFoldersInit = useRef(true);
  const skipTagsInit = useRef(true);
  const skipNotesInit = useRef(true);
  useEffect(() => {
    if (skipFoldersInit.current) {
      skipFoldersInit.current = false;
      return;
    }
    folderApi
      .list()
      .then((folderTree) => setFolders(folderTree))
      .catch(() => {
        // 刷新失败不打断当前编辑，下次打开时 loadData 会再拉
      });
  }, [foldersTick]);
  useEffect(() => {
    if (skipTagsInit.current) {
      skipTagsInit.current = false;
      return;
    }
    tagApi.list("tag").then(setAllTags).catch(() => {});
  }, [tagsTick]);

  // 文档自身 tick：侧边栏改名 / 外部更新时同步 title 输入框 + meta，
  // 但用户在编辑（dirty）时不动 title 字段，避免冲掉未保存的修改。
  // 用 ref 跳首次（与 loadData 重复）+ ref 读 dirty/title 避免循环依赖。
  const dirtyRef = useRef(dirty);
  useEffect(() => {
    dirtyRef.current = dirty;
  }, [dirty]);

  /**
   * 编辑器就绪回调。
   *
   * 除把实例交给大纲/打印等使用外，在首帧稳定后把「编辑器自身的 Markdown 序列化」
   * 作为脏基线：tiptap-markdown 反序列化再序列化会与库/源文件里的原文存在排版差异
   * （列表符号、硬换行、围栏代码块收尾等），这类差异不是用户修改，若按原文比较
   * 就会在"打开即关"时误报未保存。基线对齐后，只有真正的编辑才会落进 dirty。
   */
  const handleEditorReady = useCallback(
    (ed: unknown | null) => {
      setEditorInstance(ed);
      if (!ed) return;
      // 仅当当前是干净状态、且没有待恢复草稿时才对基线（避免把未保存内容当成已保存）
      window.setTimeout(() => {
        if (dirtyRef.current) return;
        if (getDraft(noteId)) return;
        const md = readEditorMarkdown(ed);
        if (typeof md === "string") savedRef.current.content = md;
      }, 0);
    },
    [noteId, getDraft],
  );

  // 跨窗口同步：另一个 webview（主窗 ↔ popout）保存了同一 id 的文档后，
  // 这里通过 Tauri 全局事件 `note:updated` 收到通知。Zustand store 是 per-webview 的，
  // 没法跨进程同步，所以走 Tauri 事件桥。
  // 冲突保护：当前 buffer dirty 时不强制覆盖，弹 notification 让用户决定。
  useEffect(() => {
    if (!noteId) return;
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    listen<{ id: number; sourceLabel: string }>("note:updated", async (e) => {
      if (cancelled) return;
      const payload = e.payload;
      if (payload.id !== noteId) return;
      if (payload.sourceLabel === CURRENT_WINDOW_LABEL) return; // 自己触发的，忽略

      const reload = async () => {
        try {
          const fresh = await noteApi.get(noteId);
          if (cancelled) return;
          savedRef.current = { title: fresh.title, content: fresh.content };
          setNote(fresh);
          setTitle(fresh.title);
          setContent(fresh.content);
          setDirty(false);
          setTabDirty(noteId, false);
          clearDraft(noteId);
          patchCachedNote(noteId, fresh);
        } catch {
          // 拉失败就不动 buffer
        }
      };

      if (dirtyRef.current) {
        notification.warning({
          key: `note-updated-${noteId}`,
          message: "其他窗口已更新此文档",
          description: "另一个窗口刚刚保存了内容。当前窗口有未保存修改——加载新版本会丢弃这些修改。",
          btn: (
            <Button
              size="small"
              type="primary"
              onClick={() => {
                notification.destroy(`note-updated-${noteId}`);
                void reload();
              }}
            >
              覆盖加载
            </Button>
          ),
          duration: 0, // 永不自动消失
        });
      } else {
        await reload();
      }
    }).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [noteId, notification, setTabDirty, clearDraft]);
  useEffect(() => {
    if (skipNotesInit.current) {
      skipNotesInit.current = false;
      return;
    }
    if (!noteId) return;
    let cancelled = false;
    noteApi
      .get(noteId)
      .then((fresh) => {
        if (cancelled) return;
        setNote(fresh);
        patchCachedNote(noteId, fresh);
        if (!dirtyRef.current) {
          savedRef.current = {
            title: fresh.title,
            content: fresh.content,
          };
          setTitle(fresh.title);
        }
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [notesTick, noteId]);

  /**
   * 保存当前文档。
   * silent=true 用于"跳转前自动保存"场景：不弹"保存成功"toast，避免干扰用户操作；
   *             但若有未匹配的 wiki 链接仍会弹 warning（这种信息必须告知）。
   */
  async function handleSave(silent = false) {
    // 状态仍属于上一篇文档时禁止写入，避免切文档竞态把旧内容覆盖到新 id
    if (ownedNoteIdRef.current !== noteId) return;
    // 加密文档未解锁：内容只是占位符，任何保存都会污染密文
    if (encLocked) return;
    if (!title.trim()) {
      if (!silent) message.warning("标题不能为空");
      return;
    }

    // 以编辑器里的实时内容为准。点击保存 / Ctrl+S 的瞬间编辑器通常刚失焦，
    // 父组件的 content 还停留在上一次 onChange（300ms 防抖），直接用它保存会丢最后一段输入。
    const latestContent = readEditorMarkdown(editorInstance) ?? content;
    const nextTitle = title.trim();

    // 和已落库版本一致 → 没有真实修改（常见于"打开思维导图/点工具栏导致 blur"
    // 触发的 Markdown 重新序列化）。直接清掉脏标记，不做多余的 IPC + 写回文件。
    if (
      nextTitle === savedRef.current.title &&
      latestContent === savedRef.current.content
    ) {
      if (latestContent !== content) setContent(latestContent);
      setDirty(false);
      setTabDirty(noteId, false);
      clearDraft(noteId);
      if (!silent) message.success("没有需要保存的修改");
      return;
    }

    if (latestContent !== content) setContent(latestContent);

    setSaving(true);
    setSaveError(null);
    try {
      const updated = await noteApi.update(noteId, {
        title: nextTitle,
        content: latestContent,
        folder_id: note?.folder_id,
      });
      savedRef.current = { title: updated.title, content: latestContent };
      setNote(updated);
      patchCachedNote(noteId, updated);
      // 保存期间用户可能继续输入：只有编辑器内容仍等于刚落库的版本才算"已保存"，
      // 否则保留脏标记，交给防抖/自动保存继续把新内容写下去。
      const afterSaveMd = readEditorMarkdown(editorInstance) ?? latestContent;
      const stillClean =
        afterSaveMd === latestContent && title.trim() === nextTitle;
      setDirty(!stillClean);
      setTabDirty(noteId, !stillClean);
      updateTabTitle(noteId, updated.title);
      // 内容已落库，清掉草稿快照
      clearDraft(noteId);

      // 解析 [[]] 链接并同步
      const wikiTitles = extractWikiLinks(latestContent);
      const missing: string[] = [];
      if (wikiTitles.length > 0) {
        const targetIds: number[] = [];
        for (const t of wikiTitles) {
          try {
            const id = await linkApi.findIdByTitle(t);
            if (id != null) {
              targetIds.push(id);
            } else {
              missing.push(t);
            }
          } catch {
            missing.push(t);
          }
        }
        await linkApi.syncLinks(noteId, targetIds).catch(() => {});
      } else {
        await linkApi.syncLinks(noteId, []).catch(() => {});
      }

      unmatchedWikiRef.current = missing;
      // 未匹配告警：同一标签页打开期间只弹一次（自动/手动保存一视同仁，列表变化也不再弹）；
      // 关闭标签页时若仍未解决，由卸载 effect 再提醒一次。
      if (missing.length > 0 && !wikiWarnedRef.current) {
        wikiWarnedRef.current = true;
        notification.warning({
          key: `wiki-missing-${noteId}`,
          message: `已保存，但 ${missing.length} 个 wiki 链接未能匹配到文档`,
          description: wikiMissingDescription(missing),
          duration: 10,
          placement: "topRight",
        });
      } else if (!silent) {
        message.success("保存成功");
      }
      // 出链保存在保存时才同步进 note_links，让底部状态栏重拉计数
      setLinkRefreshTick((n) => n + 1);

      // 外部 .md 双向同步：若该文档是从 .md 文件打开来的，把当前内容写回原文件
      // （新内核挂载文档可能没有 legacy source_file_path，后端会按 documents 解析路径）
      if (updated.source_file_type === "md") {
        try {
          const r = await sourceWritebackApi.writeBack(noteId, false);
          if (r.kind === "conflict") {
            // 弹 Modal 让用户选；选"覆盖外部"再调一次 force=true
            Modal.confirm({
              title: "原文件被外部改过",
              content: (
                <div>
                  <p style={{ marginBottom: 4 }}>检测到原文件在本应用之外被修改：</p>
                  <p style={{ fontFamily: "monospace", fontSize: 12, wordBreak: "break-all" }}>
                    {r.file_path}
                  </p>
                  <p style={{ marginTop: 8 }}>选择"覆盖外部"会用本应用里的内容覆盖磁盘文件；选"取消"则保留外部修改，本应用的修改仅停留在数据库里。</p>
                </div>
              ),
              okText: "覆盖外部",
              okButtonProps: { danger: true },
              cancelText: "取消",
              onOk: async () => {
                try {
                  await sourceWritebackApi.writeBack(noteId, true);
                  message.success("已覆盖原文件");
                } catch (err) {
                  message.error(`写回失败: ${err}`);
                }
              },
            });
          } else if (r.kind === "missing") {
            notification.warning({
              message: "原文件已不可访问",
              description: "本应用与外部 .md 的双向同步暂时中断，但你的修改已保存到本地数据库。",
              duration: 6,
            });
          } else if (r.kind === "ok" && r.assets_copied > 0 && !silent) {
            message.info(`已同步原文件，新插入 ${r.assets_copied} 个图片复制到旁侧 .assets/`);
          }
        } catch (err) {
          // 写回失败不阻塞保存主流程，只静默记日志
          console.warn("[writeback] failed:", err);
        }
      }
    } catch (e) {
      setSaveError(String(e));
      message.error(String(e));
    } finally {
      setSaving(false);
    }
  }

  // 模块设置中心：停止编辑 N 秒后静默自动保存。
  // 用 ref 持有最新 handleSave，避免定时器闭包拿到旧 state。
  const handleSaveRef = useRef(handleSave);
  handleSaveRef.current = handleSave;
  const savingRef = useRef(saving);
  savingRef.current = saving;

  useEffect(() => {
    if (!notesConfig.auto_save_enabled) return;
    if (!dirty || saving || !title.trim()) return;
    const seconds = Number(notesConfig.auto_save_delay);
    const delayMs =
      (Number.isFinite(seconds) ? Math.max(0.5, Math.min(10, seconds)) : 1.2) * 1000;
    const timer = window.setTimeout(() => {
      // 定时器触发时可能刚好有一次手动保存在飞，跳过并等 saving 变化后重新计时
      if (savingRef.current) return;
      void handleSaveRef.current(true);
    }, delayMs);
    return () => window.clearTimeout(timer);
  }, [
    dirty,
    saving,
    title,
    content,
    notesConfig.auto_save_enabled,
    notesConfig.auto_save_delay,
  ]);

  /**
   * 跳转前保护：若当前有未保存修改，先静默保存再跳转，避免内容被新页面 loadData 覆盖丢失。
   * 用于所有 navigate 到其他文档/路由的场景（wiki 链接点击、消歧选择、模糊匹配等）。
   */
  async function ensureSavedBeforeNavigate() {
    if (dirty && title.trim()) {
      await handleSave(true);
    }
  }

  // dirty 时把 (title, content) 节流写入 store 草稿。
  // 用途：editor unmount 后（切 tab / 跳 wiki）下次回来能恢复；关 tab / 退出时能批量持久化。
  useEffect(() => {
    if (!dirty) return;
    const t = setTimeout(() => {
      // 同上：内容尚未切到当前文档时不写草稿，否则新文档会"继承"上一篇内容
      if (ownedNoteIdRef.current !== noteId) return;
      setDraft(noteId, { title, content });
    }, 400);
    return () => clearTimeout(t);
  }, [dirty, title, content, noteId, setDraft]);

  // unmount 时强制 flush 一次 draft（防止 400ms debounce 未触发的最后输入丢失）
  // 用 ref 捕获最新 state，避免闭包陷阱
  const flushRef = useRef<{ dirty: boolean; title: string; content: string }>({
    dirty: false, title: "", content: "",
  });
  flushRef.current = { dirty, title, content };
  useEffect(() => {
    return () => {
      const f = flushRef.current;
      if (f.dirty && f.title.trim()) {
        setDraft(noteId, { title: f.title, content: f.content });
      }
    };
  }, [noteId, setDraft]);

  // unmount 时同步把最新内容 fire-and-forget 入库（兜底：点侧边栏换路由 / 关 Tab 等
  // 场景 ensureSavedBeforeNavigate 没覆盖的路径，避免用户切其他功能后内容只活在 store
  // 草稿里、关 app 就丢。组件已卸载无法 await，但 Tauri 进程还在跑，IPC 能完成落库。
  const dbSaveOnUnmountRef = useRef<{
    dirty: boolean;
    title: string;
    content: string;
    folderId: number | null | undefined;
  }>({ dirty: false, title: "", content: "", folderId: null });
  dbSaveOnUnmountRef.current = {
    dirty,
    title,
    content,
    folderId: note?.folder_id,
  };
  useEffect(() => {
    return () => {
      const s = dbSaveOnUnmountRef.current;
      if (!s.dirty || !s.title.trim()) return;
      // 归属校验：卸载时若状态还不是当前 noteId 的内容，宁可不写也不能写错文档
      if (ownedNoteIdRef.current !== noteId) return;
      noteApi
        .update(noteId, {
          title: s.title.trim(),
          content: s.content,
          folder_id: s.folderId,
        })
        .then(() => {
          // 入库成功 → 清掉 store 草稿 & dirty 标记
          useTabsStore.getState().clearDraft(noteId);
          useTabsStore.getState().setTabDirty(noteId, false);
        })
        .catch(() => {
          // 入库失败时 store 里的 draft 保留，下次打开能恢复
        });
    };
  }, [noteId]);

  // 关闭标签页（keep-alive 实例卸载）时：若最后一次保存仍有未匹配的 wiki 链接，再提醒一次。
  // 同一通知 key 替换掉可能还停留在屏幕上的首次告警，避免叠两条。
  useEffect(() => {
    return () => {
      const missing = unmatchedWikiRef.current;
      if (missing.length === 0) return;
      notification.warning({
        key: `wiki-missing-${noteId}`,
        message: `已关闭文档，仍有 ${missing.length} 个 wiki 链接未能匹配到文档`,
        description: wikiMissingDescription(missing),
        duration: 10,
        placement: "topRight",
      });
    };
  }, [noteId, notification]);

  // Ctrl+S / Cmd+S 保存：用 ref 避免 useEffect 每次渲染都 re-subscribe
  const saveRef = useRef<() => void>(() => {});
  saveRef.current = handleSave;
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (!activeRef.current) return;
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "s") {
        e.preventDefault();
        saveRef.current();
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  async function handleDelete() {
    try {
      await noteApi.delete(noteId);
      NOTE_DATA_CACHE.delete(noteId);
      // 文档已删除，卸载时的 wiki 未匹配提醒不再有意义
      unmatchedWikiRef.current = [];
      message.success("删除成功");
      useTabsStore.getState().closeTab(noteId);
      useAppStore.getState().bumpNotesRefresh();
      navigate("/notes");
    } catch (e) {
      message.error(String(e));
    }
  }

  /**
   * 打开历史版本。有未保存改动时先落一次库：否则在抽屉里恢复旧版后，
   * 编辑器里还没保存的改动会被新正文直接顶掉（而且它们从没进过快照）。
   */
  async function openHistory() {
    if (dirty) await handleSave(true);
    setHistoryOpen(true);
  }

  const handleSnapshotRestored = useCallback(
    (restored: string) => {
      setContent(restored);
      setDirty(false);
      patchCachedNote(noteId, { content: restored });
      // updated_at 等元信息也变了，顺手刷一次；失败不影响正文已恢复
      void noteApi.get(noteId).then((fresh) => {
        setNote(fresh);
        patchCachedNote(noteId, fresh);
      }).catch(() => {});
    },
    [noteId],
  );

  async function handleTogglePin() {
    try {
      const isPinned = await noteApi.togglePin(noteId);
      setNote((prev) => (prev ? { ...prev, is_pinned: isPinned } : prev));
      patchCachedNote(noteId, { is_pinned: isPinned });
      message.success(isPinned ? "已置顶" : "已取消置顶");
    } catch (e) {
      message.error(String(e));
    }
  }

  /**
   * T-003: 切换文档"隐藏"状态。
   * 隐藏后主界面看不到此文档，但保留在当前编辑器 tab 里以便继续编辑；
   * 取消隐藏立即回到普通可见态。
   */
  async function handleToggleHidden() {
    if (!note) return;
    const next = !note.is_hidden;
    try {
      await noteApi.setHidden(noteId, next);
      setNote((prev) => (prev ? { ...prev, is_hidden: next } : prev));
      patchCachedNote(noteId, { is_hidden: next });
      message.success(next ? "已隐藏（主界面不可见）" : "已取消隐藏");
    } catch (e) {
      message.error(String(e));
    }
  }

  /**
   * T-007: 切换文档加密态。
   *
   * 前置：vault 必须已解锁。未解锁时弹 unlock/setup Modal，解锁后用户需再点一次本按钮。
   *
   * 加密时：读当前 content → 后端调 vault 加密 → content 变成 "🔒 已加密..." 占位；
   * 取消加密时：后端解密得到原文并写回 content。
   * 加密/取消后都重新 loadNote() 拿最新态。
   */
  const [vaultModal, setVaultModal] = useState<{
    open: boolean;
    mode: "setup" | "unlock";
  }>({ open: false, mode: "unlock" });

  // keep-alive 后台 tab：切走后收起仅属于本页的浮层。
  // Antd Modal/Drawer/附件预览都会 portal 到 document.body，不跟随 display:none 隐藏，
  // 不收起就会悬浮在激活文档之上。
  useEffect(() => {
    if (active) return;
    setHistoryOpen(false);
    setSlideshowOpen(false);
    setAiDrawerOpen(false);
    setPdfPreviewOpen(false);
    setDisambigOpen(false);
    setVaultModal((s) => (s.open ? { ...s, open: false } : s));
    useAttachmentPreviewStore.getState().close();
    // 隐藏容器里的 contenteditable 若仍持有焦点，键盘输入会落到看不见的编辑器上
    const ae = document.activeElement as HTMLElement | null;
    if (ae && editorScrollElRef.current?.contains(ae)) ae.blur();
  }, [active]);
  /** 加密文档在保险库锁着时只显示解锁面板，不把占位符交给编辑器 */
  const [encLocked, setEncLocked] = useState(false);
  /** 本次打开保险库弹窗是否为了继续切换加密态（解锁成功后自动继续） */
  const vaultPendingToggleRef = useRef(false);

  /** vault 已就绪时真正执行加密 / 取消加密 */
  async function applyEncryptToggle() {
    if (!note) return;
    try {
      if (note.is_encrypted) {
        await vaultApi.disableEncrypt(noteId);
        message.success("已取消加密");
      } else {
        // 先把当前编辑器未保存的 content 落库，否则 encrypt_note 读到的是老内容
        if (dirty) await handleSave(true);
        await vaultApi.encryptNote(noteId);
        message.success("已加密（主界面将显示占位文本）");
      }
      // 重新拉文档以拿到最新 is_encrypted；解锁态下解密回明文继续显示
      const raw = await noteApi.get(noteId);
      let fresh = raw;
      let locked = false;
      if (raw.is_encrypted) {
        try {
          fresh = { ...raw, content: await vaultApi.decryptNote(noteId) };
        } catch {
          locked = true;
        }
      }
      setEncLocked(locked);
      savedRef.current = { title: fresh.title, content: fresh.content };
      setNote(fresh);
      patchCachedNote(noteId, fresh);
      setContent(fresh.content);
      setTitle(fresh.title);
      setDirty(false);
    } catch (e) {
      message.error(String(e));
    }
  }

  /** 加密文档被锁住时：先确认保险库状态，再弹解锁 / 首次设置 */
  async function handleUnlockEncrypted() {
    try {
      const vs = await vaultApi.status();
      setVaultModal({ open: true, mode: vs === "notset" ? "setup" : "unlock" });
    } catch (e) {
      message.error(`读取保险库状态失败：${e}`);
    }
  }

  async function handleToggleEncrypt() {
    if (!note) return;
    // 先确认 vault 状态
    let vs;
    try {
      vs = await vaultApi.status();
    } catch (e) {
      message.error(`读取 vault 状态失败：${e}`);
      return;
    }
    if (vs === "notset") {
      // 首次设置：设置成功后自动继续本次加密操作
      vaultPendingToggleRef.current = true;
      setVaultModal({ open: true, mode: "setup" });
      message.info("请先设置主密码，设置后将自动完成加密");
      return;
    }
    if (vs === "locked") {
      // 已设置但本会话未解锁：解锁成功后自动继续本次加密操作
      vaultPendingToggleRef.current = true;
      setVaultModal({ open: true, mode: "unlock" });
      return;
    }
    // unlocked
    await applyEncryptToggle();
  }

  /**
   * 点击正文里的相对文件链接（按当前文档源文件目录解析后的绝对路径）：
   * - Markdown / 文本 → 走「打开外部 md」流程（复用已导入文档或导入后跳转）
   * - 其它文件 → 交给系统默认程序打开
   */
  async function handleOpenLinkedFile(absPath: string) {
    try {
      if (isMarkdownLikeFile(absPath)) {
        await ensureSavedBeforeNavigate();
        const res = await importApi.openMarkdownFile(absPath);
        useAppStore.getState().bumpNotesRefresh();
        navigate(`/notes/${res.noteId}`);
      } else {
        await openPath(shellOpenablePath(absPath));
      }
    } catch (e) {
      message.error(`打开链接失败：${e}`);
    }
  }

  /** Ctrl/Cmd + 点击 [[标题]] 时跳转到对应文档 */
  async function handleWikiLinkClick(wikiTitle: string) {
    try {
      const results = await linkApi.searchTargets(wikiTitle, 20);
      const exactMatches = results.filter((item) => item.title === wikiTitle);

      // 精确命中 1 条：直接跳
      if (exactMatches.length === 1) {
        await ensureSavedBeforeNavigate();
        navigate(`/notes/${exactMatches[0].id}`);
        return;
      }

      // 精确命中多条：弹消歧 Modal
      if (exactMatches.length > 1) {
        const notes = await Promise.all(
          exactMatches.map((item) => noteApi.get(item.id).catch(() => null)),
        );
        const valid = notes.filter((n): n is Note => n !== null);
        if (valid.length === 1) {
          await ensureSavedBeforeNavigate();
          navigate(`/notes/${valid[0].id}`);
          return;
        }
        setDisambigTitle(wikiTitle);
        setDisambigItems(valid);
        setDisambigOpen(true);
        return;
      }

      // 无精确匹配但有模糊匹配：跳转相近的第一条
      if (results.length > 0) {
        await ensureSavedBeforeNavigate();
        navigate(`/notes/${results[0].id}`);
        message.info(`未找到同名文档，跳转到相近的「${results[0].title}」`);
        return;
      }

      message.warning(`未找到文档「${wikiTitle}」`);
    } catch (e) {
      message.error(`跳转失败: ${e}`);
    }
  }

  async function handleDisambigSelect(targetId: number) {
    setDisambigOpen(false);
    await ensureSavedBeforeNavigate();
    navigate(`/notes/${targetId}`);
  }

  async function handleOpenSourceFile() {
    try {
      const abs = await sourceFileApi.getAbsolutePath(noteId);
      if (!abs) {
        message.warning("原始文件丢失或未关联");
        return;
      }
      // PDF 用内置 iframe Modal 预览；其他类型（Word 等）用系统默认应用打开
      if (note?.source_file_type === "pdf") {
        setPdfPreviewUrl(convertFileSrc(abs));
        setPdfPreviewAbsPath(abs);
        setPdfPreviewOpen(true);
      } else {
        await openPath(shellOpenablePath(abs));
      }
    } catch (e) {
      message.error(`打开失败: ${e}`);
    }
  }

  async function handleExportNote() {
    const parentDir = await openDialog({
      directory: true,
      title: "选择导出目录",
    });
    if (!parentDir) return;
    try {
      const result = await exportApi.exportSingle(noteId, parentDir as string);
      // 通过 Modal.success 给两个明确的后续操作按钮
      Modal.success({
        title: "导出成功",
        content: (
          <div>
            <p style={{ marginBottom: 4 }}>
              {result.assets_copied > 0
                ? `已导出 .md 与 ${result.assets_copied} 个资产文件，目录：`
                : "已导出 .md，目录："}
            </p>
            <p style={{ fontFamily: "monospace", fontSize: 12, wordBreak: "break-all" }}>
              {result.root_dir}
            </p>
          </div>
        ),
        okText: "打开所在文件夹",
        onOk: () => revealItemInDir(result.root_dir).catch(() => {}),
        closable: true,
      });
    } catch (e) {
      message.error(`导出失败: ${e}`);
    }
  }

  /**
   * 导出用的自包含 HTML：优先取编辑器实时 DOM，保住标题自动编号 / callout /
   * mermaid 等只活在渲染层的内容。编辑器未就绪或生成失败时返回 undefined，
   * 后端会退回 Markdown 重渲（批量导出、弹窗初始化等场景）。
   */
  async function buildExportBodyHtml(): Promise<string | undefined> {
    if (!editorInstance) return undefined;
    try {
      return await editorDomToSelfContainedHtml(editorInstance, title);
    } catch (e) {
      console.warn("[export] 生成自包含 HTML 失败，退回 Markdown 渲染:", e);
      return undefined;
    }
  }

  /**
   * 导出用的结构化文档模型：editor.getJSON() + 标题自动编号。
   *
   * 标题编号只活在 ProseMirror decoration 里，JSON 本身没有；按 heading 顺序
   * 单独传给后端，由结构化渲染器补到标题文本前。
   */
  function buildExportBodyJson():
    | { doc: Record<string, unknown>; headingNumbers: string[] }
    | undefined {
    if (!editorInstance) return undefined;
    try {
      return {
        doc: editorInstance.getJSON() as Record<string, unknown>,
        headingNumbers: getHeadingNumberEntries(editorInstance.state).map(
          (entry) => entry.label ?? "",
        ),
      };
    } catch (e) {
      console.warn("[export] 生成结构化 JSON 失败，退回 HTML / Markdown:", e);
      return undefined;
    }
  }

  /** Word 引擎提示：结构化导出最一致，转换器次之，内置生成器会简化复杂版式。 */
  function wordEngineHint(engine: WordExportResult["engine"]): string {
    if (engine === "structured") {
      return "按编辑器文档模型结构化生成，标题/列表/表格/代码块与复杂版式一致性更高";
    }
    return engine === "converter"
      ? "使用本机 Office / WPS / LibreOffice 转换，版式保真度较高"
      : "未检测到 Office / WPS / LibreOffice，已使用内置生成器（复杂版式可能简化）";
  }

  /** T-020: 导出为 Word (.docx) — 用 save dialog 选最终文件路径 */
  async function handleExportWord() {
    const safeName = title.replace(/[/\\:*?"<>|]/g, "_").trim() || "未命名";
    const filePath = await save({
      defaultPath: `${safeName}.docx`,
      filters: [{ name: "Word", extensions: ["docx"] }],
    });
    if (!filePath) return;
    // 实时 DOM 内嵌图片/附件需要时间，先给 loading 再生成
    const hideLoading = message.loading("正在生成 Word…", 0);
    try {
      // 结构化 JSON 优先（含复杂版式）；HTML 作为后端回退（转换器路径）保留。
      const bodyJson = buildExportBodyJson();
      const bodyHtml = await buildExportBodyHtml();
      const result = await exportApi.exportSingleToWord(
        noteId,
        filePath,
        bodyHtml,
        bodyJson?.doc,
        bodyJson?.headingNumbers,
      );
      hideLoading();
      const parts = [
        `嵌入图片 ${result.imagesEmbedded} 张`,
        result.imagesMissing > 0 ? `${result.imagesMissing} 张缺失，已用占位符替代` : "",
        result.attachmentsInlined > 0 ? `内嵌附件 ${result.attachmentsInlined} 个` : "",
        result.attachmentsCopied > 0
          ? `附件 ${result.attachmentsCopied} 个（已放到同名 .attachments 文件夹）`
          : "",
      ].filter(Boolean);
      Modal.success({
        title: "导出 Word 成功",
        content: (
          <div>
            <p style={{ marginBottom: 4 }}>{parts.join("，")}，文件：</p>
            <p style={{ marginBottom: 4, fontSize: 12, color: token.colorTextSecondary }}>
              {wordEngineHint(result.engine)}
            </p>
            <p style={{ fontFamily: "monospace", fontSize: 12, wordBreak: "break-all" }}>
              {result.filePath}
            </p>
          </div>
        ),
        okText: "打开所在文件夹",
        onOk: () => revealItemInDir(result.filePath).catch(() => {}),
        closable: true,
      });
    } catch (e) {
      hideLoading();
      message.error(`导出 Word 失败: ${e}`);
    }
  }

  /** T-020: 导出为 HTML — 单文件，图片内嵌 base64，可独立分享 */
  async function handleExportHtml() {
    const safeName = title.replace(/[/\\:*?"<>|]/g, "_").trim() || "未命名";
    let hideLoading: (() => void) | null = null;
    try {
      // save() 也放进 try：对话框插件调用失败（权限/窗口异常）时若不捕获，
      // Promise 拒绝会被吞掉，用户看到的就是「点了没反应」。
      const filePath = await save({
        defaultPath: `${safeName}.html`,
        filters: [{ name: "HTML", extensions: ["html", "htm"] }],
      });
      if (!filePath) return;
      // 与 Word 相同：实时 DOM 才能保住标题编号 / callout / mermaid
      hideLoading = message.loading("正在生成 HTML…", 0);
      const bodyHtml = await buildExportBodyHtml();
      const result = await exportApi.exportSingleToHtml(noteId, filePath, bodyHtml);
      Modal.success({
        title: "导出 HTML 成功",
        content: (
          <div>
            <p style={{ marginBottom: 4 }}>
              {`内嵌图片 ${result.imagesInlined} 张` +
                (result.imagesMissing > 0
                  ? `（${result.imagesMissing} 张缺失）`
                  : "")}
              {result.attachmentsInlined > 0
                ? `，内嵌附件 ${result.attachmentsInlined} 个`
                : ""}
              ，文件：
            </p>
            <p style={{ fontFamily: "monospace", fontSize: 12, wordBreak: "break-all" }}>
              {result.filePath}
            </p>
          </div>
        ),
        okText: "打开所在文件夹",
        onOk: () => revealItemInDir(result.filePath).catch(() => {}),
        closable: true,
      });
    } catch (e) {
      message.error(`导出 HTML 失败: ${e}`);
    } finally {
      hideLoading?.();
    }
  }

  /** R-005 导出为 PDF（旧版排版）— 复用 HTML 渲染管线，iframe 拉起系统打印对话框后另存为 PDF。 */
  async function handleExportPdf() {
    const hide = message.loading("正在准备 PDF 打印…", 0);
    try {
      const html = await exportApi.renderHtmlForPdf(noteId);
      hide();
      message.info("请在打印对话框中选择「另存为 PDF」", 3);
      const safeName = title.replace(/[/\\:*?"<>|]/g, "_").trim() || "未命名";
      await printHtmlAsPdf(html, safeName);
    } catch (e) {
      hide();
      message.error(`导出 PDF 失败: ${e}`);
    }
  }

  /** 导出为 EPUB 3：正文走 markdown 重渲，公式转 MathML，图片拆成独立资源 */
  async function handleExportEpub() {
    const safeName = title.replace(/[/\\:*?"<>|]/g, "_").trim() || "未命名";
    let hideLoading: (() => void) | null = null;
    try {
      const filePath = await save({
        defaultPath: `${safeName}.epub`,
        filters: [{ name: "EPUB", extensions: ["epub"] }],
      });
      if (!filePath) return;
      hideLoading = message.loading("正在生成 EPUB…", 0);
      const result = await exportApi.exportSingleToEpub(noteId, filePath);
      const parts = [
        `${result.chapters} 章`,
        result.imagesEmbedded > 0 ? `图片 ${result.imagesEmbedded} 张` : "",
        result.mathConverted > 0 ? `公式 ${result.mathConverted} 个` : "",
        result.mathFailed > 0 ? `${result.mathFailed} 个公式降级为文本` : "",
        result.imagesMissing > 0 ? `${result.imagesMissing} 张图片缺失` : "",
      ].filter(Boolean);
      Modal.success({
        title: "导出 EPUB 成功",
        content: (
          <div>
            <p style={{ marginBottom: 4 }}>{parts.join("，")}，文件：</p>
            <p style={{ fontFamily: "monospace", fontSize: 12, wordBreak: "break-all" }}>
              {result.filePath}
            </p>
          </div>
        ),
        okText: "打开所在文件夹",
        onOk: () => revealItemInDir(result.filePath).catch(() => {}),
        closable: true,
      });
    } catch (e) {
      message.error(`导出 EPUB 失败: ${e}`);
    } finally {
      hideLoading?.();
    }
  }

  /**
   * 延迟到菜单关闭动画结束后再执行动作。
   *
   * 原生保存 / 打印对话框会暂停 WebView 的合成动画：若在菜单 leave 动画
   * 尚未结束时同步打开，rc-motion 永远收不到 animationend，菜单 DOM 会
   * 永久停在 `pointer-events: none` 的关闭态（表现为「点一次之后菜单再也点不动」）。
   */
  function runAfterMenuClose(fn: () => void) {
    setTimeout(fn, 250);
  }

  /** R-005b 打印 / 打印成 PDF（所见即所得）：编辑器实时 DOM → 系统打印对话框。 */
  async function handlePrint() {
    if (!editorInstance) {
      message.warning(
        viewMode === "source"
          ? "源码模式下无法所见即所得打印，请先退出源码模式"
          : "编辑器尚未就绪，请稍候再试",
      );
      return;
    }
    // 图多的文档内嵌资源要走几秒到几十秒，用可更新的 loading 报进度
    const KEY = "kb-print-progress";
    message.open({
      key: KEY,
      type: "loading",
      content: "正在准备打印…",
      duration: 0,
    });
    let skipped = 0;
    try {
      await printEditorContent(editorInstance, title, (p) => {
        if (p.phase === "images" && p.total > 0) {
          message.open({
            key: KEY,
            type: "loading",
            content: `正在内嵌图片 ${p.current}/${p.total}…`,
            duration: 0,
          });
        } else if (p.phase === "attachments" && p.total > 0) {
          message.open({
            key: KEY,
            type: "loading",
            content: "正在内嵌附件…",
            duration: 0,
          });
        } else if (p.phase === "done") {
          skipped = p.skipped ?? 0;
          message.open({
            key: KEY,
            type: "loading",
            content: "正在生成打印文档…",
            duration: 0,
          });
        }
      });
      message.destroy(KEY);
      message.info("请在打印对话框中选择打印机，或「另存为 PDF」", 3);
      if (skipped > 0) {
        message.warning(
          `有 ${skipped} 个图片/附件体积过大未内嵌，打印结果可能缺失`,
          5,
        );
      }
    } catch (e) {
      message.destroy(KEY);
      message.error(`打印失败: ${e}`);
    }
  }

  /** #12 复制为 Word：把当前文档复制成富文本（图片内嵌），可直接粘贴到 Word / WPS。 */
  async function handleCopyForWord() {
    if (!editorInstance) {
      message.warning(
        viewMode === "source"
          ? "源码模式下无法复制为富文本，请先退出源码模式"
          : "编辑器尚未就绪，请稍候再试",
      );
      return;
    }
    const hide = message.loading("正在复制为富文本…", 0);
    try {
      await copyEditorContentForWord(editorInstance, title);
      hide();
      message.success("已复制为富文本，可直接粘贴到 Word / WPS / 邮件");
    } catch (e) {
      hide();
      message.error(`复制失败: ${e}`);
    }
  }

  async function handleTagsChange(newTagIds: number[]) {
    const currentIds = noteTags.map((t) => t.id);
    const toAdd = newTagIds.filter((id) => !currentIds.includes(id));
    const toRemove = currentIds.filter((id) => !newTagIds.includes(id));

    try {
      for (const tagId of toAdd) {
        await tagApi.addToNote(noteId, tagId);
      }
      for (const tagId of toRemove) {
        await tagApi.removeFromNote(noteId, tagId);
      }
      // 刷新文档标签
      const updatedTags = await tagApi.getNoteTags(noteId);
      setNoteTags(updatedTags);
    } catch (e) {
      message.error(String(e));
    }
  }

  /** 调整单个标签的颜色（点击 tag chip 弹 Popover 触发） */
  async function handleChangeTagColor(tagId: number, color: string | null) {
    try {
      await tagApi.setColor(tagId, color);
      // 本地立即更新当前文档的标签显示，避免等 refresh
      setNoteTags((prev) =>
        prev.map((t) => (t.id === tagId ? { ...t, color } : t)),
      );
      setAllTags((prev) =>
        prev.map((t) => (t.id === tagId ? { ...t, color } : t)),
      );
      // 通知标签页等其他消费者刷新
      useAppStore.getState().bumpTagsRefresh();
    } catch (e) {
      message.error(String(e));
    }
  }

  /** 在编辑器里直接创建新标签并挂到当前文档 */
  async function handleCreateTag(name: string) {
    const trimmed = name.trim();
    if (!trimmed) return;
    // 同名已存在 → 直接复用（不重复创建）
    const existing = allTags.find((t) => t.name === trimmed);
    try {
      const tag = existing ?? (await tagApi.create(trimmed));
      if (!existing) {
        setAllTags((prev) => [...prev, tag]);
        // 通知其他消费者（标签页/其他编辑器 tab）刷新标签列表
        useAppStore.getState().bumpTagsRefresh();
      }
      await tagApi.addToNote(noteId, tag.id);
      const updatedTags = await tagApi.getNoteTags(noteId);
      setNoteTags(updatedTags);
      message.success(existing ? `已添加「${trimmed}」` : `已创建并添加「${trimmed}」`);
    } catch (e) {
      message.error(String(e));
    }
  }

  async function handleFolderChange(folderId: number | null) {
    try {
      await noteApi.moveToFolder(noteId, folderId);
      setNote((prev) => (prev ? { ...prev, folder_id: folderId } : prev));
      patchCachedNote(noteId, { folder_id: folderId });
      // 通知侧边栏 NotesPanel 重拉「未分类」+「目标文件夹」文档列表，
      // 否则在编辑器里改完目录，左侧侧边栏对应位置不会出现这条文档
      useAppStore.getState().bumpNotesRefresh();
      useAppStore.getState().bumpFoldersRefresh();
      message.success("已移动");
    } catch (e) {
      message.error(String(e));
    }
  }

  function handleTitleChange(val: string) {
    // 切文档过渡期（编辑器仍显示上一篇）不接受写入，避免把旧内容记到新 id
    if (ownedNoteIdRef.current !== noteId) return;
    setTitle(val);
    // 只和"已落库版本"比较：blur / 打开思维导图时的无改动回传不应点亮"未保存"
    const nextDirty = val.trim() !== savedRef.current.title;
    setDirty(nextDirty);
    setTabDirty(noteId, nextDirty);
    updateTabTitle(noteId, val || "未命名");
  }

  function handleContentChange(val: string) {
    if (ownedNoteIdRef.current !== noteId) return;
    setContent(val);
    const nextDirty = val !== savedRef.current.content;
    setDirty(nextDirty);
    setTabDirty(noteId, nextDirty);
  }

  // 只有「还没显示过任何文档」时才整页 Spin；切 tab 时保持编辑器挂载，
  // 避免卸载重建（Markdown 重新解析、NodeView/archify 重挂、滚动位置丢失）。
  if (loading && !note) {
    return (
      <div className="editor-page">
        <div className="flex items-center justify-center flex-1">
          <Spin size="large" />
        </div>
      </div>
    );
  }

  return (
    <div className="editor-page">
      {/* 顶部工具栏 */}
      <div className="editor-topbar">
        {/* 用普通 flex 容器而非 Space：Space 的 .ant-space-item 默认可收缩，
            窗口变窄时「更新于 20 分钟前」会被压成一字一行的竖排。
            这里让保存胶囊不收缩，只有时间文本可截断。 */}
        <div className="editor-topbar__left">
          {loading && note && (
            <Spin size="small" style={{ marginRight: 8 }} />
          )}
          {note && (
            <Text
              type="secondary"
              className="editor-topbar__meta"
              title={`最后更新：${new Date(note.updated_at).toLocaleString("zh-CN")}`}
            >
              更新于 {relativeTime(note.updated_at)}
            </Text>
          )}
          {/* 常驻保存状态胶囊：toast 一闪就没，回头看不出存没存上。
              优先级 保存中 > 保存失败 > 未保存 > 已保存 */}
          {saving ? (
            <span className="kb-saved is-saving">
              <Text>保存中…</Text>
            </span>
          ) : saveError ? (
            <Tooltip title={`${saveError}（点击重试）`}>
              <span
                className="kb-saved is-error"
                style={{ cursor: "pointer" }}
                onClick={() => void handleSave()}
              >
                <Text type="danger">保存失败</Text>
              </span>
            </Tooltip>
          ) : dirty ? (
            <Tooltip
              title={
                notesConfig.auto_save_enabled
                  ? "停止输入片刻即自动保存；也可按 Ctrl+S 立即保存"
                  : "按 Ctrl+S 保存。自动保存已关闭，可在模块设置 → 自动保存里开启"
              }
            >
              <span className="kb-saved is-dirty">
                <Text>未保存</Text>
              </span>
            </Tooltip>
          ) : (
            <Tooltip
              title={
                notesConfig.auto_save_enabled
                  ? "停止输入片刻即自动保存，可在模块设置 → 自动保存里调整延迟"
                  : "自动保存已关闭，按 Ctrl+S 保存"
              }
            >
              <span className="kb-saved">
                <Text>已保存</Text>
              </span>
            </Tooltip>
          )}
        </div>
        <Space align="center" size={2} className="editor-topbar__right">
          <Segmented
            size="small"
            value={viewMode}
            onChange={(v) => changeViewMode(v as "edit" | "read" | "source")}
            options={[
              {
                value: "edit",
                icon: <Pencil size={15} />,
                tooltip: "编辑模式",
              },
              {
                value: "read",
                icon: <BookOpen size={15} />,
                tooltip: "阅读模式（只读预览）",
              },
              {
                value: "source",
                icon: <Code size={15} />,
                tooltip: "源码模式（Markdown 原文）",
              },
            ]}
          />
          <Tooltip title={focusMode ? "退出专注模式 (Esc)" : "专注模式 (F11)"}>
            <Button
              icon={focusMode ? <Minimize2 size={16} /> : <Maximize2 size={16} />}
              onClick={() => setFocusMode(!focusMode)}
            />
          </Tooltip>
          <Tooltip title="历史版本（保存 / 同步覆盖前会自动留底）">
            <Button
              icon={<History size={16} />}
              onClick={() => void openHistory()}
            />
          </Tooltip>
          <Tooltip title="幻灯片演示（用 --- 分页）">
            <Button
              icon={<Presentation size={16} />}
              onClick={() => setSlideshowOpen(true)}
            />
          </Tooltip>
          <Tooltip title={note?.is_pinned ? "取消置顶" : "置顶"}>
            <Button
              type={note?.is_pinned ? "primary" : "default"}
              icon={<Pin size={16} />}
              onClick={handleTogglePin}
            />
          </Tooltip>
          <Tooltip
            title={
              note?.is_hidden
                ? "取消隐藏（回到主列表）"
                : "隐藏此文档（主列表/搜索/图谱不可见）"
            }
          >
            <Button
              type={note?.is_hidden ? "primary" : "default"}
              icon={note?.is_hidden ? <EyeOff size={16} /> : <Eye size={16} />}
              onClick={handleToggleHidden}
            />
          </Tooltip>
          <Tooltip
            title={
              note?.is_encrypted
                ? "取消加密（恢复为普通文档）"
                : "加密此文档（需先设置并解锁主密码）"
            }
          >
            <Button
              type={note?.is_encrypted ? "primary" : "default"}
              icon={note?.is_encrypted ? <Lock size={16} /> : <Unlock size={16} />}
              onClick={handleToggleEncrypt}
            />
          </Tooltip>
          <Tooltip title={outlineVisible ? "隐藏大纲" : "显示大纲"}>
            <Button
              type={effectiveOutlineVisible ? "primary" : "default"}
              icon={<ListTree size={16} />}
              onClick={toggleOutline}
            />
          </Tooltip>
          <Tooltip title="思维导图（全图页面）">
            <Button
              icon={<Sparkles size={16} />}
              onClick={async () => {
                if (!Number.isFinite(noteId)) return;
                if (dirty) await handleSave(true);
                navigate(`/mindmap?note=${noteId}`);
              }}
            />
          </Tooltip>
          <Tooltip title="文档图谱（独立页面）">
            <Button
              icon={<GitBranch size={16} />}
              onClick={async () => {
                if (!Number.isFinite(noteId)) return;
                if (dirty) await handleSave(true);
                navigate(`/graph?note=${noteId}`);
              }}
            />
          </Tooltip>
          <Tooltip title="框图（独立页面）">
            <Button
              icon={<Network size={16} />}
              onClick={async () => {
                if (!Number.isFinite(noteId)) return;
                if (dirty) await handleSave(true);
                navigate(`/archify?note=${noteId}`);
              }}
            />
          </Tooltip>
          {/* popout 窗口里再点这个按钮没有意义（同 id 只会前置已存在窗口），直接隐藏 */}
          {!IS_POPOUT_WINDOW && (
            <Tooltip title="新窗口打开">
              <Button
                icon={<ExternalLink size={16} />}
                onClick={async () => {
                  if (!noteId) return;
                  // 弹新窗口前先把未保存内容落库，避免 pop-out 看到老版本
                  if (dirty) await handleSave(true);
                  try {
                    await noteApi.openInNewWindow(noteId);
                  } catch (e) {
                    message.error(`打开新窗口失败：${e}`);
                  }
                }}
              />
            </Tooltip>
          )}
          <Tooltip
            title={
              backlinks.length > 0
                ? `${backlinks.length} 条反向链接 — 点击滚动到底部查看`
                : "反向链接（暂无）— 点击查看说明"
            }
          >
            <Badge
              count={backlinks.length}
              size="small"
              offset={[-2, 2]}
              color={backlinks.length > 0 ? undefined : "var(--kb-border)"}
            >
              <Button
                icon={<Link2 size={16} />}
                onClick={() => {
                  document
                    .getElementById("backlinks-panel")
                    ?.scrollIntoView({ behavior: "smooth", block: "start" });
                }}
              />
            </Badge>
          </Tooltip>
          <Tooltip
            title={
              saving
                ? "正在保存…"
                : dirty
                  ? notesConfig.auto_save_enabled
                    ? "保存更改 (Ctrl+S) — 自动保存已开启"
                    : "保存更改 (Ctrl+S)"
                  : "已保存，没有待保存的更改"
            }
          >
            <Button
              type="primary"
              icon={<Save size={16} />}
              loading={saving}
              onClick={() => handleSave()}
              disabled={!dirty}
            />
          </Tooltip>
          {note?.source_file_path && (
            <Tooltip
              title={
                note?.source_file_type === "pdf"
                  ? "查看原始 PDF"
                  : `用系统默认应用打开原始文件${
                      note?.source_file_type ? `（.${note.source_file_type}）` : ""
                    }`
              }
            >
              <Button
                icon={<FileTextIcon size={16} />}
                onClick={handleOpenSourceFile}
              />
            </Tooltip>
          )}
          {/* T-020 导出按钮：默认导出 Markdown；右侧下拉可选 Word / HTML */}
          <Space.Compact>
            <Tooltip title="导出为 Markdown">
              <Button
                icon={<Share size={16} />}
                onClick={handleExportNote}
              />
            </Tooltip>
            <Dropdown
              trigger={["click"]}
              menu={{
                items: [
                  {
                    key: "md",
                    label: "导出为 Markdown",
                    onClick: () => runAfterMenuClose(() => void handleExportNote()),
                  },
                  {
                    key: "docx",
                    label: "导出为 Word (.docx)",
                    onClick: () => runAfterMenuClose(() => void handleExportWord()),
                  },
                  {
                    key: "copy-word",
                    label: "复制为 Word（富文本，可直接粘贴）",
                    onClick: () =>
                      runAfterMenuClose(() => void handleCopyForWord()),
                  },
                  {
                    key: "html",
                    label: "导出为 HTML (单文件)",
                    onClick: () => runAfterMenuClose(() => void handleExportHtml()),
                  },
                  {
                    key: "epub",
                    label: "导出为 EPUB (.epub)",
                    onClick: () => runAfterMenuClose(() => void handleExportEpub()),
                  },
                  { type: "divider" },
                  {
                    key: "print",
                    label: "打印 / 打印成 PDF（所见即所得）",
                    icon: <Printer size={14} />,
                    onClick: () => runAfterMenuClose(() => void handlePrint()),
                  },
                  {
                    key: "pdf",
                    label: "导出为 PDF (旧版排版)",
                    onClick: () => runAfterMenuClose(() => void handleExportPdf()),
                  },
                ],
              }}
            >
              <Button icon={<ChevronDown size={14} />} title="更多导出格式" />
            </Dropdown>
          </Space.Compact>
          <Tooltip title="AI 助手">
            <Button
              icon={<Bot size={16} />}
              onClick={async () => {
                // 先确保未保存内容已落库，否则 AI 拿到的还是老正文
                if (dirty) await handleSave(true);
                setAiSelection(undefined);
                setAiDrawerOpen(true);
              }}
            />
          </Tooltip>
          <Tooltip title="删除此文档">
            <Popconfirm
              title="确认删除此文档？"
              okText="删除"
              cancelText="取消"
              onConfirm={handleDelete}
            >
              <Button danger icon={<Trash2 size={16} />} />
            </Popconfirm>
          </Tooltip>
        </Space>
      </div>

      {/* 编辑器主体容器（图谱/思维导图/框图均改为独立页面） */}
      <div
        style={{
          flex: 1,
          display: "flex",
          flexDirection: "row",
          minHeight: 0,
          overflow: "hidden",
        }}
      >
      {/* 可滚动的编辑主体 */}
      <div
        className="editor-body editor-body--scroll-main"
        ref={bindEditorBody}
        data-outline={effectiveOutlineVisible ? "on" : undefined}
        data-outline-pos={outlinePosition}
        style={{
          flex: 1,
          minWidth: 0,
          ...(effectiveOutlineVisible && {
            // 覆盖 CSS 里固定的 200px，并按大纲位置排轨道：
            // 右侧 = 正文 | 6px 分隔 | 大纲；左侧 = 大纲 | 6px 分隔 | 正文
            gridTemplateColumns:
              outlinePosition === "left"
                ? `${outlineWidth}px 6px minmax(0, 1fr)`
                : `minmax(0, 1fr) 6px ${outlineWidth}px`,
          }),
        }}
      >
        <div className="editor-main-col" ref={bindEditorScroll}>
        {/* 工具栏吸顶槽位：编辑器内的工具栏 portal 到这里 */}
        <div className="editor-toolbar-slot" ref={bindToolbarSlot} />
        <div className="editor-content-area">
          {/* 标题：用 position:relative 父级 + 绝对定位 mic / clear 模拟 suffix。
              不直接用 antd Input.suffix / allowClear——两者都会包一层
              .ant-input-affix-wrapper 把 borderless 大标题撑成白底大框。 */}
          <div style={{ position: "relative" }}>
            <Input.TextArea
              value={title}
              onChange={(e) => handleTitleChange(e.target.value)}
              readOnly={loading}
              placeholder="文档标题"
              variant="borderless"
              className="editor-title"
              autoSize={{ minRows: 1, maxRows: 6 }}
              onKeyDown={(e) => {
                // 标题是单行语义：Enter 不插入换行，长标题仅靠自动折行显示
                if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                  e.preventDefault();
                }
              }}
              style={{ paddingRight: 64 }}
            />
            <div
              style={{
                position: "absolute",
                right: 4,
                top: 14,
                display: "flex",
                alignItems: "center",
                gap: 6,
              }}
            >
              {title && (
                // 与 antd allowClear 视觉一致：CloseCircleFilled 灰色实心圆 ×，hover 加深
                <CloseCircleFilled
                  onClick={() => handleTitleChange("")}
                  title="清空"
                  style={{
                    cursor: "pointer",
                    fontSize: 14,
                    color: "rgba(0, 0, 0, 0.25)",
                    transition: "color 0.2s",
                  }}
                  onMouseEnter={(e) => {
                    (e.currentTarget as unknown as HTMLElement).style.color =
                      "rgba(0, 0, 0, 0.45)";
                  }}
                  onMouseLeave={(e) => {
                    (e.currentTarget as unknown as HTMLElement).style.color =
                      "rgba(0, 0, 0, 0.25)";
                  }}
                />
              )}
              <MicButton
                stripTrailingPunctuation
                onTranscribed={(text) =>
                  handleTitleChange(title ? `${title} ${text}` : text)
                }
              />
            </div>
          </div>

          {/* 文件夹 + 标签元数据 */}
          <div className="editor-meta">
            <MetaBar
              noteTags={noteTags}
              allTags={allTags}
              folders={folders}
              folderId={note?.folder_id ?? null}
              onTagsChange={handleTagsChange}
              onFolderChange={handleFolderChange}
              onCreateTag={handleCreateTag}
              onChangeTagColor={handleChangeTagColor}
              tagsReadOnly={tagsReadOnly}
              tagsReadOnlyHint={tagsReadOnlyHint}
            />
          </div>

          {/* 内容编辑区 */}
          {encLocked ? (
            <div className="flex flex-col items-center justify-center gap-3 py-24">
              <Lock size={36} strokeWidth={1.6} style={{ opacity: 0.7 }} />
              <div style={{ fontSize: 15, fontWeight: 500 }}>这篇文档已加密</div>
              <div style={{ fontSize: 12, opacity: 0.6 }}>
                输入主密码解锁后即可查看和编辑，本次运行期间保持解锁
              </div>
              <Button type="primary" icon={<Unlock size={14} />} onClick={handleUnlockEncrypted}>
                解锁查看
              </Button>
            </div>
          ) : viewMode === "source" ? (
            <div style={{ padding: "8px 0" }}>
              <MarkdownSourceEditor value={content} onChange={handleContentChange} />
            </div>
          ) : (
            <TiptapEditor
              content={content}
              onChange={handleContentChange}
              placeholder="开始写点什么..."
              noteId={noteId}
              readOnly={viewMode === "read" || loading}
              toolbarSlot={toolbarSlotEl}
              sourceFilePath={note?.source_file_path ?? null}
              onOpenLinkedFile={handleOpenLinkedFile}
              onWikiLinkClick={handleWikiLinkClick}
              onAskAi={(selected) => {
                // 选段触发 → 选段挂到抽屉的"引用 chip"，输入框留空给用户写问题
                setAiSelection(selected);
                setAiDrawerOpen(true);
              }}
              onEditorReady={handleEditorReady}
              // 文档正文底部不再重复显示字数/字符/阅读时长：
              // 字数统计已挪到顶部 MetaBar（可在模块设置里开关），
              // 字符 / 阅读时长由页面底部状态栏显示
              showFooterStats={false}
              onStats={setEditorStats}
            />
          )}

          {/* 反向链接 */}
          <BacklinksPanel
            backlinks={backlinks}
            onNavigate={async (id) => {
              await ensureSavedBeforeNavigate();
              navigate(`/notes/${id}`);
            }}
          />
        </div>
        </div>

        {/* 大纲左侧拖拽分隔条：6px 宽，col-resize；与思维导图分隔条同模式：
            mousedown 进入拖拽态 → 全局 mousemove 调宽 → mouseup 解绑落库 */}
        {effectiveOutlineVisible && (
          <div
            role="separator"
            aria-orientation="vertical"
            aria-label="拖动调整大纲宽度（双击还原默认）"
            className="editor-outline-splitter"
            onMouseDown={(e) => {
              e.preventDefault();
              outlineDragRef.current = {
                startX: e.clientX,
                startWidth: outlineWidth,
                latest: outlineWidth,
              };
              const handleMove = (ev: MouseEvent) => {
                const ref = outlineDragRef.current;
                if (!ref) return;
                // 大纲在右：鼠标向左（X 减小）变宽；大纲在左：鼠标向右变宽
                const delta =
                  outlinePosition === "left"
                    ? ev.clientX - ref.startX
                    : ref.startX - ev.clientX;
                const next = Math.max(160, Math.min(480, ref.startWidth + delta));
                ref.latest = next;
                setOutlineWidth(next);
              };
              const handleUp = () => {
                window.removeEventListener("mousemove", handleMove);
                window.removeEventListener("mouseup", handleUp);
                const ref = outlineDragRef.current;
                if (ref) {
                  localStorage.setItem("editor.outlineWidth", String(ref.latest));
                  outlineDragRef.current = null;
                }
              };
              window.addEventListener("mousemove", handleMove);
              window.addEventListener("mouseup", handleUp);
            }}
            onDoubleClick={() => {
              setOutlineWidth(OUTLINE_DEFAULT_WIDTH);
              localStorage.setItem(
                "editor.outlineWidth",
                String(OUTLINE_DEFAULT_WIDTH),
              );
            }}
          />
        )}

        {/* 右侧大纲面板：sticky 跟随滚动；用户偏好关闭 / 思维导图打开 时自隐 */}
        {effectiveOutlineVisible && (
          <aside className="editor-outline-aside" data-outline-pos={outlinePosition}>
            <EditorOutline
              editor={editorInstance}
              scrollRoot={editorScrollEl}
              onHide={toggleOutline}
            />
          </aside>
        )}
      </div>

      </div>

      {/* 底部状态栏：常驻页面底部，不随正文滚动。
          放在横向分栏容器**之外** —— 内容区有 40vh padding-bottom，挂在里面
          会被推到离视觉底部很远的地方。大纲列宽 + 6px 分隔条通过 outlineSpace
          让位，左右沿与正文卡片对齐。 */}
      <LinkStatusBar
        variant="statusbar"
        leading={
          <>
            <span className="kb-sb-mode">
              {viewMode === "source" ? "源码" : viewMode === "read" ? "阅读" : "富文本"}
            </span>
            {note && (
              <span>
                {note.created_at?.slice(0, 10)} 创建 · {relativeTime(note.updated_at)} 修改
              </span>
            )}
          </>
        }
        trailing={
          viewMode === "source" ? (
            <>
              {notesConfig.show_word_count && (
                <EditorStats text={content} variant="statusbar" />
              )}
              {sourceStats && (
                <>
                  <span>{sourceStats.chars.toLocaleString()} 字符</span>
                  <span>约 {sourceStats.readMinutes} min</span>
                </>
              )}
            </>
          ) : (
            <>
              {notesConfig.show_word_count &&
                (editorInstance ? (
                  <EditorStats editor={editorInstance} variant="statusbar" />
                ) : (
                  <span>{editorStats?.words.toLocaleString() ?? 0} 字</span>
                ))}
              {editorStats && (
                <>
                  <span>{editorStats.chars.toLocaleString()} 字符</span>
                  <span>约 {editorStats.readingTime}</span>
                </>
              )}
            </>
          )
        }
        noteId={Number.isFinite(noteId) ? noteId : undefined}
        refreshKey={linkRefreshTick}
        outlineSpace={effectiveOutlineVisible ? outlineWidth + 6 : 0}
        outlinePos={effectiveOutlineVisible ? outlinePosition : undefined}
        onNavigate={async (id) => {
          await ensureSavedBeforeNavigate();
          navigate(`/notes/${id}`);
        }}
      />

      {/* 历史版本抽屉：开过一次才挂载，没点过的用户不用为它买单 */}
      {historyOpen && (
        <NoteSnapshotDrawer
          open={historyOpen}
          onClose={() => setHistoryOpen(false)}
          noteId={noteId}
          onRestored={handleSnapshotRestored}
        />
      )}

      {/* 幻灯片演示：fixed 全屏覆盖，按 --- 分页 */}
      <SlideshowView
        open={slideshowOpen}
        onClose={() => setSlideshowOpen(false)}
        html={content}
        title={title}
        sourceFilePath={note?.source_file_path ?? null}
        onOpenLinkedFile={handleOpenLinkedFile}
      />

      {/* PDF 原文件预览 */}
      <Modal
        open={pdfPreviewOpen}
        title={
          <div
            className="flex items-center justify-between"
            style={{ paddingRight: 32, gap: 8 }}
          >
            <span className="truncate" style={{ minWidth: 0 }}>
              {note?.title ? `${note.title} · 原始 PDF` : "原始 PDF"}
            </span>
            <Space size={4}>
              <Tooltip
                title={pdfPreviewMaximized ? "还原窗口" : "最大化"}
              >
                <Button
                  size="small"
                  type="text"
                  icon={
                    pdfPreviewMaximized ? (
                      <Minimize2 size={14} />
                    ) : (
                      <Maximize2 size={14} />
                    )
                  }
                  onClick={() => setPdfPreviewMaximized((v) => !v)}
                />
              </Tooltip>
              {/*
                兜底按钮：部分 WebView2（较老版本 / 更严格的 CSP 配置）会拦截
                iframe 加载 asset: 协议并显示"已阻止此内容"。点这个按钮可
                立即切到系统 PDF 阅读器，避免卡在空白页。
              */}
              <Button
                size="small"
                icon={<FolderOpen size={14} />}
                onClick={async () => {
                  if (!pdfPreviewAbsPath) return;
                  try {
                    await openPath(pdfPreviewAbsPath);
                    setPdfPreviewOpen(false);
                  } catch (e) {
                    message.error(`打开失败: ${e}`);
                  }
                }}
              >
                用系统应用打开
              </Button>
            </Space>
          </div>
        }
        footer={null}
        onCancel={() => {
          setPdfPreviewOpen(false);
          // 下次打开回到默认"大窗口"态，避免总是全屏打扰
          setPdfPreviewMaximized(false);
        }}
        width={pdfPreviewMaximized ? "100vw" : "85vw"}
        style={
          pdfPreviewMaximized
            ? { top: 0, paddingBottom: 0, maxWidth: "100vw", margin: 0 }
            : { top: 30 }
        }
        styles={{
          body: {
            padding: 0,
            height: pdfPreviewMaximized ? "calc(100vh - 56px)" : "78vh",
          },
        }}
        destroyOnHidden
      >
        {pdfPreviewUrl && (
          <iframe
            src={pdfPreviewUrl}
            title="PDF 预览"
            style={{ width: "100%", height: "100%", border: "none" }}
          />
        )}
      </Modal>

      {/* 同名文档消歧 */}
      <Modal
        open={disambigOpen}
        title={`「${disambigTitle}」存在 ${disambigItems.length} 条同名文档`}
        footer={null}
        onCancel={() => setDisambigOpen(false)}
        width={520}
      >
        <Text type="secondary" style={{ fontSize: 13 }}>
          请选择要打开的那一条：
        </Text>
        <List
          size="small"
          style={{ marginTop: 12 }}
          dataSource={disambigItems}
          renderItem={(item) => (
            <List.Item
              style={{ cursor: "pointer" }}
              onClick={() => handleDisambigSelect(item.id)}
            >
              <List.Item.Meta
                title={item.title}
                description={
                  <span style={{ fontSize: 12 }}>
                    {item.folder_id ? `文件夹 #${item.folder_id}` : "未分类"}
                    {" · "}
                    更新于 {relativeTime(item.updated_at)}
                  </span>
                }
              />
            </List.Item>
          )}
        />
      </Modal>

      <NoteAiDrawer
        noteId={noteId}
        open={aiDrawerOpen}
        onClose={() => setAiDrawerOpen(false)}
        pendingSelection={aiSelection}
      />

      <VaultModal
        open={vaultModal.open}
        mode={vaultModal.mode}
        intent="encrypt"
        onClose={() => {
          // 用户取消：放弃本次待执行的加密操作
          vaultPendingToggleRef.current = false;
          setVaultModal((s) => ({ ...s, open: false }));
        }}
        onSuccess={() => {
          // 锁住的加密文档：解锁后直接把正文载出来
          if (encLocked) {
            void loadData();
            return;
          }
          if (!vaultPendingToggleRef.current) return;
          vaultPendingToggleRef.current = false;
          // 解锁 / 首次设置成功后直接继续加密，不再要求用户点第二次
          void applyEncryptToggle();
        }}
      />

      {/* 文档内附件/三维模型预览：仅激活 tab 挂载，避免多份 keep-alive 实例重复弹层 */}
      {active && <AttachmentPreviewModal />}
    </div>
  );
}

import { useIsMobile } from "@/hooks/useIsMobile";
import { MobileNoteEditor } from "./MobileNoteEditor";

/**
 * 桌面端文档 tab 宿主（keep-alive）。
 *
 * 每个打开过的 markdown 文档 tab 常驻一个独立的 DesktopNoteEditorPage 实例：
 * 切 tab 只改路由与显隐（display:none），不重新走 loadData / 不重新解析 Markdown，
 * TiptapEditor、NodeView、archify 编译结果、撤销历史与滚动位置都保留在各自实例里。
 * 宿主挂在 AppLayout 层常驻，切到文档列表/其他页面也只隐藏不卸载；
 * 关闭 tab 时对应实例才卸载（原有卸载兜底保存逻辑继续生效）。
 */
export function DesktopEditorTabsHost() {
  // 由 AppLayout 常驻挂载，不在 notes/:id 路由子树内，故直接从 pathname 解析当前文档
  const location = useLocation();
  const routeMatch = /^\/notes\/(\d+)\/?$/.exec(location.pathname);
  const routeNoteId = routeMatch ? Number(routeMatch[1]) : NaN;
  const tabs = useTabsStore((s) => s.tabs);

  // 切到已存在的 tab 时同步 tabs store 的 activeId（keep-alive 下不再由 loadData 触发）
  useEffect(() => {
    if (!Number.isFinite(routeNoteId)) return;
    const { tabs: current, activateTab } = useTabsStore.getState();
    if (current.some((t) => t.id === routeNoteId)) activateTab(routeNoteId);
  }, [routeNoteId]);

  const mountedIds: number[] = [];
  const seen = new Set<number>();
  for (const t of tabs) {
    if (t.noteType === "whiteboard") continue;
    if (seen.has(t.id)) continue;
    seen.add(t.id);
    mountedIds.push(t.id);
  }
  const routeTab = tabs.find((t) => t.id === routeNoteId);
  if (
    Number.isFinite(routeNoteId) &&
    routeTab?.noteType !== "whiteboard" &&
    !seen.has(routeNoteId)
  ) {
    mountedIds.push(routeNoteId);
  }

  return (
    <>
      {mountedIds.map((tid) => {
        const isActive = tid === routeNoteId;
        return (
          <div key={tid} style={{ display: isActive ? undefined : "none" }}>
            <DesktopNoteEditorPage noteIdOverride={tid} active={isActive} />
          </div>
        );
      })}
    </>
  );
}

export default function NoteEditorPage() {
  const isMobile = useIsMobile();
  if (isMobile) return <MobileNoteEditor />;
  // 桌面端编辑器由 AppLayout 中常驻的 DesktopEditorTabsHost 渲染；
  // 路由组件本身返回空，避免切到文档列表时整棵编辑器树被卸载。
  return null;
}
