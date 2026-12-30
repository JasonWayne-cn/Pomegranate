/**
 * Office 工作台（Phase 0）。
 *
 * - 多文档会话：每个文档一个 Worker，元数据进 Zustand，重对象留在页面 runtime Map
 * - PPTX：画布编辑器（选中/拖动/缩放/内联文本/撤销）
 * - DOCX / XLSX / PDF：只读预览（编辑能力按路线图后续阶段开放）
 * - 显式保存、另存为、关闭拦截、最近文件
 */
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type MouseEvent as ReactMouseEvent,
  type UIEvent as ReactUIEvent,
  type WheelEvent as ReactWheelEvent,
} from "react";
import { useNavigate, useSearchParams } from "react-router-dom";
import {
  Alert,
  Button,
  Input,
  List,
  Modal,
  Segmented,
  Select,
  Space,
  Spin,
  Table,
  Tabs,
  message,
  notification,
  theme as antdTheme,
} from "antd";
import type { InputRef } from "antd";
import "@/styles/office-sheet-tabs.css";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import { openPath } from "@tauri-apps/plugin-opener";
import type {
  OfficeBackupInfo,
  PdfPageData,
  PdfSearchPageHit,
  XlsxSheetPreview,
} from "@/lib/api/pptxSpike";
import { pptxSpikeApi } from "@/lib/api/pptxSpike";
import { isPdfPasswordError } from "@/lib/office/pdfPassword";
import { mountApi } from "@/lib/api";
import { fontMetricsApi, type FontMetrics } from "@/lib/api/fontMetrics";
import {
  PptxWorkerClient,
  type OfficeOpenedData,
  type PptxSlidePreviewData,
} from "@/lib/office/pptxWorkerClient";
import { EditorCanvas } from "@/lib/office/editor/EditorCanvas";
import { usePptxEditor } from "@/lib/office/editor/usePptxEditor";
import { collectEditableNodes } from "@/lib/office/editor/geometry";
import { cycleIndex, moveTarget } from "@/lib/office/editor/slideActions";
import type { PptxSceneResult } from "@/lib/office/editor/protocol";
import {
  FORMAT_EXTENSION,
  FORMAT_LABEL,
  OFFICE_OPEN_FILTERS,
  baseName,
  formatOf,
  officePathForFile,
  stripExtension,
  type OfficeFormat,
} from "@/lib/office/formats";
import {
  useOfficeStore,
  loadFileFingerprint,
  saveFileFingerprint,
  moveFileFingerprint,
  type OfficeSessionMeta,
} from "@/store/office";
import { OfficeTopBar } from "@/components/office/OfficeTopBar";
import { OfficeEmptyState } from "@/components/office/OfficeEmptyState";
import { OfficeStatusBar } from "@/components/office/OfficeStatusBar";
import { SaveGuardDialog } from "@/components/office/SaveGuardDialog";
import { OfficePptxCommandBar } from "@/components/office/OfficePptxCommandBar";
import { OfficePropertyPanel } from "@/components/office/OfficePropertyPanel";
import { DocxPageView } from "@/components/office/DocxPageView";
import { PdfPageCard } from "@/components/office/PdfPageCard";
import { OfficeSidePane } from "@/components/office/OfficeSidePane";
import { officeFileBytesCache } from "@/lib/office/fileBytesCache";
import { assertSafeZipBytes } from "@/lib/office/zipGuard";
import {
  buildMergeLookup,
  buildSheetGrid,
  columnLabel,
  pushCapped,
  type SheetGridRow,
} from "@/lib/office/sheets";
import { sha256Hex } from "@/lib/office/hash";
import {
  SESSION_STORAGE_KEY,
  parseSessionSnapshot,
  type OfficeSessionSnapshot,
} from "@/lib/office/sessionSnapshot";

const DEFAULT_FONT_FAMILIES = [
  "Calibri",
  "Arial",
  "Times New Roman",
  "Cambria",
  "Segoe UI",
  "Aptos",
  "Microsoft YaHei",
  "SimSun",
  "SimHei",
  "KaiTi",
];

let fontMetricsCache: Record<string, FontMetrics> | null = null;

async function loadFontMetrics(): Promise<Record<string, FontMetrics> | undefined> {
  if (fontMetricsCache) return fontMetricsCache;
  try {
    const measured = await fontMetricsApi.measure(DEFAULT_FONT_FAMILIES);
    fontMetricsCache = Object.fromEntries(
      measured.map((metrics) => [metrics.family.toLowerCase(), metrics]),
    );
  } catch {
    fontMetricsCache = {};
  }
  return fontMetricsCache;
}

interface SessionRuntime {
  client: PptxWorkerClient;
  slides: PptxSlidePreviewData[];
  docxHtml?: string;
  docxSaved?: Uint8Array;
  docxTextBlocks?: Array<{ blockIndex: number; type: string; text: string; preview: string }>;
  docxCanUndo?: boolean;
  docxCanRedo?: boolean;
  xlsx?: XlsxSheetPreview[];
  /** 当前磁盘上的 xlsx 字节（撤销/重做写回用） */
  xlsxBytes?: Uint8Array;
  xlsxUndo: Uint8Array[];
  xlsxRedo: Uint8Array[];
  pdf?: PdfPageData[];
  /** PDF 总页数（分批加载进度） */
  pdfTotal?: number;
  /** 正在加载更多 PDF 页 */
  pdfLoadingMore?: boolean;
  /** 加密 PDF 的会话内口令（不持久化） */
  pdfPassword?: string;
  slide: number;
  /** 打开/最近一次保存时的文件 SHA-256，用于检测外部修改 */
  fileHash?: string;
}

function isEditableFormat(format: OfficeFormat): boolean {
  return format === "pptx" || format === "docx";
}

/** PDF 每批渲染页数：一次 IPC 控制在几页，避免大文件把 base64 payload 顶爆 */
const PDF_PAGE_BATCH = 4;

/** Uint8Array → 独立 ArrayBuffer（避免把共享底层 buffer 全部传给 Worker）。 */
function toArrayBuffer(bytes: Uint8Array): ArrayBuffer {
  return bytes.buffer.slice(
    bytes.byteOffset,
    bytes.byteOffset + bytes.byteLength,
  ) as ArrayBuffer;
}

function revokePdfPages(pages?: PdfPageData[]): void {
  for (const page of pages ?? []) {
    if (page.png_url) URL.revokeObjectURL(page.png_url);
  }
}

/** 会话是否处于只读/预览锁定态（不能编辑、保存）。 */
function isLockedSession(meta: OfficeSessionMeta | null | undefined): boolean {
  return !meta || !!meta.readOnly || !meta.editEnabled;
}

/** 拉取一批 PDF 页：先拿元数据（文本层），再按页二进制拉 PNG 并生成 Blob URL。 */
async function fetchPdfPages(
  path: string,
  start: number,
  count: number,
  password?: string,
): Promise<PdfPageData[]> {
  const metas = await pptxSpikeApi.pdfPagesMeta(path, start, count, password);
  if (metas.length === 0) return [];
  const buffers = await Promise.all(
    metas.map((meta) => pptxSpikeApi.pdfRenderPage(path, meta.page, password)),
  );
  return metas.map((meta, index) => ({
    ...meta,
    png_url: URL.createObjectURL(
      new Blob([new Uint8Array(buffers[index]!)], { type: "image/png" }),
    ),
  }));
}

/**
 * Windows 扩展路径（`\\?\D:\...`）不接受正斜杠；挂载相对路径在 DB 里用 `/`
 * 拼接旧会话时可能混入 `/`，统一转成 `\` 再交给 Rust/pdfium。
 */
function normalizeFsPath(path: string): string {
  if (/^[A-Za-z]:[\\/]/.test(path) || path.startsWith("\\\\")) {
    return path.replace(/\//g, "\\");
  }
  return path;
}

/** 交给系统默认应用打开前去掉 Windows 扩展路径前缀（`\\?\`，UNC 为 `\\?\UNC\`）。 */
function shellOpenablePath(path: string): string {
  if (path.startsWith("\\\\?\\UNC\\")) return "\\\\" + path.slice(8);
  return path.replace(/^\\\\\?\\/, "");
}

export default function OfficeWorkspacePage() {
  const { token } = antdTheme.useToken();
  const sessions = useOfficeStore((state) => state.sessions);
  const activeId = useOfficeStore((state) => state.activeId);
  const recent = useOfficeStore((state) => state.recent);
  const addSession = useOfficeStore((state) => state.addSession);
  const updateSession = useOfficeStore((state) => state.updateSession);
  const removeSession = useOfficeStore((state) => state.removeSession);
  const setActive = useOfficeStore((state) => state.setActive);
  const addRecent = useOfficeStore((state) => state.addRecent);
  const removeRecent = useOfficeStore((state) => state.removeRecent);
  const clearRecent = useOfficeStore((state) => state.clearRecent);

  const [activeSlide, setActiveSlide] = useState(0);
  const [zoom, setZoom] = useState(100);
  const [pdfViewMode, setPdfViewMode] = useState<"single" | "continuous" | "multi">(
    "continuous",
  );
  /** PDF 页面在 100% 时的基准宽度（按滚动容器实测，避免百分比宽度被 flex 压缩） */
  const [pdfBaseWidth, setPdfBaseWidth] = useState(900);
  /** PDF 页内搜索（服务端全文搜索 + 跳页高亮） */
  const [pdfQuery, setPdfQuery] = useState("");
  const [pdfHitIndex, setPdfHitIndex] = useState(0);
  const [pdfSearchPages, setPdfSearchPages] = useState<PdfSearchPageHit[]>([]);
  const [pdfSearching, setPdfSearching] = useState(false);
  const pdfSearchSeqRef = useRef(0);
  const jumpSeqRef = useRef(0);
  /** 加密 PDF 口令输入弹窗 */
  const [pdfPasswordPrompt, setPdfPasswordPrompt] = useState<{
    message: string;
  } | null>(null);
  const [pdfPasswordValue, setPdfPasswordValue] = useState("");
  const pdfPromptResolverRef = useRef<((value: string | null) => void) | null>(
    null,
  );
  /** 备份历史弹窗 */
  const [backupModal, setBackupModal] = useState<{
    id: string;
    path: string;
    name: string;
  } | null>(null);
  const [backupList, setBackupList] = useState<OfficeBackupInfo[]>([]);
  const [backupLoading, setBackupLoading] = useState(false);
  /** 开始编辑选择弹窗（直接编辑原文件 / 另存副本） */
  const [editChoice, setEditChoice] = useState<{
    id: string;
    name: string;
    format: OfficeFormat;
  } | null>(null);
  const [opening, setOpening] = useState(false);
  const [closing, setClosing] = useState<{ id: string; name: string } | null>(null);
  /**
   * 正在关闭最后一个会话并离开工作台。
   * removeSession 是同步状态更新，navigate 走 React Router 的 transition，
   * 中间会有一帧 activeMeta=null；没有这个标记就会闪现空工作台。
   */
  const [leaving, setLeaving] = useState(false);
  const [sheetIndex, setSheetIndex] = useState(0);
  const [docxBusy, setDocxBusy] = useState(false);
  const [xlsxBusy, setXlsxBusy] = useState(false);
  const [xlsxCell, setXlsxCell] = useState("");
  const [xlsxValue, setXlsxValue] = useState("");
  /** 当前选区：锚点(ar/ac) + 焦点(fr/fc)，数据网格坐标；用于高亮、地址联动与复制 */
  const [xlsxSel, setXlsxSel] = useState<{
    sheet: number;
    ar: number;
    ac: number;
    fr: number;
    fc: number;
  } | null>(null);
  const xlsxSelectingRef = useRef(false);
  const xlsxValueRef = useRef<InputRef>(null);
  const [restorable, setRestorable] = useState<OfficeSessionSnapshot | null>(null);
  const [version, setVersion] = useState(0);

  const runtimesRef = useRef<Map<string, SessionRuntime>>(new Map());
  /** 已自动重开过的 PDF 路径，避免 HMR/重载后反复重建 */
  const autoReopenRef = useRef<Set<string>>(new Set());
  /** PDF 滚动容器（连续阅读自动加载 / 单页滚轮翻页用） */
  const pdfScrollRef = useRef<HTMLDivElement | null>(null);
  const activeIdRef = useRef<string | null>(null);
  const activeSlideRef = useRef(0);
  const clientRef = useRef<PptxWorkerClient | null>(null);
  // 外部挂载跳转：/office?path=<绝对路径>&readonly=<0|1>
  const [searchParams] = useSearchParams();
  const navigate = useNavigate();

  useEffect(() => {
    activeSlideRef.current = activeSlide;
  }, [activeSlide]);

  const bump = useCallback(() => setVersion((value) => value + 1), []);

  const activeSession = useMemo(
    () => sessions.find((item) => item.id === activeId) ?? null,
    [sessions, activeId],
  );
  const runtime = activeId ? runtimesRef.current.get(activeId) : undefined;

  /** 后端返回的每页命中数 → 扁平化为逐条命中的 (page, ordinal) 列表 */
  const pdfOccurrences = useMemo(() => {
    const list: Array<{ page: number; ordinal: number }> = [];
    for (const hit of pdfSearchPages) {
      for (let ordinal = 0; ordinal < hit.count; ordinal += 1) {
        list.push({ page: hit.page, ordinal });
      }
    }
    return list;
  }, [pdfSearchPages]);
  const pdfActiveOccurrence = pdfOccurrences[pdfHitIndex] ?? null;

  // 切换会话时清空页内搜索
  useEffect(() => {
    setPdfQuery("");
    setPdfHitIndex(0);
    setPdfSearchPages([]);
  }, [activeId]);

  useEffect(() => {
    setPdfHitIndex(0);
  }, [pdfQuery]);

  // 输入防抖后调用后端全文搜索（覆盖未加载页面）
  useEffect(() => {
    if (!activeSession || activeSession.format !== "pdf") {
      setPdfSearchPages([]);
      setPdfSearching(false);
      return;
    }
    const query = pdfQuery.trim();
    const seq = ++pdfSearchSeqRef.current;
    if (!query) {
      setPdfSearchPages([]);
      setPdfSearching(false);
      return;
    }
    setPdfSearching(true);
    const sessionId = activeSession.id;
    const path = activeSession.path;
    const timer = setTimeout(() => {
      const rt = runtimesRef.current.get(sessionId);
      void pptxSpikeApi
        .pdfSearch(path, query, 500, rt?.pdfPassword)
        .then((hits) => {
          if (seq !== pdfSearchSeqRef.current) return;
          setPdfSearchPages(hits);
          setPdfSearching(false);
        })
        .catch((error) => {
          if (seq !== pdfSearchSeqRef.current) return;
          setPdfSearchPages([]);
          setPdfSearching(false);
          message.error(
            `搜索 PDF 失败: ${error instanceof Error ? error.message : String(error)}`,
          );
        });
    }, 250);
    return () => clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pdfQuery, activeSession?.id, activeSession?.format, activeSession?.status]);

  useEffect(() => {
    if (pdfOccurrences.length === 0) {
      if (pdfHitIndex !== 0) setPdfHitIndex(0);
    } else if (pdfHitIndex >= pdfOccurrences.length) {
      setPdfHitIndex(pdfOccurrences.length - 1);
    }
  }, [pdfOccurrences, pdfHitIndex]);

  // 命中切换时：确保目标页已加载并滚动到高亮字符
  useEffect(() => {
    if (!activeSession || activeSession.format !== "pdf") return;
    const occurrence = pdfOccurrences[pdfHitIndex];
    if (!occurrence) return;
    void jumpToPdfOccurrence(activeSession, occurrence);
    // jumpToPdfOccurrence 每次渲染重建，只响应命中/模式变化
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pdfHitIndex, pdfOccurrences, pdfViewMode, activeSession?.id]);

  // 旧版 .doc：空白 Word 页 + 不支持提示（切走/卸载时收起对应通知）
  const docNoticeId = activeSession?.format === "doc" ? activeSession.id : null;
  const docNoticePath = activeSession?.format === "doc" ? activeSession.path : null;
  useEffect(() => {
    if (!docNoticeId || !docNoticePath) return;
    const key = `office-doc-unsupported-${docNoticeId}`;
    notification.warning({
      key,
      message: "不支持的文件格式",
      description: "当前支持docx文件读取，不支持doc文件格式。",
      duration: 0,
      actions: (
        <Space size={8}>
          <Button
            size="small"
            style={{ background: "#1f2937", borderColor: "#1f2937", color: "#fff" }}
            onClick={() => {
              openPath(shellOpenablePath(docNoticePath)).catch((error) => {
                message.error(error instanceof Error ? error.message : String(error));
              });
            }}
          >
            用系统程序打开原文件
          </Button>
          <Button size="small" onClick={() => notification.destroy(key)}>
            取消
          </Button>
        </Space>
      ),
    });
    return () => {
      notification.destroy(key);
    };
  }, [docNoticeId, docNoticePath]);

  const handleThumbnail = useCallback(
    (slide: number, svg: string) => {
      const id = activeIdRef.current;
      if (!id) return;
      const rt = runtimesRef.current.get(id);
      if (!rt) return;
      rt.slide = slide;
      rt.slides = rt.slides.map((item) => (item.index === slide ? { ...item, svg } : item));
      setActiveSlide(slide);
      bump();
    },
    [bump],
  );

  const handleApplied = useCallback(() => {
    const id = activeIdRef.current;
    if (id) updateSession(id, { dirty: true });
  }, [updateSession]);

  const handleError = useCallback((cause: unknown) => {
    message.error(cause instanceof Error ? cause.message : String(cause));
  }, []);

  const handleDeck = useCallback(
    (result: PptxSceneResult) => {
      const id = activeIdRef.current;
      if (!id) return;
      const rt = runtimesRef.current.get(id);
      if (!rt) return;
      if (result.slides) rt.slides = result.slides;
      rt.slide = result.slide;
      setActiveSlide(result.slide);
      updateSession(id, {
        pageCount: result.pageCount ?? result.slides?.length ?? rt.slides.length,
      });
      bump();
    },
    [bump, updateSession],
  );

  const editor = usePptxEditor({
    clientRef,
    onThumbnail: handleThumbnail,
    onError: handleError,
    onApplied: handleApplied,
    onDeck: handleDeck,
  });

  useEffect(() => {
    return () => {
      for (const rt of runtimesRef.current.values()) {
        rt.client.terminate();
        revokePdfPages(rt.pdf);
      }
      runtimesRef.current.clear();
    };
  }, []);

  // 拖选单元格：鼠标松开（无论在表格内外）都结束拖选
  useEffect(() => {
    const onUp = () => {
      xlsxSelectingRef.current = false;
    };
    window.addEventListener("mouseup", onUp);
    return () => window.removeEventListener("mouseup", onUp);
  }, []);

  // 启动时提供“恢复上次会话”，不自动打开，避免一次加载多个大文件。
  useEffect(() => {
    if (useOfficeStore.getState().sessions.length > 0) return;
    const snapshot = parseSessionSnapshot(localStorage.getItem(SESSION_STORAGE_KEY));
    if (snapshot) setRestorable(snapshot);
  }, []);

  useEffect(() => {
    if (sessions.length === 0) return;
    try {
      const paths = sessions.filter((item) => item.status !== "error").map((item) => item.path);
      if (paths.length === 0) return;
      const active = sessions.find((item) => item.id === activeId);
      const snapshot: OfficeSessionSnapshot = {
        paths,
        activePath: active?.path ?? null,
      };
      localStorage.setItem(SESSION_STORAGE_KEY, JSON.stringify(snapshot));
    } catch {
      /* 存储失败不影响会话 */
    }
  }, [sessions, activeId]);

  const activateSession = useCallback(
    (id: string) => {
      setActive(id);
      activeIdRef.current = id;
      setLeaving(false);
      const meta = useOfficeStore.getState().sessions.find((item) => item.id === id);
      const rt = runtimesRef.current.get(id);
      clientRef.current = rt?.client ?? null;
      setActiveSlide(rt?.slide ?? 0);
      setSheetIndex(0);
      // 先清空上一份文档的场景，避免切换瞬间看到旧画面。
      editor.reset();
      if (meta?.format === "pptx" && meta.status === "ready") {
        void editor.openSlide(rt?.slide ?? 0);
      }
      bump();
    },
    [bump, editor, setActive],
  );

  function askPdfPassword(messageText: string): Promise<string | null> {
    return new Promise((resolve) => {
      pdfPromptResolverRef.current = resolve;
      setPdfPasswordValue("");
      setPdfPasswordPrompt({ message: messageText });
    });
  }

  function closePdfPrompt(value: string | null) {
    const resolver = pdfPromptResolverRef.current;
    pdfPromptResolverRef.current = null;
    setPdfPasswordPrompt(null);
    resolver?.(value);
  }

  /** 打开 PDF 前获取页数；遇到加密 PDF 时弹窗索要口令并可重试。 */
  async function openPdfInfo(
    path: string,
  ): Promise<{ total: number; password?: string }> {
    try {
      return { total: await pptxSpikeApi.pdfPageCount(path) };
    } catch (err) {
      if (!isPdfPasswordError(err)) throw err;
      let lastError: unknown = err;
      for (let attempt = 0; attempt < 3; attempt += 1) {
        const input = await askPdfPassword(
          attempt === 0 ? "该 PDF 已加密，请输入打开密码" : "密码错误，请重新输入",
        );
        if (input == null) throw lastError;
        try {
          const total = await pptxSpikeApi.pdfPageCount(path, input);
          return { total, password: input };
        } catch (nextError) {
          if (!isPdfPasswordError(nextError)) throw nextError;
          lastError = nextError;
        }
      }
      throw lastError;
    }
  }

  async function openDocument(
    pathArg?: string,
    readOnly = false,
    noteId?: number,
    editNow = false,
  ) {
    let path = pathArg;
    if (!path) {
      const selected = await openDialog({ multiple: false, filters: OFFICE_OPEN_FILTERS });
      if (typeof selected !== "string") return;
      path = selected;
    }
    path = normalizeFsPath(path);

    // 文件被重命名/移动后，旧绝对路径会 os error 2。
    // 打开前先用上一次成功打开时记录的同目录 (扩展名, size, mtime) 指纹找回新路径，
    // 命中则把标签/最近记录一起迁到新路径，不再报「打开失败」。
    {
      let stat = null;
      try {
        stat = await pptxSpikeApi.fileStat(path);
      } catch {
        /* 状态查询失败按"不存在"处理 */
      }
      if (!stat) {
        const fp = loadFileFingerprint(path);
        if (fp) {
          try {
            const renamed = await pptxSpikeApi.findRenamed(path, fp.size, fp.mtime);
            if (renamed) {
              const next = normalizeFsPath(renamed);
              if (next !== path) {
                message.info(
                  `「${baseName(path)}」已重命名为「${baseName(next)}」，已自动切换`,
                );
                moveFileFingerprint(path, next, fp);
                // 旧路径若残留错误会话，一并清掉，避免重复标签
                const stale = useOfficeStore
                  .getState()
                  .sessions.find((item) => item.path === path);
                if (stale) {
                  const staleRuntime = runtimesRef.current.get(stale.id);
                  staleRuntime?.client.terminate();
                  revokePdfPages(staleRuntime?.pdf);
                  runtimesRef.current.delete(stale.id);
                  removeSession(stale.id);
                }
                removeRecent(path);
                path = next;
              }
            }
          } catch {
            /* 找回失败继续按原路径打开，让上层给出明确错误 */
          }
        }
      }
    }
    // 每次显式打开都允许自动恢复再试一次
    autoReopenRef.current.delete(path);
    const format = formatOf(path);
    if (!format) {
      message.error("不支持的文件类型");
      return;
    }
    const existing = useOfficeStore
      .getState()
      .sessions.find((item) => item.path === path);
    if (existing) {
      const live = runtimesRef.current.get(existing.id);
      // 已经是 ready 但页列表为空：原地重新拉取页数/首页，不销毁会话。
      // 注意只在 ready 时判断：loading 阶段的 pdf 本来就是空的，不能重建（会打断在途打开）。
      const pdfReadyEmpty =
        existing.format === "pdf" &&
        existing.status === "ready" &&
        (!live?.pdf || live.pdf.length === 0);
      if (live && existing.status !== "error") {
        if (noteId != null && existing.noteId !== noteId) {
          updateSession(existing.id, { noteId });
        }
        if (useOfficeStore.getState().activeId !== existing.id) {
          activateSession(existing.id);
        }
        if (pdfReadyEmpty) void reloadPdfPages(existing, live);
        return;
      }
      // HMR / 页面重载后 runtimesRef 会丢，而会话元数据仍在；
      // 直接激活会得到空白（PDF 表现为“无可渲染页面”）。重建会话。
      live?.client.terminate();
      revokePdfPages(live?.pdf);
      runtimesRef.current.delete(existing.id);
      removeSession(existing.id);
    }

    const id = crypto.randomUUID();
    const name = baseName(path);
    addSession({
      id,
      path,
      name,
      format,
      status: "loading",
      dirty: false,
      saving: false,
      readOnly,
      editEnabled: editNow && !readOnly,
      noteId,
    });

    const rt: SessionRuntime = {
      client: new PptxWorkerClient(),
      slides: [],
      slide: 0,
      xlsxUndo: [],
      xlsxRedo: [],
    };
    runtimesRef.current.set(id, rt);
    activateSession(id);
    setOpening(true);

    // 旧版 .doc（OLE 二进制）不在工作台解析能力内：不读字节、不解析，
    // 直接就绪并展示空白 Word 页；不支持提示由下方 doc 通知 effect 弹出。
    if (format === "doc") {
      updateSession(id, { status: "ready", readOnly: true });
      addRecent({ path, name, format });
      try {
        const stat = await pptxSpikeApi.fileStat(path);
        if (stat) saveFileFingerprint(path, stat);
      } catch {
        /* 指纹记录失败不影响打开 */
      }
      setOpening(false);
      bump();
      return;
    }

    try {
      if (format === "pptx" || format === "docx") {
        // 大文件保护：读取前给出提示（读取仍会继续，由用户决定是否等待）。
        try {
          const size = await pptxSpikeApi.fileSize(path);
          if (size > 80 * 1024 * 1024) {
            message.warning("文档超过 80MB，解析可能占用较多内存");
          }
        } catch {
          /* 大小查询失败不阻断打开 */
        }
        const bytes = await officeFileBytesCache.load(path);
        assertSafeZipBytes(bytes);
        rt.fileHash = await sha256Hex(bytes);
        const fontMetrics = format === "docx" ? await loadFontMetrics() : undefined;
        const result: OfficeOpenedData = await rt.client.open(
          format,
          toArrayBuffer(bytes),
          format === "pptx" ? 960 : 820,
          { fontMetrics },
        );
        if (result.kind === "pptx") {
          rt.slides = result.slides;
          updateSession(id, { status: "ready", pageCount: result.info.slideCount });
          if (activeIdRef.current === id) void editor.openSlide(0);
        } else {
          rt.docxHtml = result.html;
          rt.docxSaved = result.saved;
          rt.docxTextBlocks = result.textBlocks;
          rt.docxCanUndo = !!result.canUndo;
          rt.docxCanRedo = !!result.canRedo;
          updateSession(id, { status: "ready", pageCount: result.info.pageCount });
        }
      } else if (format === "xlsx") {
        const bytes = await officeFileBytesCache.load(path);
        assertSafeZipBytes(bytes);
        const sheets = await pptxSpikeApi.xlsxPreview(path);
        rt.xlsx = sheets;
        rt.xlsxBytes = bytes;
        rt.fileHash = await sha256Hex(bytes);
        updateSession(id, { status: "ready", pageCount: sheets.length });
      } else {
        // 先拿总页数（加密 PDF 弹窗索要口令），再分批渲染首批；
        // 剩余页由「加载更多 / 加载全部」按需拉取。
        const pdfInfo = await openPdfInfo(path);
        const total = pdfInfo.total;
        const pages =
          total > 0
            ? await fetchPdfPages(path, 0, PDF_PAGE_BATCH, pdfInfo.password)
            : [];
        rt.pdfPassword = pdfInfo.password;
        rt.pdf = pages;
        rt.pdfTotal = total;
        setActiveSlide(0);
        updateSession(id, { status: "ready", pageCount: total });
      }
      addRecent({ path, name, format });
      // 记录文件指纹，供以后"原地改名"时自动找回（os error 2 的兜底）
      try {
        const stat = await pptxSpikeApi.fileStat(path);
        if (stat) saveFileFingerprint(path, stat);
      } catch {
        /* 指纹记录失败不影响打开 */
      }
      bump();
    } catch (error) {
      const text = error instanceof Error ? error.message : String(error);
      console.error("[office] 打开文档失败", path, error);
      updateSession(id, { status: "error", error: text });
      rt.client.terminate();
      revokePdfPages(rt.pdf);
      rt.pdf = [];
      message.error(text);
    } finally {
      setOpening(false);
    }
  }

  // HMR / 页面重载后，Zustand 里的会话元数据可能还在，但页面内的 runtime
  // （Worker、PDF 页、场景）已随组件重建丢失。此时标签会显示空白，
  // PDF 则表现为“无可渲染页面”。挂载时清理这些孤儿会话，并重开当前激活文件。
  async function restoreLastSession() {
    const snapshot = restorable;
    if (!snapshot) return;
    setRestorable(null);
    setOpening(true);
    try {
      for (const path of snapshot.paths) {
        await openDocument(path);
      }
      if (snapshot.activePath) {
        const target = useOfficeStore
          .getState()
          .sessions.find((item) => item.path === snapshot.activePath);
        if (target) activateSession(target.id);
      }
    } finally {
      setOpening(false);
    }
  }

  // 外部挂载文件树跳转：带 path 参数进入时打开原文件；已打开则切到该会话
  useEffect(() => {
    const path = searchParams.get("path");
    if (!path) return;
    const rawNote = searchParams.get("note");
    const parsedNote = rawNote ? Number(rawNote) : NaN;
    const noteId =
      Number.isFinite(parsedNote) && parsedNote > 0 ? parsedNote : undefined;
    const state = useOfficeStore.getState();
    const existing = state.sessions.find((item) => item.path === path);
    // 只有 runtime 仍然存活时才能直接激活；离开页面 / HMR 后 runtime 已清空，
    // 直接激活会停在「正在准备文档…」且永远不结束，必须交给 openDocument 重建。
    if (
      existing &&
      existing.status !== "error" &&
      runtimesRef.current.has(existing.id)
    ) {
      if (noteId != null && existing.noteId !== noteId) {
        updateSession(existing.id, { noteId });
      }
      if (state.activeId !== existing.id) activateSession(existing.id);
      return;
    }
    void openDocument(path, searchParams.get("readonly") === "1", noteId);
    // openDocument / activateSession 每次渲染重建，这里只响应 query 变化
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [searchParams]);

  async function confirmOverwriteIfChanged(
    rt: SessionRuntime,
    meta: OfficeSessionMeta,
  ): Promise<boolean> {
    if (!rt.fileHash) return true;
    try {
      // 必须回源读磁盘，不能用缓存，否则无法发现外部修改
      const current = await officeFileBytesCache.loadFresh(meta.path);
      if ((await sha256Hex(current)) === rt.fileHash) return true;
    } catch {
      return true;
    }
    return new Promise<boolean>((resolve) => {
      Modal.confirm({
        title: "文件已被外部修改",
        content: `「${meta.name}」在打开后被其他程序修改。继续写入会覆盖这些修改。`,
        okText: "覆盖",
        cancelText: "取消",
        okButtonProps: { danger: true },
        onOk: () => resolve(true),
        onCancel: () => resolve(false),
      });
    });
  }

  const saveSession = useCallback(
    async (id: string, saveAs = false): Promise<boolean> => {
      const meta = useOfficeStore.getState().sessions.find((item) => item.id === id);
      const rt = runtimesRef.current.get(id);
      if (!meta || !rt || !isEditableFormat(meta.format)) return false;
      if (isLockedSession(meta)) {
        message.warning(
          meta.readOnly
            ? "该文件位于只读挂载点，无法保存回原文件"
            : "当前为预览模式，请先点击“开始编辑”",
        );
        return false;
      }

      let target = meta.path;
      if (saveAs) {
        const chosen = await saveDialog({
          defaultPath: meta.name,
          filters: [
            {
              name: FORMAT_LABEL[meta.format],
              extensions: [FORMAT_EXTENSION[meta.format]],
            },
          ],
        });
        if (!chosen) return false;
        target = chosen;
      }

      if (!saveAs && !(await confirmOverwriteIfChanged(rt, meta))) return false;

      updateSession(id, { saving: true });
      try {
        const bytes = await rt.client.save();
        await pptxSpikeApi.write(target, bytes);
        officeFileBytesCache.invalidate(target);
        // 挂载内的文件立刻重抽索引，避免搜索 / RAG 在下一轮轮询前命中旧正文。
        void mountApi.refreshPath(target).catch(() => {});
        rt.fileHash = await sha256Hex(bytes);
        const name = baseName(target);
        updateSession(id, { saving: false, dirty: false, path: target, name });
        addRecent({ path: target, name, format: meta.format });
        message.success("已保存");
        bump();
        return true;
      } catch (error) {
        updateSession(id, { saving: false });
        message.error(error instanceof Error ? error.message : String(error));
        return false;
      }
    },
    [addRecent, bump, updateSession],
  );

  const handleDocxCommit = useCallback(
    async (blockIndex: number, text: string) => {
      const id = activeIdRef.current;
      const meta = useOfficeStore.getState().sessions.find((item) => item.id === id);
      const rt = id ? runtimesRef.current.get(id) : null;
      if (!id || !meta || !rt || meta.format !== "docx" || isLockedSession(meta)) return;
      setDocxBusy(true);
      try {
        const result = await rt.client.updateDocxText(blockIndex, text);
        rt.docxHtml = result.html;
        rt.docxSaved = result.saved;
        rt.docxTextBlocks = result.textBlocks;
        rt.docxCanUndo = !!result.canUndo;
        rt.docxCanRedo = !!result.canRedo;
        updateSession(id, { dirty: true, pageCount: result.info.pageCount });
        bump();
        message.success("已更新段落");
      } catch (error) {
        message.error(error instanceof Error ? error.message : String(error));
      } finally {
        setDocxBusy(false);
      }
    },
    [bump, updateSession],
  );

  const docxHistory = useCallback(
    async (action: "undo" | "redo") => {
      const id = activeIdRef.current;
      const meta = useOfficeStore.getState().sessions.find((item) => item.id === id);
      const rt = id ? runtimesRef.current.get(id) : null;
      if (!id || !meta || !rt || meta.format !== "docx" || isLockedSession(meta)) return;
      setDocxBusy(true);
      try {
        const result =
          action === "undo" ? await rt.client.undoDocx() : await rt.client.redoDocx();
        rt.docxHtml = result.html;
        rt.docxSaved = result.saved;
        rt.docxTextBlocks = result.textBlocks;
        rt.docxCanUndo = !!result.canUndo;
        rt.docxCanRedo = !!result.canRedo;
        updateSession(id, { dirty: true, pageCount: result.info.pageCount });
        bump();
      } catch (error) {
        message.error(error instanceof Error ? error.message : String(error));
      } finally {
        setDocxBusy(false);
      }
    },
    [bump, updateSession],
  );

  const handleXlsxCell = useCallback(async () => {
    const id = activeIdRef.current;
    const meta = useOfficeStore.getState().sessions.find((item) => item.id === id);
    const rt = id ? runtimesRef.current.get(id) : null;
    const cell = xlsxCell.trim();
    const sheet = rt?.xlsx?.[sheetIndex]?.name;
    if (!id || !meta || !rt || meta.format !== "xlsx" || isLockedSession(meta) || !cell || !sheet) {
      return;
    }
    if (!(await confirmOverwriteIfChanged(rt, meta))) return;
    setXlsxBusy(true);
    try {
      const before = rt.xlsxBytes ?? (await officeFileBytesCache.load(meta.path));
      const next = await pptxSpikeApi.xlsxSetCell(meta.path, sheet, cell, xlsxValue);
      officeFileBytesCache.invalidate(meta.path);
      rt.xlsx = next;
      rt.xlsxBytes = await officeFileBytesCache.loadFresh(meta.path);
      rt.fileHash = await sha256Hex(rt.xlsxBytes);
      rt.xlsxUndo = pushCapped(rt.xlsxUndo, before);
      rt.xlsxRedo = [];
      updateSession(id, { dirty: false });
      setXlsxCell("");
      setXlsxValue("");
      bump();
      message.success("单元格已写回文件");
    } catch (error) {
      message.error(error instanceof Error ? error.message : String(error));
    } finally {
      setXlsxBusy(false);
    }
  }, [bump, sheetIndex, updateSession, xlsxCell, xlsxValue]);

  const xlsxHistory = useCallback(
    async (action: "undo" | "redo") => {
      const id = activeIdRef.current;
      const meta = useOfficeStore.getState().sessions.find((item) => item.id === id);
      const rt = id ? runtimesRef.current.get(id) : null;
      if (!id || !meta || !rt || meta.format !== "xlsx") return;
      if (isLockedSession(meta)) {
        message.warning(
          meta.readOnly
            ? "该文件位于只读挂载点，无法修改"
            : "当前为预览模式，请先点击“开始编辑”",
        );
        return;
      }
      const stack = action === "undo" ? rt.xlsxUndo : rt.xlsxRedo;
      if (stack.length === 0) {
        message.info(action === "undo" ? "没有可撤销的单元格写入" : "没有可重做的写入");
        return;
      }
      if (!(await confirmOverwriteIfChanged(rt, meta))) return;
      setXlsxBusy(true);
      try {
        const target = stack[stack.length - 1]!;
        const current = rt.xlsxBytes ?? (await officeFileBytesCache.load(meta.path));
        await pptxSpikeApi.write(meta.path, target);
        officeFileBytesCache.invalidate(meta.path);
        rt.fileHash = await sha256Hex(target);
        const sheets = await pptxSpikeApi.xlsxPreview(meta.path);
        rt.xlsx = sheets;
        rt.xlsxBytes = target;
        if (action === "undo") {
          rt.xlsxUndo = rt.xlsxUndo.slice(0, -1);
          rt.xlsxRedo = pushCapped(rt.xlsxRedo, current);
        } else {
          rt.xlsxRedo = rt.xlsxRedo.slice(0, -1);
          rt.xlsxUndo = pushCapped(rt.xlsxUndo, current);
        }
        bump();
        message.success(action === "undo" ? "已撤销单元格写入" : "已重做单元格写入");
      } catch (error) {
        message.error(error instanceof Error ? error.message : String(error));
      } finally {
        setXlsxBusy(false);
      }
    },
    [bump],
  );

  async function exportSlide(kind: "png" | "svg") {
    const sceneData = editor.scene;
    const id = activeIdRef.current;
    const meta = useOfficeStore.getState().sessions.find((item) => item.id === id);
    if (!sceneData || !meta || meta.format !== "pptx") return;
    const target = await saveDialog({
      defaultPath: `${stripExtension(meta.name)}-第${sceneData.slide + 1}页.${kind}`,
      filters: [{ name: kind.toUpperCase(), extensions: [kind] }],
    });
    if (!target) return;
    try {
      if (kind === "svg") {
        await pptxSpikeApi.writeExport(target, new TextEncoder().encode(sceneData.svg));
      } else {
        const url = URL.createObjectURL(
          new Blob([sceneData.svg], { type: "image/svg+xml;charset=utf-8" }),
        );
        try {
          const image = new Image();
          await new Promise<void>((resolve, reject) => {
            image.onload = () => resolve();
            image.onerror = () => reject(new Error("SVG 渲染失败"));
            image.src = url;
          });
          const scale = 2;
          const canvas = document.createElement("canvas");
          canvas.width = Math.round(sceneData.widthPx * scale);
          canvas.height = Math.round(sceneData.heightPx * scale);
          const ctx = canvas.getContext("2d");
          if (!ctx) throw new Error("无法创建画布");
          ctx.fillStyle = "#ffffff";
          ctx.fillRect(0, 0, canvas.width, canvas.height);
          ctx.drawImage(image, 0, 0, canvas.width, canvas.height);
          const blob = await new Promise<Blob | null>((resolve) =>
            canvas.toBlob(resolve, "image/png"),
          );
          if (!blob) throw new Error("PNG 编码失败");
          await pptxSpikeApi.writeExport(target, new Uint8Array(await blob.arrayBuffer()));
        } finally {
          URL.revokeObjectURL(url);
        }
      }
      message.success("已导出");
    } catch (error) {
      message.error(error instanceof Error ? error.message : String(error));
    }
  }

  const closeSession = useCallback(
    (id: string) => {
      const stateBefore = useOfficeStore.getState();
      const closingMeta = stateBefore.sessions.find((item) => item.id === id);
      const wasActive = stateBefore.activeId === id;
      const hasRemaining = stateBefore.sessions.some((item) => item.id !== id);
      const viewing =
        !!closingMeta &&
        normalizeFsPath(searchParams.get("path") ?? "") === closingMeta.path;

      const rt = runtimesRef.current.get(id);
      rt?.client.terminate();
      revokePdfPages(rt?.pdf);
      runtimesRef.current.delete(id);

      // 关闭当前唯一会话且要离开工作台：先立起 leaving，避免 removeSession 到
      // navigate 提交之间的那一帧渲染出空工作台。
      if (wasActive && !hasRemaining && viewing) setLeaving(true);

      removeSession(id);
      const nextId = useOfficeStore.getState().activeId;
      if (nextId) {
        // 仅当关掉的是当前会话时才切换激活；关闭非活跃标签不应 reset 当前文档。
        if (wasActive) activateSession(nextId);
      } else {
        activeIdRef.current = null;
        clientRef.current = null;
        editor.reset();
        setActiveSlide(0);
        try {
          localStorage.removeItem(SESSION_STORAGE_KEY);
        } catch {
          /* 忽略存储错误 */
        }
        setRestorable(null);
        bump();
      }

      // 标签栏与 URL 保持同步：关闭的是当前查看的文件时，切到相邻会话或文档列表
      if (viewing) {
        const state = useOfficeStore.getState();
        const next = state.sessions.find((item) => item.id === state.activeId);
        if (next) {
          navigate(officePathForFile(next.path, !!next.readOnly, next.noteId), {
            replace: true,
          });
        } else {
          navigate("/notes", { replace: true });
        }
      }
    },
    [activateSession, bump, editor, navigate, removeSession, searchParams],
  );

  const requestClose = useCallback(
    (id: string) => {
      const meta = useOfficeStore.getState().sessions.find((item) => item.id === id);
      if (!meta) return;
      if (meta.dirty) setClosing({ id, name: meta.name });
      else closeSession(id);
    },
    [closeSession],
  );

  // 全局标签栏发来的关闭请求：走同一套未保存确认流程
  useEffect(() => {
    function onRequestClose(event: Event) {
      const id = (event as CustomEvent<{ id?: string }>).detail?.id;
      if (!id) return;
      event.preventDefault();
      requestClose(id);
    }
    window.addEventListener("office:request-close", onRequestClose);
    return () =>
      window.removeEventListener("office:request-close", onRequestClose);
  }, [requestClose]);

  const activeMeta = activeSession;

  const selectedNode = useMemo(() => {
    if (!editor.scene || !editor.selectedId) return null;
    return (
      collectEditableNodes(editor.scene.scene).find(
        (node) => node.id === editor.selectedId,
      ) ?? null
    );
  }, [editor.scene, editor.selectedId]);

  useEffect(() => {
    function onKeyDown(event: KeyboardEvent) {
      const meta = useOfficeStore
        .getState()
        .sessions.find((item) => item.id === activeIdRef.current);
      if (!meta) return;
      const mod = event.ctrlKey || event.metaKey;
      const target = event.target as HTMLElement | null;
      const typing =
        !!target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.isContentEditable);

      if (mod && event.key.toLowerCase() === "s") {
        event.preventDefault();
        if (isEditableFormat(meta.format)) void saveSession(meta.id, event.shiftKey);
        return;
      }
      if (typing) return;
      const isPptx = meta.format === "pptx";
      const isDocx = meta.format === "docx";
      const isXlsx = meta.format === "xlsx";
      const locked = isLockedSession(meta);

      if (mod) {
        const key = event.key.toLowerCase();
        if (key === "z" || key === "y") {
          event.preventDefault();
          if (isPptx) {
            if (key === "y" || event.shiftKey) void editor.redo();
            else void editor.undo();
          } else if (isDocx) {
            void docxHistory(key === "y" || event.shiftKey ? "redo" : "undo");
          } else if (isXlsx) {
            void xlsxHistory(key === "y" || event.shiftKey ? "redo" : "undo");
          }
          return;
        }
        if (key === "w") {
          event.preventDefault();
          requestClose(meta.id);
          return;
        }
        if (!isPptx) return;
        if (locked) return;
        if (event.shiftKey && key === "d") {
          event.preventDefault();
          void editor.duplicateSlide();
          return;
        }
        if (key === "m") {
          event.preventDefault();
          void editor.insertSlide();
          return;
        }
        return;
      }

      if (!isPptx) return;

      const nodes = editor.scene ? collectEditableNodes(editor.scene.scene) : [];
      const selected = editor.selectedId
        ? nodes.find((node) => node.id === editor.selectedId) ?? null
        : null;
      const passive = !target || target === document.body;

      if (event.altKey && (event.key === "ArrowUp" || event.key === "ArrowDown")) {
        event.preventDefault();
        const pageCount = meta.pageCount ?? 1;
        const to = moveTarget(
          activeSlideRef.current,
          pageCount,
          event.key === "ArrowUp" ? -1 : 1,
        );
        if (to != null) void editor.moveSlide(to);
        return;
      }

      if (!passive) return;

      // 元素微移
      if (
        !locked &&
        selected &&
        (event.key === "ArrowUp" ||
          event.key === "ArrowDown" ||
          event.key === "ArrowLeft" ||
          event.key === "ArrowRight")
      ) {
        event.preventDefault();
        const step = event.shiftKey ? 10 : 1;
        const dx =
          event.key === "ArrowLeft" ? -step : event.key === "ArrowRight" ? step : 0;
        const dy =
          event.key === "ArrowUp" ? -step : event.key === "ArrowDown" ? step : 0;
        void editor.commitTransform(selected, {
          x: selected.box.x + dx,
          y: selected.box.y + dy,
          w: selected.box.w,
          h: selected.box.h,
        });
        return;
      }

      // Tab 在元素间循环（已有选中时才接管，避免破坏焦点导航）
      if (event.key === "Tab" && selected) {
        event.preventDefault();
        const current = nodes.findIndex((node) => node.id === selected.id);
        const next = cycleIndex(current, nodes.length, event.shiftKey ? -1 : 1);
        if (next >= 0) editor.select(nodes[next]!);
      }
    }
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [docxHistory, editor, requestClose, saveSession, xlsxHistory]);

  function requestEditMode(meta: OfficeSessionMeta) {
    if (meta.readOnly || meta.editEnabled) return;
    if (!(meta.format === "pptx" || meta.format === "docx" || meta.format === "xlsx")) {
      return;
    }
    setEditChoice({ id: meta.id, name: meta.name, format: meta.format });
  }

  function startEditDirect() {
    const choice = editChoice;
    if (!choice) return;
    updateSession(choice.id, { editEnabled: true });
    setEditChoice(null);
    message.success("已进入编辑模式，写回前会自动备份原文件");
  }

  async function startEditAsCopy() {
    const choice = editChoice;
    if (!choice) return;
    const meta = useOfficeStore.getState().sessions.find((item) => item.id === choice.id);
    setEditChoice(null);
    if (!meta) return;
    try {
      const chosen = await saveDialog({
        title: "另存为副本",
        defaultPath: `${stripExtension(meta.name)}-副本.${FORMAT_EXTENSION[choice.format]}`,
        filters: [
          {
            name: FORMAT_LABEL[choice.format],
            extensions: [FORMAT_EXTENSION[choice.format]],
          },
        ],
      });
      if (!chosen) return;
      const target = normalizeFsPath(chosen);
      const bytes = await officeFileBytesCache.load(meta.path);
      await pptxSpikeApi.write(target, bytes);
      officeFileBytesCache.invalidate(target);
      message.success("已创建副本，正在打开…");
      await openDocument(target, false, undefined, true);
    } catch (error) {
      message.error(error instanceof Error ? error.message : String(error));
    }
  }

  async function openBackupHistory(meta: OfficeSessionMeta) {
    if (!(meta.format === "pptx" || meta.format === "docx" || meta.format === "xlsx")) {
      return;
    }
    setBackupModal({ id: meta.id, path: meta.path, name: meta.name });
    setBackupList([]);
    setBackupLoading(true);
    try {
      const list = await pptxSpikeApi.backupList(meta.path);
      setBackupList(list);
    } catch (error) {
      message.error(
        `读取备份失败: ${error instanceof Error ? error.message : String(error)}`,
      );
    } finally {
      setBackupLoading(false);
    }
  }

  async function restoreBackupEntry(entry: OfficeBackupInfo) {
    const modal = backupModal;
    if (!modal) return;
    const meta = useOfficeStore.getState().sessions.find((item) => item.id === modal.id);
    if (!meta) {
      message.warning("对应会话已关闭");
      setBackupModal(null);
      return;
    }
    const confirmed = await new Promise<boolean>((resolve) => {
      Modal.confirm({
        title: "恢复备份",
        content: `确定用该备份替换「${meta.name}」当前内容吗？恢复前会自动备份当前版本。${
          meta.dirty ? "当前有未保存修改，将会丢失。" : ""
        }`,
        okText: "恢复",
        cancelText: "取消",
        okButtonProps: { danger: true },
        onOk: () => resolve(true),
        onCancel: () => resolve(false),
      });
    });
    if (!confirmed) return;
    try {
      await pptxSpikeApi.backupRestore(meta.path, entry.path);
      officeFileBytesCache.invalidate(meta.path);
      message.success("已恢复备份，正在重新载入…");
      setBackupModal(null);
      const keepEdit = !!meta.editEnabled;
      const rt = runtimesRef.current.get(meta.id);
      rt?.client.terminate();
      revokePdfPages(rt?.pdf);
      runtimesRef.current.delete(meta.id);
      removeSession(meta.id);
      await openDocument(meta.path, !!meta.readOnly, meta.noteId, keepEdit);
    } catch (error) {
      message.error(error instanceof Error ? error.message : String(error));
    }
  }

  function externalOpen(meta: OfficeSessionMeta) {
    openPath(shellOpenablePath(meta.path)).catch((error) => {
      message.error(error instanceof Error ? error.message : String(error));
    });
  }

  /** 已有 runtime 但页列表为空：原地重新拉页数 + 首批，不销毁会话。 */
  async function reloadPdfPages(meta: OfficeSessionMeta, rt: SessionRuntime) {
    if (rt.pdfLoadingMore) return;
    rt.pdfLoadingMore = true;
    bump();
    try {
      let total: number;
      let password = rt.pdfPassword;
      try {
        total = await pptxSpikeApi.pdfPageCount(meta.path, password);
      } catch (err) {
        if (!isPdfPasswordError(err)) throw err;
        const info = await openPdfInfo(meta.path);
        total = info.total;
        password = info.password;
        rt.pdfPassword = password;
      }
      const pages =
        total > 0 ? await fetchPdfPages(meta.path, 0, PDF_PAGE_BATCH, password) : [];
      revokePdfPages(rt.pdf);
      rt.pdf = pages;
      rt.pdfTotal = total;
      setActiveSlide(0);
      updateSession(meta.id, { status: "ready", pageCount: total, error: undefined });
    } catch (error) {
      const text = error instanceof Error ? error.message : String(error);
      console.error("[office] PDF 页加载失败", meta.path, error);
      updateSession(meta.id, { status: "error", error: text });
      message.error(text);
    } finally {
      rt.pdfLoadingMore = false;
      bump();
    }
  }

  /** 当前 PDF 会话页列表为空时：优先原地重载；runtime 丢失才重建会话。 */
  function reopenActivePdf() {
    if (!activeMeta || activeMeta.format !== "pdf") return;
    autoReopenRef.current.delete(activeMeta.path);
    const rt = runtimesRef.current.get(activeMeta.id);
    if (rt) {
      void reloadPdfPages(activeMeta, rt);
      return;
    }
    removeSession(activeMeta.id);
    void openDocument(
      activeMeta.path,
      !!activeMeta.readOnly,
      activeMeta.noteId,
      !!activeMeta.editEnabled,
    );
  }

  /** 追加加载 PDF 页；`all=true` 时按批拉完剩余全部页。 */
  async function loadPdfPages(meta: OfficeSessionMeta, all: boolean) {
    const rt = runtimesRef.current.get(meta.id);
    if (!rt || rt.pdfLoadingMore) return;
    const loaded = rt.pdf?.length ?? 0;
    const total = rt.pdfTotal ?? loaded;
    if (loaded >= total) return;

    rt.pdfLoadingMore = true;
    bump();
    const hideLoading = all ? message.loading("正在渲染全部 PDF 页…", 0) : undefined;
    try {
      if (all) {
        let next = loaded;
        while (next < total) {
          const batch = await fetchPdfPages(
            meta.path,
            next,
            PDF_PAGE_BATCH,
            rt.pdfPassword,
          );
          if (batch.length === 0) break;
          rt.pdf = [...(rt.pdf ?? []), ...batch];
          next = rt.pdf.length;
          bump();
        }
      } else {
        const batch = await fetchPdfPages(
          meta.path,
          loaded,
          PDF_PAGE_BATCH,
          rt.pdfPassword,
        );
        rt.pdf = [...(rt.pdf ?? []), ...batch];
      }
    } catch (error) {
      message.error(
        `加载 PDF 页失败: ${error instanceof Error ? error.message : String(error)}`,
      );
    } finally {
      hideLoading?.();
      rt.pdfLoadingMore = false;
      bump();
    }
  }

  /** 单页模式跳页；目标页未加载时按批补齐。 */
  async function goToPdfPage(meta: OfficeSessionMeta, index: number) {
    const rt = runtimesRef.current.get(meta.id);
    if (!rt) return;
    const total = rt.pdfTotal ?? 0;
    const target = Math.max(0, Math.min(index, Math.max(0, total - 1)));
    setActiveSlide(target);
    if (pdfScrollRef.current) pdfScrollRef.current.scrollTop = 0;
    let loaded = rt.pdf?.length ?? 0;
    while (loaded <= target && loaded < total) {
      await loadPdfPages(meta, false);
      const next = rt.pdf?.length ?? 0;
      if (next === loaded) break;
      loaded = next;
    }
  }

  /** 搜索命中跳转：确保目标页已加载，再滚动到当前高亮字符。 */
  async function jumpToPdfOccurrence(
    meta: OfficeSessionMeta,
    occurrence: { page: number; ordinal: number },
  ) {
    const rt = runtimesRef.current.get(meta.id);
    if (!rt) return;
    const seq = ++jumpSeqRef.current;
    if (pdfViewMode === "single") {
      await goToPdfPage(meta, occurrence.page - 1);
    } else {
      const targetIndex = occurrence.page - 1;
      let guard = 0;
      while (
        (rt.pdf?.length ?? 0) <= targetIndex &&
        (rt.pdf?.length ?? 0) < (rt.pdfTotal ?? 0) &&
        guard < 200
      ) {
        const before = rt.pdf?.length ?? 0;
        await loadPdfPages(meta, false);
        if ((rt.pdf?.length ?? 0) === before) break;
        guard += 1;
      }
    }
    if (seq !== jumpSeqRef.current) return;
    let tries = 0;
    const tryScroll = () => {
      if (seq !== jumpSeqRef.current) return;
      const hitEl = document.querySelector<HTMLElement>('[data-pdf-hit="active"]');
      if (hitEl) {
        hitEl.scrollIntoView({ block: "center", inline: "nearest", behavior: "smooth" });
        return;
      }
      if (tries < 25) {
        tries += 1;
        setTimeout(tryScroll, 40);
        return;
      }
      document
        .querySelector<HTMLElement>(`[data-pdf-page="${occurrence.page}"]`)
        ?.scrollIntoView({ block: "center", behavior: "smooth" });
    };
    setTimeout(tryScroll, 30);
  }

  /** 单页模式：滚轮到底自动翻下一页，顶部向上滚翻上一页。 */
  function handlePdfWheel(e: ReactWheelEvent<HTMLDivElement>) {
    if (pdfViewMode !== "single" || !activeMeta) return;
    const total = runtime?.pdfTotal ?? 0;
    if (total <= 1) return;
    const el = e.currentTarget;
    const atBottom = el.scrollTop + el.clientHeight >= el.scrollHeight - 2;
    const atTop = el.scrollTop <= 2;
    if (e.deltaY > 0 && atBottom && activeSlide < total - 1) {
      void goToPdfPage(activeMeta, activeSlide + 1);
    } else if (e.deltaY < 0 && atTop && activeSlide > 0) {
      void goToPdfPage(activeMeta, activeSlide - 1);
    }
  }

  /** 连续/多页模式：接近底部时自动追加下一批页面，并按滚动位置更新当前页码。 */
  function handlePdfScroll(e: ReactUIEvent<HTMLDivElement>) {
    if (pdfViewMode === "single" || !activeMeta) return;
    const el = e.currentTarget;
    if (!runtime?.pdfLoadingMore && el.scrollTop + el.clientHeight >= el.scrollHeight - 480) {
      void loadPdfPages(activeMeta, false);
    }

    // 以视口上方 35% 处的页作为"当前页"：既不会刚滚一点就跳页，
    // 也能在一页滚出屏幕大半时及时更新底部状态栏页码。
    const nodes = el.querySelectorAll<HTMLElement>("[data-pdf-page]");
    if (nodes.length === 0) return;
    const anchor = el.getBoundingClientRect().top + el.clientHeight * 0.35;
    let current = Number(nodes[0].dataset.pdfPage ?? 1) - 1;
    for (const node of nodes) {
      if (node.getBoundingClientRect().top <= anchor) {
        current = Number(node.dataset.pdfPage ?? 1) - 1;
      } else {
        break;
      }
    }
    setActiveSlide((prev) => (prev === current ? prev : current));
  }

  // 切换视图模式时回到顶部，避免连续模式沿用单页的滚动位置
  useEffect(() => {
    if (pdfScrollRef.current) pdfScrollRef.current.scrollTop = 0;
  }, [pdfViewMode]);

  // 实测 PDF 滚动容器宽度，作为 100% 缩放基准（像素宽度不受 flex 压缩影响）
  useEffect(() => {
    if (activeMeta?.format !== "pdf") return;
    const el = pdfScrollRef.current;
    if (!el) return;
    const update = () => setPdfBaseWidth(Math.max(320, el.clientWidth - 32));
    update();
    const observer = new ResizeObserver(update);
    observer.observe(el);
    return () => observer.disconnect();
  }, [activeMeta?.id, activeMeta?.format, activeMeta?.status]);

  // HMR / 页面重载后 runtime 会丢失，但会话元数据（pageCount）还在；
  // PDF 视图此时会显示“无可渲染页面”。自动重建一次，避免用户手动点“重新打开”。
  useEffect(() => {
    if (!activeMeta || activeMeta.format !== "pdf" || activeMeta.status !== "ready") {
      return;
    }
    const rt = runtimesRef.current.get(activeMeta.id);
    if (rt && (rt.pdf?.length ?? 0) > 0) return;
    if (autoReopenRef.current.has(activeMeta.path)) return;
    autoReopenRef.current.add(activeMeta.path);
    if (rt) void reloadPdfPages(activeMeta, rt);
    else reopenActivePdf();
    // reopenActivePdf 每次渲染重建，只对活跃 PDF 状态变化触发
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeMeta?.id, activeMeta?.status, activeMeta?.pageCount, version]);

  // 非 PDF 会话同样可能「状态 ready、runtime 已丢失」：离开 Office 工作台再返回、
  // HMR 或页面重载时 runtimesRef 会被清空，但 Zustand 里的会话元数据还在。
  // 旧逻辑直接激活旧会话，PPTX/DOCX/XLSX 就会永久停在加载态，必须按原路径重建。
  useEffect(() => {
    if (
      !activeMeta ||
      activeMeta.status !== "ready" ||
      activeMeta.format === "pdf"
    ) {
      return;
    }
    if (runtimesRef.current.has(activeMeta.id)) return;
    if (autoReopenRef.current.has(activeMeta.path)) return;
    autoReopenRef.current.add(activeMeta.path);
    void openDocument(
      activeMeta.path,
      !!activeMeta.readOnly,
      activeMeta.noteId,
      !!activeMeta.editEnabled,
    );
    // openDocument 每次渲染重建，这里只响应活跃会话/版本变化
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeMeta?.id, activeMeta?.status, activeMeta?.format, version]);

  function renderContent() {
    if (!activeMeta) return null;
    if (activeMeta.status === "loading") {
      return (
        <div className="flex h-full items-center justify-center">
          <Spin tip="正在打开文档…" />
        </div>
      );
    }
    if (activeMeta.status === "error") {
      return (
        <div className="p-6">
          <Alert
            type="error"
            showIcon
            message="文档打开失败"
            description={
              <div className="space-y-2">
                <div>{activeMeta.error}</div>
                <div className="flex items-center gap-3">
                  <Button
                    size="small"
                    type="primary"
                    onClick={() =>
                      void openDocument(
                        activeMeta.path,
                        !!activeMeta.readOnly,
                        activeMeta.noteId,
                        !!activeMeta.editEnabled,
                      )
                    }
                  >
                    重试
                  </Button>
                  <a onClick={() => externalOpen(activeMeta)}>用系统默认程序打开</a>
                  <a onClick={() => closeSession(activeMeta.id)}>关闭标签</a>
                </div>
              </div>
            }
          />
        </div>
      );
    }

    if (activeMeta.format === "pptx") {
      if (!editor.scene) {
        return (
          <div className="flex h-full items-center justify-center">
            <Spin tip="正在准备画布…" />
          </div>
        );
      }
      const pptxRuntime = runtime;
      return (
        <div className="flex min-h-0 flex-1">
          <OfficeSidePane storageKey="office.side.ppt" defaultWidth={160} min={110} max={420}>
            <div className="h-full overflow-y-auto p-2">
              {(pptxRuntime?.slides ?? []).map((slide) => (
                <button
                  key={slide.index}
                  type="button"
                  onClick={() => {
                    if (pptxRuntime) pptxRuntime.slide = slide.index;
                    setActiveSlide(slide.index);
                    void editor.openSlide(slide.index);
                  }}
                  className={`mb-2 block w-full rounded border-2 p-0 text-left ${
                    activeSlide === slide.index
                      ? "border-blue-500"
                      : "border-transparent hover:border-gray-300"
                  }`}
                >
                  <div
                    className="overflow-hidden bg-white [&>svg]:block [&>svg]:h-full [&>svg]:w-full"
                    style={{ aspectRatio: `${slide.widthPx} / ${slide.heightPx}` }}
                    dangerouslySetInnerHTML={{ __html: slide.svg }}
                  />
                  <div className="px-1 py-0.5 text-[11px] text-gray-500">
                    第 {slide.index + 1} 页
                  </div>
                </button>
              ))}
            </div>
          </OfficeSidePane>
          <div className="min-h-0 flex-1 overflow-auto p-4" style={{ background: token.colorBgLayout }}>
            <div
              style={{
                width: `${zoom}%`,
                margin: "0 auto",
                pointerEvents: isLockedSession(activeMeta) ? "none" : undefined,
              }}
            >
              <EditorCanvas
                scene={editor.scene.scene}
                svg={editor.scene.svg}
                selectedId={editor.selectedId}
                busy={editor.busy}
                onSelect={editor.select}
                onCommitTransform={(node, box) => {
                  if (!isLockedSession(activeMeta)) void editor.commitTransform(node, box);
                }}
                onCommitText={(node, text) => {
                  if (!isLockedSession(activeMeta)) void editor.commitText(node, text);
                }}
              />
            </div>
            <div className="mt-2 text-center text-[11px]" style={{ color: token.colorTextTertiary }}>
              单击选中 · 拖动移动 · 拖动控制点缩放 · 双击文本编辑（Ctrl+Enter 提交，Esc 取消）
            </div>
          </div>
          <OfficePropertyPanel
            node={selectedNode}
            disabled={editor.busy || isLockedSession(activeMeta)}
            onChange={(edit) => void editor.commitStyle(edit)}
            onTransform={(node, box) => void editor.commitTransform(node, box)}
            onRotation={(node, rotDeg) => void editor.commitRotation(node, rotDeg)}
          />
        </div>
      );
    }

    if (activeMeta.format === "doc") {
      // 旧版 .doc 无法解析：展示一张空白 Word 页（纸张样式与 docx 预览一致）
      return (
        <div className="min-h-0 flex-1 overflow-auto bg-gray-100 p-4">
          <div style={{ zoom: zoom / 100 }}>
            <div
              style={{
                width: 820,
                minHeight: 1120,
                margin: "0 auto",
                background: "#fff",
                boxShadow: "0 1px 4px rgba(0,0,0,.1)",
                boxSizing: "border-box",
              }}
            />
          </div>
        </div>
      );
    }

    if (activeMeta.format === "docx") {
      const html = runtime?.docxHtml;
      if (!html) {
        // runtime 缺失：上面的恢复 effect 会自动重建，先展示加载态。
        if (!runtime) {
          return (
            <div className="flex h-full items-center justify-center">
              <Spin tip="正在准备文档…" />
            </div>
          );
        }
        // runtime 在但没有解析出 HTML：明确提示，而不是无限转圈。
        return (
          <div className="p-6">
            <Alert
              type="info"
              showIcon
              message="没有可显示的文档内容"
              description={
                <div className="space-y-2">
                  <div>未能从该 Word 文件中解析出正文，可能是空文档或格式不受支持。</div>
                  <a onClick={() => externalOpen(activeMeta)}>用系统默认程序打开</a>
                </div>
              }
            />
          </div>
        );
      }
      const headings = (runtime?.docxTextBlocks ?? []).filter(
        (block) => block.type === "heading",
      );
      return (
        <div className="flex min-h-0 flex-1">
          <OfficeSidePane storageKey="office.side.docx" defaultWidth={192} min={140} max={360}>
            <div className="h-full overflow-y-auto p-2">
              <div className="mb-2 text-[11px] font-medium" style={{ color: token.colorTextSecondary }}>
                标题导航
              </div>
              {headings.length === 0 ? (
                <div className="text-[11px]" style={{ color: token.colorTextTertiary }}>
                  未检测到标题
                </div>
              ) : (
                headings.map((block) => (
                  <button
                    key={block.blockIndex}
                    type="button"
                    className="mb-1 block w-full truncate rounded px-1 py-0.5 text-left text-[12px] hover:bg-black/5"
                    title={block.text}
                    onClick={() => {
                      document
                        .querySelector(`[data-block-index="${block.blockIndex}"]`)
                        ?.scrollIntoView({ block: "center", behavior: "smooth" });
                    }}
                  >
                    {block.text}
                  </button>
                ))
              )}
              <div className="mt-3 text-[11px]" style={{ color: token.colorTextTertiary }}>
                双击正文段落可编辑；Ctrl+Enter 提交，Esc 取消。
              </div>
            </div>
          </OfficeSidePane>
          <DocxPageView
            html={html}
            zoom={zoom}
            busy={docxBusy || isLockedSession(activeMeta)}
            blocks={runtime?.docxTextBlocks}
            onCommit={(blockIndex, text) => void handleDocxCommit(blockIndex, text)}
          />
        </div>
      );
    }

    if (activeMeta.format === "xlsx") {
      const sheets = runtime?.xlsx ?? [];
      const rangeBounds = (() => {
        if (!xlsxSel || xlsxSel.sheet !== sheetIndex) return null;
        return {
          r1: Math.min(xlsxSel.ar, xlsxSel.fr),
          r2: Math.max(xlsxSel.ar, xlsxSel.fr),
          c1: Math.min(xlsxSel.ac, xlsxSel.fc),
          c2: Math.max(xlsxSel.ac, xlsxSel.fc),
        };
      })();
      const sheetAddr = (
        sheet: (typeof sheets)[number],
        r: number,
        c: number,
      ) => {
        const colBase =
          sheet.start_col && sheet.start_col > 0 ? sheet.start_col : 1;
        const rowBase =
          sheet.start_row && sheet.start_row > 0 ? sheet.start_row : 1;
        const colAbs = sheet.col_indexes?.[c] ?? colBase + c;
        const rowAbs = sheet.row_indexes?.[r] ?? rowBase + r;
        return `${columnLabel(colAbs - 1)}${rowAbs}`;
      };
      const rangeLabel = (() => {
        if (!rangeBounds) return "";
        const sheet = sheets[sheetIndex];
        if (!sheet) return "";
        return `${sheetAddr(sheet, rangeBounds.r1, rangeBounds.c1)}:${sheetAddr(
          sheet,
          rangeBounds.r2,
          rangeBounds.c2,
        )}`;
      })();
      /** 把选区按 TSV 复制到剪贴板，可直接粘回 Excel */
      const copyXlsxSelection = () => {
        if (!rangeBounds || xlsxSel?.sheet !== sheetIndex) return;
        const sheet = sheets[sheetIndex];
        if (!sheet) return;
        const all: string[][] = [sheet.headers, ...sheet.rows];
        const lines: string[] = [];
        for (let r = rangeBounds.r1; r <= rangeBounds.r2; r++) {
          const row = all[r] ?? [];
          const cells: string[] = [];
          for (let c = rangeBounds.c1; c <= rangeBounds.c2; c++) {
            cells.push(row[c] ?? "");
          }
          lines.push(cells.join("\t"));
        }
        navigator.clipboard
          .writeText(lines.join("\n"))
          .then(() =>
            message.success(
              `已复制 ${lines.length} 行 × ${rangeBounds.c2 - rangeBounds.c1 + 1} 列`,
            ),
          )
          .catch((e) => message.error(`复制失败：${e}`));
      };
      return (
        <div className="flex min-h-0 flex-1 flex-col px-3 pt-3">
          <div className="mb-3 flex shrink-0 flex-wrap items-center gap-2">
            <Select
              size="small"
              style={{ width: 160 }}
              value={sheets[sheetIndex]?.name}
              onChange={(name) => {
                const index = sheets.findIndex((sheet) => sheet.name === name);
                if (index >= 0) setSheetIndex(index);
              }}
              options={sheets.map((sheet) => ({ value: sheet.name, label: sheet.name }))}
            />
            <Input
              size="small"
              style={{ width: 110 }}
              placeholder="单元格 A1"
              value={xlsxCell}
              disabled={isLockedSession(activeMeta)}
              onChange={(event) => setXlsxCell(event.target.value)}
            />
            <Input
              ref={xlsxValueRef}
              size="small"
              style={{ width: 220 }}
              placeholder="新值"
              value={xlsxValue}
              disabled={isLockedSession(activeMeta)}
              onChange={(event) => setXlsxValue(event.target.value)}
              onPressEnter={() => void handleXlsxCell()}
            />
            <Button
              type="primary"
              size="small"
              loading={xlsxBusy}
              disabled={isLockedSession(activeMeta) || !xlsxCell.trim()}
              onClick={() => void handleXlsxCell()}
            >
              写入单元格
            </Button>
            <Button
              size="small"
              disabled={!rangeBounds}
              onClick={copyXlsxSelection}
            >
              复制选区
            </Button>
            {rangeLabel && (
              <span
                className="text-[11px]"
                style={{ color: token.colorTextSecondary }}
              >
                已选 {rangeLabel}
              </span>
            )}
            <span className="text-[11px]" style={{ color: token.colorTextTertiary }}>
              单击定位 / 拖选区域 / 双击载入值；修改即时写回；预览前 500 行
            </span>
          </div>
          {sheets.length > 0 && (
            <Tabs
              className="office-sheet-tabs"
              activeKey={String(sheetIndex)}
              onChange={(key) => {
                setSheetIndex(Number(key));
                setXlsxSel(null);
              }}
              tabPosition="bottom"
              items={sheets.map((sheet, index) => {
                const grid = buildSheetGrid(sheet);
                const { anchors, covered } = buildMergeLookup(sheet.merges);
                // 真实 Excel 行列号（后端给的是 1-based 起点；0 表示未知，退回 1）
                const startRow = sheet.start_row && sheet.start_row > 0 ? sheet.start_row : 1;
                const startCol = sheet.start_col && sheet.start_col > 0 ? sheet.start_col : 1;
                // 真实 Excel 列/行号（隐藏行列已被后端剔除，用索引数组还原）
                const colAbs = (col: number) => sheet.col_indexes?.[col] ?? startCol + col;
                const rowAbs = (gridRow: number) =>
                  sheet.row_indexes?.[gridRow] ?? startRow + gridRow;
                const cellAddress = (gridRow: number, col: number) =>
                  `${columnLabel(colAbs(col) - 1)}${rowAbs(gridRow)}`;
                /** 点选单元格：单击定位地址，双击把原值载入"新值"输入框 */
                const pickCell = (
                  gridRow: number,
                  col: number,
                  text: string,
                  loadValue: boolean,
                ) => {
                  setXlsxSel({
                    sheet: index,
                    ar: gridRow,
                    ac: col,
                    fr: gridRow,
                    fc: col,
                  });
                  setXlsxCell(cellAddress(gridRow, col));
                  if (loadValue) {
                    setXlsxValue(text);
                    requestAnimationFrame(() => xlsxValueRef.current?.focus());
                  }
                };
                // General 格式下 Excel 会把数字右对齐；没有显式对齐样式时按值类型兜底
                const isNumeric = (s: string) =>
                  /^-?\d+(\.\d+)?%?$/.test(s.trim());

                /** 把后端返回的单元格样式映射成 td 内联样式 */
                // Excel 边框线型 → CSS border 简写
                const cssBorder = (side: {
                  style: string;
                  color?: string;
                }): string => {
                  const s = side.style;
                  const width =
                    s === "thick" || s === "double"
                      ? 3
                      : s.startsWith("medium")
                        ? 2
                        : 1;
                  const kind = s === "double"
                    ? "double"
                    : s.toLowerCase().includes("dash")
                      ? "dashed"
                      : s === "dotted"
                        ? "dotted"
                        : "solid";
                  return `${width}px ${kind} ${side.color ?? token.colorBorderSecondary}`;
                };

                const cellStyleOf = (
                  rowIndex: number,
                  colIndex: number,
                  text: string,
                ): CSSProperties => {
                  const styleIdx = sheet.style_indexes?.[rowIndex]?.[colIndex];
                  const cs =
                    styleIdx != null ? (sheet.styles?.[styleIdx] ?? null) : null;
                  const style: CSSProperties = {};
                  if (cs) {
                    if (cs.bold) style.fontWeight = 600;
                    if (cs.italic) style.fontStyle = "italic";
                    const decorations: string[] = [];
                    if (cs.underline) decorations.push("underline");
                    if (cs.strike) decorations.push("line-through");
                    if (decorations.length) style.textDecoration = decorations.join(" ");
                    if (cs.font_name) style.fontFamily = `"${cs.font_name}"`;
                    // pt → px
                    if (cs.font_size) style.fontSize = cs.font_size * (96 / 72);
                    if (cs.color) style.color = cs.color;
                    if (cs.fill) style.background = cs.fill;
                    if (cs.align) style.textAlign = cs.align;
                    if (cs.valign) style.verticalAlign = cs.valign;
                    // Excel indent 单位 ≈ 一个字符宽，约 9px
                    if (cs.indent) style.paddingLeft = cs.indent * 9;
                    if (cs.rotation === 255) {
                      style.writingMode = "vertical-rl";
                    } else if (cs.rotation && cs.rotation <= 90) {
                      // 1–90：逆时针
                      style.transform = `rotate(-${cs.rotation}deg)`;
                    } else if (cs.rotation && cs.rotation <= 180) {
                      // 91–180：Excel 用 90+角度 表示顺时针旋转
                      style.transform = `rotate(${cs.rotation - 90}deg)`;
                    }
                    if (cs.borders) {
                      if (cs.borders.left) style.borderLeft = cssBorder(cs.borders.left);
                      if (cs.borders.right) style.borderRight = cssBorder(cs.borders.right);
                      if (cs.borders.top) style.borderTop = cssBorder(cs.borders.top);
                      if (cs.borders.bottom) style.borderBottom = cssBorder(cs.borders.bottom);
                    }
                    style.whiteSpace = cs.wrap ? "pre-wrap" : "nowrap";
                  } else {
                    style.whiteSpace = "nowrap";
                  }
                  if (!cs?.align && isNumeric(text)) style.textAlign = "right";
                  style.overflow = "hidden";
                  style.userSelect = "none";
                  if (xlsxSel && xlsxSel.sheet === index) {
                    const r1 = Math.min(xlsxSel.ar, xlsxSel.fr);
                    const r2 = Math.max(xlsxSel.ar, xlsxSel.fr);
                    const c1 = Math.min(xlsxSel.ac, xlsxSel.fc);
                    const c2 = Math.max(xlsxSel.ac, xlsxSel.fc);
                    if (
                      rowIndex >= r1 &&
                      rowIndex <= r2 &&
                      colIndex >= c1 &&
                      colIndex <= c2
                    ) {
                      style.boxShadow = `inset 0 0 0 1px ${token.colorPrimary}`;
                    }
                  }
                  return style;
                };

                return {
                  key: String(index),
                  label: sheet.name,
                  children: (
                    <div className="office-sheet-scroll">
                      <div style={{ zoom: zoom / 100 }}>
                      <Table
                        size="small"
                        bordered
                        className="office-sheet-table"
                        pagination={false}
                        dataSource={grid}
                        onRow={(row) => {
                          const gridIndex = row.header ? 0 : (row.key ?? 0) + 1;
                          const h = sheet.row_heights?.[gridIndex];
                          return h && h > 0 ? { style: { height: h } } : {};
                        }}
                        columns={[
                          {
                            title: "",
                            dataIndex: "key",
                            width: 44,
                            // 显示真实 Excel 行号（表头行 = startRow）
                            render: (_: unknown, row: SheetGridRow) =>
                              rowAbs(row.header ? 0 : (row.key ?? 0) + 1),
                          },
                          ...sheet.headers.map((_header, colIndex) => ({
                            title: columnLabel(colAbs(colIndex) - 1),
                            width: sheet.col_widths?.[colIndex] ?? 110,
                            // 单击定位 / 双击载入当前值（只读会话仍可定位）
                            onCell: (row: SheetGridRow, rowIndex?: number) => {
                              const gridRow = rowIndex ?? 0;
                              return {
                                onMouseDown: (e: ReactMouseEvent) => {
                                  if (e.button !== 0) return;
                                  xlsxSelectingRef.current = true;
                                  pickCell(
                                    gridRow,
                                    colIndex,
                                    row.cells[colIndex] ?? "",
                                    false,
                                  );
                                },
                                onMouseEnter: () => {
                                  if (!xlsxSelectingRef.current) return;
                                  setXlsxSel((prev) =>
                                    prev && prev.sheet === index
                                      ? { ...prev, fr: gridRow, fc: colIndex }
                                      : prev,
                                  );
                                },
                                onClick: () =>
                                  pickCell(
                                    gridRow,
                                    colIndex,
                                    row.cells[colIndex] ?? "",
                                    false,
                                  ),
                                onDoubleClick: () =>
                                  pickCell(
                                    gridRow,
                                    colIndex,
                                    row.cells[colIndex] ?? "",
                                    true,
                                  ),
                              };
                            },
                            // 合并单元格：锚点带 rowSpan/colSpan，被覆盖格子 span 置 0 隐藏。
                            // 单元格样式（粗体/颜色/底色/对齐/字号）来自 xlsx 原始样式。
                            render: (_: unknown, row: SheetGridRow, rowIndex: number) => {
                              const key = `${rowIndex}:${colIndex}`;
                              const text = row.cells[colIndex] ?? "";
                              const style = cellStyleOf(rowIndex, colIndex, text);
                              if (covered.has(key)) {
                                return {
                                  children: null,
                                  props: { colSpan: 0, rowSpan: 0, style: { display: "none" } },
                                };
                              }
                              const span = anchors.get(key);
                              const styleIdx = sheet.style_indexes?.[rowIndex]?.[colIndex];
                              const cs =
                                styleIdx != null
                                  ? (sheet.styles?.[styleIdx] ?? null)
                                  : null;
                              const content = (
                                <span
                                  className={
                                    row.header && !cs?.bold ? "font-medium" : undefined
                                  }
                                >
                                  {text}
                                </span>
                              );
                              const props: {
                                colSpan?: number;
                                rowSpan?: number;
                                style: CSSProperties;
                              } = { style };
                              if (span) {
                                props.colSpan = span.colSpan;
                                props.rowSpan = span.rowSpan;
                              }
                              return { children: content, props };
                            },
                          })),
                        ]}
                      />
                      </div>
                    </div>
                  ),
                };
              })}
            />
          )}
        </div>
      );
    }

    const pages = runtime?.pdf ?? [];
    const total = runtime?.pdfTotal ?? pages.length;
    const allLoaded = pages.length >= total;
    const remaining = Math.max(0, total - pages.length);
    const current = Math.max(0, Math.min(activeSlide, Math.max(0, total - 1)));
    // 像素宽度：>100% 时整页变宽并可横向滚动；百分比宽度在 flex 容器里会被压回 100%
    const pdfPageWidth = Math.max(120, Math.round((pdfBaseWidth * zoom) / 100));
    const maxWidth = zoom > 100 ? undefined : pdfViewMode === "multi" ? 1600 : 1200;
    const activeOccurrence = pdfActiveOccurrence;
    const totalHits = pdfOccurrences.length;
    const pageCard = (page: PdfPageData) => (
      <PdfPageCard
        key={page.page}
        page={page}
        query={pdfQuery}
        activeOrdinal={
          activeOccurrence && activeOccurrence.page === page.page
            ? activeOccurrence.ordinal
            : null
        }
      />
    );

    return (
      <div className="flex min-h-0 flex-1 flex-col bg-gray-100">
        <div
          className="flex shrink-0 flex-wrap items-center gap-2 border-b px-3 py-2"
          style={{ background: token.colorBgContainer, borderColor: token.colorBorderSecondary }}
        >
          <Segmented
            size="small"
            value={pdfViewMode}
            onChange={(value) => setPdfViewMode(value as "single" | "continuous" | "multi")}
            options={[
              { label: "单页", value: "single" },
              { label: "连续", value: "continuous" },
              { label: "多页", value: "multi" },
            ]}
          />
          {pdfViewMode === "single" && (
            <div className="flex items-center gap-1.5">
              <Button
                size="small"
                disabled={current <= 0}
                onClick={() => void goToPdfPage(activeMeta, current - 1)}
              >
                上一页
              </Button>
              <span className="min-w-[72px] text-center text-xs tabular-nums">
                {total > 0 ? `${current + 1} / ${total}` : "0 / 0"}
              </span>
              <Button
                size="small"
                disabled={total === 0 || current >= total - 1}
                onClick={() => void goToPdfPage(activeMeta, current + 1)}
              >
                下一页
              </Button>
            </div>
          )}
          <div className="flex items-center gap-1">
            <Input
              size="small"
              allowClear
              placeholder="搜索 PDF 全文"
              title="在当前 PDF 所有页面中搜索（未加载页会自动加载）"
              value={pdfQuery}
              onChange={(event) => setPdfQuery(event.target.value)}
              onPressEnter={() => {
                if (totalHits > 0) {
                  setPdfHitIndex((index) => (index + 1) % totalHits);
                }
              }}
              style={{ width: 160 }}
            />
            <Button
              size="small"
              disabled={totalHits === 0}
              onClick={() =>
                setPdfHitIndex((index) =>
                  (index - 1 + totalHits) % totalHits,
                )
              }
            >
              上一个
            </Button>
            <span className="min-w-[52px] text-center text-xs tabular-nums">
              {pdfQuery.trim()
                ? pdfSearching
                  ? "搜索中…"
                  : totalHits > 0
                    ? `${pdfHitIndex + 1} / ${totalHits}`
                    : "0 命中"
                : ""}
            </span>
            <Button
              size="small"
              disabled={totalHits === 0}
              onClick={() =>
                setPdfHitIndex((index) => (index + 1) % totalHits)
              }
            >
              下一个
            </Button>
          </div>
          <div className="flex-1" />
          <span className="text-xs" style={{ color: token.colorTextTertiary }}>
            {total === 0
              ? "无页面"
              : allLoaded
                ? `共 ${total} 页（已全部加载）`
                : `已加载 ${pages.length} / ${total} 页`}
          </span>
          {!allLoaded && total > 0 && (
            <>
              <Button
                size="small"
                loading={runtime?.pdfLoadingMore}
                onClick={() => void loadPdfPages(activeMeta, false)}
              >
                加载更多（{Math.min(PDF_PAGE_BATCH, remaining)} 页）
              </Button>
              <Button
                size="small"
                disabled={runtime?.pdfLoadingMore}
                onClick={() => void loadPdfPages(activeMeta, true)}
              >
                加载全部
              </Button>
            </>
          )}
          {total === 0 && (
            <Button size="small" onClick={reopenActivePdf}>
              重新打开 PDF
            </Button>
          )}
        </div>

        <div
          ref={pdfScrollRef}
          onScroll={handlePdfScroll}
          onWheel={handlePdfWheel}
          className="min-h-0 flex-1 overflow-auto p-4"
        >
          {total === 0 ? (
            <div className="flex h-full items-center justify-center text-sm" style={{ color: token.colorTextSecondary }}>
              PDF 无可渲染页面；PDF 只读
            </div>
          ) : pdfViewMode === "single" ? (
            // 不用 flex 居中：flex 项默认 shrink，会把 >100% 的宽度压回容器宽
            <div className="w-full">
              <div
                className="mx-auto"
                style={{ width: pdfPageWidth, maxWidth, flexShrink: 0 }}
              >
                {pages[current] ? (
                  pageCard(pages[current]!)
                ) : (
                  <div className="flex justify-center py-16">
                    <Spin tip="正在加载该页…" />
                  </div>
                )}
              </div>
            </div>
          ) : pdfViewMode === "continuous" ? (
            // 连续阅读：页与页只留很窄的间距，滚到底部自动追加下一页
            <div
              className="mx-auto flex flex-col gap-2"
              style={{ width: pdfPageWidth, maxWidth, flexShrink: 0 }}
            >
              {pages.map(pageCard)}
            </div>
          ) : (
            <div
              className="grid grid-cols-1 gap-4 md:grid-cols-2"
              style={{ width: pdfPageWidth, maxWidth, flexShrink: 0 }}
            >
              {pages.map(pageCard)}
            </div>
          )}
          {!allLoaded && total > 0 && pdfViewMode !== "single" && (
            <div
              className="py-4 text-center text-xs"
              style={{ color: token.colorTextTertiary }}
            >
              {runtime?.pdfLoadingMore
                ? "正在加载更多页面…"
                : "继续向下滚动自动加载下一页…"}
            </div>
          )}
        </div>
      </div>
    );
  }

  // 关闭最后一个会话、等待 navigate 提交期间不渲染空工作台（见 closeSession）
  if (leaving && !activeMeta) return null;

  const openPathParam = searchParams.get("path") ?? "";
  const openingFromUrl = !activeMeta && !!formatOf(openPathParam);

  return (
    <div className="flex h-full min-h-0 flex-col" style={{ background: token.colorBgLayout }}>
      <OfficeTopBar
        session={activeMeta}
        canUndo={
          activeMeta?.format === "docx"
            ? !!runtime?.docxCanUndo
            : activeMeta?.format === "xlsx"
              ? !!runtime?.xlsxUndo.length
              : editor.canUndo
        }
        canRedo={
          activeMeta?.format === "docx"
            ? !!runtime?.docxCanRedo
            : activeMeta?.format === "xlsx"
              ? !!runtime?.xlsxRedo.length
              : editor.canRedo
        }
        busy={editor.busy || docxBusy || xlsxBusy}
        onBack={() => {
          // 与文档编辑器一致：有历史栈就回退，否则回文档列表
          if (window.history.length > 1) navigate(-1);
          else navigate("/notes");
        }}
        onSave={() => activeMeta && void saveSession(activeMeta.id)}
        onSaveAs={() => activeMeta && void saveSession(activeMeta.id, true)}
        onUndo={() => {
          if (activeMeta?.format === "docx") void docxHistory("undo");
          else if (activeMeta?.format === "xlsx") void xlsxHistory("undo");
          else void editor.undo();
        }}
        onRedo={() => {
          if (activeMeta?.format === "docx") void docxHistory("redo");
          else if (activeMeta?.format === "xlsx") void xlsxHistory("redo");
          else void editor.redo();
        }}
        onExternal={() => activeMeta && externalOpen(activeMeta)}
        locked={isLockedSession(activeMeta)}
        onStartEdit={() => activeMeta && requestEditMode(activeMeta)}
        onShowBackups={() => activeMeta && void openBackupHistory(activeMeta)}
        noteId={activeMeta?.noteId}
        onOpenMindMap={() => {
          if (activeMeta?.noteId != null) {
            navigate(`/mindmap?note=${activeMeta.noteId}`);
          }
        }}
        onOpenGraph={() => {
          if (activeMeta?.noteId != null) {
            navigate(`/graph?note=${activeMeta.noteId}`);
          }
        }}
        onOpenArchify={() => {
          if (activeMeta?.noteId != null) {
            navigate(`/archify?note=${activeMeta.noteId}`);
          }
        }}
      />

      {activeMeta?.format === "pptx" && activeMeta.status === "ready" && (
        <OfficePptxCommandBar
          pageCount={activeMeta.pageCount ?? runtime?.slides.length ?? 1}
          activeSlide={activeSlide}
          busy={editor.busy}
          locked={isLockedSession(activeMeta)}
          onInsert={() => {
            if (!isLockedSession(activeMeta)) void editor.insertSlide();
          }}
          onDuplicate={() => {
            if (!isLockedSession(activeMeta)) void editor.duplicateSlide();
          }}
          onDelete={() => {
            if (!isLockedSession(activeMeta)) void editor.deleteSlide();
          }}
          onMove={(to) => {
            if (!isLockedSession(activeMeta)) void editor.moveSlide(to);
          }}
          onExportPng={() => void exportSlide("png")}
          onExportSvg={() => void exportSlide("svg")}
        />
      )}

      {!activeMeta ? (
        openingFromUrl ? (
          // 带 path 进入的首帧：会话尚未创建，显示加载态而不是空工作台
          <div className="flex min-h-0 flex-1 items-center justify-center">
            <Spin tip="正在打开文档…" />
          </div>
        ) : (
          <div className="min-h-0 flex-1">
            <OfficeEmptyState
              recent={recent}
              busy={opening}
              onOpen={() => void openDocument()}
              onOpenRecent={(path) => void openDocument(path)}
              onRemoveRecent={removeRecent}
              onClearRecent={clearRecent}
              restorable={
                restorable
                  ? {
                      count: restorable.paths.length,
                      onRestore: () => void restoreLastSession(),
                      onDismiss: () => setRestorable(null),
                    }
                  : null
              }
            />
          </div>
        )
      ) : (
        <>
          <div className="flex min-h-0 flex-1 flex-col">{renderContent()}</div>
          <OfficeStatusBar
            session={activeMeta}
            activeSlide={activeSlide}
            zoom={zoom}
            busy={editor.busy || docxBusy || xlsxBusy}
            onZoom={setZoom}
          />
        </>
      )}

      {/* 加密 PDF 口令输入 */}
      <Modal
        open={!!pdfPasswordPrompt}
        title="PDF 需要密码"
        okText="解锁"
        cancelText="取消"
        onOk={() => closePdfPrompt(pdfPasswordValue)}
        onCancel={() => closePdfPrompt(null)}
        destroyOnHidden
      >
        <div className="space-y-2">
          <div className="text-xs" style={{ color: token.colorTextSecondary }}>
            {pdfPasswordPrompt?.message}
          </div>
          <Input.Password
            autoFocus
            value={pdfPasswordValue}
            placeholder="请输入 PDF 打开密码"
            onChange={(event) => setPdfPasswordValue(event.target.value)}
            onPressEnter={() => closePdfPrompt(pdfPasswordValue)}
          />
        </div>
      </Modal>

      {/* 备份历史 */}
      <Modal
        open={!!backupModal}
        title={`备份历史${backupModal ? ` - ${backupModal.name}` : ""}`}
        footer={null}
        onCancel={() => setBackupModal(null)}
        destroyOnHidden
        width={520}
      >
        {backupLoading ? (
          <div className="flex justify-center py-8">
            <Spin tip="正在读取备份…" />
          </div>
        ) : backupList.length === 0 ? (
          <Alert
            type="info"
            showIcon
            message="暂无备份"
            description="首次保存修改前会自动保留一份原文件备份。"
          />
        ) : (
          <List
            size="small"
            dataSource={backupList}
            renderItem={(item) => (
              <List.Item
                actions={[
                  <Button
                    key="restore"
                    size="small"
                    danger
                    onClick={() => void restoreBackupEntry(item)}
                  >
                    恢复
                  </Button>,
                ]}
              >
                <List.Item.Meta
                  title={new Date(item.timestampMs).toLocaleString()}
                  description={`${(item.size / 1024).toFixed(1)} KB`}
                />
              </List.Item>
            )}
          />
        )}
      </Modal>

      {/* 开始编辑：直接编辑原文件 / 另存副本并编辑 */}
      <Modal
        open={!!editChoice}
        title="进入编辑模式"
        onCancel={() => setEditChoice(null)}
        destroyOnHidden
        footer={
          <Space>
            <Button onClick={() => setEditChoice(null)}>取消</Button>
            <Button onClick={() => void startEditAsCopy()}>
              另存为副本并编辑
            </Button>
            <Button type="primary" onClick={startEditDirect}>
              直接编辑原文件
            </Button>
          </Space>
        }
      >
        <div className="space-y-2 text-sm">
          <div>
            「{editChoice?.name}」当前为只读预览。选择进入编辑模式的方式：
          </div>
          <div className="text-xs" style={{ color: token.colorTextSecondary }}>
            直接编辑原文件会在写回前自动备份当前版本；另存为副本不会改动原文件。
          </div>
        </div>
      </Modal>

      <SaveGuardDialog
        open={!!closing}
        fileName={closing?.name ?? ""}
        saving={!!closing && !!sessions.find((item) => item.id === closing.id)?.saving}
        onCancel={() => setClosing(null)}
        onDiscard={() => {
          if (closing) closeSession(closing.id);
          setClosing(null);
        }}
        onSave={() => {
          if (!closing) return;
          void saveSession(closing.id).then((ok) => {
            if (ok) closeSession(closing.id);
            setClosing(null);
          });
        }}
      />
    </div>
  );
}
