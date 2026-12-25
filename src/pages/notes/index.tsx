import { useState, useEffect, useMemo, useCallback, useRef, startTransition, type ReactNode } from "react";
import { useNavigate, useSearchParams, useLocation } from "react-router-dom";
import {
  Table,
  Button,
  Input,
  Checkbox,
  Space,
  Typography,
  message,
  Modal,
  Popconfirm,
  Tooltip,
  Card,
  Row,
  Col,
  Segmented,
  Tag,
  Timeline,
  Popover,
  Tree,
  Divider,
  Pagination,
  Dropdown,
  Spin,
  Empty,
  theme as antdTheme,
} from "antd";
import {
  Search,
  Trash2,
  Edit3,
  Share,
  LayoutList,
  LayoutGrid,
  Clock,
  Pin,
  PinOff,
  RefreshCw,
  Calendar,
  Folder as FolderIcon,
  GitBranch,
  CornerUpLeft,
  Filter as FilterIcon,
  Bot,
  ChevronDown,
  ExternalLink,
  Copy,
  X,
  FileDown,
  ArrowUp,
  ArrowDown,
  PenTool,
  Network,
  Sparkles,
} from "lucide-react";
import { useVirtualizer } from "@tanstack/react-virtual";
import type { ColumnsType } from "antd/es/table";
import { open as openDialog, save } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import {
  noteApi,
  exportApi,
  folderApi,
  tagApi,
  trashApi,
  moduleConfigApi,
  llmGraphApi,
  mountApi,
  pdfApi,
  searchApi,
} from "@/lib/api";
import { highlightSnippet, highlightText } from "@/lib/highlight";
import { importWordFiles } from "@/lib/wordImport";
import { MODULE_CONFIG_CHANGED_EVENT } from "@/modules/types";
import { MicButton } from "@/components/MicButton";
import { useContextMenu } from "@/hooks/useContextMenu";
import {
  ContextMenuOverlay,
  type ContextMenuEntry,
} from "@/components/ui/ContextMenuOverlay";
import {
  DndContext,
  closestCenter,
  PointerSensor,
  useSensor,
  useSensors,
  type DragEndEvent,
} from "@dnd-kit/core";
import {
  SortableContext,
  verticalListSortingStrategy,
  useSortable,
  arrayMove,
} from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import { useTabsStore } from "@/store/tabs";
import { useAppStore } from "@/store";
import { relativeTime } from "@/lib/utils";
import { notePreviewText } from "@/lib/notePreview";
import {
  isReadonlySourceNote,
  isReadonlySourcePath,
} from "@/lib/noteFileType";
import { EmptyState } from "@/components/ui/EmptyState";
import { FolderCreateButton } from "@/components/FolderCreateButton";
import { NewNoteButton } from "@/components/NewNoteButton";
import { createBlankAndOpen } from "@/lib/noteCreator";
import { startAiChatWithNotes } from "@/lib/aiAttach";
import { officePathForNote } from "@/lib/office/resolveOffice";
import { FileTypeIcon } from "@/components/FileTypeIcon";
import { ExportFolderModal } from "@/components/notes/ExportFolderModal";
// AntD 已有 Tag 组件同名，这里给类型起个别名避免冲突
import type {
  Note,
  PageResult,
  Folder,
  LlmGraphScopeStatus,
  MountedSourceRef,
  SearchResult,
  Tag as NoteTag,
} from "@/types";

const { Title, Text, Paragraph } = Typography;

/** 卡片视图固定高度与预览行数计算：卡片高度减去标题行（1 行）等固定占用后得到可显示预览行数 */
const CARD_HEIGHT = 170;
const CARD_BODY_PADDING_Y = 20; // 卡片 body 上下 padding 10 + 10
const CARD_TITLE_ROW = 24; // 标题 1 行（含下边距）
const CARD_FOOTER_ROW = 26; // 底部时间 / 操作行与间距
const CARD_PREVIEW_LINE_HEIGHT = 16;
const CARD_PREVIEW_ROWS = Math.max(
  1,
  Math.floor(
    (CARD_HEIGHT - CARD_BODY_PADDING_Y - CARD_TITLE_ROW - CARD_FOOTER_ROW) /
      CARD_PREVIEW_LINE_HEIGHT,
  ),
);

/**
 * 菜单项动作延迟到下拉关闭动画结束后再执行。
 *
 * 原生保存对话框会暂停 WebView 合成动画；若在菜单 leave 动画结束前同步打开，
 * rc-motion 收不到 animationend，菜单会永久卡在 pointer-events:none 的关闭态，
 * 之后点任何菜单项都没反应。
 */
function runAfterMenuClose(fn: () => void) {
  setTimeout(fn, 250);
}

type ViewMode = "list" | "card" | "timeline";

/** 文档列表「显示」筛选项（四类：文本 / PDF / Office / EPUB，对齐挂载索引的文件类别） */
const NOTE_FILE_FILTERS = [
  { value: "text", shortLabel: "文本", label: "文本（.md, .txt）" },
  { value: "pdf", shortLabel: "PDF", label: "PDF（.pdf）" },
  {
    value: "office",
    shortLabel: "Office",
    label: "Office（.docx, .xlsx, .pptx 等）",
  },
  { value: "epub", shortLabel: "EPUB", label: "EPUB（.epub）" },
] as const;

const NOTE_FILE_FILTER_VALUES = NOTE_FILE_FILTERS.map((f) => f.value);

type SortMode = "default" | "custom" | "created" | "title";

/** 每种排序模式的自然方向：标题升序、时间降序（最新在前）、自定义升序 */
const SORT_DEFAULT_DESC: Record<SortMode, boolean> = {
  title: false,
  default: true,
  created: true,
  custom: false,
};

/** 源文件类型 → 列表「类型」列文案 */
function fileTypeLabel(sourceType: string | null | undefined): string {
  const ext = (sourceType ?? "").toLowerCase();
  switch (ext) {
    case "":
    case "md":
    case "markdown":
      return "Markdown";
    case "txt":
    case "text":
      return "TXT";
    case "pdf":
      return "PDF";
    case "epub":
      return "EPUB";
    case "docx":
    case "docm":
    case "doc":
      return "Word";
    case "xlsx":
    case "xls":
    case "xlsm":
    case "xlsb":
    case "ods":
    case "csv":
    case "tsv":
      return "Excel";
    case "pptx":
    case "pptm":
      return "PowerPoint";
    default:
      return ext.toUpperCase();
  }
}

/**
 * 自定义排序模式下用的 antd Table 行：把每个 <tr> 包成 @dnd-kit/sortable 节点。
 * 通过 antd Table `components.body.row` 注入。activationConstraint 由父级 PointerSensor
 * 控制，避免 click 误触发拖拽（保证 checkbox / 行 click 仍能正常用）。
 */
function SortableTableRow(
  props: React.HTMLAttributes<HTMLTableRowElement> & {
    "data-row-key"?: string | number;
  },
) {
  const id = String(props["data-row-key"] ?? "");
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } =
    useSortable({ id });
  const style: React.CSSProperties = {
    ...props.style,
    transform: CSS.Transform.toString(transform),
    transition,
    cursor: "grab",
    ...(isDragging
      ? { position: "relative" as const, zIndex: 999, opacity: 0.7 }
      : {}),
  };
  return (
    <tr {...props} ref={setNodeRef} style={style} {...attributes} {...listeners} />
  );
}

/** 在文件夹树中按 id 查找节点 */
function findFolderNode(list: Folder[], id: number): Folder | null {
  for (const f of list) {
    if (f.id === id) return f;
    if (f.children.length) {
      const found = findFolderNode(f.children, id);
      if (found) return found;
    }
  }
  return null;
}

/** 文件夹自身 + 全部子孙 id（搜索范围「含子文件夹」用） */
function collectFolderSubtreeIds(list: Folder[], rootId: number): number[] {
  const root = findFolderNode(list, rootId);
  if (!root) return [rootId];
  const out: number[] = [];
  const walk = (f: Folder) => {
    out.push(f.id);
    for (const c of f.children) walk(c);
  };
  walk(root);
  return out;
}

/** 将文档按日期分组 */
function groupByDate(notes: Note[]): Map<string, Note[]> {
  const map = new Map<string, Note[]>();
  for (const note of notes) {
    const date = note.updated_at.slice(0, 10);
    if (!map.has(date)) map.set(date, []);
    map.get(date)!.push(note);
  }
  return map;
}

/** 格式化日期标签 */
function formatDateLabel(dateStr: string): string {
  const today = new Date().toISOString().slice(0, 10);
  const yesterday = new Date(Date.now() - 86400000).toISOString().slice(0, 10);
  if (dateStr === today) return "今天";
  if (dateStr === yesterday) return "昨天";
  return dateStr;
}

/** 文档标签装饰（React.memo 避免重渲染） */
const NoteDecorators = ({
  note,
  warningColor,
  hasLlmGraph,
  hasArchify,
}: {
  note: Note;
  warningColor: string;
  hasLlmGraph?: boolean;
  hasArchify?: boolean;
}) => {
  const navigate = useNavigate();
  return (
    <span className="inline-flex items-center gap-1 ml-1">
      {note.is_pinned && <Pin size={11} style={{ color: warningColor }} />}
      {note.is_daily && (
        <Tag color="blue" style={{ fontSize: 10, lineHeight: "14px", padding: "0 3px", margin: 0 }}>
          日记
        </Tag>
      )}
      {hasLlmGraph && (
        <Tooltip title="已有 LLM 图谱，点击打开 LLM 图谱页">
          <Tag
            color="green"
            style={{
              fontSize: 10,
              lineHeight: "14px",
              padding: "0 3px",
              margin: 0,
              cursor: "pointer",
            }}
            onClick={(e) => {
              e.stopPropagation();
              navigate(`/graph?note=${note.id}`);
            }}
          >
            LLM
          </Tag>
        </Tooltip>
      )}
      {hasArchify && (
        <Tooltip title="已有框图，点击打开框图页">
          <Tag
            color="green"
            style={{
              fontSize: 10,
              lineHeight: "14px",
              padding: "0 3px",
              margin: 0,
              cursor: "pointer",
            }}
            onClick={(e) => {
              e.stopPropagation();
              navigate(`/archify?note=${note.id}`);
            }}
          >
            框图
          </Tag>
        </Tooltip>
      )}
    </span>
  );
};

/** 列表视图状态按钮列里的小标签样式 */
const STATUS_CELL_TAG_STYLE = {
  fontSize: 10,
  lineHeight: "14px",
  padding: "0 3px",
  margin: 0,
} as const;

/** 列表视图状态按钮列统一按钮（点击进入对应文档的图谱 / 框图 / 思维导图） */
function StatusCellButton({
  title,
  onClick,
  children,
}: {
  title: string;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <Tooltip title={title}>
      <Button
        size="small"
        onClick={onClick}
        style={{
          padding: "0 5px",
          height: 22,
          fontSize: 11,
          display: "inline-flex",
          alignItems: "center",
          gap: 4,
        }}
      >
        {children}
      </Button>
    </Tooltip>
  );
}

/** 把 Folder[] 映射为 antd Tree 的节点结构（key = folder id） */
type FolderTreeNode = {
  key: number;
  title: ReactNode;
  children?: FolderTreeNode[];
};
function foldersToAntTree(folders: Folder[]): FolderTreeNode[] {
  return folders.map((f) => ({
    key: f.id,
    title: (
      <span className="inline-flex items-center gap-1.5" style={{ fontSize: 13 }}>
        <FolderIcon size={13} style={{ opacity: 0.6 }} />
        {f.name}
      </span>
    ),
    children: f.children?.length ? foldersToAntTree(f.children) : undefined,
  }));
}
function collectAllFolderKeys(nodes: FolderTreeNode[]): number[] {
  const out: number[] = [];
  for (const n of nodes) {
    out.push(n.key);
    if (n.children?.length) out.push(...collectAllFolderKeys(n.children));
  }
  return out;
}

/** 批量移动按钮：Popover 里用 Tree 选目标文件夹（含"移到根目录"快捷项）
 *  onMove 由父组件提供：负责调后端 + 清 selection + 刷新列表 */
function BatchMoveButton({
  folders,
  open,
  onOpenChange,
  onMove,
}: {
  folders: Folder[];
  open: boolean;
  onOpenChange: (v: boolean) => void;
  onMove: (folderId: number | null) => void | Promise<void>;
}) {
  const treeData = useMemo(() => foldersToAntTree(folders), [folders]);
  const [expandedKeys, setExpandedKeys] = useState<React.Key[]>([]);
  useEffect(() => {
    if (open) setExpandedKeys(collectAllFolderKeys(treeData));
  }, [open, treeData]);

  return (
    <Popover
      trigger="click"
      open={open}
      onOpenChange={onOpenChange}
      placement="bottomLeft"
      destroyOnHidden
      content={
        <div style={{ width: 260 }}>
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
                  fontSize: 12,
                  opacity: 0.6,
                }}
              >
                还没有文件夹
              </div>
            ) : (
              <Tree
                blockNode
                treeData={treeData}
                expandedKeys={expandedKeys}
                onExpand={(keys) => setExpandedKeys(keys)}
                onSelect={(keys) => {
                  if (keys.length > 0) {
                    void onMove(keys[0] as number);
                  }
                }}
              />
            )}
          </div>
          <Divider style={{ margin: "8px 0" }} />
          <Button
            size="small"
            type="text"
            block
            icon={<CornerUpLeft size={13} />}
            onClick={() => void onMove(null)}
            style={{ textAlign: "left", justifyContent: "flex-start" }}
          >
            移到根目录
          </Button>
        </div>
      }
    >
      <Button size="small">移动到…</Button>
    </Popover>
  );
}

/** 批量打标签按钮：Popover 里多选标签，确认后追加到所有选中文档（不清除原有）
 *  onDone 由父组件注入：调 API + 清 selection + 刷新 */
function BatchTagButton({
  noteIds,
  onDone,
}: {
  noteIds: number[];
  onDone: (tagIds: number[]) => void | Promise<void>;
}) {
  const [open, setOpen] = useState(false);
  const [allTags, setAllTags] = useState<NoteTag[]>([]);
  const [picked, setPicked] = useState<number[]>([]);
  const [filter, setFilter] = useState("");

  // 每次打开时拉一次最新标签，并重置选择
  useEffect(() => {
    if (!open) return;
    setPicked([]);
    setFilter("");
    tagApi
      .list()
      .then(setAllTags)
      .catch((e) => message.error(`加载标签失败: ${e}`));
  }, [open]);

  const filtered = useMemo(() => {
    const q = filter.trim().toLowerCase();
    if (!q) return allTags;
    return allTags.filter((t) => t.name.toLowerCase().includes(q));
  }, [allTags, filter]);

  function toggle(id: number) {
    setPicked((prev) =>
      prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id],
    );
  }

  async function confirm() {
    if (picked.length === 0) {
      message.info("请选择要添加的标签");
      return;
    }
    await onDone(picked);
    setOpen(false);
  }

  return (
    <Popover
      trigger="click"
      open={open}
      onOpenChange={setOpen}
      placement="bottomLeft"
      destroyOnHidden
      content={
        <div style={{ width: 260 }}>
          <Input
            size="small"
            placeholder="筛选标签..."
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
            allowClear
            style={{ marginBottom: 6 }}
          />
          <div
            style={{
              maxHeight: 220,
              overflowY: "auto",
              display: "flex",
              flexWrap: "wrap",
              gap: 6,
              padding: "2px 0",
            }}
          >
            {filtered.length === 0 ? (
              <div
                style={{
                  textAlign: "center",
                  padding: "12px 8px",
                  fontSize: 12,
                  opacity: 0.6,
                  width: "100%",
                }}
              >
                {allTags.length === 0 ? "还没有标签" : "无匹配"}
              </div>
            ) : (
              filtered.map((tag) => {
                const active = picked.includes(tag.id);
                return (
                  <Tag
                    key={tag.id}
                    color={active ? tag.color || "blue" : undefined}
                    onClick={() => toggle(tag.id)}
                    style={{
                      cursor: "pointer",
                      padding: "2px 10px",
                      fontSize: 13,
                      fontWeight: active ? 600 : undefined,
                      opacity: active ? 1 : 0.75,
                    }}
                  >
                    {tag.name}
                  </Tag>
                );
              })
            )}
          </div>
          <Divider style={{ margin: "8px 0" }} />
          <div className="flex justify-between items-center">
            <span style={{ fontSize: 11, opacity: 0.6 }}>
              已选 {picked.length} 个 · 将应用到 {noteIds.length} 篇
            </span>
            <Space size={4}>
              <Button size="small" onClick={() => setOpen(false)}>
                取消
              </Button>
              <Button
                size="small"
                type="primary"
                disabled={picked.length === 0}
                onClick={confirm}
              >
                添加
              </Button>
            </Space>
          </div>
        </div>
      }
    >
      <Button size="small">打标签…</Button>
    </Popover>
  );
}

/** 文档列表"目录"列的单元格：
 *  - 展示当前文件夹名或"—"（无目录）
 *  - 点击 → Popover 里 Tree 选择新文件夹 → 调 moveToFolder → 刷新列表
 *  - 保留"筛选此文件夹"快捷入口（原表格里的跳转语义） */
function FolderChangeCell({
  noteId,
  currentFolderId,
  folders,
  folderMap,
  onChanged,
  onFilterClick,
}: {
  noteId: number;
  currentFolderId: number | null;
  folders: Folder[];
  folderMap: Map<number, string>;
  onChanged: () => void;
  onFilterClick: (folderId: number) => void;
}) {
  const { token } = antdTheme.useToken();
  const [open, setOpen] = useState(false);
  const [saving, setSaving] = useState(false);
  const treeData = useMemo(() => foldersToAntTree(folders), [folders]);
  const [expandedKeys, setExpandedKeys] = useState<React.Key[]>([]);
  useEffect(() => {
    if (open) setExpandedKeys(collectAllFolderKeys(treeData));
  }, [open, treeData]);

  async function applyMove(folderId: number | null) {
    if (folderId === currentFolderId) {
      setOpen(false);
      return;
    }
    setSaving(true);
    try {
      await noteApi.moveToFolder(noteId, folderId);
      useAppStore.getState().bumpFoldersRefresh();
      // 同时刷新侧边栏 NotesPanel 的「未分类」/ 目标文件夹文档列表
      useAppStore.getState().bumpNotesRefresh();
      onChanged();
      setOpen(false);
    } catch (e) {
      message.error(String(e));
    } finally {
      setSaving(false);
    }
  }

  const currentName =
    currentFolderId != null ? folderMap.get(currentFolderId) ?? null : null;

  const popoverContent = (
    <div style={{ width: 240 }}>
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
      <div style={{ maxHeight: 260, overflowY: "auto", margin: "0 -4px", padding: "0 4px" }}>
        {treeData.length === 0 ? (
          <div
            style={{
              textAlign: "center",
              padding: "12px 8px",
              color: token.colorTextTertiary,
              fontSize: 12,
            }}
          >
            还没有文件夹
          </div>
        ) : (
          <Tree
            blockNode
            treeData={treeData}
            selectedKeys={currentFolderId != null ? [currentFolderId] : []}
            expandedKeys={expandedKeys}
            onExpand={(keys) => setExpandedKeys(keys)}
            onSelect={(keys) => {
              if (keys.length > 0) applyMove(keys[0] as number);
            }}
            disabled={saving}
          />
        )}
      </div>
      <Divider style={{ margin: "8px 0" }} />
      <div style={{ display: "flex", flexDirection: "column", gap: 2 }}>
        <Button
          size="small"
          type="text"
          block
          disabled={currentFolderId == null || saving}
          icon={<CornerUpLeft size={13} />}
          onClick={() => applyMove(null)}
          style={{ textAlign: "left", justifyContent: "flex-start" }}
        >
          移到根目录
        </Button>
        {currentFolderId != null && (
          <Button
            size="small"
            type="text"
            block
            icon={<FilterIcon size={13} />}
            onClick={() => {
              onFilterClick(currentFolderId);
              setOpen(false);
            }}
            style={{ textAlign: "left", justifyContent: "flex-start" }}
          >
            筛选此文件夹下的文档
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
      destroyOnHidden
      content={popoverContent}
    >
      {currentName ? (
        <a style={{ fontSize: 12 }} onClick={(e) => e.preventDefault()}>
          {currentName}
        </a>
      ) : (
        <span
          style={{ fontSize: 12, color: token.colorTextTertiary, cursor: "pointer" }}
        >
          —
        </span>
      )}
    </Popover>
  );
}

/** 桌面版原 NoteListPage（保留全部 1300+ 行实现） */
function DesktopNoteListPage({ active = true }: { active?: boolean }) {
  const navigate = useNavigate();
  const location = useLocation();
  const [, setSearchParams] = useSearchParams();
  /**
   * 列表在 AppLayout 中常驻（keep-alive），切到文档编辑器时当前路由查询参数会被清空。
   * 隐藏期间冻结为离开列表前的查询参数，避免 folderId 等状态漂移触发重拉；
   * 重新激活时再切回真实 URL 查询。
   */
  const lastActiveSearchRef = useRef(location.search);
  if (active) lastActiveSearchRef.current = location.search;
  const effectiveSearch = active ? location.search : lastActiveSearchRef.current;
  const searchParams = useMemo(() => new URLSearchParams(effectiveSearch), [effectiveSearch]);
  const { token } = antdTheme.useToken();
  /** 当前列表数据对应的 folderId（用于区分"切回列表"与"URL 文件夹真的变了"） */
  const loadedFolderRef = useRef<string | null | undefined>(undefined);

  /** 外部 PDF/Word/Excel 进 Office 工作台打开原文件；普通文档进编辑器。 */
  async function openNoteOrOffice(note: Pick<Note, "id" | "source_file_path">) {
    const officePath = await officePathForNote(note);
    navigate(officePath ?? `/notes/${note.id}`);
  }

  const [data, setData] = useState<PageResult<Note>>({
    items: [],
    total: 0,
    page: 1,
    page_size: 12,
  });
  const [loading, setLoading] = useState(false);
  /** 当前页文档的轻量存在性标识（是否已有 LLM 图谱 / 框图；不读正文） */
  const [presenceMap, setPresenceMap] = useState<
    Record<number, { has_llm_graph: boolean; has_archify: boolean }>
  >({});
  /** 卡片视图按需拉取的当前页文档正文（note_id -> content） */
  const [cardContents, setCardContents] = useState<Record<number, string>>({});
  /** 列表存在性请求序号：丢弃过期响应，避免快速翻页时旧结果覆盖新结果 */
  const presenceReqRef = useRef(0);
  const [keyword, setKeyword] = useState(searchParams.get("keyword") || "");
  const [viewMode, setViewMode] = useState<ViewMode>("list");
  /** 列表视图每页条数：持久化在 store（默认 30，上限 100） */
  const listPageSize = useAppStore((s) => s.notesPageSize);
  const setListPageSize = useAppStore((s) => s.setNotesPageSize);
  /** 列表排序模式（仅 list 视图生效）。"custom" 才启用拖拽排序；默认按修改时间倒序 */
  const [sortBy, setSortBy] = useState<SortMode>("default");
  /** 每个排序模式各自记住顺序 / 倒序，持久化在本机 */
  const [sortDescMap, setSortDescMap] = useState<Record<SortMode, boolean>>(
    () => {
      try {
        const raw = localStorage.getItem("notes.sortDesc");
        if (raw) {
          const parsed = JSON.parse(raw) as Partial<Record<SortMode, boolean>>;
          return { ...SORT_DEFAULT_DESC, ...parsed };
        }
      } catch {
        /* 偏好损坏时回退默认 */
      }
      return { ...SORT_DEFAULT_DESC };
    },
  );
  const sortDesc = sortDescMap[sortBy] ?? false;

  function toggleSortDesc() {
    setSortDescMap((prev) => {
      const next = { ...prev, [sortBy]: !prev[sortBy] };
      try {
        localStorage.setItem("notes.sortDesc", JSON.stringify(next));
      } catch {
        /* 持久化失败不影响本次切换 */
      }
      return next;
    });
  }
  /** 「显示」筛选：按文件类型过滤；默认全选，偏好持久化在 localStorage */
  const [fileKinds, setFileKinds] = useState<string[]>(() => {
    try {
      const raw = localStorage.getItem("notes.fileKinds");
      if (raw) {
        const parsed = JSON.parse(raw);
        if (Array.isArray(parsed)) {
          // 旧偏好值（md/txt/word/sheet/slide/office 等）迁移到新的四类
          const migrated = new Set<string>();
          for (const raw of parsed) {
            if (typeof raw !== "string") continue;
            switch (raw) {
              case "md":
              case "txt":
              case "text":
                migrated.add("text");
                break;
              case "pdf":
                migrated.add("pdf");
                break;
              case "epub":
                migrated.add("epub");
                break;
              case "word":
              case "sheet":
              case "slide":
              case "office":
                migrated.add("office");
                break;
              default:
                break;
            }
          }
          return [...migrated].filter((v) =>
            NOTE_FILE_FILTER_VALUES.some((k) => k === v),
          );
        }
      }
    } catch {
      // 偏好损坏时回落默认
    }
    return [...NOTE_FILE_FILTER_VALUES];
  });
  /** 更新「显示」筛选并持久化偏好 */
  const updateFileKinds = useCallback((next: string[]) => {
    setFileKinds(next);
    try {
      localStorage.setItem("notes.fileKinds", JSON.stringify(next));
    } catch {
      // 持久化失败不影响本次筛选
    }
  }, []);
  /**
   * 文档页搜索方式：
   * - title：仅标题（原列表过滤）
   * - body：正文检索（原行为：list_notes 标题+正文，保留分页/排序）
   * - fulltext：全文检索（FTS5，相关度排序 + snippet，结果替换列表）
   */
  const [searchMode, setSearchMode] = useState<"title" | "body" | "fulltext">(
    () => {
      try {
        const raw = localStorage.getItem("notes.searchMode");
        if (raw === "title" || raw === "body" || raw === "fulltext") return raw;
        // 迁移旧偏好：notes.searchContent = 1 → 正文检索
        return localStorage.getItem("notes.searchContent") === "1"
          ? "body"
          : "title";
      } catch {
        return "title";
      }
    },
  );

  function updateSearchMode(mode: "title" | "body" | "fulltext") {
    setSearchMode(mode);
    try {
      localStorage.setItem("notes.searchMode", mode);
    } catch {
      /* 持久化失败不影响本次切换 */
    }
  }
  /** 文档页搜索：是否递归子文件夹（默认否，保持"只列直属"；偏好持久化） */
  const [searchRecursive, setSearchRecursive] = useState<boolean>(() => {
    try {
      return localStorage.getItem("notes.searchRecursive") === "1";
    } catch {
      return false;
    }
  });
  /** 是否包含只读源文件（Office / PDF / EPUB）；默认勾选以保持原列表行为，偏好持久化 */
  const [includeReadonly, setIncludeReadonly] = useState<boolean>(() => {
    try {
      return localStorage.getItem("notes.includeReadonly") !== "0";
    } catch {
      return true;
    }
  });
  /**
   * 全文检索态：搜索方式 = fulltext + 关键词非空 + 列表视图 → 走后端 FTS，
   * 结果临时替换分页表格；切回标题/正文检索或清空关键词恢复普通列表。
   */
  const [searchResults, setSearchResults] = useState<SearchResult[]>([]);
  const [searchLoading, setSearchLoading] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);
  const searchActive =
    searchMode === "fulltext" &&
    keyword.trim().length > 0 &&
    viewMode === "list";

  /** 当前页选中的文档 id，翻页/切换文件夹自动清空 */
  const [selectedIds, setSelectedIds] = useState<number[]>([]);
  /** 导出全部为 ZIP 的进行中状态 */
  const [exportingZip, setExportingZip] = useState(false);
  /** 合并导出弹窗目标（null = 全库，打开时设置具体目标） */
  const [exportTarget, setExportTarget] = useState<{
    id: number | null;
    name: string;
  } | null>(null);
  /** 批量移动 Popover 的开关 */
  const [batchMoveOpen, setBatchMoveOpen] = useState(false);
  /** 选中项中挂载影子文档的原文件引用（用于「导入为原生文档」） */
  const [mountedSources, setMountedSources] = useState<MountedSourceRef[]>([]);
  /** 「导入为原生文档」进行中 */
  const [importingNative, setImportingNative] = useState(false);

  // 选中项变化时解析挂载原文件；普通本地文档不会返回
  useEffect(() => {
    let alive = true;
    if (selectedIds.length === 0) {
      setMountedSources([]);
      return;
    }
    mountApi
      .resolveSources(selectedIds)
      .then((refs) => {
        if (alive) setMountedSources(refs);
      })
      .catch(() => {
        if (alive) setMountedSources([]);
      });
    return () => {
      alive = false;
    };
  }, [selectedIds]);

  /** 选中项里可导入为原生文档的挂载 PDF / Word */
  const importableSources = useMemo(() => {
    const isWord = (ext: string) =>
      ext === "docx" || ext === "docm" || ext === "doc";
    return mountedSources.filter((s) => {
      const ext = (s.sourceType ?? "").toLowerCase();
      return ext === "pdf" || isWord(ext);
    });
  }, [mountedSources]);

  /** 把选中的挂载 PDF / Word 原文件导入为普通本地文档 */
  async function handleImportMountedAsNative() {
    const pdfPaths = importableSources
      .filter((s) => (s.sourceType ?? "").toLowerCase() === "pdf")
      .map((s) => s.absPath);
    const wordPaths = importableSources
      .filter((s) =>
        ["docx", "docm", "doc"].includes((s.sourceType ?? "").toLowerCase()),
      )
      .map((s) => s.absPath);
    if (pdfPaths.length === 0 && wordPaths.length === 0) {
      message.info("选中的文档里没有可导入的挂载 PDF / Word 文件");
      return;
    }

    const targetFolderId =
      folderId && folderId !== "uncategorized" ? Number(folderId) : null;

    setImportingNative(true);
    let created = 0;
    const failures: string[] = [];
    try {
      if (pdfPaths.length > 0) {
        const results = await pdfApi.importPdfs(pdfPaths, targetFolderId);
        for (const r of results) {
          if (r.noteId != null) created += 1;
          else
            failures.push(
              `${r.sourcePath.split(/[\\/]/).pop()}: ${r.error ?? "导入失败"}`,
            );
        }
      }
      if (wordPaths.length > 0) {
        const results = await importWordFiles(wordPaths, targetFolderId);
        for (const r of results) {
          if (r.noteId != null) created += 1;
          else
            failures.push(
              `${r.sourcePath.split(/[\\/]/).pop()}: ${r.error ?? "导入失败"}`,
            );
        }
      }
      if (created > 0) message.success(`已导入 ${created} 篇原生文档`);
      if (failures.length > 0) {
        message.warning(
          `${failures.length} 个文件导入失败：${failures.slice(0, 3).join("；")}${failures.length > 3 ? " …" : ""}`,
        );
      }
      setSelectedIds([]);
      useAppStore.getState().bumpNotesRefresh();
      await loadNotes(1);
    } catch (e) {
      message.error(`导入为原生文档失败: ${e}`);
    } finally {
      setImportingNative(false);
    }
  }

  const folderId = searchParams.get("folder");

  /** 当前真实文件夹 id（未分类 / 全库都视为 null，对应全库图谱范围） */
  const graphFolderId = useMemo<number | null>(() => {
    if (!folderId || folderId === "uncategorized") return null;
    const id = Number(folderId);
    return Number.isFinite(id) ? id : null;
  }, [folderId]);

  /** 当前作用域的建图状态：全建图 / 部分建图 / 未建图 / 有更新 */
  const [graphStatus, setGraphStatus] = useState<LlmGraphScopeStatus | null>(null);

  // 文件夹 id → name 映射（用于显示目录列）
  const [folderMap, setFolderMap] = useState<Map<number, string>>(new Map());
  // 原始文件夹树，供"目录"列的 Popover 选择器用
  const [folders, setFolders] = useState<Folder[]>([]);

  /** 外部挂载（同步文件夹）下的文件夹 id 集合：用于区分同步文档 */
  const syncedFolderIds = useMemo(() => {
    const ids = new Set<number>();
    const walk = (list: Folder[]) => {
      for (const f of list) {
        if (f.mount_id) ids.add(f.id);
        if (f.children?.length) walk(f.children);
      }
    };
    walk(folders);
    return ids;
  }, [folders]);

  /** 当前选中的文件夹名；null 表示"全库"（未选文件夹） */
  const selectedFolderName = useMemo(() => {
    if (!folderId) return null;
    if (folderId === "uncategorized") return "未分类";
    const fid = Number(folderId);
    return Number.isFinite(fid) ? folderMap.get(fid) ?? "文件夹" : "文件夹";
  }, [folderId, folderMap]);

  /** 退出文件夹选中，回到全库（保留其它查询参数，如关键字） */
  const exitFolderSelection = useCallback(() => {
    setSearchParams(
      (prev) => {
        const sp = new URLSearchParams(prev);
        sp.delete("folder");
        return sp;
      },
      { replace: true },
    );
  }, [setSearchParams]);

  /**
   * 当前目录的子文件夹。
   *
   * 点击文档目录树后，主区只列该目录的直属文档；子文件夹以入口按钮展示，
   * 不把子孙文件夹里的文档平铺进来。
   */
  const childFolders = useMemo(() => {
    if (!folderId || folderId === "uncategorized") return [];
    const id = Number(folderId);
    if (!Number.isFinite(id)) return [];
    return findFolderNode(folders, id)?.children ?? [];
  }, [folders, folderId]);

  /** 当前目录的父目录 id（顶层目录为 null） */
  const parentFolderId = useMemo(() => {
    if (!folderId || folderId === "uncategorized") return null;
    const id = Number(folderId);
    if (!Number.isFinite(id)) return null;
    return findFolderNode(folders, id)?.parent_id ?? null;
  }, [folders, folderId]);

  /** 父目录名称（用于「返回上级」按钮文案） */
  const parentFolderName =
    parentFolderId != null ? folderMap.get(parentFolderId) ?? null : null;

  /** 返回上级目录（保留关键字等其它查询参数） */
  const goToParentFolder = useCallback(() => {
    if (parentFolderId == null) return;
    setSearchParams(
      (prev) => {
        const sp = new URLSearchParams(prev);
        sp.set("folder", String(parentFolderId));
        return sp;
      },
      { replace: true },
    );
  }, [parentFolderId, setSearchParams]);

  // 依赖全局 foldersRefreshTick：Sidebar 新建/改名/删文件夹后自动重建 id→name 映射
  const foldersRefreshTick = useAppStore((s) => s.foldersRefreshTick);
  useEffect(() => {
    folderApi.list().then((list) => {
      setFolders(list);
      const map = new Map<number, string>();
      function flatten(flist: Folder[]) {
        for (const f of flist) {
          map.set(f.id, f.name);
          if (f.children?.length) flatten(f.children);
        }
      }
      flatten(list);
      setFolderMap(map);
    });
  }, [foldersRefreshTick]);

  useEffect(() => {
    if (!active) return;
    // 切回列表时若 URL 文件夹没变则复用已有数据，不重拉
    if (loadedFolderRef.current === folderId) return;
    loadNotes(1);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [folderId, active]);

  // 排序模式 / 方向切换时重新拉取（排序由后端决定）
  const skipSortInitRef = useRef(true);
  useEffect(() => {
    if (skipSortInitRef.current) {
      skipSortInitRef.current = false;
      return;
    }
    if (!active) return;
    loadNotes(1);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sortBy, sortDesc]);

  // 「显示」筛选切换时从第一页重新拉取
  const skipFileKindsInitRef = useRef(true);
  useEffect(() => {
    if (skipFileKindsInitRef.current) {
      skipFileKindsInitRef.current = false;
      return;
    }
    if (!active) return;
    loadNotes(1);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [fileKinds]);

  // 搜索方式 / 含子文件夹变化时，若已有搜索词则立即重搜。
  // - 全文检索（列表视图）：由上面的 FTS effect 负责
  // - 标题 / 正文检索：继续走分页列表（非列表视图也走这里）
  useEffect(() => {
    if (!active) return;
    const fulltextInList = searchMode === "fulltext" && viewMode === "list";
    if (keyword.trim() && !fulltextInList) loadNotes(1, keyword);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [searchMode, searchRecursive]);

  // 「含子文件夹」切换时即使没有搜索词也要重拉列表：
  // 选中 → 包含子文件夹文档（include_descendants=true）；取消 → 只查当前文件夹直属
  const skipRecursiveInitRef = useRef(true);
  useEffect(() => {
    if (skipRecursiveInitRef.current) {
      skipRecursiveInitRef.current = false;
      return;
    }
    if (!active) return;
    // 有搜索词时由上方 effect / FTS effect 负责
    if (keyword.trim()) return;
    loadNotes(1);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [searchRecursive]);

  // 「含只读文件」切换时重拉列表 / 重新全文检索
  const skipIncludeReadonlyInitRef = useRef(true);
  useEffect(() => {
    if (skipIncludeReadonlyInitRef.current) {
      skipIncludeReadonlyInitRef.current = false;
      return;
    }
    if (!active) return;
    const fulltextInList = searchMode === "fulltext" && viewMode === "list";
    if (fulltextInList && keyword.trim()) return; // FTS effect 依赖 includeReadonly，会自动重查
    loadNotes(1, keyword.trim() ? keyword : undefined);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [includeReadonly]);

  // 模块设置中心：读取「文档 → 默认排序」，并在抽屉保存后即时应用。
  // 读取失败或值不合法时保持页面默认排序，不打断列表加载。
  useEffect(() => {
    let alive = true;
    const SORT_VALUES = ["default", "custom", "created", "title"] as const;

    async function applyDefaultSort() {
      try {
        const stored = await moduleConfigApi.getMany(["module.notes.default_sort"]);
        const value = stored["module.notes.default_sort"];
        if (alive && value && (SORT_VALUES as readonly string[]).includes(value)) {
          setSortBy(value as (typeof SORT_VALUES)[number]);
        }
      } catch {
        // 配置读取失败时静默保留当前排序
      }
    }

    void applyDefaultSort();
    const onConfigChanged = (event: Event) => {
      const detail = (event as CustomEvent<{ view?: string }>).detail;
      if (detail?.view === "notes") void applyDefaultSort();
    };
    window.addEventListener(MODULE_CONFIG_CHANGED_EVENT, onConfigChanged);

    return () => {
      alive = false;
      window.removeEventListener(MODULE_CONFIG_CHANGED_EVENT, onConfigChanged);
    };
  }, []);

  // 监听全局"刷新"触发器：任何创建/导入流程完成后都会 bump，触发列表重拉。
  // 常驻隐藏期间不重拉；若隐藏期间 tick 变了，重新激活时补一次刷新。
  const notesRefreshTick = useAppStore((s) => s.notesRefreshTick);
  const lastSeenNotesTickRef = useRef(notesRefreshTick);
  useEffect(() => {
    if (!active) return;
    if (notesRefreshTick === lastSeenNotesTickRef.current) return;
    lastSeenNotesTickRef.current = notesRefreshTick;
    loadNotes(1);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [notesRefreshTick, active]);

  // 列表内全文检索：复用全局 search_notes（FTS5），按当前文件夹 / 未分类限定范围。
  // 仅 searchMode = fulltext 时启用；防抖 300ms；清空关键词恢复普通分页列表。
  useEffect(() => {
    if (!active) return;
    const q = keyword.trim();
    if (!q || viewMode !== "list" || searchMode !== "fulltext") {
      setSearchResults([]);
      setSearchLoading(false);
      setSearchError(null);
      return;
    }
    let cancelled = false;
    setSearchLoading(true);
    setSearchError(null);
    const timer = window.setTimeout(async () => {
      try {
        let folderIds: number[] | undefined;
        let uncategorized = false;
        if (folderId === "uncategorized") {
          uncategorized = true;
        } else if (folderId) {
          const id = Number(folderId);
          if (Number.isFinite(id)) {
            folderIds = searchRecursive
              ? collectFolderSubtreeIds(folders, id)
              : [id];
          }
        }
        // 全文检索固定检索标题 + 正文（FTS5），不使用 titleOnly。
        // excludeDaily：文档页不展示日记，检索结果保持同一口径。
        const results = await searchApi.search(q, 100, {
          ...(folderIds ? { folderIds } : {}),
          ...(uncategorized ? { uncategorized: true } : {}),
          excludeDaily: true,
        });
        // 取消「含只读文件」时过滤掉只读源文件结果（外部二进制索引 / 只读扩展名）
        const visibleResults = includeReadonly
          ? results
          : results.filter(
              (r) => !(r.ext_index_only || isReadonlySourcePath(r.abs_path)),
            );
        if (!cancelled) setSearchResults(visibleResults);
      } catch (e) {
        if (!cancelled) {
          setSearchError(String(e));
          setSearchResults([]);
        }
      } finally {
        if (!cancelled) setSearchLoading(false);
      }
    }, 300);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [
    keyword,
    viewMode,
    folderId,
    searchRecursive,
    searchMode,
    includeReadonly,
    folders,
    notesRefreshTick,
  ]);

  // 建图状态：随当前文件夹与列表/文件夹刷新而变化
  useEffect(() => {
    let cancelled = false;
    llmGraphApi
      .getScopeStatus(graphFolderId)
      .then((s) => {
        if (!cancelled) setGraphStatus(s);
      })
      .catch(() => {
        if (!cancelled) setGraphStatus(null);
      });
    return () => {
      cancelled = true;
    };
  }, [graphFolderId, notesRefreshTick, foldersRefreshTick]);

  useEffect(() => {
    if (!active) return;
    const kw = searchParams.get("keyword");
    if (kw) {
      setKeyword(kw);
      loadNotes(1, kw);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [searchParams]);

  const loadNotes = useCallback(
    async (page: number, kw?: string, pageSizeOverride?: number) => {
      setLoading(true);
      try {
        loadedFolderRef.current = folderId;
        const isUncategorized = folderId === "uncategorized";
        const result = await noteApi.list({
          page,
          page_size:
            viewMode === "timeline"
              ? 50
              : (pageSizeOverride ?? listPageSize),
          keyword: (kw ?? keyword) || undefined,
          // folder=uncategorized 是常驻"未分类"虚拟文件夹（folder_id IS NULL）
          folder_id: isUncategorized
            ? undefined
            : folderId
              ? Number(folderId)
              : undefined,
          uncategorized: isUncategorized || undefined,
          // 选中目录时默认只列直属文档；勾选「含子文件夹」才递归子孙目录。
          include_descendants:
            !isUncategorized && folderId ? searchRecursive : undefined,
          // 三种视图共用同一套排序工具条
          sort_by: sortBy,
          sort_desc: sortDesc,
          // 与左侧文档树一致：显示挂载目录里的 PDF/Word/Excel
          include_external_docs: true,
          // 默认仅标题检索；勾选「正文检索」时标题 + 正文（复用中文加权匹配）
          search_content: searchMode === "body",
          // 「显示」筛选：全选时不传（不过滤）；全不选时传空数组（后端返回空集）
          file_kinds:
            fileKinds.length === NOTE_FILE_FILTER_VALUES.length
              ? undefined
              : fileKinds,
          // 取消勾选「含只读文件」时排除 Office / PDF / EPUB 等只读源文件
          include_readonly: includeReadonly,
        });
        setData(result);
        setLoading(false);
        // 状态徽标改为异步补充存在性（不阻塞列表 loading；只查索引表不读正文）
        const ids = result.items.map((n) => n.id);
        const reqId = ++presenceReqRef.current;
        if (ids.length === 0) {
          setPresenceMap({});
        } else {
          noteApi
            .presence(ids)
            .then((list) => {
              if (presenceReqRef.current !== reqId) return;
              const map: Record<number, { has_llm_graph: boolean; has_archify: boolean }> = {};
              for (const p of list) {
                map[p.note_id] = {
                  has_llm_graph: p.has_llm_graph,
                  has_archify: p.has_archify,
                };
              }
              setPresenceMap(map);
            })
            .catch(() => {
              if (presenceReqRef.current === reqId) setPresenceMap({});
            });
        }
      } catch (e) {
        message.error(String(e));
      } finally {
        setLoading(false);
      }
    },
    [
      viewMode,
      keyword,
      folderId,
      listPageSize,
      sortBy,
      sortDesc,
      searchMode,
      searchRecursive,
      includeReadonly,
      fileKinds,
    ],
  );

  /** 导出全部笔记为单个 ZIP（保留文件夹层级，含图片 / 附件资源） */
  async function handleExportAllZip() {
    try {
      const stamp = new Date().toISOString().slice(0, 10);
      const target = await save({
        defaultPath: `知识库导出_${stamp}.zip`,
        filters: [{ name: "ZIP 压缩包", extensions: ["zip"] }],
      });
      if (!target) return;
      setExportingZip(true);
      const r = await exportApi.exportNotesZip(target, null, true);
      if (r.exported > 0) {
        message.success(
          `已导出 ${r.exported} 篇文档${r.assetsCopied > 0 ? `，资源 ${r.assetsCopied} 个` : ""}`,
        );
      } else {
        message.info("没有可导出的文档");
      }
      if (r.errors.length > 0) {
        message.warning(`${r.errors.length} 篇导出失败`);
      }
    } catch (e) {
      message.error(`导出失败: ${e}`);
    } finally {
      setExportingZip(false);
    }
  }

  const handleDelete = useCallback(
    async (id: number) => {
      try {
        await noteApi.delete(id);
        useTabsStore.getState().closeTab(id);
        message.success("删除成功");
        useAppStore.getState().bumpNotesRefresh();
        loadNotes(data.page);
      } catch (e) {
        message.error(String(e));
      }
    },
    [data.page, loadNotes],
  );

  /** 同步文档：按原文件强制重新抽取，覆盖影子文档的本地编辑 */
  const handleRefreshSynced = useCallback(
    async (record: Note) => {
      const hide = message.loading("正在按原文件刷新…", 0);
      try {
        const result = await mountApi.reextract(record.id);
        hide();
        if (result.missing) {
          message.warning("原文件已不存在，保留了现有影子文档");
        } else if (result.status === "failed") {
          message.warning(
            `已刷新索引，但内容抽取失败：${result.error ?? "未知错误"}`,
          );
        } else {
          message.success("已按原文件强制刷新");
        }
        // 编辑器里若打开着旧内容，关闭后由用户重新进入，避免旧内容覆盖新索引
        useTabsStore.getState().closeTab(record.id);
        useAppStore.getState().bumpNotesRefresh();
        loadNotes(data.page);
      } catch (e) {
        hide();
        message.error(`刷新失败：${e}`);
      }
    },
    [data.page, loadNotes],
  );

  const handleExport = useCallback(async (record: Note) => {
    const parentDir = await openDialog({
      directory: true,
      title: "选择导出目录",
    });
    if (!parentDir) return;
    try {
      const result = await exportApi.exportSingle(record.id, parentDir as string);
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
  }, []);

  /** 批量导出：循环调单条 export，每篇文档会在父目录下生成 `{标题}/` 子目录 */
  const handleExportBatch = useCallback(async (ids: number[]) => {
    if (ids.length === 0) return;
    const parentDir = await openDialog({
      directory: true,
      title: `选择导出目录（共 ${ids.length} 篇）`,
    });
    if (!parentDir) return;
    const hide = message.loading(`正在导出 ${ids.length} 篇…`, 0);
    let success = 0;
    let totalAssets = 0;
    const failed: number[] = [];
    for (const id of ids) {
      try {
        const result = await exportApi.exportSingle(id, parentDir as string);
        success += 1;
        totalAssets += result.assets_copied;
      } catch (e) {
        failed.push(id);
        console.warn(`[export] 文档 ${id} 导出失败:`, e);
      }
    }
    hide();
    Modal.success({
      title: failed.length === 0 ? "导出完成" : "导出完成（部分失败）",
      content: (
        <div>
          <p style={{ marginBottom: 4 }}>
            成功 {success} 篇{failed.length > 0 ? `，失败 ${failed.length} 篇` : ""}；
            共复制资产 {totalAssets} 个。父目录：
          </p>
          <p style={{ fontFamily: "monospace", fontSize: 12, wordBreak: "break-all" }}>
            {parentDir}
          </p>
        </div>
      ),
      okText: "打开所在文件夹",
      onOk: () => revealItemInDir(parentDir as string).catch(() => {}),
      closable: true,
    });
  }, []);

  /** 单条 Word 导出（save dialog 选最终 .docx 路径） */
  const handleExportWordSingle = useCallback(async (record: Note) => {
    const safeName = record.title.replace(/[/\\:*?"<>|]/g, "_").trim() || "未命名";
    const filePath = await save({
      defaultPath: `${safeName}.docx`,
      filters: [{ name: "Word", extensions: ["docx"] }],
    });
    if (!filePath) return;
    try {
      const result = await exportApi.exportSingleToWord(record.id, filePath);
      Modal.success({
        title: "导出 Word 成功",
        content: (
          <div>
            <p style={{ marginBottom: 4 }}>
              {`嵌入图片 ${result.imagesEmbedded} 张` +
                (result.imagesMissing > 0
                  ? `（${result.imagesMissing} 张缺失，已用占位符替代）`
                  : "")}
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
      message.error(`导出 Word 失败: ${e}`);
    }
  }, []);

  /** 单条 HTML 导出（save dialog 选最终 .html 路径） */
  const handleExportHtmlSingle = useCallback(async (record: Note) => {
    const safeName = record.title.replace(/[/\\:*?"<>|]/g, "_").trim() || "未命名";
    const filePath = await save({
      defaultPath: `${safeName}.html`,
      filters: [{ name: "HTML", extensions: ["html", "htm"] }],
    });
    if (!filePath) return;
    try {
      const result = await exportApi.exportSingleToHtml(record.id, filePath);
      Modal.success({
        title: "导出 HTML 成功",
        content: (
          <div>
            <p style={{ marginBottom: 4 }}>
              {`内嵌图片 ${result.imagesInlined} 张` +
                (result.imagesMissing > 0
                  ? `（${result.imagesMissing} 张缺失）`
                  : "")}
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
    }
  }, []);

  /** 单条 EPUB 导出（公式转 MathML，图片拆为独立资源） */
  const handleExportEpubSingle = useCallback(async (record: Note) => {
    const safeName = record.title.replace(/[/\\:*?"<>|]/g, "_").trim() || "未命名";
    const filePath = await save({
      defaultPath: `${safeName}.epub`,
      filters: [{ name: "EPUB", extensions: ["epub"] }],
    });
    if (!filePath) return;
    try {
      const result = await exportApi.exportSingleToEpub(record.id, filePath);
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
    }
  }, []);

  /** 批量导出为单篇文件（Word/HTML/EPUB）：选一次目录，循环按 `{title}.{ext}` 命名；同名自动加序号 _2、_3 */
  const handleExportBatchSingleFile = useCallback(
    async (ids: number[], ext: "docx" | "html" | "epub") => {
      if (ids.length === 0) return;
      const parentDir = await openDialog({
        directory: true,
        title: `选择导出目录（共 ${ids.length} 篇 → .${ext}）`,
      });
      if (!parentDir) return;

      const sep = (parentDir as string).includes("\\") ? "\\" : "/";
      // 同次批量内的命名去重：记录已用名（去 ext 后小写比较，模拟 Windows 不分大小写文件名冲突）
      const usedKeys = new Set<string>();
      const allocatePath = (rawTitle: string): string => {
        const base = rawTitle.replace(/[/\\:*?"<>|]/g, "_").trim() || "未命名";
        let candidate = base;
        let n = 2;
        while (usedKeys.has(candidate.toLowerCase())) {
          candidate = `${base}_${n}`;
          n += 1;
        }
        usedKeys.add(candidate.toLowerCase());
        return `${parentDir}${sep}${candidate}.${ext}`;
      };

      const hide = message.loading(`正在导出 ${ids.length} 篇 .${ext}…`, 0);
      let success = 0;
      let images = 0;
      const failed: number[] = [];
      for (const id of ids) {
        const note = data.items.find((n) => n.id === id);
        const targetPath = allocatePath(note?.title ?? `note-${id}`);
        try {
          if (ext === "docx") {
            const r = await exportApi.exportSingleToWord(id, targetPath);
            images += r.imagesEmbedded;
          } else if (ext === "html") {
            const r = await exportApi.exportSingleToHtml(id, targetPath);
            images += r.imagesInlined;
          } else {
            const r = await exportApi.exportSingleToEpub(id, targetPath);
            images += r.imagesEmbedded;
          }
          success += 1;
        } catch (e) {
          failed.push(id);
          console.warn(`[export] 文档 ${id} 导出 ${ext} 失败:`, e);
        }
      }
      hide();
      Modal.success({
        title: failed.length === 0 ? `导出 .${ext} 完成` : `导出 .${ext} 完成（部分失败）`,
        content: (
          <div>
            <p style={{ marginBottom: 4 }}>
              成功 {success} 篇{failed.length > 0 ? `，失败 ${failed.length} 篇` : ""}；
              {ext === "docx" ? "嵌入" : ext === "html" ? "内嵌" : "打包"} {images} 张图片。目录：
            </p>
            <p style={{ fontFamily: "monospace", fontSize: 12, wordBreak: "break-all" }}>
              {parentDir}
            </p>
          </div>
        ),
        okText: "打开所在文件夹",
        onOk: () => revealItemInDir(parentDir as string).catch(() => {}),
        closable: true,
      });
    },
    [data.items],
  );

  const handleTrashAll = useCallback(() => {
    Modal.confirm({
      title: "全部删除",
      content: `将全部 ${data.total} 篇文档删除，可在回收站中恢复或彻底删除。`,
      okText: "确认删除",
      cancelText: "取消",
      onOk: async () => {
        try {
          const count = await noteApi.trashAll();
          useTabsStore.getState().closeAllTabs();
          message.success(`已将 ${count} 篇文档移到回收站`);
          useAppStore.getState().bumpNotesRefresh();
          loadNotes(1);
        } catch (e) {
          message.error(String(e));
        }
      },
    });
  }, [data.total, loadNotes]);


  const handleSearch = useCallback(() => {
    loadNotes(1, keyword);
  }, [loadNotes, keyword]);

  const handleViewChange = useCallback(
    (v: string) => {
      // startTransition 标记为非紧急，让 Segmented 滑块动画先跑完
      startTransition(() => {
        setViewMode(v as ViewMode);
        if (v === "timeline") {
          loadNotes(1);
        }
      });
    },
    [loadNotes],
  );

  // ─── DnD 自定义排序（仅 list + sortBy=custom） ──────
  // PointerSensor 设 5px 激活距离，防止 click 误触发拖拽（checkbox / 行 click 仍正常）
  const dndSensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 5 } }),
  );
  const dndEnabled = viewMode === "list" && sortBy === "custom";

  const handleDragEnd = useCallback(
    async (event: DragEndEvent) => {
      const { active, over } = event;
      if (!over || active.id === over.id) return;
      const oldIdx = data.items.findIndex((n) => String(n.id) === String(active.id));
      const newIdx = data.items.findIndex((n) => String(n.id) === String(over.id));
      if (oldIdx < 0 || newIdx < 0) return;
      // 同档校验：list_notes 第一排序键是 is_pinned DESC，跨档拖排会被 ORDER BY 拉回原档，
      // 视觉上"跳到最上"非常迷惑 → 直接拒绝
      const dragNote = data.items[oldIdx];
      const dropNote = data.items[newIdx];
      if (dragNote.is_pinned !== dropNote.is_pinned) {
        message.info(
          dragNote.is_pinned
            ? "置顶文档不能拖到普通文档之间（先取消置顶）"
            : "普通文档不能拖到置顶文档之间（先置顶它）",
        );
        return;
      }
      const reordered = arrayMove(data.items, oldIdx, newIdx);
      // 乐观更新
      setData((prev) => ({ ...prev, items: reordered }));
      const ids = reordered.map((n) => n.id);
      // 倒序显示时，界面顺序与 sort_order 升序相反；落库前翻转，
      // 保证切换到「顺序」看到的仍是同一份自定义列表。
      if (sortDesc) ids.reverse();
      try {
        await noteApi.reorder(ids);
      } catch (e) {
        message.error(`排序保存失败：${e}`);
        loadNotes(data.page);
      }
    },
    [data.items, data.page, loadNotes, sortDesc],
  );

  // ─── 列表行右键菜单 ──────────────────────────
  const noteCtx = useContextMenu<Note>();
  const [renameTarget, setRenameTarget] = useState<Note | null>(null);
  const [renameValue, setRenameValue] = useState("");

  const handleSoftDelete = useCallback(
    async (id: number) => {
      try {
        await trashApi.softDelete(id);
        useTabsStore.getState().closeTab(id);
        message.success("已移到回收站");
        useAppStore.getState().bumpNotesRefresh();
        loadNotes(data.page);
      } catch (e) {
        message.error(String(e));
      }
    },
    [data.page, loadNotes],
  );

  const handleTogglePin = useCallback(
    async (id: number) => {
      try {
        const next = await noteApi.togglePin(id);
        message.success(next ? "已置顶" : "已取消置顶");
        useAppStore.getState().bumpNotesRefresh();
        loadNotes(data.page);
      } catch (e) {
        message.error(String(e));
      }
    },
    [data.page, loadNotes],
  );

  const handleRenameSubmit = useCallback(async () => {
    if (!renameTarget) return;
    const newTitle = renameValue.trim();
    if (!newTitle) {
      message.warning("标题不能为空");
      return;
    }
    if (newTitle === renameTarget.title) {
      setRenameTarget(null);
      return;
    }
    try {
      // 列表接口不再返回正文：重命名前先取完整文档再写回，避免把 content 清空
      const fresh = await noteApi.get(renameTarget.id);
      await noteApi.update(renameTarget.id, {
        title: newTitle,
        content: fresh.content,
        folder_id: fresh.folder_id,
      });
      message.success("已重命名");
      setRenameTarget(null);
      useAppStore.getState().bumpNotesRefresh();
      loadNotes(data.page);
    } catch (e) {
      message.error(String(e));
    }
  }, [renameTarget, renameValue, data.page, loadNotes]);

  const noteCtxMenuItems = useMemo<ContextMenuEntry[]>(() => {
    const note = noteCtx.state.payload;
    if (!note) return [];
    return [
      {
        key: "open",
        label: "打开",
        icon: <ExternalLink size={13} />,
        onClick: () => {
          noteCtx.close();
          openNoteOrOffice(note);
        },
      },
      {
        key: "rename",
        label: "重命名",
        icon: <Edit3 size={13} />,
        onClick: () => {
          noteCtx.close();
          setRenameTarget(note);
          setRenameValue(note.title);
        },
      },
      {
        key: "copy-wiki",
        label: "复制 wiki 链接",
        icon: <Copy size={13} />,
        onClick: () => {
          noteCtx.close();
          navigator.clipboard
            .writeText(`[[${note.title}]]`)
            .then(() => message.success("已复制"))
            .catch((err) => message.error(String(err)));
        },
      },
      {
        key: "toggle-pin",
        label: note.is_pinned ? "取消置顶" : "置顶",
        icon: note.is_pinned ? <PinOff size={13} /> : <Pin size={13} />,
        onClick: () => {
          noteCtx.close();
          handleTogglePin(note.id);
        },
      },
      { type: "divider" },
      {
        key: "export-md",
        label: "导出为 Markdown",
        icon: <FileDown size={13} />,
        onClick: () => {
          noteCtx.close();
          void handleExport(note);
        },
      },
      {
        key: "export-word",
        label: "导出为 Word (.docx)",
        icon: <FileDown size={13} />,
        onClick: () => {
          noteCtx.close();
          void handleExportWordSingle(note);
        },
      },
      {
        key: "export-html",
        label: "导出为 HTML (单文件)",
        icon: <FileDown size={13} />,
        onClick: () => {
          noteCtx.close();
          void handleExportHtmlSingle(note);
        },
      },
      {
        key: "export-epub",
        label: "导出为 EPUB (.epub)",
        icon: <FileDown size={13} />,
        onClick: () => {
          noteCtx.close();
          void handleExportEpubSingle(note);
        },
      },
      { type: "divider" },
      {
        key: "soft-delete",
        label: "移到回收站",
        icon: <Trash2 size={13} />,
        danger: true,
        onClick: () => {
          noteCtx.close();
          handleSoftDelete(note.id);
        },
      },
    ];
  }, [
    noteCtx,
    navigate,
    handleTogglePin,
    handleSoftDelete,
    handleExport,
    handleExportWordSingle,
    handleExportHtmlSingle,
    handleExportEpubSingle,
  ]);

  const columns: ColumnsType<Note> = useMemo(
    () => [
      {
        // 绝对序号：跨页连续（(page-1)*pageSize + 行内索引 + 1），翻页不重置
        title: "#",
        key: "index",
        width: 36,
        align: "right" as const,
        onCell: () => ({ style: { paddingLeft: 4, paddingRight: 4 } }),
        render: (_: unknown, __: Note, index: number) => (
          <span style={{ color: token.colorTextTertiary, fontSize: 12 }}>
            {(data.page - 1) * data.page_size + index + 1}
          </span>
        ),
      },
      {
        title: "类型",
        key: "file_type",
        width: 48,
        align: "center" as const,
        render: (_: unknown, record: Note) => {
          const label =
            record.note_type === "whiteboard"
              ? "白板"
              : fileTypeLabel(record.source_file_type);
          return (
            <Tooltip title={label}>
              <span className="inline-flex items-center justify-center">
                {record.note_type === "whiteboard" ? (
                  <PenTool size={14} style={{ color: token.colorPrimary }} />
                ) : (
                  <FileTypeIcon type={record.source_file_type || "md"} size={14} />
                )}
              </span>
            </Tooltip>
          );
        },
      },
      {
        title: "标题",
        dataIndex: "title",
        key: "title",
        ellipsis: true,
        // 标题文字（尤其是被 ellipsis 截断时）会贴到下一列，给单元格右侧留点呼吸空间
        onCell: () => ({ style: { paddingRight: 24 } }),
        render: (title: string, record: Note) => {
          // 子文件夹文档标记：当前选中是某文件夹，且这条文档 folder_id 不等于该选中
          // → 文档其实在子孙文件夹下；前面加 ↳ 小箭头作为轻量视觉提示
          const numericFolderId =
            folderId && folderId !== "uncategorized" ? Number(folderId) : null;
          const isFromDescendant =
            numericFolderId !== null && record.folder_id !== numericFolderId;
          return (
            <span className="flex items-center">
              {isFromDescendant && (
                <Tooltip
                  title={`来自子文件夹：${record.folder_id ? folderMap.get(record.folder_id) ?? "?" : "未分类"}`}
                >
                  <span
                    style={{
                      color: token.colorTextTertiary,
                      marginRight: 4,
                      fontSize: 12,
                    }}
                  >
                    ↳
                  </span>
                </Tooltip>
              )}
              <a
                onClick={() => openNoteOrOffice(record)}
                style={
                  isReadonlySourceNote(record)
                    ? { fontStyle: "italic" }
                    : undefined
                }
              >
                {title}
              </a>
              {/* 列表视图：LLM / 框图 / 思维导图 入口改由独立状态按钮列展示 */}
              <NoteDecorators note={record} warningColor={token.colorWarning} />
            </span>
          );
        },
      },
      {
        title: "图谱",
        key: "llm_graph",
        width: 76,
        render: (_: unknown, record: Note) => {
          const hasGraph = !!presenceMap[record.id]?.has_llm_graph;
          const tip = hasGraph
            ? "已有 LLM 图谱；点击进入文档图谱查看状态"
            : "暂无 LLM 图谱；点击进入文档图谱";
          return (
            <StatusCellButton title={tip} onClick={() => navigate(`/graph?note=${record.id}`)}>
              <Tag
                color={hasGraph ? "green" : "default"}
                style={STATUS_CELL_TAG_STYLE}
              >
                {hasGraph ? "有" : "无"}
              </Tag>
            </StatusCellButton>
          );
        },
      },
      {
        title: "框图",
        key: "archify_block",
        width: 44,
        align: "center" as const,
        render: (_: unknown, record: Note) => {
          const hasArchify = !!presenceMap[record.id]?.has_archify;
          const tip = hasArchify
            ? "已有框图；点击查看该文档的框图"
            : "暂无框图；点击查看该文档的框图";
          return (
            <StatusCellButton title={tip} onClick={() => navigate(`/archify?note=${record.id}`)}>
              <Network
                size={14}
                style={{
                  color: hasArchify
                    ? token.colorSuccess
                    : token.colorTextQuaternary,
                }}
              />
            </StatusCellButton>
          );
        },
      },
      {
        title: "导图",
        key: "mindmap_entry",
        width: 44,
        align: "center" as const,
        render: (_: unknown, record: Note) => (
          <StatusCellButton
            title="查看该文档的思维导图"
            onClick={() => navigate(`/mindmap?note=${record.id}`)}
          >
            <Sparkles size={14} style={{ color: token.colorTextQuaternary }} />
          </StatusCellButton>
        ),
      },
      {
        title: "目录",
        dataIndex: "folder_id",
        key: "folder",
        width: 120,
        ellipsis: true,
        render: (fid: number | null, record: Note) => (
          <FolderChangeCell
            noteId={record.id}
            currentFolderId={fid}
            folders={folders}
            folderMap={folderMap}
            onChanged={() => loadNotes(data.page)}
            onFilterClick={(id) => navigate(`/notes?folder=${id}`)}
          />
        ),
      },
      {
        title: "字数",
        dataIndex: "word_count",
        key: "word_count",
        width: 70,
        render: (val: number) => (
          <Text type="secondary" style={{ fontSize: 12 }}>
            {val}
          </Text>
        ),
      },
      {
        title: "更新时间",
        dataIndex: "updated_at",
        key: "updated_at",
        width: 110,
        render: (val: string) => (
          <Text type="secondary" style={{ fontSize: 12 }}>
            {relativeTime(val)}
          </Text>
        ),
      },
    ],
    [navigate, token.colorWarning, token.colorError, token.colorSuccess, token.colorTextQuaternary, token.colorTextTertiary, folderMap, folders, loadNotes, data.page, data.page_size, presenceMap],
  );

  // 时间线分组（缓存）
  const dateGroups = useMemo(() => groupByDate(data.items), [data.items]);

  // 文档纯文本预览（仅卡片视图需要；基于按需拉取的 cardContents 计算）
  // 用 notePreviewText 而非 stripHtml：剥掉 Markdown / 双链 / 白板 JSON 等语法噪声
  const notePreviews = useMemo(() => {
    const map = new Map<number, string>();
    for (const n of data.items) {
      const content = cardContents[n.id];
      if (content === undefined) continue;
      map.set(n.id, notePreviewText(content, { title: n.title, noteType: n.note_type }));
    }
    return map;
  }, [data.items, cardContents]);

  // 卡片视图单独查询当前页正文（列表接口不再返回 content）
  useEffect(() => {
    if (!active || viewMode !== "card") return;
    const ids = data.items.map((n) => n.id);
    if (ids.length === 0) {
      setCardContents({});
      return;
    }
    let cancelled = false;
    noteApi
      .getContents(ids)
      .then((items) => {
        if (cancelled) return;
        const map: Record<number, string> = {};
        for (const it of items) map[it.id] = it.content;
        setCardContents(map);
      })
      .catch(() => {
        if (!cancelled) setCardContents({});
      });
    return () => {
      cancelled = true;
    };
  }, [active, viewMode, data.items]);

  // ─── 虚拟滚动（卡片视图） ────────────────────
  // 将文档按 3 列分行
  const cardRows = useMemo(() => {
    const rows: Note[][] = [];
    for (let i = 0; i < data.items.length; i += 3) {
      rows.push(data.items.slice(i, i + 3));
    }
    return rows;
  }, [data.items]);

  const cardContainerRef = useRef<HTMLDivElement>(null);

  const rowVirtualizer = useVirtualizer({
    count: cardRows.length,
    getScrollElement: () => cardContainerRef.current,
    estimateSize: () => 182, // 170 card + 12 gap
    overscan: 3,
  });

  /** 建图状态颜色与文案：绿=已建图，蓝=部分建图，黄=未建图，红=有更新 */
  const graphStatusMeta = !graphStatus
    ? null
    : graphStatus.state === "full"
      ? { color: token.colorSuccess, label: "已建图" }
      : graphStatus.state === "partial"
        ? { color: token.colorInfo, label: "部分建图" }
        : graphStatus.state === "stale"
          ? { color: token.colorError, label: "有更新" }
          : { color: token.colorWarning, label: "未建图" };
  const graphStatusTip =
    graphStatus && graphStatusMeta
      ? `文档图谱 · ${graphStatusMeta.label}（共 ${graphStatus.total} 篇：已建 ${graphStatus.built}，部分 ${graphStatus.partial}，待更新 ${graphStatus.stale}，失败 ${graphStatus.failed}）`
      : "文档图谱";

  /** 分页条：三种视图共用，固定在页面底部（参照 KB：列表滚动、分页条不动） */
  const pagerBar = (
    <div className="kb-pager">
      <span className="kb-pager-total">
        共 <b>{data.total}</b> 篇 · 第 {data.page} /{" "}
        {Math.max(1, Math.ceil(data.total / data.page_size))} 页
      </span>
      <Pagination
        current={data.page}
        pageSize={data.page_size}
        total={data.total}
        // 时间线固定每页 50 条（按日期分组需要一屏多看几天），不提供条数切换
        showSizeChanger={viewMode !== "timeline"}
        pageSizeOptions={["12", "20", "30", "50", "100"]}
        onChange={(page, size) => {
          setSelectedIds([]);
          if (size !== listPageSize) {
            // 改了每页条数 → 同步 state；loadNotes 用 override 立即生效，
            // 不依赖 useCallback 重建后才生效（否则会闪一次旧 size）
            setListPageSize(size);
            loadNotes(page, undefined, size);
          } else {
            loadNotes(page);
          }
        }}
        size="small"
      />
    </div>
  );

  const toggleNoteSelected = (id: number, checked: boolean) => {
    setSelectedIds((prev) => {
      if (checked) return prev.includes(id) ? prev : [...prev, id];
      return prev.filter((x) => x !== id);
    });
  };

  /** 文档工具条：列表 / 卡片 / 时间线三种视图共用 */
  const docToolbar = !searchActive && (
    <div
      className="flex-shrink-0 flex items-center justify-between gap-2 px-3 py-2"
      style={{ borderBottom: `1px solid ${token.colorBorderSecondary}` }}
    >
      <div className="flex min-w-0 items-center gap-2">
        <Checkbox
          checked={
            data.items.length > 0 &&
            data.items.every((n) => selectedIds.includes(n.id))
          }
          indeterminate={
            selectedIds.length > 0 &&
            !(
              data.items.length > 0 &&
              data.items.every((n) => selectedIds.includes(n.id))
            )
          }
          onChange={(e) =>
            setSelectedIds(
              e.target.checked ? data.items.map((n) => n.id) : [],
            )
          }
          style={{ fontSize: 12, whiteSpace: "nowrap" }}
        >
          全选
        </Checkbox>
        <span style={{ fontSize: 12, color: token.colorTextSecondary }}>
          显示
        </span>
        <Popover
          trigger="click"
          placement="bottomLeft"
          content={
            <Checkbox.Group
              value={fileKinds}
              onChange={(values) => updateFileKinds(values as string[])}
              style={{
                display: "flex",
                flexDirection: "column",
                gap: 4,
              }}
              options={NOTE_FILE_FILTERS.map((f) => ({
                label: f.label,
                value: f.value,
              }))}
            />
          }
        >
          <Button
            size="small"
            title="可按文件类型过滤显示"
            style={{
              maxWidth: 340,
              overflow: "hidden",
              textOverflow: "ellipsis",
              whiteSpace: "nowrap",
            }}
          >
            {fileKinds.length === 0
              ? "无"
              : NOTE_FILE_FILTERS.filter((f) =>
                  fileKinds.includes(f.value),
                )
                  .map((f) => f.shortLabel)
                  .join("、")}
          </Button>
        </Popover>
      </div>
      {/* 排序工具条居中布局 */}
      <div className="flex min-w-0 flex-1 items-center justify-center gap-1.5">
        <span
          style={{
            fontSize: 12,
            color: token.colorTextSecondary,
          }}
        >
          排序
        </span>
        <Segmented
          size="small"
          value={sortBy}
          onChange={(v) => setSortBy(v as SortMode)}
          options={[
            {
              value: "title",
              label: (
                <Tooltip title="按标题可将相关文档列在一起">
                  <span>标题</span>
                </Tooltip>
              ),
            },
            {
              value: "default",
              label: (
                <Tooltip title="能够快速查看最新更改的文档">
                  <span>修改时间</span>
                </Tooltip>
              ),
            },
            {
              value: "created",
              label: (
                <Tooltip title="用于按历史查看文档">
                  <span>创建时间</span>
                </Tooltip>
              ),
            },
            {
              value: "custom",
              label: (
                <Tooltip title="自定义排序（列表视图可上下拖拽调整顺序）">
                  <span>自定义</span>
                </Tooltip>
              ),
            },
          ]}
        />
        <Tooltip
          title={
            sortDesc
              ? "当前：倒序（点击切换为顺序）"
              : "当前：顺序（点击切换为倒序）"
          }
        >
          <Button
            size="small"
            type="text"
            icon={sortDesc ? <ArrowDown size={14} /> : <ArrowUp size={14} />}
            onClick={toggleSortDesc}
            aria-label={sortDesc ? "切换为顺序" : "切换为倒序"}
            style={{ paddingInline: 6 }}
          >
            {sortDesc ? "倒序" : "顺序"}
          </Button>
        </Tooltip>
      </div>
      <div className="flex items-center gap-2">
        <Space.Compact size="small">
          <Button
            loading={exportingZip}
            onClick={() => void handleExportAllZip()}
          >
            导出全部
          </Button>
          <Dropdown
            trigger={["click"]}
            menu={{
              items: [
                {
                  key: "merged-all",
                  label: "合并导出全部（单文件）…",
                  onClick: () =>
                    runAfterMenuClose(() =>
                      setExportTarget({ id: null, name: "全部文档" }),
                    ),
                },
              ],
            }}
          >
            <Button icon={<ChevronDown size={12} />} title="更多导出方式" />
          </Dropdown>
        </Space.Compact>
        {data.total > 0 && (
          <Button
            size="small"
            icon={<Trash2 size={14} />}
            onClick={handleTrashAll}
          >
            全部删除
          </Button>
        )}
      </div>
    </div>
  );

  return (
    <div className="flex-1 flex flex-col min-h-0 px-4">
      {/* 顶部标题栏：文档标题 + 文档图谱 + 子文件夹入口（单行不折行） */}
      <div
        className="flex items-center mb-2 flex-shrink-0 gap-1.5 min-w-0"
        data-tour="notes-toolbar"
      >
        <Title
          level={3}
          ellipsis
          style={{
            margin: 0,
            lineHeight: "32px",
            minWidth: 0,
            whiteSpace: "nowrap",
          }}
        >
          文档-{selectedFolderName ?? "全库"}
        </Title>
        {folderId && (
          <Tooltip title="退出文件夹，查看全库">
            <Button
              type="text"
              size="small"
              icon={<X size={16} />}
              aria-label="退出文件夹"
              onClick={exitFolderSelection}
              style={{ flexShrink: 0 }}
            />
          </Tooltip>
        )}
        <Tooltip title={graphStatusTip}>
          <Button
            aria-label="文档图谱"
            icon={
              <GitBranch
                size={16}
                color={graphStatusMeta?.color ?? token.colorTextSecondary}
              />
            }
            onClick={() =>
              navigate(
                graphFolderId ? `/graph?folder=${graphFolderId}` : "/graph",
              )
            }
            style={{ flexShrink: 0 }}
          />
        </Tooltip>
        {childFolders.length > 0 && (
          <div
            className="flex min-w-0 flex-1 items-center gap-1.5 overflow-x-auto whitespace-nowrap"
            data-tour="notes-child-folders"
          >
            <span
              className="shrink-0"
              style={{ fontSize: 12, color: token.colorTextSecondary }}
            >
              子文件夹
            </span>
            {childFolders.map((f) => (
              <Button
                key={f.id}
                size="small"
                icon={<FolderIcon size={13} />}
                onClick={() => navigate(`/notes?folder=${f.id}`)}
                className="shrink-0"
              >
                <span
                  className="inline-block max-w-[140px] overflow-hidden text-ellipsis whitespace-nowrap"
                  style={{ verticalAlign: "bottom" }}
                >
                  {f.name}
                </span>
                {f.note_count > 0 && (
                  <span style={{ marginLeft: 6, opacity: 0.55 }}>
                    {f.note_count}
                  </span>
                )}
              </Button>
            ))}
          </div>
        )}
        {parentFolderId != null && (
          <div
            className="ml-auto flex shrink-0 items-center"
            data-tour="notes-parent-folder"
          >
            <Button
              size="small"
              icon={<CornerUpLeft size={13} />}
              onClick={goToParentFolder}
            >
              返回上级{parentFolderName ? `：${parentFolderName}` : ""}
            </Button>
          </div>
        )}
      </div>

      {/* 搜索栏：搜索模式 + 输入框 + 搜索按钮 + 视图切换 + 新建文件夹 / 新建文档同一行；
          输入框定宽（参考 KB 顶栏搜索 260px），mic 在 Input 的 suffix 内（与首页搜索一致）。 */}
      <div
        className="mb-2 flex-shrink-0 flex flex-wrap items-center gap-1.5"
        data-tour="notes-search"
        style={{ fontSize: 12 }}
      >
        <Tooltip title="包含 PDF / Word / Excel / EPUB 等只读源文件">
          <Checkbox
            checked={includeReadonly}
            onChange={(e) => {
              const v = e.target.checked;
              setIncludeReadonly(v);
              try {
                localStorage.setItem("notes.includeReadonly", v ? "1" : "0");
              } catch {
                /* localStorage 不可用时忽略 */
              }
            }}
            style={{ flexShrink: 0, whiteSpace: "nowrap" }}
          >
            含只读文件
          </Checkbox>
        </Tooltip>
        {folderId && folderId !== "uncategorized" && (
          <Checkbox
            checked={searchRecursive}
            onChange={(e) => {
              const v = e.target.checked;
              setSearchRecursive(v);
              try {
                localStorage.setItem("notes.searchRecursive", v ? "1" : "0");
              } catch {
                /* localStorage 不可用时忽略 */
              }
            }}
            style={{ flexShrink: 0, whiteSpace: "nowrap" }}
          >
            含子文件夹
          </Checkbox>
        )}
        <Segmented
          size="small"
          value={searchMode}
          onChange={(v) =>
            updateSearchMode(v as "title" | "body" | "fulltext")
          }
          options={[
            { value: "title", label: "标题" },
            { value: "body", label: "正文" },
            { value: "fulltext", label: "全文" },
          ]}
        />
        <Input
          placeholder={
            searchMode === "fulltext"
              ? "全文检索：标题 + 正文..."
              : searchMode === "body"
                ? "搜索标题或正文..."
                : "搜索文档标题..."
          }
          prefix={<Search size={16} />}
          suffix={
            <MicButton
              size="small"
              stripTrailingPunctuation
              onTranscribed={(text) =>
                setKeyword((prev) => (prev ? `${prev} ${text}` : text))
              }
            />
          }
          value={keyword}
          onChange={(e) => setKeyword(e.target.value)}
          onPressEnter={handleSearch}
          allowClear
          style={{ width: 260, flex: "0 1 260px", minWidth: 140 }}
        />
        <Button type="primary" onClick={handleSearch}>
          搜索
        </Button>
        <div className="ml-auto flex items-center gap-1.5">
          <Segmented
            value={viewMode}
            onChange={handleViewChange}
            options={[
              { value: "list", icon: <LayoutList size={14} />, title: "列表" },
              { value: "card", icon: <LayoutGrid size={14} />, title: "卡片" },
              { value: "timeline", icon: <Clock size={14} />, title: "时间线" },
            ]}
            size="small"
          />
          <FolderCreateButton parentId={graphFolderId} />
          <NewNoteButton folderId={folderId ? Number(folderId) : null} />
        </div>
      </div>

      {/* 批量工具条：有选中时显示（列表 / 卡片 / 时间线通用） */}
      {selectedIds.length > 0 && (
        <div
          className="mb-2 flex items-center gap-2 flex-shrink-0"
          style={{
            padding: "8px 12px",
            borderRadius: 8,
            background: token.colorPrimaryBg,
            color: token.colorPrimary,
            border: `1px solid ${token.colorPrimaryBorder}`,
          }}
        >
          <span style={{ fontSize: 13 }}>已选 {selectedIds.length} 条</span>
          <Divider orientation="vertical" />
          <BatchMoveButton
            folders={folders}
            open={batchMoveOpen}
            onOpenChange={setBatchMoveOpen}
            onMove={async (folderId) => {
              try {
                const n = await noteApi.moveBatch(selectedIds, folderId);
                message.success(`已移动 ${n} 条到目标文件夹`);
                setSelectedIds([]);
                setBatchMoveOpen(false);
                await loadNotes(data.page);
                useAppStore.getState().bumpFoldersRefresh();
              } catch (e) {
                message.error(`移动失败: ${e}`);
              }
            }}
          />
          {importableSources.length > 0 && (
            <Button
              size="small"
              type="primary"
              icon={<FileDown size={14} />}
              loading={importingNative}
              onClick={() => void handleImportMountedAsNative()}
            >
              导入为原生文档
            </Button>
          )}
          <BatchTagButton
            noteIds={selectedIds}
            onDone={async (tagIds) => {
              try {
                const n = await noteApi.addTagsBatch(selectedIds, tagIds);
                message.success(`已添加 ${n} 条关联`);
                setSelectedIds([]);
                await loadNotes(data.page);
                useAppStore.getState().bumpTagsRefresh();
              } catch (e) {
                message.error(`打标签失败: ${e}`);
              }
            }}
          />
          <Popconfirm
            title={`确认将 ${selectedIds.length} 篇文档移到回收站？`}
            okText="移到回收站"
            okButtonProps={{ danger: true }}
            onConfirm={async () => {
              try {
                const n = await noteApi.trashBatch(selectedIds);
                message.success(`已移到回收站 ${n} 条`);
                setSelectedIds([]);
                useAppStore.getState().bumpNotesRefresh();
                await loadNotes(data.page);
              } catch (e) {
                message.error(`删除失败: ${e}`);
              }
            }}
          >
            <Button size="small" danger icon={<Trash2 size={14} />}>
              删除
            </Button>
          </Popconfirm>
          <Space.Compact size="small">
            <Tooltip title="批量导出为 Markdown">
              <Button
                size="small"
                icon={<Share size={14} />}
                onClick={() => handleExportBatch(selectedIds)}
              >
                批量导出
              </Button>
            </Tooltip>
            <Dropdown
              trigger={["click"]}
              menu={{
                items: [
                  {
                    key: "md",
                    label: "批量导出为 Markdown",
                    onClick: () => runAfterMenuClose(() => void handleExportBatch(selectedIds)),
                  },
                  {
                    key: "docx",
                    label: "批量导出为 Word (.docx)",
                    onClick: () => runAfterMenuClose(() => void handleExportBatchSingleFile(selectedIds, "docx")),
                  },
                  {
                    key: "html",
                    label: "批量导出为 HTML (单文件)",
                    onClick: () => runAfterMenuClose(() => void handleExportBatchSingleFile(selectedIds, "html")),
                  },
                  {
                    key: "epub",
                    label: "批量导出为 EPUB (.epub)",
                    onClick: () => runAfterMenuClose(() => void handleExportBatchSingleFile(selectedIds, "epub")),
                  },
                ],
              }}
            >
              <Button size="small" icon={<ChevronDown size={12} />} title="更多导出格式" />
            </Dropdown>
          </Space.Compact>
          <Button
            size="small"
            icon={<Bot size={14} />}
            onClick={async () => {
              // 找第一篇文档的标题给新对话用作默认名
              const firstId = selectedIds[0];
              const firstTitle = data.items.find((n) => n.id === firstId)?.title;
              try {
                await startAiChatWithNotes(selectedIds, firstTitle, navigate);
              } catch (e) {
                message.error(`发起 AI 会话失败: ${e}`);
              }
            }}
          >
            发到 AI
          </Button>
          <Button size="small" onClick={() => setSelectedIds([])}>
            取消选择
          </Button>
        </div>
      )}

      {/* 列表视图：表格 + 分页条共享同一个白色卡片，短列表底下不再露出页面背景 */}
      {viewMode === "list" && (
        <>
        <div
          className="flex-1 flex flex-col min-h-0 notes-list-flat"
          style={{
            background: token.colorBgContainer,
            borderRadius: "var(--kb-radius-card)",
            border: "1px solid var(--kb-border-card)",
            overflow: "hidden",
          }}
        >
          {docToolbar}
          <div className="flex-1 min-h-0 overflow-auto" data-tour="notes-list">
            {searchActive ? (
              <div className="p-3">
                <div
                  className="mb-2 flex flex-wrap items-center gap-2 text-xs"
                  style={{ color: token.colorTextSecondary }}
                >
                  <span>全文检索「{keyword.trim()}」</span>
                  <span>·</span>
                  <span>
                    范围：
                    {folderId === "uncategorized"
                      ? "未分类"
                      : folderId
                        ? (findFolderNode(folders, Number(folderId))?.name ??
                          "当前文件夹") +
                          (searchRecursive ? "（含子文件夹）" : "")
                        : "全部文档"}
                    ，标题 + 正文，按相关度排序
                  </span>
                  <span>·</span>
                  <span>
                    {searchLoading ? "搜索中…" : `${searchResults.length} 条`}
                  </span>
                </div>
                {searchLoading ? (
                  <div className="flex justify-center py-12">
                    <Spin />
                  </div>
                ) : searchError ? (
                  <div
                    className="py-8 text-center text-xs"
                    style={{ color: token.colorError }}
                  >
                    搜索失败：{searchError}
                  </div>
                ) : searchResults.length === 0 ? (
                  <Empty description="没有匹配的文档" />
                ) : (
                  <div className="flex flex-col gap-1">
                    {searchResults.map((r) => (
                      <div
                        key={r.id}
                        onClick={() => {
                          // Office / PDF 等二进制文档：直接进 Office 工作台打开原文件
                          if (r.ext_index_only && r.abs_path) {
                            const params = new URLSearchParams({
                              path: r.abs_path,
                              readonly: r.read_only ? "1" : "0",
                              t: String(Date.now()),
                            });
                            navigate(`/office?${params.toString()}`);
                            return;
                          }
                          void (async () => {
                            try {
                              const note = await noteApi.get(r.id);
                              await openNoteOrOffice(note);
                            } catch {
                              navigate(`/notes/${r.id}`);
                            }
                          })();
                        }}
                        className="cursor-pointer rounded-md px-2.5 py-2 hover:bg-black/5"
                      >
                        <div
                          className="flex items-center gap-1.5 truncate"
                          style={{ fontSize: 13, color: token.colorText }}
                        >
                          {r.note_type === "whiteboard" ? (
                            <PenTool
                              size={13}
                              style={{ color: token.colorPrimary, flexShrink: 0 }}
                            />
                          ) : (
                            <FileTypeIcon
                              type={
                                r.abs_path
                                  ?.split(".")
                                  .pop()
                                  ?.toLowerCase() || "md"
                              }
                              size={13}
                            />
                          )}
                          <span
                            className="truncate"
                            style={
                              isReadonlySourcePath(r.abs_path)
                                ? { fontStyle: "italic" }
                                : undefined
                            }
                          >
                            {highlightText(r.title || "未命名", keyword.trim())}
                          </span>
                          {r.folder_id != null && (
                            <span
                              className="ml-auto shrink-0 truncate"
                              style={{
                                fontSize: 11,
                                color: token.colorTextTertiary,
                              }}
                            >
                              {findFolderNode(folders, r.folder_id)?.name ?? ""}
                            </span>
                          )}
                        </div>
                        {r.snippet && (
                          <div
                            className="truncate"
                            style={{
                              fontSize: 11,
                              color: token.colorTextTertiary,
                              paddingLeft: 19,
                              marginTop: 1,
                            }}
                          >
                            {highlightSnippet(r.snippet, keyword.trim())}
                          </div>
                        )}
                      </div>
                    ))}
                  </div>
                )}
              </div>
            ) : dndEnabled ? (
              <DndContext
                sensors={dndSensors}
                collisionDetection={closestCenter}
                onDragEnd={handleDragEnd}
              >
                <SortableContext
                  items={data.items.map((n) => String(n.id))}
                  strategy={verticalListSortingStrategy}
                >
                  <Table
                    className="notes-list-table"
                    columns={columns}
                    dataSource={data.items}
                    rowKey="id"
                    loading={loading}
                    size="small"
                    pagination={false}
                    showHeader={false}
                    rowSelection={{
                      selectedRowKeys: selectedIds,
                      onChange: (keys) =>
                        setSelectedIds(keys.map((k) => Number(k))),
                      columnWidth: 40,
                    }}
                    components={{ body: { row: SortableTableRow } }}
                    onRow={(record) => ({
                      onContextMenu: (e: React.MouseEvent) => {
                        e.preventDefault();
                        noteCtx.open(
                          { clientX: e.clientX, clientY: e.clientY },
                          record,
                        );
                      },
                    })}
                  />
                </SortableContext>
              </DndContext>
            ) : (
              <Table
                className="notes-list-table"
                columns={columns}
                dataSource={data.items}
                rowKey="id"
                loading={loading}
                size="small"
                pagination={false}
                showHeader={false}
                rowSelection={{
                  selectedRowKeys: selectedIds,
                  onChange: (keys) => setSelectedIds(keys.map((k) => Number(k))),
                  columnWidth: 40,
                }}
                onRow={(record) => ({
                  onContextMenu: (e) => {
                    e.preventDefault();
                    noteCtx.open(
                      { clientX: e.clientX, clientY: e.clientY },
                      record,
                    );
                  },
                })}
              />
            )}
          </div>
          {!searchActive && pagerBar}
        </div>
        </>
      )}

      {/* 卡片视图（虚拟滚动） */}
      {viewMode === "card" && (
        <>
          {docToolbar && (
            <div
              className="flex-shrink-0"
              style={{
                background: token.colorBgContainer,
                borderRadius: "var(--kb-radius-card)",
                border: "1px solid var(--kb-border-card)",
                marginBottom: 12,
                overflow: "hidden",
              }}
            >
              {docToolbar}
            </div>
          )}
          {loading ? (
            <Row gutter={[12, 12]}>
              {[1, 2, 3].map((i) => (
                <Col key={i} span={8}>
                  <Card loading style={{ height: 170 }} />
                </Col>
              ))}
            </Row>
          ) : data.items.length > 0 ? (
            <>
              <div
                ref={cardContainerRef}
                style={{
                  flex: 1,
                  minHeight: 0,
                  overflow: "auto",
                }}
              >
                <div
                  style={{
                    height: `${rowVirtualizer.getTotalSize()}px`,
                    width: "100%",
                    position: "relative",
                  }}
                >
                  {rowVirtualizer.getVirtualItems().map((virtualRow) => {
                    const row = cardRows[virtualRow.index];
                    return (
                      <div
                        key={virtualRow.key}
                        style={{
                          position: "absolute",
                          top: 0,
                          left: 0,
                          width: "100%",
                          height: `${virtualRow.size}px`,
                          transform: `translateY(${virtualRow.start}px)`,
                        }}
                      >
                        <Row gutter={[12, 12]}>
                          {row.map((note) => (
                            <Col key={note.id} xs={24} sm={12} md={8}>
                              <Card
                                hoverable
                                size="small"
                                onClick={() => openNoteOrOffice(note)}
                                style={{
                                  height: CARD_HEIGHT,
                                  display: "flex",
                                  flexDirection: "column",
                                  borderLeft: note.is_pinned
                                    ? `3px solid ${token.colorWarning}`
                                    : undefined,
                                  borderColor: selectedIds.includes(note.id)
                                    ? token.colorPrimary
                                    : undefined,
                                }}
                                styles={{
                                  body: {
                                    flex: 1,
                                    overflow: "hidden",
                                    display: "flex",
                                    flexDirection: "column",
                                    padding: "10px 12px",
                                  },
                                }}
                              >
                                <div className="flex items-center gap-1 mb-1">
                                  <Checkbox
                                    checked={selectedIds.includes(note.id)}
                                    onClick={(e) => e.stopPropagation()}
                                    onChange={(e) =>
                                      toggleNoteSelected(note.id, e.target.checked)
                                    }
                                    style={{ flexShrink: 0 }}
                                  />
                                  <Title
                                    level={5}
                                    ellipsis
                                    style={{
                                      marginBottom: 0,
                                      fontSize: 13,
                                      flex: 1,
                                      fontStyle: isReadonlySourceNote(note)
                                        ? "italic"
                                        : undefined,
                                    }}
                                  >
                                    {note.title}
                                  </Title>
                                  <NoteDecorators
                                    note={note}
                                    warningColor={token.colorWarning}
                                    hasLlmGraph={presenceMap[note.id]?.has_llm_graph}
                                    hasArchify={presenceMap[note.id]?.has_archify}
                                  />
                                </div>
                                {isReadonlySourceNote(note) ? (
                                  <div
                                    style={{
                                      flex: 1,
                                      display: "flex",
                                      alignItems: "center",
                                      justifyContent: "center",
                                      marginBottom: 6,
                                    }}
                                  >
                                    <FileTypeIcon
                                      type={note.source_file_type}
                                      size={40}
                                    />
                                  </div>
                                ) : (
                                  <Paragraph
                                    type="secondary"
                                    ellipsis={{ rows: CARD_PREVIEW_ROWS }}
                                    style={{
                                      fontSize: 11,
                                      lineHeight: `${CARD_PREVIEW_LINE_HEIGHT}px`,
                                      flex: 1,
                                      marginBottom: 6,
                                    }}
                                  >
                                    {cardContents[note.id] === undefined
                                      ? "加载中…"
                                      : notePreviews.get(note.id)?.slice(
                                          0,
                                          CARD_PREVIEW_ROWS * 60,
                                        ) || "暂无内容"}
                                  </Paragraph>
                                )}
                                <div className="flex items-center justify-between">
                                  <Text type="secondary" style={{ fontSize: 10 }}>
                                    {relativeTime(note.updated_at)}
                                    {note.word_count > 0 && ` · ${note.word_count} 字`}
                                  </Text>
                                  <Space size={0}>
                                    {note.folder_id != null &&
                                    syncedFolderIds.has(note.folder_id) ? (
                                      <Tooltip title="按原文件强制刷新（会覆盖本地编辑）">
                                        <Button
                                          type="text"
                                          size="small"
                                          icon={<RefreshCw size={11} />}
                                          onClick={(e) => {
                                            e.stopPropagation();
                                            void handleRefreshSynced(note);
                                          }}
                                          style={{ height: 20, width: 20, padding: 0 }}
                                        />
                                      </Tooltip>
                                    ) : (
                                      <Dropdown
                                        trigger={["click"]}
                                        menu={{
                                          items: [
                                            {
                                              key: "md",
                                              label: "导出为 Markdown",
                                              onClick: () => runAfterMenuClose(() => void handleExport(note)),
                                            },
                                            {
                                              key: "docx",
                                              label: "导出为 Word (.docx)",
                                              onClick: () => runAfterMenuClose(() => void handleExportWordSingle(note)),
                                            },
                                            {
                                              key: "html",
                                              label: "导出为 HTML (单文件)",
                                              onClick: () => runAfterMenuClose(() => void handleExportHtmlSingle(note)),
                                            },
                                            {
                                              key: "epub",
                                              label: "导出为 EPUB (.epub)",
                                              onClick: () => runAfterMenuClose(() => void handleExportEpubSingle(note)),
                                            },
                                          ],
                                        }}
                                      >
                                        <Tooltip title="导出">
                                          <Button
                                            type="text"
                                            size="small"
                                            icon={<Share size={11} />}
                                            onClick={(e) => e.stopPropagation()}
                                            style={{ height: 20, width: 20, padding: 0 }}
                                          />
                                        </Tooltip>
                                      </Dropdown>
                                    )}
                                    <Popconfirm
                                      title="确认删除？"
                                      onConfirm={(e) => {
                                        e?.stopPropagation();
                                        handleDelete(note.id);
                                      }}
                                    >
                                      <Tooltip title="删除">
                                        <Button
                                          type="text"
                                          danger
                                          size="small"
                                          icon={<Trash2 size={11} />}
                                          onClick={(e) => e.stopPropagation()}
                                          style={{ height: 20, width: 20, padding: 0 }}
                                        />
                                      </Tooltip>
                                    </Popconfirm>
                                  </Space>
                                </div>
                              </Card>
                            </Col>
                          ))}
                        </Row>
                      </div>
                    );
                  })}
                </div>
              </div>

              {pagerBar}
            </>
          ) : (
            <EmptyState
              description="暂无文档"
              actionText="创建第一篇文档"
              onAction={() =>
                createBlankAndOpen(
                  folderId ? Number(folderId) : null,
                  navigate,
                  { useDefaults: !folderId },
                )
              }
            />
          )}
        </>
      )}

      {/* 时间线视图 */}
      {viewMode === "timeline" && (
        <>
          {docToolbar && (
            <div
              className="flex-shrink-0"
              style={{
                background: token.colorBgContainer,
                borderRadius: "var(--kb-radius-card)",
                border: "1px solid var(--kb-border-card)",
                marginBottom: 12,
                overflow: "hidden",
              }}
            >
              {docToolbar}
            </div>
          )}
          {loading ? (
            <Card loading style={{ height: 200 }} />
          ) : data.items.length > 0 ? (
            <>
            <div className="pl-2 flex-1 min-h-0 overflow-auto">
              {Array.from(dateGroups.entries()).map(([date, notes]) => (
                <div key={date} className="mb-5">
                  <div
                    className="flex items-center gap-2 mb-2 pb-1"
                    style={{
                      borderBottom: `1px solid ${token.colorBorderSecondary}`,
                    }}
                  >
                    <Calendar size={13} style={{ color: token.colorPrimary }} />
                    <Text strong style={{ fontSize: 13, color: token.colorPrimary }}>
                      {formatDateLabel(date)}
                    </Text>
                    <Text type="secondary" style={{ fontSize: 11 }}>
                      {notes.length} 篇
                    </Text>
                  </div>
                  <Timeline
                    items={notes.map((note) => ({
                      color: note.is_pinned ? "gold" : note.is_daily ? "blue" : "gray",
                      children: (
                        <div
                          className="cursor-pointer group -mt-0.5"
                          onClick={() => openNoteOrOffice(note)}
                        >
                          <div className="flex items-center gap-1.5">
                            <Checkbox
                              checked={selectedIds.includes(note.id)}
                              onClick={(e) => e.stopPropagation()}
                              onChange={(e) =>
                                toggleNoteSelected(note.id, e.target.checked)
                              }
                              style={{ flexShrink: 0 }}
                            />
                            <Text
                              style={{
                                fontSize: 13,
                                fontStyle: isReadonlySourceNote(note)
                                  ? "italic"
                                  : undefined,
                              }}
                              className="group-hover:text-blue-500 transition-colors"
                            >
                              {note.title}
                            </Text>
                            <NoteDecorators
                              note={note}
                              warningColor={token.colorWarning}
                              hasLlmGraph={presenceMap[note.id]?.has_llm_graph}
                              hasArchify={presenceMap[note.id]?.has_archify}
                            />
                            <Text
                              type="secondary"
                              style={{ fontSize: 10, marginLeft: "auto" }}
                            >
                              {note.updated_at.slice(11, 16)}
                            </Text>
                          </div>
                        </div>
                      ),
                    }))}
                  />
                </div>
              ))}
            </div>
            {pagerBar}
            </>
          ) : (
            <EmptyState
              description="暂无文档"
              actionText="创建第一篇文档"
              onAction={() =>
                createBlankAndOpen(
                  folderId ? Number(folderId) : null,
                  navigate,
                  { useDefaults: !folderId },
                )
              }
            />
          )}
        </>
      )}

      {/* "新建文档"入口已统一到 NewNoteButton 分段按钮 */}

      {/* 列表行右键菜单（list 视图） */}
      <ContextMenuOverlay
        open={!!noteCtx.state.payload}
        x={noteCtx.state.x}
        y={noteCtx.state.y}
        items={noteCtxMenuItems}
        onClose={noteCtx.close}
      />

      {/* 重命名弹窗 */}
      <Modal
        title="重命名文档"
        open={!!renameTarget}
        onOk={handleRenameSubmit}
        onCancel={() => setRenameTarget(null)}
        okText="确定"
        cancelText="取消"
        destroyOnClose
      >
        <Input
          value={renameValue}
          onChange={(e) => setRenameValue(e.target.value)}
          onPressEnter={handleRenameSubmit}
          placeholder="新标题"
          autoFocus
        />
      </Modal>

      {/* 合并导出弹窗（单文件 / 支持 EPUB / Word / HTML / Markdown） */}
      <ExportFolderModal
        target={exportTarget}
        onClose={() => setExportTarget(null)}
      />

    </div>
  );
}

// ─── 移动端 Wrapper（T-M008 二期）───────────────────
import { useIsMobile } from "@/hooks/useIsMobile";
import { MobileNotes } from "./MobileNotes";

/**
 * 桌面端文档列表常驻容器（keep-alive）：挂载在 AppLayout 层，
 * 切到文档编辑页/其他页面时只隐藏不卸载，返回列表时不重新挂载、不重拉数据。
 */
export function DesktopNotesListHost({ active }: { active: boolean }) {
  return (
    <div
      style={{
        display: active ? "flex" : "none",
        flexDirection: "column",
        // 作为 Content（flex 列）的唯一弹性子项撑满剩余高度，
        // 让列表页内部滚动区有界、底部统计/分页条贴底
        flex: active ? 1 : undefined,
        minHeight: 0,
        overflow: "hidden",
      }}
    >
      <DesktopNoteListPage active={active} />
    </div>
  );
}

export default function NoteListPage() {
  const isMobile = useIsMobile();
  if (isMobile) return <MobileNotes />;
  // 桌面端文档列表由 AppLayout 中常驻的 DesktopNotesListHost 渲染；
  // 路由组件本身返回空，避免切换页面时列表整棵树被卸载。
  return null;
}
