import { useState, useEffect, useRef, useMemo, startTransition } from "react";
import { useNavigate, useLocation } from "react-router-dom";
import {
  Tree,
  Button,
  Skeleton,
  theme as antdTheme,
  Input,
  message,
  Modal,
  Tooltip,
} from "antd";
import {
  ContextMenuOverlay,
  type ContextMenuEntry,
} from "@/components/ui/ContextMenuOverlay";
import {
  NotebookText,
  ChevronDown,
  ChevronRight,
  Edit3,
  Trash,
  Trash2,
  Plus,
  FolderOpen,
  FolderSync,
  RefreshCw,
  ChevronsDownUp,
  Eye,
  EyeOff,
  BookOpen,
  Search,
  LayoutTemplate,
  ExternalLink,
  Copy,
  Pin,
  PinOff,
  Inbox,
  Sparkles,
  Lock,
  Unlock,
  FileDown,
} from "lucide-react";
import { useFolderEncrypt } from "@/components/vault/useFolderEncrypt";
import { isFolderEncrypted } from "@/components/vault/useVaultGate";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { FolderFilled } from "@ant-design/icons";
import type { DataNode } from "antd/es/tree";
import Markdown from "react-markdown";
import { useAppStore } from "@/store";
import { MicButton } from "@/components/MicButton";
import { useTabsStore } from "@/store/tabs";
import { useModuleConfig } from "@/hooks/useModuleConfig";
import {
  aiChatApi,
  folderApi,
  importApi,
  mountApi,
  noteApi,
  sourceFileApi,
  trashApi,
} from "@/lib/api";
import type { ExternalMount, Folder, Note, ScannedFile } from "@/types";
import { officePathForSource } from "@/lib/office/formats";
import { officePathForNote } from "@/lib/office/resolveOffice";
import { parseEmojiPrefix } from "@/lib/treeIcons";
import { isReadonlySourceNote } from "@/lib/noteFileType";
import { FileTypeIcon } from "@/components/FileTypeIcon";
import { FolderCreateButton } from "@/components/FolderCreateButton";
import { NewNoteButton } from "@/components/NewNoteButton";
import { TemplatePickerModal } from "@/components/TemplatePickerModal";
import { ExportFolderModal } from "@/components/notes/ExportFolderModal";
import {
  createBlankAndOpen,
  importEpubsFlow,
  importPdfsFlow,
  importTextFlow,
  importWordFlow,
} from "@/lib/noteCreator";
import { ImportPreviewModal } from "@/components/ImportPreviewModal";

/**
 * NotesPanel —— Activity Bar 模式下"文档"视图的主面板内容。
 *
 * 负责：
 *   · 顶部：视图标题 + 新建文档 + 打开本机 md
 *   · 主体：文件夹树（创建 / 重命名 / 删除 / 拖拽 / 右键菜单 / 导入）
 *
 * 实现基线：从原 Sidebar.tsx 的文件夹树部分拆出，交互零改动。
 */

/** 临时"新建子文件夹"节点的 key 前缀 */
const NEW_NODE_PREFIX = "__new_under_";

/** 文档叶节点 key 前缀（与文件夹 id 区分） */
const NOTE_KEY_PREFIX = "note:";

/** 「未分类」虚拟根节点 key（folder_id IS NULL 的文档挂在这里） */
const UNCATEGORIZED_KEY = "__uncategorized__";

/** 文档目录树的两个固定虚拟根：外部同步目录（挂载镜像）/ 内部文档目录（纯 UI 分组，不落库） */
const EXTERNAL_ROOT_KEY = "__external_root__";
const INTERNAL_ROOT_KEY = "__internal_root__";
/** 外部同步目录为空时的占位提示节点 */
const EXTERNAL_EMPTY_KEY = "__external_root_empty__";
function isVirtualRootKey(key: string): boolean {
  return key === EXTERNAL_ROOT_KEY || key === INTERNAL_ROOT_KEY;
}

/** 单个文件夹直属文档的展示上限（超过引导用户去主区） */
const NOTES_PER_FOLDER_LIMIT = 100;

function isNoteKey(key: string): boolean {
  return key.startsWith(NOTE_KEY_PREFIX);
}
function noteIdFromKey(key: string): number {
  return Number(key.slice(NOTE_KEY_PREFIX.length));
}
function noteKey(id: number): string {
  return `${NOTE_KEY_PREFIX}${id}`;
}

/**
 * 树节点只展示这些字段；内容/updated_at 变化但标题和类型没变时，
 * 不需要替换 notesByFolder 触发整棵树重渲染。
 */
function sameNoteHeaders(old: Note[] | undefined, next: Note[]): boolean {
  if (!old || old.length !== next.length) return false;
  for (let i = 0; i < old.length; i += 1) {
    const a = old[i];
    const b = next[i];
    if (
      a.id !== b.id ||
      a.title !== b.title ||
      a.note_type !== b.note_type ||
      a.source_file_type !== b.source_file_type ||
      a.is_pinned !== b.is_pinned
    ) {
      return false;
    }
  }
  return true;
}

/** 文件夹树签名：名称/层级/计数/外部挂载标记都没变时，跳过 setFolders */
function folderSignature(list: Folder[]): string {
  return list
    .map((f) =>
      [
        f.id,
        f.name,
        f.parent_id ?? "",
        f.sort_order,
        f.note_count,
        f.office_count ?? 0,
        f.pdf_count ?? 0,
        f.mount_id ?? "",
        f.color ?? "",
        folderSignature(f.children),
      ].join("\u0001"),
    )
    .join("\u0002");
}

function sameFolderTree(a: Folder[], b: Folder[]): boolean {
  return folderSignature(a) === folderSignature(b);
}

/** 收集所有文件夹 id 字符串（用于 defaultExpandAll 场景） */
function collectAllKeys(folders: Folder[]): string[] {
  const keys: string[] = [];
  const walk = (list: Folder[]) => {
    for (const f of list) {
      keys.push(String(f.id));
      if (f.children.length) walk(f.children);
    }
  };
  walk(folders);
  return keys;
}

/** Tree DataNode 扩展：携带 isNote 标志和原始数据，便于 renderTitle 区分 */
type TreeNoteData = { isNote: true; note: Note };
/** isChild：是否为子文件夹（非根级），用于 renderTitle 加视觉小点区分层级 */
/** isExternal：外部挂载镜像文件夹，图标改用 FolderSync */
/** folder：目录树悬停提示要读各类型计数；「未分类」虚拟根没有 folder */
type TreeFolderData = {
  isNote: false;
  isChild: boolean;
  isExternal: boolean;
  folder: Folder | null;
  /** 虚拟根节点：external / internal；外部空占位：external-empty */
  virtualRoot?: "external" | "internal" | "external-empty";
};
type TreeNodeData = TreeNoteData | TreeFolderData;
type EnrichedNode = DataNode & { data?: TreeNodeData };

/** 将 Folder[] + 各文件夹直属文档 转为 antd Tree 的 DataNode[]
 *
 * 子节点顺序：先所有子文件夹（保持原有顺序），后所有直属文档（按 updated_at 倒序，
 * 由后端排序）。单个文件夹文档数 > NOTES_PER_FOLDER_LIMIT 时只展示前 N 条。
 */
function foldersToTreeData(
  folders: Folder[],
  creatingUnderKey: string | null,
  notesByFolder: Map<number, Note[]>,
  tabTitleByNoteId: Map<number, string>,
  showNotes: boolean,
  depth: number = 0,
): EnrichedNode[] {
  return folders.map((f) => {
    const subFolders: EnrichedNode[] = f.children.length
      ? foldersToTreeData(
          f.children,
          creatingUnderKey,
          notesByFolder,
          tabTitleByNoteId,
          showNotes,
          depth + 1,
        )
      : [];

    // 关闭「显示文件」时树上只留文件夹结构
    const noteLeaves: EnrichedNode[] = (!showNotes ? [] : (notesByFolder.get(f.id) ?? []))
      .slice(0, NOTES_PER_FOLDER_LIMIT)
      .map((n) => ({
        key: noteKey(n.id),
        // 当该文档 tab 已打开时，优先用 tabs store 的实时 title（编辑器
        // handleTitleChange 同步进去）→ 用户在编辑器键入即可看到侧边栏跟随。
        // 没打开 tab 时回退到 DB 拉的 n.title。
        title: tabTitleByNoteId.get(n.id) || n.title || "未命名",
        isLeaf: true,
        data: { isNote: true, note: n },
      }));

    const children: EnrichedNode[] = [...subFolders, ...noteLeaves];

    if (creatingUnderKey === String(f.id)) {
      children.unshift({
        key: `${NEW_NODE_PREFIX}${f.id}`,
        title: "",
        isLeaf: true,
      });
    }

    return {
      key: String(f.id),
      // 文档树只显示文件夹名；文档 / Office / PDF 计数改为悬停提示
      title: f.name,
      // 显式 isLeaf:false：children 为 undefined 时 antd Tree 会推断成叶子，
      // 拖拽落在叶子上会被当成"同级排序"，无法 drop-into 折叠的空文件夹。
      isLeaf: false,
      children: children.length ? children : undefined,
      data: {
        isNote: false,
        isChild: depth > 0,
        isExternal: f.mount_id != null,
        folder: f,
      },
    };
  });
}

/** 文件夹悬停提示：文档[n]，Office[m]，PDF[k] */
function folderTooltip(f: Folder): string {
  return `文档 ${f.note_count}，Office ${f.office_count ?? 0}，PDF ${f.pdf_count ?? 0}`;
}

/** 在文件夹树中按 id 查找节点（右键菜单判断加密标记用） */
function findFolderNode(folders: Folder[], id: number): Folder | null {
  for (const f of folders) {
    if (f.id === id) return f;
    if (f.children.length) {
      const found = findFolderNode(f.children, id);
      if (found) return found;
    }
  }
  return null;
}

/** 在文件夹树中按 id 查找名称 */
function findFolderName(folders: Folder[], id: number): string | null {
  for (const f of folders) {
    if (f.id === id) return f.name;
    if (f.children.length) {
      const found = findFolderName(f.children, id);
      if (found !== null) return found;
    }
  }
  return null;
}

/** 获取指定父节点下的所有直接子文件夹 id（parent_id == null 代表根级） */
function getChildIds(folders: Folder[], parentId: number | null): number[] {
  if (parentId === null) return folders.map((f) => f.id);
  let result: number[] = [];
  const walk = (list: Folder[]) => {
    for (const f of list) {
      if (f.id === parentId) {
        result = f.children.map((c) => c.id);
        return;
      }
      if (f.children.length) walk(f.children);
    }
  };
  walk(folders);
  return result;
}

/** 在文件夹树中按 id 查找父节点 id（根节点返回 null；未找到返回 null） */
function findFolderParentId(folders: Folder[], id: number): number | null {
  let result: number | null = null;
  let found = false;
  const walk = (list: Folder[]) => {
    for (const f of list) {
      if (found) return;
      if (f.id === id) {
        result = f.parent_id;
        found = true;
        return;
      }
      if (f.children.length) walk(f.children);
    }
  };
  walk(folders);
  return result;
}

/**
 * 收集从根到 targetId（含）的所有祖先文件夹 id 路径
 *
 * 用于"跳到文档 → 自动展开树"：把这条路径上的所有文件夹从 collapsed 集合中移除，
 * 即可把目标文档所在层级展开到可见。targetId 不在树里时返回空数组。
 */
function collectAncestorFolderIds(folders: Folder[], targetId: number): number[] {
  let path: number[] = [];
  const walk = (list: Folder[], stack: number[]): boolean => {
    for (const f of list) {
      const next = [...stack, f.id];
      if (f.id === targetId) {
        path = next;
        return true;
      }
      if (f.children.length && walk(f.children, next)) return true;
    }
    return false;
  };
  walk(folders, []);
  return path;
}

export function NotesPanel() {
  const navigate = useNavigate();
  const location = useLocation();
  const isUncategorizedActive =
    location.pathname === "/notes" &&
    new URLSearchParams(location.search).get("folder") === "uncategorized";
  const foldersRefreshTick = useAppStore((s) => s.foldersRefreshTick);
  const notesRefreshTick = useAppStore((s) => s.notesRefreshTick);
  const folderEnc = useFolderEncrypt();
  // 订阅 tabs：编辑器 handleTitleChange 实时调 updateTabTitle，这里把 tab.title
  // 当作 ephemeral overlay 覆盖渲染——用户在编辑器输入标题立刻能看到侧边栏跟随，
  // 不必等保存。tab 关闭后 overlay 自然消失，回退到 DB 标题。
  const tabs = useTabsStore((s) => s.tabs);
  const tabTitleByNoteId = useMemo(
    () => new Map(tabs.map((t) => [t.id, t.title])),
    [tabs],
  );
  const { token } = antdTheme.useToken();

  // 文档模块常规设置：是否在文件夹名后显示文档总数
  const { values: notesConfig } = useModuleConfig("notes", {
    show_folder_note_count: true,
  });
  const showFolderNoteCount = notesConfig.show_folder_note_count !== false;

  // 文档结构树是否显示文件（关闭时只显示文件夹层级），偏好持久化
  const [showFilesInTree, setShowFilesInTree] = useState<boolean>(() => {
    try {
      return localStorage.getItem("notes.showFilesInTree") !== "0";
    } catch {
      return true;
    }
  });
  function toggleShowFilesInTree() {
    setShowFilesInTree((prev) => {
      const next = !prev;
      try {
        localStorage.setItem("notes.showFilesInTree", next ? "1" : "0");
      } catch {
        /* 忽略持久化失败 */
      }
      return next;
    });
  }

  // 文件夹直属文档缓存（按 folderId 索引）。
  // 展开时按需加载；notesRefreshTick 变化时清空已加载的项触发重拉。
  const [notesByFolder, setNotesByFolder] = useState<Map<number, Note[]>>(
    () => new Map(),
  );
  // 正在请求的 folderId 集合，避免同一个文件夹并发请求
  const loadingNotesRef = useRef<Set<number>>(new Set());

  // 未分类文档（folder_id IS NULL）：底部"未分类"虚拟节点展开时按需加载，
  // 让用户在 NotesPanel 顶部"+ 新建文档"建出来的 null-folder 文档能立刻看到。
  // 展开/收起态走 store 持久化（跨视图保留），文档列表本地缓存（首次展开后秒开）。
  const uncategorizedExpanded = useAppStore((s) => s.notesUncategorizedExpanded);
  const setUncategorizedExpanded = useAppStore((s) => s.setNotesUncategorizedExpanded);
  const [uncategorizedNotes, setUncategorizedNotes] = useState<Note[]>([]);
  /** 未分类文档总数（与已加载条数解耦：收起时也能显示真实数量） */
  const [uncategorizedTotal, setUncategorizedTotal] = useState(0);
  const loadingUncategorizedRef = useRef(false);

  /** 拉某个文件夹的直属文档（include_descendants=false） */
  async function loadNotesForFolder(folderId: number) {
    if (loadingNotesRef.current.has(folderId)) return;
    loadingNotesRef.current.add(folderId);
    try {
      const r = await noteApi.list({
        folder_id: folderId,
        include_descendants: false,
        page: 1,
        page_size: NOTES_PER_FOLDER_LIMIT,
        // 树是组织视图，按用户自定义顺序展示（sort_order ASC）；
        // 未拖排过的文档 sort_order 由 v31 迁移按 updated_at DESC 初始化，
        // 肉眼仍是时间序，拖排后立刻可见
        sort_by: "custom",
        // 文档树需要显示挂载目录里的 PDF/Word/Excel（索引影子文档）
        include_external_docs: true,
      });
      setNotesByFolder((prev) => {
        // 标题/顺序/类型都没变 → 返回原 Map，React 直接 bail out，
        // 避免外部挂载内容变化时整棵树重渲染。
        if (sameNoteHeaders(prev.get(folderId), r.items)) return prev;
        const next = new Map(prev);
        next.set(folderId, r.items);
        return next;
      });
    } catch (e) {
      console.warn(`[notes-panel] 加载文件夹 ${folderId} 文档失败:`, e);
    } finally {
      loadingNotesRef.current.delete(folderId);
    }
  }

  /** 拉未分类文档（folder_id IS NULL） */
  async function loadUncategorizedNotes() {
    if (loadingUncategorizedRef.current) return;
    loadingUncategorizedRef.current = true;
    try {
      const r = await noteApi.list({
        uncategorized: true,
        page: 1,
        page_size: NOTES_PER_FOLDER_LIMIT,
        sort_by: "custom",
        include_external_docs: true,
      });
      setUncategorizedNotes((prev) =>
        sameNoteHeaders(prev, r.items) ? prev : r.items,
      );
      setUncategorizedTotal(r.total);
    } catch (e) {
      console.warn("[notes-panel] 加载未分类文档失败:", e);
    } finally {
      loadingUncategorizedRef.current = false;
    }
  }

  // 用 store 里的预热缓存做种子，避免首次打开 Panel 时空白闪烁；
  // useEffect 仍会后台 loadFolders 拿最新数据替换。
  const [folders, setFolders] = useState<Folder[]>(
    () => useAppStore.getState().prefetchedFolders ?? [],
  );
  // 仅当无预热缓存且尚未首次 loadFolders 时为 true → 显示 Skeleton 而不是"暂无文件夹"
  const [initialLoading, setInitialLoading] = useState(
    () => useAppStore.getState().prefetchedFolders === null,
  );

  // 文件夹展开状态由 store 的"折叠集合"派生：collapsed 之外的所有文件夹 id 视为展开。
  // 这样新建文件夹默认展开（因为不在 collapsed 集合里），符合直觉；
  // 用户每次操作 → setNotesFolderCollapsed → 自动 persist → 跨视图/重启保留。
  const collapsedFolderKeys = useAppStore((s) => s.notesCollapsedFolderKeys);
  /** 外部挂载点列表：目录树用于只读判断 / 挂载数量展示（加载失败不影响树本身） */
  const [mounts, setMounts] = useState<ExternalMount[]>([]);
  /** 正在强制同步的挂载点 id（树节点同步按钮的 loading 态） */
  const [syncingMountId, setSyncingMountId] = useState<number | null>(null);
  const allFolderKeys = useMemo(() => collectAllKeys(folders), [folders]);
  /** 含两个虚拟根在内的全部可折叠 key（collapsed 集合以它为准） */
  const allCollapsibleKeys = useMemo(
    () => [EXTERNAL_ROOT_KEY, INTERNAL_ROOT_KEY, ...allFolderKeys],
    [allFolderKeys],
  );
  const expandedKeys = useMemo<React.Key[]>(() => {
    const collapsed = new Set(collapsedFolderKeys);
    const folderExpanded: React.Key[] = allCollapsibleKeys.filter(
      (k) => !collapsed.has(k),
    );
    if (uncategorizedExpanded) folderExpanded.push(UNCATEGORIZED_KEY);
    return folderExpanded;
  }, [allCollapsibleKeys, collapsedFolderKeys, uncategorizedExpanded]);

  // 「启动默认收起」开关与会话级标记：开启时每次启动都把文件夹收起一次。
  // 会话标记不持久化，应用重启后自动归 false，从而再次收起。
  const collapseFoldersOnStartup = useAppStore(
    (s) => s.notesCollapseFoldersOnStartup,
  );
  const startupCollapseApplied = useAppStore(
    (s) => s.notesStartupCollapseApplied,
  );

  // 首次进入（含老版本升级后第一次打开）：关闭「启动收起」时默认展开全部文件夹。
  // 之后由用户操作驱动，flag 持久化后不再重置。
  const initialCollapseDone = useAppStore(
    (s) => s.notesFoldersInitialCollapseDone,
  );
  useEffect(() => {
    if (initialCollapseDone) return;
    if (folders.length === 0) return;
    if (!collapseFoldersOnStartup) {
      useAppStore.getState().clearNotesCollapsedFolders();
    }
    useAppStore.getState().markNotesFoldersInitialCollapseDone();
  }, [initialCollapseDone, folders.length, collapseFoldersOnStartup]);

  // 每次启动（本会话首次拿到文件夹）默认全部收起。
  useEffect(() => {
    if (!collapseFoldersOnStartup || startupCollapseApplied) return;
    if (folders.length === 0) return;
    useAppStore.getState().setNotesAllFoldersCollapsed(allCollapsibleKeys);
    useAppStore.getState().markNotesStartupCollapseApplied();
  }, [
    collapseFoldersOnStartup,
    startupCollapseApplied,
    folders.length,
    allCollapsibleKeys,
  ]);

  const [creatingRoot, setCreatingRoot] = useState(false);
  const [newRootName, setNewRootName] = useState("");

  const [creatingUnderKey, setCreatingUnderKey] = useState<string | null>(null);
  const [newChildName, setNewChildName] = useState("");

  const [editingKey, setEditingKey] = useState<string | null>(null);
  const [editingName, setEditingName] = useState("");

  const [selectedKey, setSelectedKey] = useState<string | null>(null);

  /** 文件预览弹窗（md / txt 在应用内预览，Office 类跳工作台） */
  const [filePreview, setFilePreview] = useState<{
    name: string;
    path: string;
    ext: string;
    text: string;
  } | null>(null);
  const [previewLoading, setPreviewLoading] = useState(false);

  async function handlePreviewFile() {
    try {
      const picked = await openDialog({
        multiple: false,
        filters: [
          {
            name: "文档",
            extensions: [
              "md",
              "markdown",
              "txt",
              "docx",
              "docm",
              "pdf",
              "xlsx",
              "xlsm",
            ],
          },
        ],
      });
      const path = Array.isArray(picked) ? picked[0] : picked;
      if (!path) return;

      // Word / PDF / Excel：复用 Office 工作台的只读预览链路
      const officePath = officePathForSource(path);
      if (officePath) {
        navigate(officePath);
        return;
      }

      const ext = path.toLowerCase().split(".").pop() ?? "";
      if (ext !== "md" && ext !== "markdown" && ext !== "txt") {
        message.info("该文件类型暂不支持应用内预览");
        return;
      }

      setPreviewLoading(true);
      const base64 = await sourceFileApi.readFileAsBase64(path);
      // 按 UTF-8 解码：直接 atob 会把中文变成乱码
      const bytes = Uint8Array.from(atob(base64), (c) => c.charCodeAt(0));
      const text = new TextDecoder("utf-8").decode(bytes);
      setFilePreview({
        name: path.split(/[\\/]/).pop() ?? "未命名",
        path,
        ext,
        text,
      });
    } catch (e) {
      message.error(`预览失败：${e}`);
    } finally {
      setPreviewLoading(false);
    }
  }

  /** md / txt 预览后可按原「打开 md」流程导入为新文档 */
  function handlePreviewImport() {
    if (!filePreview) return;
    const path = filePreview.path;
    setFilePreview(null);
    // shell-first：先到打开中页面，导入在那边异步完成
    navigate(`/notes/opening?path=${encodeURIComponent(path)}`);
  }

  const [contextMenu, setContextMenu] = useState<{
    key: string;
    name: string;
    x: number;
    y: number;
    ts: number;
  } | null>(null);

  /** OS 文件拖拽到面板时的高亮态（只对包含 Files 的 dataTransfer 生效，不干扰 Tree 内部拖拽） */
  const [fileDragOver, setFileDragOver] = useState(false);
  /** 拖入文件夹的批量导入进度（null = 未在导入） */
  const [folderImportProgress, setFolderImportProgress] = useState<{
    done: number;
    total: number;
  } | null>(null);

  // 扫描文件夹导入的预览弹窗状态
  const [importPreview, setImportPreview] = useState<{
    files: ScannedFile[];
    rootPath: string;
    folderId: number;
  } | null>(null);

  // 右键"从模板…"弹窗状态：folderId=null 表示尚未打开
  const [templatePickerFolder, setTemplatePickerFolder] = useState<number | null>(null);
  /** 文件夹导出弹窗目标（支持保留目录结构 / 合并为单个文件） */
  const [exportFolderTarget, setExportFolderTarget] = useState<{
    id: number | null;
    name: string;
  } | null>(null);

  // 外部点击 / Esc 关闭由 ContextMenuOverlay 内部自管，无需在此挂监听

  // 双击判定：300ms 内同一节点视为双击（进入重命名）
  const lastClickRef = useRef<{ key: string; time: number } | null>(null);
  // Esc 取消编辑时置 true，后续 onBlur 跳过提交
  const cancelEditRef = useRef(false);

  useEffect(() => {
    loadFolders();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [foldersRefreshTick]);

  /**
   * URL → 树状态同步：当路由进入 /notes/:id（来自搜索面板、Ctrl+K、首页 dropdown 等）时，
   *
   *   1. 立刻把 selectedKey 设到该文档，让侧栏高亮一致
   *   2. 异步查 note.folder_id：
   *        - null → 展开"未分类"虚拟节点 + 触发拉取
   *        - 非 null → 收集从根到 folder 的所有祖先 id，
   *          从 collapsed 集合中移除，让该层级在树上可见 + 拉文档列表
   *
   * 不依赖任何缓存（直接 noteApi.get 拿权威 folder_id），避免缓存陈旧导致跳错位置。
   * folders 加进 deps：首次 panel mount 时 folders 可能还在加载，等加载完会重跑这条 effect。
   */
  const noteIdFromUrl = useMemo<number | null>(() => {
    const m = location.pathname.match(/^\/notes\/(\d+)$/);
    return m ? Number(m[1]) : null;
  }, [location.pathname]);

  useEffect(() => {
    if (noteIdFromUrl == null) return;

    // ① 立即高亮（不等异步）—— 用户视觉立刻有反馈
    setSelectedKey(noteKey(noteIdFromUrl));

    // ② 异步：查 folder_id 并展开到对应位置
    let cancelled = false;
    noteApi
      .get(noteIdFromUrl)
      .then((note) => {
        if (cancelled) return;
        const fid = note.folder_id;
        if (fid === null) {
          // 未分类：展开虚拟节点 + 拉文档
          const store = useAppStore.getState();
          if (!store.notesUncategorizedExpanded) {
            store.setNotesUncategorizedExpanded(true);
          }
          if (store.notesCollapsedFolderKeys.includes(INTERNAL_ROOT_KEY)) {
            store.setNotesFolderCollapsed(INTERNAL_ROOT_KEY, false);
          }
          if (uncategorizedNotes.length === 0) {
            void loadUncategorizedNotes();
          }
        } else {
          // 在文件夹下：把祖先全展开；同时展开所属的虚拟根（外部/内部）
          const path = collectAncestorFolderIds(folders, fid);
          if (path.length > 0) {
            const expandKeys = new Set(path.map(String));
            const targetNode = findFolderNode(folders, fid);
            expandKeys.add(
              targetNode?.mount_id != null
                ? EXTERNAL_ROOT_KEY
                : INTERNAL_ROOT_KEY,
            );
            const store = useAppStore.getState();
            const newCollapsed = store.notesCollapsedFolderKeys.filter(
              (k) => !expandKeys.has(k),
            );
            if (
              newCollapsed.length !== store.notesCollapsedFolderKeys.length
            ) {
              store.setNotesAllFoldersCollapsed(newCollapsed);
            }
          }
          // 拉这个文件夹的直属文档（懒加载缓存）
          if (!notesByFolder.has(fid)) {
            void loadNotesForFolder(fid);
          }
        }
      })
      .catch(() => {
        // 文档不存在 / 已删，安静失败：保留高亮即可，不打扰用户
      });

    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [noteIdFromUrl, folders]);

  // notes 数据变化时（新建/编辑/删除 / 外部挂载同步）：
  // 原地重拉已展开的文件夹，**不清空 notesByFolder**。
  //
  // 之前先 `setNotesByFolder(new Map())` 会让所有文件夹子节点瞬间消失，
  // 等异步请求回来再出现 —— 外部挂载每轮扫描触发刷新时，左侧树会明显跳动。
  // 现在保留旧列表，等新数据回来再逐文件夹替换，视觉上更稳定。
  useEffect(() => {
    const expandedFolderIds: number[] = [];
    for (const k of expandedKeys) {
      const s = String(k);
      if (!s.startsWith(NEW_NODE_PREFIX) && !isNoteKey(s)) {
        const id = Number(s);
        if (Number.isFinite(id)) expandedFolderIds.push(id);
      }
    }
    expandedFolderIds.forEach((id) => void loadNotesForFolder(id));
    // 同步重拉未分类（仅在已展开时；折叠态等下次展开按需拉）
    if (uncategorizedExpanded) {
      void loadUncategorizedNotes();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [notesRefreshTick]);

  // 未分类总数：不展开也要显示。只取 total，不把整页文档塞进内存。
  useEffect(() => {
    let cancelled = false;
    noteApi
      .list({
        uncategorized: true,
        page: 1,
        page_size: 1,
        include_external_docs: true,
      })
      .then((r) => {
        if (!cancelled) setUncategorizedTotal(r.total);
      })
      .catch(() => {
        /* 计数失败不影响树本身 */
      });
    return () => {
      cancelled = true;
    };
  }, [notesRefreshTick]);

  // 切换"未分类"展开：展开时第一次进入要拉数据；折叠不卸载缓存（下次展开秒开）
  useEffect(() => {
    if (uncategorizedExpanded && uncategorizedNotes.length === 0) {
      void loadUncategorizedNotes();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [uncategorizedExpanded]);

  /**
   * 展开/收起：把 antd 给的 keys 视作"用户期望展开的全集"，
   * 反推折叠集合 = 所有现存文件夹 id - 期望展开的 → 写入 store 持久化。
   * 同时对"新出现"的展开节点触发按需加载。
   */
  function handleExpand(keys: React.Key[]) {
    const expandedFolderSet = new Set<string>();
    let nextUncatExpanded = false;
    for (const k of keys) {
      const s = String(k);
      if (s === UNCATEGORIZED_KEY) {
        nextUncatExpanded = true;
        continue;
      }
      if (s === EXTERNAL_EMPTY_KEY) continue;
      if (isVirtualRootKey(s)) {
        expandedFolderSet.add(s);
        continue;
      }
      if (s.startsWith(NEW_NODE_PREFIX) || isNoteKey(s)) continue;
      if (Number.isFinite(Number(s))) expandedFolderSet.add(s);
    }

    // 同步未分类节点的展开态到 store（持久化跨视图保留）
    if (nextUncatExpanded !== uncategorizedExpanded) {
      setUncategorizedExpanded(nextUncatExpanded);
      if (nextUncatExpanded && uncategorizedNotes.length === 0) {
        void loadUncategorizedNotes();
      }
    }

    const prevSet = new Set(expandedKeys.map(String));
    const newCollapsed = allCollapsibleKeys.filter(
      (k) => !expandedFolderSet.has(k),
    );
    useAppStore.getState().setNotesAllFoldersCollapsed(newCollapsed);

    for (const k of expandedFolderSet) {
      if (prevSet.has(k)) continue;
      const id = Number(k);
      if (Number.isFinite(id) && !notesByFolder.has(id)) {
        void loadNotesForFolder(id);
      }
    }
  }

  // 初次拿到文件夹后，对默认展开的文件夹批量预热文档，避免一打开就要点一下才显示
  useEffect(() => {
    if (folders.length === 0 || expandedKeys.length === 0) return;
    for (const k of expandedKeys) {
      const s = String(k);
      if (s.startsWith(NEW_NODE_PREFIX) || isNoteKey(s)) continue;
      const id = Number(s);
      if (Number.isFinite(id) && !notesByFolder.has(id)) {
        void loadNotesForFolder(id);
      }
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [folders, expandedKeys]);

  async function loadFolders() {
    try {
      const [list, mountList] = await Promise.all([
        folderApi.list(),
        mountApi.list().catch(() => null),
      ]);
      setFolders((prev) => (sameFolderTree(prev, list) ? prev : list));
      if (mountList) setMounts(mountList);
      // 顺手清理已删除文件夹在折叠集合里的孤儿 id，避免持久化无限沉淀
      // （两个虚拟根的 key 永远合法，不能被 prune 掉）
      useAppStore
        .getState()
        .pruneNotesCollapsedFolders([
          EXTERNAL_ROOT_KEY,
          INTERNAL_ROOT_KEY,
          ...collectAllKeys(list),
        ]);
    } catch (e) {
      console.error("加载文件夹失败:", e);
    } finally {
      setInitialLoading(false);
    }
  }

  /** 外部同步文件夹的强制同步刷新：忽略增量缓存重建索引，仍遵守该挂载的同步范围/类型设置 */
  async function handleForceSyncMount(mount: ExternalMount, e: React.MouseEvent) {
    e.stopPropagation();
    e.preventDefault();
    if (syncingMountId !== null) return;
    setSyncingMountId(mount.id);
    try {
      const r = await mountApi.scan(mount.id, true);
      if (r.errors.length) {
        message.warning(
          `「${mount.name}」同步完成：扫描 ${r.scanned} 篇，${r.errors.length} 个错误`,
        );
      } else {
        message.success(`「${mount.name}」已强制同步：扫描 ${r.scanned} 篇`);
      }
      // 刷新树与文档列表（后端同时会广播 db:external-changed）
      loadFolders();
      useAppStore.getState().bumpNotesRefresh();
    } catch (err) {
      message.error(`同步失败: ${err}`);
    } finally {
      setSyncingMountId(null);
    }
  }

  // ─── 创建（根级 / 子级） ───────────────────────

  async function submitCreateRoot() {
    if (cancelEditRef.current) {
      cancelEditRef.current = false;
      setCreatingRoot(false);
      setNewRootName("");
      return;
    }
    const name = newRootName.trim();
    if (!name) {
      setCreatingRoot(false);
      setNewRootName("");
      return;
    }
    try {
      await folderApi.create(name);
      setNewRootName("");
      setCreatingRoot(false);
      loadFolders();
      useAppStore.getState().bumpFoldersRefresh();
    } catch (e) {
      message.error(String(e));
    }
  }

  async function submitCreateChild() {
    if (cancelEditRef.current) {
      cancelEditRef.current = false;
      setCreatingUnderKey(null);
      setNewChildName("");
      return;
    }
    const name = newChildName.trim();
    const parentKey = creatingUnderKey;
    if (!name || !parentKey) {
      setCreatingUnderKey(null);
      setNewChildName("");
      return;
    }
    try {
      await folderApi.create(name, Number(parentKey));
      setNewChildName("");
      setCreatingUnderKey(null);
      useAppStore.getState().setNotesFolderCollapsed(parentKey, false);
      loadFolders();
      useAppStore.getState().bumpFoldersRefresh();
    } catch (e) {
      message.error(String(e));
    }
  }

  function startCreateChild(parentKey: string) {
    setCreatingUnderKey(parentKey);
    setNewChildName("");
    useAppStore.getState().setNotesFolderCollapsed(parentKey, false);
  }

  // ─── 重命名 ─────────────────────────────────

  function startRename(key: string, currentName: string) {
    setEditingKey(key);
    setEditingName(currentName);
  }

  async function submitRename() {
    if (cancelEditRef.current) {
      cancelEditRef.current = false;
      setEditingKey(null);
      setEditingName("");
      return;
    }
    if (!editingKey) return;
    const key = editingKey;
    const name = editingName.trim();

    // 文档重命名：复用 update_note Command（带原 content / folder_id 一起更新）
    if (isNoteKey(key)) {
      const id = noteIdFromKey(key);
      const note = findNoteById(id);
      if (!note) {
        setEditingKey(null);
        setEditingName("");
        return;
      }
      if (!name || name === note.title) {
        setEditingKey(null);
        setEditingName("");
        return;
      }
      // 加密文档的 content 是占位符，直接 update_note 会把真实加密内容覆盖掉。
      // 引导用户在编辑器里改标题（那里能拿到解密后内容）。
      if (note.is_encrypted) {
        message.info("加密文档请在编辑器内修改标题");
        setEditingKey(null);
        setEditingName("");
        return;
      }
      try {
        // 列表接口不再返回正文：改名先取完整文档再写回，避免清空正文
        const fresh = await noteApi.get(id);
        await noteApi.update(id, {
          title: name,
          content: fresh.content,
          folder_id: fresh.folder_id,
        });
        setEditingKey(null);
        setEditingName("");
        useAppStore.getState().bumpNotesRefresh();
        // 同步 TabBar：编辑器只在自己改 title 时调 updateTabTitle，从这里
        // 改名要主动通知 tabs store，否则顶部标签栏还在显示旧标题
        useTabsStore.getState().updateTabTitle(id, name);
      } catch (e) {
        message.error(String(e));
      }
      return;
    }

    const original = findFolderName(folders, Number(key));
    if (!name || name === original) {
      setEditingKey(null);
      setEditingName("");
      return;
    }
    try {
      await folderApi.rename(Number(key), name);
      setEditingKey(null);
      setEditingName("");
      loadFolders();
      useAppStore.getState().bumpFoldersRefresh();
    } catch (e) {
      message.error(String(e));
    }
  }

  // ─── 删除 ─────────────────────────────────

  function confirmDelete(key: string, name: string) {
    Modal.confirm({
      title: `删除文件夹"${name}"`,
      content: "若文件夹下含有子文件夹或文档，将拒绝删除。请先清空内容。",
      okText: "删除",
      okType: "danger",
      cancelText: "取消",
      async onOk() {
        try {
          await folderApi.delete(Number(key));
          if (selectedKey === key) setSelectedKey(null);
          loadFolders();
          useAppStore.getState().bumpFoldersRefresh();
        } catch (e) {
          message.error(String(e));
          throw e;
        }
      },
    });
  }

  // ─── 拖拽移动 ───────────────────────────────

  type DropInfo = {
    node: { key: React.Key; pos: string };
    dragNode: { key: React.Key };
    dropPosition: number;
    dropToGap: boolean;
  };

  async function handleDrop(info: DropInfo) {
    // 防御：OS 文件拖入时 antd Tree 的 onDrop 理论上不会触发（内部无 dragNode），
    // 但不同版本行为有差异，保底校验避免 undefined.key 抛错
    if (!info.dragNode || info.dragNode.key == null) return;
    const dragKey = String(info.dragNode.key);
    const dropKey = String(info.node.key);
    if (dragKey.startsWith(NEW_NODE_PREFIX) || dropKey.startsWith(NEW_NODE_PREFIX)) return;
    // 虚拟根节点（外部同步目录 / 内部文档目录）及其占位节点不参与拖拽
    if (isVirtualRootKey(dragKey) || isVirtualRootKey(dropKey)) return;
    if (dragKey === EXTERNAL_EMPTY_KEY || dropKey === EXTERNAL_EMPTY_KEY) return;

    // ── 文档拖动 → 跨 folder 改 folder_id；同 folder 内调 reorder 改 sort_order ──
    // Why: 跨 folder 时改 sort_order 没意义（用户肯定还要再拖到目标位置），保持原行为；
    //      同 folder 时拖到另一文档上/旁 → 重排，注意：仅在列表页"自定义排序"模式下可见
    if (isNoteKey(dragKey)) {
      const noteId = noteIdFromKey(dragKey);
      const note = findNoteById(noteId);
      if (!note) return;

      // 计算目标 folderId：
      //   - 落在文件夹节点上（!dropToGap） → 目标 = 该文件夹
      //   - 落在文件夹之间的 gap → 目标 = 该文件夹的父
      //   - 落在另一篇文档上/旁 → 目标 = 那篇文档所在的文件夹
      let targetFolderId: number | null;
      let dropNoteId: number | null = null;
      if (isNoteKey(dropKey)) {
        dropNoteId = noteIdFromKey(dropKey);
        const dropNote = findNoteById(dropNoteId);
        targetFolderId = dropNote ? dropNote.folder_id : note.folder_id;
      } else if (dropKey === UNCATEGORIZED_KEY) {
        // 拖到「未分类」虚拟根 → 目标 = null（folder_id IS NULL）
        targetFolderId = null;
      } else {
        const dropFolderId = Number(dropKey);
        if (!Number.isFinite(dropFolderId)) return;
        targetFolderId = info.dropToGap
          ? findFolderParentId(folders, dropFolderId)
          : dropFolderId;
      }

      // 跨 folder：保持原"只换 folder_id"行为
      if (targetFolderId !== note.folder_id) {
        // 外部同步目录与内部文档目录之间禁止互拖：
        // 外部文档是磁盘原文件的影子，挪目录会撕裂挂载索引；内部文档也不能塞进外部镜像目录
        const sourceNode =
          note.folder_id != null
            ? findFolderNode(folders, note.folder_id)
            : null;
        const targetNode =
          targetFolderId != null
            ? findFolderNode(folders, targetFolderId)
            : null;
        const sourceExternal = sourceNode?.mount_id != null;
        const targetExternal = targetNode?.mount_id != null;
        if (sourceExternal !== targetExternal) {
          message.info(
            sourceExternal
              ? "外部同步目录中的文档不能拖入内部文档目录"
              : "内部文档不能拖入外部同步目录",
          );
          return;
        }
        try {
          await noteApi.moveToFolder(noteId, targetFolderId);
          useAppStore.getState().bumpNotesRefresh();
        } catch (e) {
          message.error(String(e));
        }
        return;
      }

      // 同 folder + dropNode 是文件夹（不是文档叶子）
      // → 用户视觉是"拖到文档列表头部上方的 gap"（子文件夹在前、文档在后）
      // → 把 dragNote 插到文档列表最前
      if (dropNoteId == null) {
        const siblings: Note[] =
          targetFolderId == null
            ? uncategorizedNotes
            : (notesByFolder.get(targetFolderId) ?? []);
        const withoutDrag = siblings.filter((n) => n.id !== noteId);
        const newOrder = [note, ...withoutDrag];
        // 乐观更新：startTransition 让 antd Tree 先完成 onDrop 内部清理 paint，
        // 下一帧再 commit 新 treeData，消除"拖完瞬间"的闪烁
        startTransition(() => {
          if (targetFolderId == null) {
            setUncategorizedNotes(newOrder);
          } else {
            setNotesByFolder((prev) => {
              const next = new Map(prev);
              next.set(targetFolderId!, newOrder);
              return next;
            });
          }
        });
        try {
          await noteApi.reorder(newOrder.map((n) => n.id));
          if (targetFolderId == null) {
            loadingUncategorizedRef.current = false;
            void loadUncategorizedNotes();
          } else {
            loadingNotesRef.current.delete(targetFolderId);
            void loadNotesForFolder(targetFolderId);
          }
          useAppStore.getState().bumpNotesRefresh();
        } catch (e) {
          message.error(String(e));
        }
        return;
      }
      // 同 folder + 落在另一文档叶子上/旁 → 计算精确插入位置
      if (dropNoteId === noteId) return;
      const dropNote = findNoteById(dropNoteId);
      if (!dropNote) return;
      // 同档校验：list_notes 第一排序键是 is_pinned DESC，置顶文档永远在前。
      // 跨档拖排 sort_order 写入后视觉上会"跳回"置顶档，体验非常迷惑——直接拒绝
      if (note.is_pinned !== dropNote.is_pinned) {
        message.info(
          note.is_pinned
            ? "置顶文档不能拖到普通文档之间（先取消置顶）"
            : "普通文档不能拖到置顶文档之间（先置顶它）",
        );
        return;
      }
      const siblings: Note[] =
        targetFolderId == null
          ? uncategorizedNotes
          : (notesByFolder.get(targetFolderId) ?? []);
      const withoutDrag = siblings.filter((n) => n.id !== noteId);
      const dropIdx = withoutDrag.findIndex((n) => n.id === dropNoteId);
      if (dropIdx < 0) return;
      // antd Tree 的 dropPosition 相对父级位置；diff 出 dropOffset 判断"落在前/后"
      const posArr = info.node.pos.split("-");
      const dropOffset =
        info.dropPosition - Number(posArr[posArr.length - 1]);
      const insertIdx = dropOffset > 0 ? dropIdx + 1 : dropIdx;
      const newOrder = [...withoutDrag];
      newOrder.splice(insertIdx, 0, note);
      // 乐观更新：startTransition 让 antd Tree 先完成 onDrop 内部清理 paint，
      // 下一帧再 commit 新 treeData，消除"拖完瞬间"的闪烁
      startTransition(() => {
        if (targetFolderId == null) {
          setUncategorizedNotes(newOrder);
        } else {
          setNotesByFolder((prev) => {
            const next = new Map(prev);
            next.set(targetFolderId!, newOrder);
            return next;
          });
        }
      });
      try {
        await noteApi.reorder(newOrder.map((n) => n.id));
        useAppStore.getState().bumpNotesRefresh();
      } catch (e) {
        message.error(String(e));
        // 失败回滚：重拉
        if (targetFolderId == null) {
          loadingUncategorizedRef.current = false;
          void loadUncategorizedNotes();
        } else {
          loadingNotesRef.current.delete(targetFolderId);
          void loadNotesForFolder(targetFolderId);
        }
      }
      return;
    }

    // 拖动文件夹时：目标若是文档，忽略
    if (isNoteKey(dropKey)) return;

    // 外部镜像文件夹不允许拖拽（改名/移动/排序由挂载管理），目标也不能是外部镜像文件夹
    const dragFolderNode = findFolderNode(folders, Number(dragKey));
    const dropFolderNode = findFolderNode(folders, Number(dropKey));
    if (dragFolderNode?.mount_id != null) return;
    if (dropFolderNode?.mount_id != null) {
      message.info("不能把内部文件夹拖入外部同步目录");
      return;
    }

    const dragId = Number(dragKey);
    const dropId = Number(dropKey);
    const currentParentId = findFolderParentId(folders, dragId);

    const posArr = info.node.pos.split("-");
    const dropOffset = info.dropPosition - Number(posArr[posArr.length - 1]);

    try {
      if (!info.dropToGap) {
        if (currentParentId === dropId) {
          const siblings = getChildIds(folders, dropId);
          const withoutDrag = siblings.filter((id) => id !== dragId);
          await folderApi.reorder([dragId, ...withoutDrag]);
        } else {
          await folderApi.move(dragId, dropId);
          const siblings = getChildIds(folders, dropId);
          await folderApi.reorder([dragId, ...siblings]);
        }
        loadFolders();
        useAppStore.getState().bumpFoldersRefresh();
        return;
      }

      const newParentId = findFolderParentId(folders, dropId);
      const rawSiblings = getChildIds(folders, newParentId);
      const withoutDrag = rawSiblings.filter((id) => id !== dragId);
      const targetIdx = withoutDrag.indexOf(dropId);
      const insertIdx = dropOffset <= 0 ? targetIdx : targetIdx + 1;
      const newOrder = [...withoutDrag];
      newOrder.splice(insertIdx, 0, dragId);

      if (currentParentId !== newParentId) {
        await folderApi.move(dragId, newParentId);
      }
      await folderApi.reorder(newOrder);
      loadFolders();
      useAppStore.getState().bumpFoldersRefresh();
    } catch (e) {
      message.error(String(e));
    }
  }

  // ─── 单击/双击 ─────────────────────────────

  /** 在 notesByFolder 缓存 + 未分类列表 里按 id 查找文档 */
  function findNoteById(id: number): Note | null {
    for (const list of notesByFolder.values()) {
      const found = list.find((n) => n.id === id);
      if (found) return found;
    }
    return uncategorizedNotes.find((n) => n.id === id) ?? null;
  }

  function handleTitleClick(key: string) {
    if (key.startsWith(NEW_NODE_PREFIX)) return;
    if (editingKey === key) return;

    // 两个固定虚拟根：点击 = 展开/收起（不是真实文件夹，不参与路由选中）
    if (isVirtualRootKey(key)) {
      const collapsed = collapsedFolderKeys.includes(key);
      useAppStore.getState().setNotesFolderCollapsed(key, !collapsed);
      return;
    }
    // 外部同步目录为空时的占位节点 → 去挂载管理页添加外部目录
    if (key === EXTERNAL_EMPTY_KEY) {
      navigate("/mounts");
      return;
    }

    // 「未分类」虚拟根节点：点击 = 切换展开 + 跳转 /notes?folder=uncategorized
    if (key === UNCATEGORIZED_KEY) {
      const cur = uncategorizedExpanded;
      setUncategorizedExpanded(!cur);
      if (!cur && uncategorizedNotes.length === 0) {
        void loadUncategorizedNotes();
      }
      if (selectedKey === UNCATEGORIZED_KEY) {
        setSelectedKey(null);
        navigate("/notes");
      } else {
        setSelectedKey(UNCATEGORIZED_KEY);
        navigate("/notes?folder=uncategorized");
      }
      return;
    }

    // 文档叶节点：单击打开编辑器；300ms 内同节点二次点击 → 进入重命名
    if (isNoteKey(key)) {
      const now = Date.now();
      const last = lastClickRef.current;
      if (last && last.key === key && now - last.time < 300) {
        lastClickRef.current = null;
        const note = findNoteById(noteIdFromKey(key));
        if (note) startRename(key, note.title || "");
        return;
      }
      lastClickRef.current = { key, time: now };
      const id = noteIdFromKey(key);
      if (Number.isFinite(id)) {
        const note = findNoteById(id);
        setSelectedKey(key);
        // 白板直接进画布页，避免先进编辑器再重定向的闪动
        if (note?.note_type === "whiteboard") {
          navigate(`/whiteboard/${id}`);
          return;
        }
        void (async () => {
          const officePath = await officePathForNote(note);
          navigate(officePath ?? `/notes/${id}`);
        })();
      }
      return;
    }

    const now = Date.now();
    const last = lastClickRef.current;
    if (last && last.key === key && now - last.time < 300) {
      lastClickRef.current = null;
      const name = findFolderName(folders, Number(key));
      if (name !== null) startRename(key, name);
      return;
    }

    lastClickRef.current = { key, time: now };

    // 点文件夹标题只做选中/取消选中，不再展开或收起任何文件夹。
    // 展开/收起统一交给左侧 chevron（onExpand）。
    if (selectedKey === key) {
      setSelectedKey(null);
      navigate("/notes");
    } else {
      setSelectedKey(key);
      navigate(`/notes?folder=${key}`);
    }
  }

  // ─── F2 快捷键 ─────────────────────────────

  function handleTreeKeyDown(e: React.KeyboardEvent) {
    if (e.key === "F2" && selectedKey && !editingKey) {
      const name = findFolderName(selectedKey ? folders : [], Number(selectedKey));
      if (name !== null) {
        e.preventDefault();
        startRename(selectedKey, name);
      }
    }
  }

  // ─── 右键菜单 ─────────────────────────────

  function buildMenuItems(key: string, name: string): ContextMenuEntry[] {
    const close = () => setContextMenu(null);

    // ─── 文档叶子菜单 ───
    if (isNoteKey(key)) {
      const noteId = noteIdFromKey(key);
      const note = findNoteById(noteId);
      const isPinned = note?.is_pinned ?? false;
      return [
        {
          key: "open",
          icon: <ExternalLink size={14} />,
          label: "打开",
          onClick: () => {
            close();
            if (note?.note_type === "whiteboard") {
              navigate(`/whiteboard/${noteId}`);
              return;
            }
            void (async () => {
              const officePath = await officePathForNote(note);
              navigate(officePath ?? `/notes/${noteId}`);
            })();
          },
        },
        {
          key: "rename",
          icon: <Edit3 size={14} />,
          label: "重命名",
          onClick: () => {
            startRename(key, name);
            close();
          },
        },
        {
          key: "copy-wiki",
          icon: <Copy size={14} />,
          label: "复制 wiki 链接",
          onClick: () => {
            navigator.clipboard
              .writeText(`[[${name}]]`)
              .then(() => message.success("已复制"))
              .catch((err) => message.error(String(err)));
            close();
          },
        },
        {
          key: "toggle-pin",
          icon: isPinned ? <PinOff size={14} /> : <Pin size={14} />,
          label: isPinned ? "取消置顶" : "置顶",
          onClick: async () => {
            close();
            try {
              const next = await noteApi.togglePin(noteId);
              message.success(next ? "已置顶" : "已取消置顶");
              useAppStore.getState().bumpNotesRefresh();
            } catch (e) {
              message.error(String(e));
            }
          },
        },
        { type: "divider" },
        {
          key: "soft-delete",
          icon: <Trash2 size={14} />,
          label: "移到回收站",
          danger: true,
          onClick: async () => {
            close();
            try {
              await trashApi.softDelete(noteId);
              useTabsStore.getState().closeTab(noteId);
              message.success("已移到回收站");
              useAppStore.getState().bumpNotesRefresh();
            } catch (e) {
              message.error(String(e));
            }
          },
        },
      ];
    }

    // ─── 两个固定虚拟根菜单 ───
    if (key === EXTERNAL_ROOT_KEY) {
      return [
        {
          key: "add-mount",
          icon: <FolderSync size={14} />,
          label: "添加外部目录…",
          onClick: () => {
            close();
            navigate("/mounts");
          },
        },
        {
          key: "collapse-root",
          icon: <ChevronsDownUp size={14} />,
          label: "折叠 / 展开",
          onClick: () => {
            close();
            const collapsed = collapsedFolderKeys.includes(EXTERNAL_ROOT_KEY);
            useAppStore
              .getState()
              .setNotesFolderCollapsed(EXTERNAL_ROOT_KEY, !collapsed);
          },
        },
      ];
    }
    if (key === INTERNAL_ROOT_KEY) {
      return [
        {
          key: "new-internal-root",
          icon: <Plus size={14} />,
          label: "新建内部文件夹",
          onClick: () => {
            close();
            useAppStore
              .getState()
              .setNotesFolderCollapsed(INTERNAL_ROOT_KEY, false);
            setCreatingRoot(true);
          },
        },
        {
          key: "collapse-root",
          icon: <ChevronsDownUp size={14} />,
          label: "折叠 / 展开",
          onClick: () => {
            close();
            const collapsed = collapsedFolderKeys.includes(INTERNAL_ROOT_KEY);
            useAppStore
              .getState()
              .setNotesFolderCollapsed(INTERNAL_ROOT_KEY, !collapsed);
          },
        },
      ];
    }

    // ─── 文件夹菜单（原有逻辑） ───
    const folderId = Number(key);

    // 外部挂载的镜像文件夹：只提供可落盘/无副作用操作，隐藏普通文件夹的
    // 新建子文件夹 / 重命名 / 删除 / 导入 / 加密（这些由挂载管理或磁盘侧负责）
    const folderNode = findFolderNode(folders, folderId);
    if (folderNode?.mount_id != null) {
      const mount = mounts.find((m) => m.id === folderNode.mount_id);
      const readOnly = mount?.readOnly ?? false;
      return [
        {
          key: "new-note-external",
          icon: <NotebookText size={14} />,
          label: readOnly ? "只读挂载，不能新建文档" : "在此新建文档（写入磁盘）",
          disabled: readOnly,
          onClick: () => {
            createBlankAndOpen(folderId, navigate);
            close();
          },
        },
        { type: "divider" },
        {
          key: "ask-ai-folder",
          icon: <Sparkles size={14} />,
          label: "对此文件夹问 AI",
          onClick: async () => {
            close();
            try {
              const conv = await aiChatApi.createConversation(
                `📁 ${name}`,
                undefined,
                folderId,
              );
              navigate("/ai", { state: { activeConvId: conv.id } });
            } catch (e) {
              message.error(`发起文件夹问答失败: ${e}`);
            }
          },
        },
        {
          key: "export-folder",
          icon: <FileDown size={14} />,
          label: "导出此文件夹…",
          onClick: () => {
            close();
            setExportFolderTarget({ id: folderId, name });
          },
        },
      ];
    }

    return [
      // ─── 创建：高频操作放第一位 ───
      {
        key: "new-note",
        icon: <NotebookText size={14} />,
        label: "在此新建文档",
        onClick: () => {
          createBlankAndOpen(folderId, navigate);
          close();
        },
      },
      {
        key: "new-child",
        icon: <Plus size={14} />,
        label: "新建子文件夹",
        onClick: () => {
          startCreateChild(key);
          close();
        },
      },
      { type: "divider" },
      // ─── 对此文件夹问 AI：新建一个检索范围限定到本文件夹（含子孙）的会话并跳转 ───
      {
        key: "ask-ai-folder",
        icon: <Sparkles size={14} />,
        label: "对此文件夹问 AI",
        onClick: async () => {
          close();
          try {
            const conv = await aiChatApi.createConversation(
              `📁 ${name}`,
              undefined,
              folderId,
            );
            navigate("/ai", { state: { activeConvId: conv.id } });
          } catch (e) {
            message.error(`发起文件夹问答失败: ${e}`);
          }
        },
      },
      {
        key: "export-folder",
        icon: <FileDown size={14} />,
        label: "导出此文件夹…",
        onClick: () => {
          close();
          setExportFolderTarget({ id: folderId, name });
        },
      },
      { type: "divider" },
      {
        key: "new-from-template",
        icon: <LayoutTemplate size={14} />,
        label: "从模板新建…",
        onClick: () => {
          setTemplatePickerFolder(folderId);
          close();
        },
      },
      { type: "divider" },
      // ─── 导入：与"+ 新建文档"按钮口径一致（MD/TXT/PDF/EPUB/Word），文件夹递归是侧边栏独占 ───
      {
        key: "import-text",
        icon: <FileTypeIcon type="md" size={14} />,
        label: "导入 Markdown / TXT 文件…",
        onClick: () => {
          void importTextFlow(folderId);
          close();
        },
      },
      {
        key: "import-md-folder",
        icon: <FolderOpen size={14} />,
        label: "导入 Markdown 文件夹…",
        onClick: () => {
          void handleImportMdFolder(key);
          close();
        },
      },
      {
        key: "import-pdf",
        icon: <FileTypeIcon type="pdf" size={14} />,
        label: "导入 PDF…",
        onClick: () => {
          void importPdfsFlow(folderId);
          close();
        },
      },
      {
        key: "import-epub",
        icon: <FileTypeIcon type="epub" size={14} />,
        label: "导入 EPUB…",
        onClick: () => {
          void importEpubsFlow(folderId);
          close();
        },
      },
      {
        key: "import-word",
        icon: <FileTypeIcon type="docx" size={14} />,
        label: "导入 Word…",
        onClick: () => {
          void importWordFlow(folderId);
          close();
        },
      },
      { type: "divider" },
      // 加密文件夹：里面（含子文件夹）的文档全部加密，新建 / 移入的自动加密
      (() => {
        const node = findFolderNode(folders, folderId);
        const inherited =
          !node?.is_encrypted && isFolderEncrypted(folders, node?.parent_id);
        return {
          key: "encrypt-folder",
          icon: node?.is_encrypted ? <Unlock size={14} /> : <Lock size={14} />,
          label: node?.is_encrypted
            ? "取消文件夹加密…"
            : inherited
              ? "加密文件夹（上级已加密）"
              : "加密文件夹…",
          onClick: () => {
            close();
            if (node) void folderEnc.toggle(node, inherited);
          },
        };
      })(),
      { type: "divider" },
      {
        key: "rename",
        icon: <Edit3 size={14} />,
        label: "重命名",
        onClick: () => {
          startRename(key, name);
          close();
        },
      },
      { type: "divider" },
      {
        key: "delete",
        icon: <Trash size={14} />,
        label: "删除",
        danger: true,
        onClick: () => {
          confirmDelete(key, name);
          close();
        },
      },
    ];
  }

  // ─── 导入到当前文件夹 ─────────────────────
  // 单文件导入（MD/TXT/PDF/EPUB/Word）已统一走 noteCreator 里的 importTextFlow / importPdfsFlow / importEpubsFlow / importWordFlow，
  // 这里只保留侧边栏独有的"扫描文件夹递归导入"流程（带 ImportPreviewModal 选副本策略 + 保留层级）。

  async function handleImportMdFolder(folderKey: string) {
    const folderId = Number(folderKey);
    try {
      const picked = await openDialog({
        directory: true,
        title: "选择要导入的 Markdown 文件夹",
      });
      if (!picked || Array.isArray(picked)) return;
      const rootPath = picked;
      const hide = message.loading("扫描中…", 0);
      let files: ScannedFile[];
      try {
        files = await importApi.scan(rootPath);
      } catch (e) {
        hide();
        message.error(`扫描失败: ${e}`);
        return;
      }
      hide();
      if (files.length === 0) {
        message.info("该文件夹下没有 .md 文件");
        return;
      }
      setImportPreview({ files, rootPath, folderId });
    } catch (e) {
      message.error(`选择目录失败: ${e}`);
    }
  }

  // ─── OS 文件拖入新建文档 ───────────────────

  /** 识别 .md/.markdown/.txt 文本文件（按扩展名；MIME 在 Windows 上常为空） */
  function isDroppedTextFile(f: File): boolean {
    const dot = f.name.lastIndexOf(".");
    if (dot < 0) return false;
    const ext = f.name.slice(dot + 1).toLowerCase();
    return ext === "md" || ext === "markdown" || ext === "txt";
  }

  /** 只有 OS 文件拖入（dataTransfer.types 含 "Files"）才视为新建文档场景，避免干扰 Tree 内部节点拖动 */
  function hasOsFiles(dt: DataTransfer): boolean {
    // dataTransfer.types 在 DOMStringList / ReadonlyArray 两种实现间兼容，统一转数组再判断
    for (let i = 0; i < dt.types.length; i++) {
      if (dt.types[i] === "Files") return true;
    }
    return false;
  }

  /**
   * 尝试从 File 对象上读非标准的 `path` 属性（Tauri 2 + WebView2 在 dragDropEnabled=false
   * 时会把 OS 绝对路径挂上来）。返回值为 null 表示至少一个文件没拿到路径。
   *
   * Why: 能拿到路径就能走 `importApi.importSelected` 全流程（去重 / source_file_path /
   *      副本策略等），比"读内容 + noteApi.create"信息量大一个维度。
   */
  function collectOsPaths(files: File[]): string[] | null {
    const paths: string[] = [];
    for (const f of files) {
      const p = (f as File & { path?: string }).path;
      if (!p) return null;
      paths.push(p);
    }
    return paths;
  }

  /**
   * 把拖入的文件各自建成文档。优先走 importApi.importSelected（能拿到 OS 路径时，
   * 享受去重/副本/source_file 追踪）；否则回退到前端 File.text() + noteApi.create。
   */
  async function handleOsFilesDropped(files: File[]) {
    const texts = files.filter(isDroppedTextFile);
    const skipped = files.length - texts.length;
    if (texts.length === 0) {
      message.warning("仅支持 .md / .txt 拖入新建文档（附件拖放请拖到编辑器内）");
      return;
    }

    // ── 快路径：能拿到 OS 路径则走 importApi（仅对 .md/.markdown，.txt 走慢路径） ──
    const mdOnly = texts.filter((f) => {
      const ext = f.name.slice(f.name.lastIndexOf(".") + 1).toLowerCase();
      return ext === "md" || ext === "markdown";
    });
    const paths = mdOnly.length === texts.length ? collectOsPaths(texts) : null;
    // T-016: 当前侧栏选中了文件夹时，落到该文件夹下（OB 用户期望）；未选中则落根
    const targetFolderId = selectedKey ? Number(selectedKey) : null;
    if (paths && paths.length > 0) {
      const hide = message.loading(`正在导入 ${paths.length} 个 Markdown 文件…`, 0);
      try {
        const result = await importApi.importSelected(paths, targetFolderId);
        hide();
        const parts: string[] = [];
        if (result.imported > 0) parts.push(`新建 ${result.imported}`);
        if (result.duplicated > 0) parts.push(`副本 ${result.duplicated}`);
        if (result.skipped > 0) parts.push(`跳过 ${result.skipped}`);
        message.success(parts.length ? `导入完成：${parts.join("，")}` : "无新增");
        if (result.errors.length > 0) {
          console.warn("[notes-panel drop] 导入失败:", result.errors);
          message.warning(`${result.errors.length} 个文件失败`);
        }
        useAppStore.getState().bumpNotesRefresh();
        useAppStore.getState().bumpFoldersRefresh();
      } catch (e) {
        hide();
        message.error(`导入失败: ${e}`);
      }
      return;
    }

    // ── 慢路径：File.text() + noteApi.create（含 .txt / 路径不可用场景） ──
    let lastId: number | null = null;
    let ok = 0;
    const errors: string[] = [];
    for (const f of texts) {
      try {
        const content = await f.text();
        const title = f.name.replace(/\.(md|markdown|txt)$/i, "").trim() || "未命名";
        // T-016: 与快路径保持一致，选中文件夹时落到该文件夹
        const note = await noteApi.create({
          title,
          content,
          folder_id: targetFolderId,
        });
        lastId = note.id;
        ok++;
      } catch (e) {
        errors.push(`${f.name}: ${e}`);
      }
    }
    if (ok > 0) {
      message.success(
        `已新建 ${ok} 篇文档${skipped > 0 ? `（忽略 ${skipped} 个非文本文件）` : ""}`,
      );
      useAppStore.getState().bumpNotesRefresh();
      useAppStore.getState().bumpFoldersRefresh();
      if (lastId) navigate(`/notes/${lastId}`);
    }
    if (errors.length > 0) {
      console.warn("[notes-panel drop] 导入失败:", errors);
      message.warning(`${errors.length} 个文件失败`);
    }
  }

  // ─── 拖入文件夹：按相对路径建目录树并导入 ─────────────────

  /** 递归读取目录项；把可导入的文本文件连同相对路径一起收集 */
  async function walkDirectoryEntry(
    entry: FileSystemDirectoryEntry,
    rel: string[],
    out: Array<{ rel: string[]; file: File }>,
  ): Promise<void> {
    const reader = entry.createReader();
    // readEntries 单次最多返回 100 条，必须循环读到空数组为止
    for (;;) {
      const batch = await new Promise<FileSystemEntry[]>((resolve, reject) => {
        reader.readEntries(resolve, reject);
      });
      if (batch.length === 0) break;
      for (const child of batch) {
        const nextRel = [...rel, child.name];
        if (child.isDirectory) {
          await walkDirectoryEntry(
            child as FileSystemDirectoryEntry,
            nextRel,
            out,
          );
        } else if (child.isFile) {
          const file = await new Promise<File>((resolve, reject) => {
            (child as FileSystemFileEntry).file(resolve, reject);
          });
          if (isDroppedTextFile(file)) {
            out.push({ rel: nextRel, file });
          }
        }
      }
    }
  }

  /** 在现有文件夹树里找某父目录下同名子文件夹（create 撞名时兜底复用） */
  function findChildFolderId(parentId: number | null, name: string): number | null {
    const findNode = (list: Folder[], id: number): Folder | null => {
      for (const f of list) {
        if (f.id === id) return f;
        const hit = findNode(f.children ?? [], id);
        if (hit) return hit;
      }
      return null;
    };
    const siblings =
      parentId == null ? folders : findNode(folders, parentId)?.children ?? [];
    return siblings.find((f) => f.name === name)?.id ?? null;
  }

  /**
   * 拖入文件夹：WebView 拿不到 OS 绝对路径，改用 FileSystemEntry 递归遍历，
   * 按相对路径逐级 `folderApi.create` 建树，再把文本文件读出来建文档。
   *
   * 限制：不处理图片等附件（Markdown 内的相对图片链接不会被打包），
   * 需要完整资源保留时仍建议走右键「导入 Markdown 文件夹…」的路径方案。
   */
  async function handleOsDirsDropped(dirs: FileSystemDirectoryEntry[]) {
    const targetFolderId =
      selectedKey && !isNoteKey(selectedKey) ? Number(selectedKey) : null;

    const collected: Array<{ rel: string[]; file: File }> = [];
    const scanKey = "notes-folder-scan";
    message.loading({ key: scanKey, content: "扫描文件夹…", duration: 0 });
    try {
      for (const dir of dirs) {
        await walkDirectoryEntry(dir, [], collected);
      }
    } catch (e) {
      message.destroy(scanKey);
      message.error(`扫描文件夹失败: ${e}`);
      return;
    }
    message.destroy(scanKey);

    if (collected.length === 0) {
      message.info("文件夹下没有 .md / .txt 文件");
      return;
    }

    setFolderImportProgress({ done: 0, total: collected.length });
    const folderIdByPath = new Map<string, number | null>();
    folderIdByPath.set("", targetFolderId);
    let ok = 0;
    const errors: string[] = [];

    try {
      for (let i = 0; i < collected.length; i++) {
        const { rel, file } = collected[i];
        try {
          let parentId = targetFolderId;
          let pathKey = "";
          for (const seg of rel.slice(0, -1)) {
            pathKey = pathKey ? `${pathKey}/${seg}` : seg;
            if (!folderIdByPath.has(pathKey)) {
              try {
                const created = await folderApi.create(seg, parentId ?? undefined);
                folderIdByPath.set(pathKey, created.id);
              } catch {
                // 同名文件夹已存在：复用现有 id，拿不到则退到父级
                folderIdByPath.set(
                  pathKey,
                  findChildFolderId(parentId, seg),
                );
              }
            }
            parentId = folderIdByPath.get(pathKey) ?? parentId;
          }
          const content = await file.text();
          const title =
            file.name.replace(/\.(md|markdown|txt)$/i, "").trim() || "未命名";
          await noteApi.create({ title, content, folder_id: parentId });
          ok++;
        } catch (e) {
          errors.push(`${rel.join("/")}: ${e}`);
        }
        if ((i + 1) % 5 === 0 || i + 1 === collected.length) {
          setFolderImportProgress({ done: i + 1, total: collected.length });
        }
      }
    } finally {
      setFolderImportProgress(null);
    }

    if (ok > 0) {
      message.success(`已按目录层级导入 ${ok} 篇文档`);
      useAppStore.getState().bumpNotesRefresh();
      useAppStore.getState().bumpFoldersRefresh();
    }
    if (errors.length > 0) {
      console.warn("[notes-panel drop] 文件夹导入失败:", errors);
      message.warning(`${errors.length} 个文件失败`);
    }
  }

  // ─── 自定义节点渲染 ─────────────────────────

  function renderTitle(node: DataNode): React.ReactNode {
    const key = String(node.key);

    if (key.startsWith(NEW_NODE_PREFIX)) {
      return (
        <Input
          size="small"
          placeholder="子文件夹名称"
          value={newChildName}
          onChange={(e) => setNewChildName(e.target.value)}
          onPressEnter={submitCreateChild}
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              cancelEditRef.current = true;
              setCreatingUnderKey(null);
              setNewChildName("");
            }
          }}
          onBlur={submitCreateChild}
          autoFocus
          allowClear
          style={{ width: "100%", minWidth: 0 }}
          onClick={(e) => e.stopPropagation()}
          // 阻止 mousedown 冒泡到 Tree node：在输入框拖选文本时不让 HTML5 drag 启动
          onMouseDown={(e) => e.stopPropagation()}
          draggable={false}
          suffix={
            <MicButton
              size="small"
              stripTrailingPunctuation
              onTranscribed={(text) =>
                setNewChildName((prev) => (prev ? `${prev} ${text}` : text))
              }
            />
          }
        />
      );
    }

    if (editingKey === key) {
      return (
        <Input
          size="small"
          value={editingName}
          onChange={(e) => setEditingName(e.target.value)}
          onPressEnter={submitRename}
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              cancelEditRef.current = true;
              setEditingKey(null);
              setEditingName("");
            }
          }}
          onBlur={submitRename}
          autoFocus
          onFocus={(e) => e.target.select()}
          style={{ width: "100%", minWidth: 0 }}
          onClick={(e) => e.stopPropagation()}
          onMouseDown={(e) => e.stopPropagation()}
          draggable={false}
        />
      );
    }

    const name = String(node.title ?? "");
    const { emoji, rest } = parseEmojiPrefix(name);
    const display = rest || name;
    // 右键菜单当前指向本节点 → 文字外加 1px 描边提示
    const contextActive = contextMenu?.key === key;
    const ctxStyle: React.CSSProperties = contextActive
      ? {
          outline: `1px solid ${token.colorPrimary}`,
          outlineOffset: 2,
          borderRadius: 4,
        }
      : {};

    // 两个固定虚拟根（外部同步目录 / 内部文档目录）与外部空占位节点
    const nodeData = (node as EnrichedNode).data;
    const virtualRoot =
      nodeData && nodeData.isNote === false ? nodeData.virtualRoot : undefined;
    if (virtualRoot) {
      const isEmptyHint = virtualRoot === "external-empty";
      const mountCount = folders.filter((f) => f.mount_id != null).length;
      return (
        <span
          className="flex items-center gap-1.5 w-full"
          onClick={(e) => {
            e.stopPropagation();
            if (isEmptyHint) navigate("/mounts");
            else handleTitleClick(key);
          }}
          title={
            virtualRoot === "external"
              ? "外部同步目录：挂载本机文件夹，文档与磁盘文件双向同步"
              : virtualRoot === "internal"
                ? "内部文档目录：保存在应用数据库中的本地文档"
                : "添加外部目录"
          }
          style={ctxStyle}
        >
          {virtualRoot === "external" ? (
            <FolderSync
              size={15}
              style={{ flexShrink: 0, color: token.colorPrimary }}
            />
          ) : virtualRoot === "internal" ? (
            <FolderFilled
              style={{ flexShrink: 0, fontSize: 15, color: token.colorTextSecondary }}
            />
          ) : (
            <Plus
              size={13}
              style={{ flexShrink: 0, color: token.colorTextTertiary }}
            />
          )}
          <span
            className="truncate"
            style={{
              fontWeight: 600,
              fontSize: 12.5,
              color: isEmptyHint ? token.colorTextTertiary : token.colorText,
            }}
          >
            {display}
          </span>
          {virtualRoot === "external" && mountCount > 0 && (
            <span
              style={{
                marginLeft: "auto",
                flexShrink: 0,
                fontSize: 11,
                color: token.colorTextTertiary,
              }}
            >
              {mountCount} 个挂载
            </span>
          )}
        </span>
      );
    }

    if (isNoteKey(key)) {
      const nodeData = (node as EnrichedNode).data;
      const note = nodeData && nodeData.isNote ? nodeData.note : null;
      const iconType = note?.source_file_type || "md";
      return (
        <span
          className="flex items-center gap-1.5 w-full min-w-0"
          onClick={(e) => {
            e.stopPropagation();
            handleTitleClick(key);
          }}
          title={name}
          style={ctxStyle}
        >
          {emoji ? (
            <span style={{ fontSize: 14, flexShrink: 0, lineHeight: 1 }}>
              {emoji}
            </span>
          ) : (
            <FileTypeIcon type={iconType} size={14} />
          )}
          <span
            className="truncate"
            style={
              note && isReadonlySourceNote(note)
                ? { fontStyle: "italic" }
                : undefined
            }
          >
            {display}
          </span>
        </span>
      );
    }

    // 「未分类」虚拟根：用 Inbox 图标 + 次要色，与普通文件夹的实心 Folder 主色区分
    if (key === UNCATEGORIZED_KEY) {
      return (
        <span
          className="flex items-center gap-1.5 w-full"
          onClick={(e) => {
            e.stopPropagation();
            handleTitleClick(key);
          }}
          title={name}
          style={ctxStyle}
        >
          <Inbox
            size={14}
            strokeWidth={2}
            style={{ flexShrink: 0, color: token.colorTextSecondary }}
          />
        <span className="truncate" style={{ color: token.colorTextSecondary }}>
            {display}
          </span>
          {uncategorizedTotal > 0 && (
            <span
              style={{
                marginLeft: "auto",
                flexShrink: 0,
                fontSize: 11,
                color: token.colorTextTertiary,
              }}
            >
              {uncategorizedTotal}
            </span>
          )}
        </span>
      );
    }

    // 文件夹：emoji 优先；否则用 hash 配色的填充文件夹图标
    // 子文件夹（非根级）在图标中央叠一个小白点，让用户一眼区分层级
    const folderData = (node as EnrichedNode).data;
    const folder = folderData && folderData.isNote === false ? folderData.folder : null;
    const isChildFolder =
      folderData && folderData.isNote === false && folderData.isChild;
    const isExternalFolder =
      folderData && folderData.isNote === false && folderData.isExternal;
    // 仅「设置里配置的挂载根文件夹」显示强制同步按钮；其子文件夹不显示
    const mountForFolder =
      folder && folder.mount_id != null
        ? mounts.find((m) => m.id === folder.mount_id && m.rootFolderId === folder.id)
        : undefined;
    const mountSyncing = mountForFolder != null && syncingMountId === mountForFolder.id;
    const hoverTitle =
      folder && showFolderNoteCount ? folderTooltip(folder) : name;
    return (
      <span
        className="flex items-center gap-1.5 w-full"
        onClick={(e) => {
          e.stopPropagation();
          handleTitleClick(key);
        }}
        // 挂载根文件夹的同步按钮自带 Tooltip：原生 title 只挂在名称上，
        // 避免悬停同步图标时与 Tooltip 提示重叠
        title={mountForFolder ? undefined : hoverTitle}
        style={ctxStyle}
      >
        {emoji ? (
          <span style={{ fontSize: 14, flexShrink: 0, lineHeight: 1 }}>
            {emoji}
          </span>
        ) : isExternalFolder ? (
          <FolderSync
            size={15}
            style={{ flexShrink: 0, color: token.colorPrimary }}
          />
        ) : isChildFolder ? (
          <span
            style={{
              position: "relative",
              flexShrink: 0,
              display: "inline-flex",
              alignItems: "center",
            }}
          >
            <FolderFilled style={{ color: token.colorPrimary }} />
            <span
              aria-hidden
              style={{
                position: "absolute",
                left: "50%",
                top: "calc(50% + 1px)",
                width: 4,
                height: 4,
                borderRadius: "50%",
                background: token.colorBgContainer,
                transform: "translate(-50%, -50%)",
                pointerEvents: "none",
              }}
            />
          </span>
        ) : (
          <FolderFilled style={{ flexShrink: 0, color: token.colorPrimary }} />
        )}
        <span className="truncate" title={mountForFolder ? hoverTitle : undefined}>
          {display}
        </span>
        {folder?.is_encrypted && (
          <Lock
            size={12}
            style={{ flexShrink: 0, color: token.colorWarning }}
            aria-label="已加密文件夹"
          />
        )}
        {folder && showFolderNoteCount && folder.note_count > 0 && (
          <span
            style={{
              marginLeft: "auto",
              flexShrink: 0,
              fontSize: 11,
              color: token.colorTextTertiary,
            }}
          >
            {folder.note_count}
          </span>
        )}
        {mountForFolder && (
          <Tooltip
            title={
              mountSyncing
                ? "正在同步…"
                : "强制同步刷新（按设置的同步范围和类型重新同步该文件夹）"
            }
            mouseEnterDelay={0.3}
          >
            <span
              role="button"
              aria-label="强制同步刷新"
              onClick={(e) => void handleForceSyncMount(mountForFolder, e)}
              onMouseDown={(e) => e.stopPropagation()}
              style={{
                marginLeft:
                  folder && showFolderNoteCount && folder.note_count > 0
                    ? 2
                    : "auto",
                flexShrink: 0,
                display: "inline-flex",
                alignItems: "center",
                cursor: mountSyncing ? "default" : "pointer",
                color: mountSyncing ? token.colorTextTertiary : token.colorTextSecondary,
              }}
            >
              <RefreshCw
                size={12}
                className={mountSyncing ? "animate-spin" : undefined}
              />
            </span>
          </Tooltip>
        )}
      </span>
    );
  }

  // useMemo：避免无关 state（如 contextMenu / fileDragOver）变化时重算整棵树
  const treeData = useMemo(() => {
    const externalRoots = folders.filter((f) => f.mount_id != null);
    const internalRoots = folders.filter((f) => f.mount_id == null);
    const externalChildren = foldersToTreeData(
      externalRoots,
      creatingUnderKey,
      notesByFolder,
      tabTitleByNoteId,
      showFilesInTree,
    );
    const internalChildren = foldersToTreeData(
      internalRoots,
      creatingUnderKey,
      notesByFolder,
      tabTitleByNoteId,
      showFilesInTree,
    );

    // 「未分类」挂在内部文档目录下：folder_id IS NULL 的文档都是内部文档。
    // 这样未分类文档也能参与 antd Tree 的拖拽（拖到任意内部文件夹会触发 handleDrop
    // 跨 folder 移动逻辑），不需要单独写一套 HTML5 drag 系统。
    const uncatTitle =
      uncategorizedTotal > 0 ? `未分类 ${uncategorizedTotal}` : "未分类";
    const uncatChildren: EnrichedNode[] = uncategorizedNotes
      .slice(0, NOTES_PER_FOLDER_LIMIT)
      .map((n) => ({
        key: noteKey(n.id),
        title: tabTitleByNoteId.get(n.id) || n.title || "未命名",
        isLeaf: true,
        data: { isNote: true, note: n },
      }));
    // 「未分类」不是文件夹：关闭「显示文件」时一并隐藏
    if (showFilesInTree) {
      internalChildren.push({
        key: UNCATEGORIZED_KEY,
        title: uncatTitle,
        isLeaf: false,
        children: uncatChildren.length ? uncatChildren : undefined,
        data: { isNote: false, isChild: false, isExternal: false, folder: null },
      });
    }

    const externalEmptyNode: EnrichedNode = {
      key: EXTERNAL_EMPTY_KEY,
      title: "还没有外部同步目录，点击添加",
      isLeaf: true,
      selectable: false,
      data: {
        isNote: false,
        isChild: true,
        isExternal: true,
        folder: null,
        virtualRoot: "external-empty",
      },
    };
    const externalNode: EnrichedNode = {
      key: EXTERNAL_ROOT_KEY,
      title: "外部同步目录",
      isLeaf: false,
      children: externalChildren.length
        ? externalChildren
        : [externalEmptyNode],
      data: {
        isNote: false,
        isChild: false,
        isExternal: true,
        folder: null,
        virtualRoot: "external",
      },
    };
    const internalNode: EnrichedNode = {
      key: INTERNAL_ROOT_KEY,
      title: "内部文档目录",
      isLeaf: false,
      children: internalChildren.length ? internalChildren : undefined,
      data: {
        isNote: false,
        isChild: false,
        isExternal: false,
        folder: null,
        virtualRoot: "internal",
      },
    };
    return [externalNode, internalNode];
  }, [
    folders,
    creatingUnderKey,
    notesByFolder,
    tabTitleByNoteId,
    uncategorizedNotes,
    uncategorizedTotal,
    showFilesInTree,
  ]);

  return (
    <div
      className="flex flex-1 flex-col min-h-0"
      style={{ overflow: "hidden" }}
      onContextMenu={(e) => e.preventDefault()}
    >
      {/* 视图标题栏 */}
      <div
        className="flex items-center gap-2 px-3 py-2.5 shrink-0"
        style={{
          borderBottom: `1px solid ${token.colorBorderSecondary}`,
        }}
      >
        <NotebookText size={15} style={{ color: token.colorPrimary }} />
        <span style={{ fontSize: 13, fontWeight: 600, color: token.colorText }}>
          文档
        </span>
        <div style={{ flex: 1 }} />
        <div style={{ display: "flex", alignItems: "center", gap: 2 }}>
          <Tooltip
            title="预览文件（Markdown / Word / PDF / Excel / TXT）"
            mouseEnterDelay={0.3}
          >
            <Button
              type="text"
              size="small"
              icon={<BookOpen size={14} />}
              loading={previewLoading}
              onClick={() => void handlePreviewFile()}
              style={{ width: 24, height: 24, padding: 0 }}
              title="预览文件"
            />
          </Tooltip>
          <FolderCreateButton iconOnly />
          <NewNoteButton iconOnly />
          <Button
            type="text"
            size="small"
            icon={<ChevronsDownUp size={14} />}
            onClick={() => {
              // 折叠 / 展开全部文件夹（state 走 store，自动 persist）。
              // 用"文件夹是否全部折叠"判断，而不是 expandedKeys.length：
              // 「未分类」节点展开时 expandedKeys 非空，会让折叠后永远走不到展开分支。
              const store = useAppStore.getState();
              const collapsedSet = new Set(store.notesCollapsedFolderKeys);
              const allCollapsed =
                allCollapsibleKeys.length > 0 &&
                allCollapsibleKeys.every((k) => collapsedSet.has(k));
              if (allCollapsed) {
                store.clearNotesCollapsedFolders();
              } else {
                store.setNotesAllFoldersCollapsed(allCollapsibleKeys);
              }
            }}
            style={{ width: 24, height: 24, padding: 0 }}
            title="折叠/展开全部"
          />
          <Tooltip
            title={showFilesInTree ? "隐藏文件（仅显示文件夹）" : "显示文件"}
            mouseEnterDelay={0.3}
          >
            <Button
              type="text"
              size="small"
              aria-label={showFilesInTree ? "隐藏文件" : "显示文件"}
              icon={
                showFilesInTree ? (
                  <Eye
                    size={14}
                    style={{ color: token.colorPrimary }}
                  />
                ) : (
                  <EyeOff
                    size={14}
                    style={{ color: token.colorTextTertiary }}
                  />
                )
              }
              onClick={toggleShowFilesInTree}
              style={{ width: 24, height: 24, padding: 0 }}
            />
          </Tooltip>
        </div>
      </div>

      {/* 拖入文件夹导入进度 */}
      {folderImportProgress && (
        <div
          className="px-3 py-1.5 shrink-0"
          style={{
            fontSize: 12,
            color: token.colorTextSecondary,
            borderBottom: `1px solid ${token.colorBorderSecondary}`,
            background: token.colorFillQuaternary,
          }}
        >
          正在导入 {folderImportProgress.done} / {folderImportProgress.total}
        </div>
      )}

      {/* 文件夹小节 —— 兼任 OS 文件拖入区（.md/.txt → 新建文档） */}
      <div
        className="flex-1 overflow-auto"
        style={{
          minHeight: 0,
          // 显示区域向上收 5mm，避免文件树滚动内容顶到面板底部圆角
          marginBottom: "5mm",
          paddingTop: 4,
          // 始终预留滚动条空间——展开未分类后内容超长出现滚动条时，
          // 不会让上方文件夹/标题区的可用宽度突然收缩。WebView2 / Chromium 94+ 原生支持
          scrollbarGutter: "stable",
          outline: fileDragOver
            ? `2px dashed ${token.colorPrimary}`
            : "none",
          outlineOffset: -2,
          transition: "outline 0.15s",
        }}
        onDragOver={(e) => {
          if (!hasOsFiles(e.dataTransfer)) return;
          e.preventDefault();
          e.dataTransfer.dropEffect = "copy";
          if (!fileDragOver) setFileDragOver(true);
        }}
        onDragLeave={(e) => {
          // 仅当离开到本容器外时清理，避免在子元素间移动时闪烁
          if (e.currentTarget.contains(e.relatedTarget as Node)) return;
          setFileDragOver(false);
        }}
        onDrop={(e) => {
          setFileDragOver(false);
          if (!hasOsFiles(e.dataTransfer)) return;
          e.preventDefault();
          e.stopPropagation();

          // 同步取 items —— DataTransfer 在 await 之后就失效
          const dirEntries: FileSystemDirectoryEntry[] = [];
          for (const it of Array.from(e.dataTransfer.items ?? [])) {
            if (it.kind !== "file") continue;
            const entry = it.webkitGetAsEntry?.();
            if (entry?.isDirectory) {
              dirEntries.push(entry as FileSystemDirectoryEntry);
            }
          }
          // 拖入文件夹：递归读目录 → 按相对路径建文件夹树 → 逐篇导入
          if (dirEntries.length > 0) {
            void handleOsDirsDropped(dirEntries);
            return;
          }

          const files = Array.from(e.dataTransfer.files);
          if (files.length === 0) return;
          void handleOsFilesDropped(files);
        }}
      >
        <div
          data-tour="notes-tree"
          style={{ padding: "4px 12px 16px" }}
          tabIndex={0}
          onKeyDown={handleTreeKeyDown}
        >
            {creatingRoot && (
              <Input
                size="small"
                placeholder="文件夹名称"
                value={newRootName}
                onChange={(e) => setNewRootName(e.target.value)}
                onPressEnter={submitCreateRoot}
                onKeyDown={(e) => {
                  if (e.key === "Escape") {
                    cancelEditRef.current = true;
                    setCreatingRoot(false);
                    setNewRootName("");
                  }
                }}
                onBlur={submitCreateRoot}
                autoFocus
                allowClear
                style={{ marginBottom: 4 }}
                suffix={
                  <MicButton
                    size="small"
                    stripTrailingPunctuation
                    onTranscribed={(text) =>
                      setNewRootName((prev) => (prev ? `${prev} ${text}` : text))
                    }
                  />
                }
              />
            )}
            {initialLoading ? (
              <div style={{ padding: "4px 8px" }}>
                <Skeleton
                  active
                  paragraph={{ rows: 4, width: ["80%", "60%", "70%", "50%"] }}
                  title={false}
                />
              </div>
            ) : treeData.length > 0 ? (
              <Tree
                className="sidebar-folder-tree"
                treeData={treeData}
                blockNode
                draggable={{
                  icon: false,
                  // 编辑态（重命名/新建子文件夹）的节点禁拖：在 input 里拖选文本
                  // 时不应触发 antd Tree 的 HTML5 drag，否则光标改不动反而把节点拖走
                  nodeDraggable: (node) => {
                    const k = String(node.key);
                    if (editingKey === k) return false;
                    if (creatingUnderKey && k.startsWith(NEW_NODE_PREFIX)) return false;
                    if (isVirtualRootKey(k) || k === EXTERNAL_EMPTY_KEY) return false;
                    const nd = (node as EnrichedNode).data;
                    if (
                      nd &&
                      nd.isNote === false &&
                      nd.folder?.mount_id != null
                    ) {
                      // 外部镜像文件夹不允许拖拽（由挂载管理负责）
                      return false;
                    }
                    return true;
                  },
                }}
                onDrop={handleDrop}
                onDragEnter={({ node }) => {
                  // 拖拽 hover 到折叠文件夹时自动展开，避免用户拖到一半还要先点开。
                  // 仅对真实文件夹节点生效；文档叶子 / 新建占位 / 未分类逻辑各自独立处理。
                  const k = String(node.key);
                  if (k.startsWith(NEW_NODE_PREFIX) || isNoteKey(k)) return;
                  if (k === EXTERNAL_EMPTY_KEY) return;
                  if (isVirtualRootKey(k)) {
                    if (collapsedFolderKeys.includes(k)) {
                      useAppStore.getState().setNotesFolderCollapsed(k, false);
                    }
                    return;
                  }
                  if (k === UNCATEGORIZED_KEY) {
                    if (!uncategorizedExpanded) {
                      setUncategorizedExpanded(true);
                      if (uncategorizedNotes.length === 0) {
                        void loadUncategorizedNotes();
                      }
                    }
                    return;
                  }
                  const id = Number(k);
                  if (!Number.isFinite(id)) return;
                  const collapsed = collapsedFolderKeys.includes(k);
                  if (collapsed) {
                    useAppStore.getState().setNotesFolderCollapsed(k, false);
                    if (!notesByFolder.has(id)) void loadNotesForFolder(id);
                  }
                }}
                selectedKeys={
                  isUncategorizedActive
                    ? [UNCATEGORIZED_KEY]
                    : selectedKey
                      ? [selectedKey]
                      : []
                }
                expandedKeys={expandedKeys}
                onExpand={handleExpand}
                titleRender={renderTitle}
                switcherIcon={({ expanded }) =>
                  expanded ? (
                    <ChevronDown size={11} strokeWidth={2.2} />
                  ) : (
                    <ChevronRight size={11} strokeWidth={2.2} />
                  )
                }
                onRightClick={({ event, node }) => {
                  event.preventDefault();
                  event.stopPropagation();
                  const key = String(node.key);
                  if (key.startsWith(NEW_NODE_PREFIX)) return;
                  if (key === EXTERNAL_EMPTY_KEY) return;
                  // 文档叶节点：用 note.title 作为 name 传给菜单
                  let name: string | null;
                  if (isNoteKey(key)) {
                    const note = findNoteById(noteIdFromKey(key));
                    if (!note) return;
                    name = note.title;
                  } else if (isVirtualRootKey(key)) {
                    name =
                      key === EXTERNAL_ROOT_KEY
                        ? "外部同步目录"
                        : "内部文档目录";
                  } else {
                    name = findFolderName(folders, Number(key));
                    if (name === null) return;
                  }
                  setContextMenu({
                    key,
                    name,
                    x: (event as unknown as React.MouseEvent).clientX,
                    y: (event as unknown as React.MouseEvent).clientY,
                    ts: Date.now(),
                  });
                }}
                style={{ background: "transparent" }}
              />
            ) : (
              !creatingRoot && (
                <div
                  className="text-center py-3"
                  style={{ color: token.colorTextQuaternary, fontSize: 12 }}
                >
                  暂无文件夹
                  <br />
                  <span
                    className="cursor-pointer"
                    style={{ color: token.colorPrimary, fontSize: 11 }}
                    onClick={() => setCreatingRoot(true)}
                  >
                    + 新建文件夹
                  </span>
                </div>
              )
            )}
          </div>
      </div>

      {/* 右键菜单（幻影锚点） */}
      {contextMenu && (
        <ContextMenuOverlay
          open
          x={contextMenu.x}
          y={contextMenu.y}
          items={buildMenuItems(contextMenu.key, contextMenu.name)}
          onClose={() => setContextMenu(null)}
        />
      )}

      {/* 文件夹加密时先确保保险库解锁 */}
      {folderEnc.modal}

      {/* 扫描文件夹 → 预览 → 导入 */}
      {importPreview && (
        <ImportPreviewModal
          open
          files={importPreview.files}
          rootPath={importPreview.rootPath}
          onCancel={() => setImportPreview(null)}
          onConfirm={async ({ policy, preserveRoot }) => {
            const { files, rootPath, folderId } = importPreview;
            setImportPreview(null);
            const paths = files.map((f) => f.path);
            const hide = message.loading(`正在导入 ${paths.length} 个文件…`, 0);
            try {
              const result = await importApi.importSelected(
                paths,
                folderId,
                rootPath,
                preserveRoot,
                policy,
              );
              hide();
              const parts: string[] = [];
              if (result.imported > 0) parts.push(`导入 ${result.imported} 篇`);
              if (result.duplicated > 0) parts.push(`副本 ${result.duplicated} 篇`);
              if (result.skipped > 0) parts.push(`跳过 ${result.skipped} 篇`);
              if (result.tags_attached && result.tags_attached > 0) {
                parts.push(`关联标签 ${result.tags_attached} 条`);
              }
              if (result.attachments_copied && result.attachments_copied > 0) {
                parts.push(`复制图片 ${result.attachments_copied} 张`);
              }
              if (parts.length > 0) message.success(parts.join("，"));
              const missCount = result.attachments_missing?.length ?? 0;
              if (missCount > 0) {
                message.warning(
                  `${missCount} 张图片在 vault 里找不到，已保留原引用`,
                );
                console.warn(
                  "[import] 缺失图片清单:",
                  result.attachments_missing,
                );
              }
              if (result.errors.length > 0) {
                message.warning(
                  `${result.errors.length} 个文件失败，详见控制台`,
                );
                console.warn("[import] 失败明细:", result.errors);
              }
              useAppStore.getState().bumpNotesRefresh();
              useAppStore.getState().bumpFoldersRefresh();
            } catch (e) {
              hide();
              message.error(`导入失败: ${e}`);
            }
          }}
        />
      )}

      {/* 文件预览：md / txt 在应用内渲染；Word / PDF / Excel 走 Office 工作台 */}
      <Modal
        open={filePreview !== null}
        title={
          <span className="flex items-center gap-2">
            <Search size={16} />
            预览：{filePreview?.name}
          </span>
        }
        width={860}
        onCancel={() => setFilePreview(null)}
        destroyOnHidden
        footer={
          filePreview
            ? [
                <Button key="import" onClick={() => void handlePreviewImport()}>
                  导入为文档
                </Button>,
                <Button
                  key="close"
                  type="primary"
                  onClick={() => setFilePreview(null)}
                >
                  关闭
                </Button>,
              ]
            : null
        }
      >
        {filePreview &&
          (filePreview.ext === "md" || filePreview.ext === "markdown" ? (
            <div
              className="prose prose-sm max-w-none overflow-auto"
              style={{
                maxHeight: "60vh",
                padding: "12px 16px",
                borderRadius: 6,
                background: "var(--kb-bg-elevated)",
                border: "1px solid var(--color-border-secondary, var(--kb-border))",
                fontSize: 14,
                lineHeight: 1.7,
              }}
            >
              <Markdown>{filePreview.text}</Markdown>
            </div>
          ) : (
            <pre
              style={{
                maxHeight: "60vh",
                overflow: "auto",
                margin: 0,
                padding: "12px 16px",
                borderRadius: 6,
                background: "var(--kb-bg-elevated)",
                border: "1px solid var(--color-border-secondary, var(--kb-border))",
                fontSize: 13,
                lineHeight: 1.6,
                whiteSpace: "pre-wrap",
                wordBreak: "break-word",
              }}
            >
              {filePreview.text}
            </pre>
          ))}
      </Modal>

      {/* 右键"从模板新建…" */}
      <TemplatePickerModal
        open={templatePickerFolder !== null}
        folderId={templatePickerFolder}
        onClose={() => setTemplatePickerFolder(null)}
      />

      {/* 文件夹导出（保留目录结构 / 合并为单个文件） */}
      <ExportFolderModal
        target={exportFolderTarget}
        onClose={() => setExportFolderTarget(null)}
      />
    </div>
  );
}
