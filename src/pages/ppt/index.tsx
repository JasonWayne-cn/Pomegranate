import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { useNavigate } from "react-router-dom";
import {
  Alert,
  Button,
  Card,
  Checkbox,
  Drawer,
  Dropdown,
  Empty,
  Input,
  InputNumber,
  List,
  Modal,
  Pagination,
  Popconfirm,
  Progress,
  Segmented,
  Select,
  Skeleton,
  Space,
  Switch,
  Table,
  Tag,
  Tooltip,
  Typography,
  message,
} from "antd";
import { isTauri } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { openPath, revealItemInDir } from "@tauri-apps/plugin-opener";
import {
  ArrowDown,
  ArrowUp,
  CheckCircle2,
  ChevronRight,
  Circle,
  CircleHelp,
  Download,
  Eye,
  FilePlus2,
  FileText,
  FolderOpen,
  History,
  Image as ImageIcon,
  Info,
  Loader2,
  Minus,
  Pause,
  Play,
  Plus,
  RotateCcw,
  Search,
  Square,
  Sparkles,
  Trash2,
  Video,
  Wand2,
} from "lucide-react";
import { aiModelApi, folderApi, noteApi } from "@/lib/api";
import { extensionApi, pptExtensionApi } from "@/lib/api/extension";
import { pptTemplateApi } from "@/lib/api/pptTemplate";
import {
  addPlanSlide,
  movePlanSlide,
  removePlanSlide,
  updatePlanSlide,
} from "@/lib/pptPlan";
import { layoutDescription, layoutDisplayName } from "@/lib/pptLayouts";
import { chartDescription, chartDisplayName } from "@/lib/pptCharts";
import { loadLastExportDir, saveLastExportDir } from "@/lib/pptPrefs";
import type { Folder, Note } from "@/types";
import type {
  PptChartMeta,
  PptDraftPage,
  PptImageAsset,
  PptExtensionStatus,
  PptJob,
  PptJobEvent,
  PptLocalFileSource,
  PptLogEvent,
  PptDraftGenerationMode,
  PptDraftKind,
  PptDraftPageEvent,
  PptDraftStatus,
  PptMetaSource,
  PptPageCandidatesResponse,
  PptPageRegenEvent,
  PptPageSelection,
  PptPlan,
  PptSearchResponse,
  PptPlanProgressEvent,
  PptPlanSnapshotEvent,
  PptSlide,
  PptSourceMeta,
  WebAudioProgress,
  WebAudioResult,
  WebDeckMeta,
  WebTtsVoice,
  WebVideoProgress,
  WebVideoResult,
} from "@/types/extension";
import type { PptTemplateCatalog } from "@/types/pptTemplate";
import { pptWebApi } from "@/lib/api/pptWeb";

const { Text, Paragraph } = Typography;
const PAGE_SIZE = 5;

function formatClock(seconds: number): string {
  const minutes = Math.floor(seconds / 60);
  const rest = seconds % 60;
  return minutes > 0 ? `${minutes} 分 ${rest} 秒` : `${rest} 秒`;
}

/** 按中文/英文句末标点拆分口播节拍（每行/每句一步）。 */
function splitNarrationSentences(text: string): string[] {
  const parts = text
    .split(/(?<=[。！？；!?;])|\n+/)
    .map((part) => part.trim())
    .filter(Boolean);
  return parts.length > 0 ? parts : [text.trim()].filter(Boolean);
}

/** 中文口播估算秒数（约 4 字/秒）。 */
function estimateSpeechSeconds(text: string): number {
  const chars = Array.from(text).filter((ch) => !/\s/.test(ch)).length;
  return Math.max(2, Math.ceil(chars / 4));
}

/** 该页实际生效的口播节拍：优先显式 narrations，缺失时按演讲备注拆分。 */
function effectiveNarrationText(slide: PptSlide): string[] {
  const explicit = (slide.narrations ?? [])
    .map((text) => text.trim())
    .filter(Boolean);
  return explicit.length > 0
    ? explicit
    : splitNarrationSentences(slide.speakerNote ?? "");
}

function baseName(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

function localFileSource(path: string): PptLocalFileSource {
  const name = baseName(path);
  const dot = name.lastIndexOf(".");
  const title = dot > 0 ? name.slice(0, dot) : name;
  const sourceType = dot > 0 ? name.slice(dot + 1).toLowerCase() : "file";
  return {
    path,
    title: title || name || "本地文件",
    sourceType,
    text: "",
    wordCount: 0,
  };
}

function sourceTypeLabel(value: string): string {
  const lower = value.toLowerCase();
  if (lower === "pdf") return "PDF";
  if (lower === "doc" || lower === "docx") return "Word";
  if (lower === "md" || lower === "markdown") return "Markdown";
  if (lower === "txt" || lower === "text") return "TXT";
  return value.toUpperCase() || "文件";
}

const JOB_STATUS_META: Record<string, { color: string; label: string }> = {
  ready: { color: "blue", label: "待渲染" },
  running: { color: "processing", label: "生成中" },
  succeeded: { color: "green", label: "已完成" },
  failed: { color: "red", label: "失败" },
  cancelled: { color: "default", label: "已取消" },
};

function jobStatusTag(status: string, stage?: string) {
  if (status === "succeeded" && stage && stage !== "done") {
    return <Tag color="cyan">草稿已生成</Tag>;
  }
  const meta = JOB_STATUS_META[status] ?? { color: "default", label: status };
  return <Tag color={meta.color}>{meta.label}</Tag>;
}

const PPT_STEP_TITLES = [
  "设置与素材",
  "制定大纲",
  "模板预览",
  "AI渲染增强",
  "导出",
] as const;

/** 每个步骤的静态说明。短句常显，长说明进标题旁的 ⓘ 悬停提示。 */
const PPT_STEP_META = [
  {
    short: "选择文档并填写生成要求",
    tip: "选择文档或添加本地文件作为素材，可补充正文素材与生成要求。确认后进入下一步生成大纲。",
  },
  {
    short: "编辑标题、要点与页序",
    tip: "AI 逐页扩展出大纲；左侧选择页面，右侧编辑标题、核心信息与要点。此步不渲染页面，模板与效果在下一步查看。",
  },
  {
    short: "选模板、应用并预览",
    tip: "左侧点选版式模板后不会立即生效：点「应用此模板」或直接点「模板生成预览」才会应用。预览只写入 svg_preview，不会覆盖正式草稿。",
  },
  {
    short: "AI 生成并确认正式草稿",
    tip: "进入本步骤不会自动生成。选择单候选或三候选后点击「开始生成」，按所选模板与效果逐页渲染；中断后可「继续生成」，全部完成后可「清除草稿」重做。",
  },
  {
    short: "导出可编辑 PPTX",
    tip: "确认正式草稿后选择导出目录并导出 PPTX；导出只读取正式草稿，不含模板预览页。",
  },
] as const;

/** 单页大纲签名：只比较影响预览的内容。 */
function slideSignature(slide: PptSlide): string {
  return JSON.stringify({
    page: slide.page,
    title: slide.title,
    coreMessage: slide.coreMessage,
    bullets: slide.bullets,
    chart: slide.chart ?? null,
    images: slide.images ?? [],
  });
}

/** 保存/载入时的每页签名基线。 */
function planBaselineOf(plan: PptPlan | null): Map<number, string> | null {
  if (!plan) return null;
  return new Map(plan.slides.map((slide) => [slide.page, slideSignature(slide)]));
}

/** 未创建作业前的本地配图。 */
interface PendingPptImage {
  path: string;
  filename: string;
  width: number;
  height: number;
  bytes: number;
  dataUrl: string;
  page?: number | null;
  caption?: string;
}

/** 配图展示条目：本地待导入与作业清单共用。 */
interface PptImageCardItem {
  id: string;
  filename: string;
  originalName?: string;
  width: number;
  height: number;
  bytes: number;
  caption: string;
  source?: string;
  tags?: string[];
  page?: number | null;
  previewDataUrl?: string | null;
}

function imageSourceLabel(source?: string): string | null {
  switch (source) {
    case "docx":
      return "文档";
    case "ai":
      return "AI";
    case "web":
      return "网络";
    default:
      return null;
  }
}

function formatFileSize(bytes: number): string {
  if (bytes >= 1024 * 1024) return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
  if (bytes >= 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${bytes} B`;
}

/** 把评分扣分项翻译成可执行的修改建议。 */
function scoreSuggestion(issue: string): string {
  if (issue.startsWith("未覆盖 evidence")) {
    return "在页面文字中加入大纲 evidence 的关键短句或数字。";
  }
  if (issue.startsWith("evidence 覆盖不足")) {
    return "补充更多 evidence 中的关键事实/数据，建议至少覆盖一半。";
  }
  if (issue.includes("结构过于相似")) {
    return "更换版式结构（时间轴/左右对比/卡片等）或调整视觉重心。";
  }
  if (issue.startsWith("文本泄漏")) {
    return "删除页面中不应出现的内部术语或占位文本。";
  }
  if (issue.includes("过于简单")) {
    return "增加内容层级、要点或图形元素，避免页面过空。";
  }
  if (issue.includes("颜色不在 spec_lock")) {
    return "改用模板规范色板，减少自定义颜色。";
  }
  if (issue.includes("字号越界")) {
    return "将字号调整到 10–72 范围，保持层级清晰。";
  }
  return "按提示调整内容或结构后点击「重新生成此页」。";
}

function StepTitle({
  title,
  short,
  tip,
}: {
  title: string;
  short?: string;
  tip?: string;
}) {
  return (
    <div className="min-w-0">
      <div className="flex items-center gap-1.5">
        <span className="truncate">{title}</span>
        {tip && (
          <Tooltip title={tip} placement="bottomLeft" mouseEnterDelay={0.15}>
            <Info
              size={14}
              tabIndex={0}
              aria-label="步骤说明"
              className="shrink-0 cursor-help text-slate-400 outline-none"
            />
          </Tooltip>
        )}
      </div>
      {short && (
        <div className="mt-0.5 text-xs font-normal text-slate-500">{short}</div>
      )}
    </div>
  );
}

/** 当前作业持久化键：离开页面后重新进入可继续上次流程 */
const PPT_ACTIVE_JOB_KEY = "ppt.activeJobId";

/** 模板页型 → 展示名（预览候选卡片用） */
const PPT_PAGE_TYPE_LABELS: Record<string, string> = {
  cover: "封面",
  toc: "目录",
  chapter: "章节",
  content: "正文",
  content_cards: "卡片",
  content_table: "表格",
  content_text_image: "图文",
  core_insight: "核心观点",
  key_findings: "关键发现",
  process_steps: "流程步骤",
  comparison: "对比",
  safety_notice: "安全提示",
  ending: "结束页",
};

function pageTypeLabel(raw: string | null | undefined): string {
  if (!raw) return "版式";
  return PPT_PAGE_TYPE_LABELS[raw] ?? raw;
}

/** 从草稿文件名解析页码，草稿未生成时也能定位对应文案页。 */
function pageFromDraftFile(file: string | null): number | null {
  if (!file) return null;
  const match = /P(\d+)\.svg$/i.exec(file);
  return match ? Number(match[1]) : null;
}

interface StepRailItem {
  title: string;
  description: string;
  tip?: string;
  disabled?: boolean;
}

/** 右侧竖向步骤导航：状态、摘要与直接跳转都在这里。 */
/** 每页标题行右侧的 AI 模型选择。 */
function ModelPicker({
  models,
  value,
  onChange,
  disabled,
}: {
  models: { id: number; name: string }[];
  value: number | undefined;
  onChange: (value: number | undefined) => void;
  disabled?: boolean;
}) {
  return (
    <span className="flex items-center gap-1 text-xs text-slate-500">
      AI 模型
      <Select
        size="small"
        allowClear
        placeholder="默认"
        value={value}
        onChange={onChange}
        disabled={disabled}
        options={models.map((model) => ({
          value: model.id,
          label: model.name,
        }))}
        className="w-40"
      />
    </span>
  );
}

/** 表单字段标签 + 悬停说明。 */
function FieldLabel({ label, tip }: { label: string; tip?: string }) {
  return (
    <span className="mb-1 flex items-center gap-1 text-sm">
      {label}
      {tip && (
        <Tooltip title={tip} placement="topLeft" mouseEnterDelay={0.15}>
          <Info
            size={13}
            tabIndex={0}
            aria-label={`${label}说明`}
            className="cursor-help text-slate-400 outline-none"
          />
        </Tooltip>
      )}
    </span>
  );
}

const RAIL_WIDTH_KEY = "ppt-rail-width";
const RAIL_MIN = 56;
const RAIL_MAX = 360;

function StepRail({
  items,
  current,
  viewStep,
  onSelect,
  onNewJob,
  onOpenHistory,
  recentJobs,
  currentJobId,
  onOpenJob,
}: {
  items: StepRailItem[];
  current: number;
  viewStep: number;
  onSelect: (index: number) => void;
  onNewJob: () => void;
  onOpenHistory: () => void;
  recentJobs: PptJob[];
  currentJobId?: string;
  onOpenJob: (job: PptJob) => void;
}) {
  // 可左右拖拽调整宽度；宽度持久化到 localStorage。
  const [width, setWidth] = useState<number>(() => {
    const saved = Number(localStorage.getItem(RAIL_WIDTH_KEY));
    return Number.isFinite(saved) && saved >= RAIL_MIN && saved <= RAIL_MAX
      ? saved
      : 176;
  });
  const [dragging, setDragging] = useState(false);
  const showLabels = width >= 140;

  function startDrag(event: { clientX: number; preventDefault: () => void }) {
    event.preventDefault();
    const startX = event.clientX;
    const startW = width;
    setDragging(true);
    const onMove = (ev: PointerEvent) => {
      const next = Math.min(
        RAIL_MAX,
        Math.max(RAIL_MIN, startW + (startX - ev.clientX)),
      );
      setWidth(next);
      try {
        localStorage.setItem(RAIL_WIDTH_KEY, String(Math.round(next)));
      } catch {
        // 存储不可用不影响拖拽
      }
    };
    const onUp = () => {
      setDragging(false);
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  }

  return (
    <aside
      style={{ width }}
      className={`relative flex h-full shrink-0 flex-col gap-1.5 overflow-y-auto border-l border-slate-200 bg-white/70 px-2 py-3 ${
        dragging ? "select-none" : ""
      }`}
    >
      {/* 左缘拖拽手柄：左右拖动调整面板宽度 */}
      <div
        role="separator"
        aria-orientation="vertical"
        title="拖动调整流程面板宽度"
        onPointerDown={startDrag}
        className={`absolute left-0 top-0 z-10 h-full w-1.5 cursor-col-resize transition-colors ${
          dragging ? "bg-blue-400/60" : "hover:bg-blue-400/40"
        }`}
      />
      <button
        type="button"
        title="新建PPT作业"
        onClick={onNewJob}
        className="flex items-center gap-2 rounded-lg border border-blue-200 bg-blue-50 px-2 py-2 text-left text-sm text-blue-600 transition hover:border-blue-300"
      >
        <Plus size={16} className="shrink-0" />
        <span className={`truncate ${showLabels ? "" : "hidden"}`}>
          新建PPT作业
        </span>
      </button>
      <button
        type="button"
        title="历史PPT作业"
        onClick={onOpenHistory}
        className="flex items-center gap-2 rounded-lg border border-slate-200 px-2 py-2 text-left text-sm text-slate-600 transition hover:border-blue-300 hover:text-blue-600"
      >
        <History size={16} className="shrink-0" />
        <span className={`truncate ${showLabels ? "" : "hidden"}`}>
          历史PPT作业
        </span>
      </button>
      {recentJobs.length > 0 && (
        <div
          className={`mb-1 flex-col gap-0.5 ${showLabels ? "flex" : "hidden"}`}
        >
          {recentJobs.map((record) => (
            <button
              key={record.id}
              type="button"
              title={record.title}
              onClick={() => onOpenJob(record)}
              className={`flex items-center gap-1.5 rounded-md px-2 py-1 text-left text-xs transition hover:bg-slate-50 ${
                record.id === currentJobId ? "bg-blue-50 text-blue-600" : ""
              }`}
            >
              <FileText size={12} className="shrink-0 text-slate-400" />
              <span className="truncate text-slate-600">{record.title}</span>
            </button>
          ))}
        </div>
      )}
      <div
        className={`mb-0.5 mt-3 border-t border-slate-200 px-2 pt-2 text-xs font-medium text-slate-400 ${
          showLabels ? "block" : "hidden"
        }`}
      >
        PPT制作流程
      </div>
      <div
        className={`mx-1 my-1 border-t border-slate-200 ${
          showLabels ? "hidden" : ""
        }`}
      />
      {items.map((item, index) => {
        const done = index < current;
        const isCurrent = index === current;
        const viewing = index === viewStep;
        return (
          <button
            key={item.title}
            type="button"
            title={item.title}
            aria-current={isCurrent ? "step" : undefined}
            onClick={() => onSelect(index)}
            className={`flex items-center gap-2 rounded-lg px-2 py-2 text-left transition ${
              viewing
                ? "bg-blue-50 ring-1 ring-blue-200"
                : "hover:bg-slate-50"
            }`}
          >
            <span
              className={`flex h-6 w-6 shrink-0 items-center justify-center rounded-full border text-xs font-medium ${
                done
                  ? "border-emerald-200 bg-emerald-50 text-emerald-600"
                  : isCurrent
                    ? "border-blue-500 bg-blue-500 text-white"
                    : "border-slate-200 bg-white text-slate-400"
              }`}
            >
              {done ? <CheckCircle2 size={14} /> : index + 1}
            </span>
            <span
              className={`min-w-0 flex-1 ${showLabels ? "block" : "hidden"}`}
            >
              <span className="flex items-center gap-1 text-sm font-medium text-slate-700">
                <span className="truncate">{item.title}</span>
                {viewing && !isCurrent && (
                  <Eye size={12} className="shrink-0 text-blue-500" />
                )}
              </span>
              <span className="line-clamp-2 text-xs leading-4 text-slate-500">
                {item.description}
              </span>
            </span>
          </button>
        );
      })}
    </aside>
  );
}

function StepPreviewPlaceholder({
  step,
  description,
  hints,
}: {
  step: number;
  description: string;
  hints: string[];
}) {
  return (
    <Card
      className="mt-4"
      title={<StepTitle title={`${PPT_STEP_TITLES[step]} · 预览`} short={description} />}
      extra={<Tag color="blue">尚未开始</Tag>}
    >
      <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
        {hints.map((hint) => (
          <div
            key={hint}
            className="rounded-lg border border-dashed border-slate-300 bg-slate-50 p-3 text-sm text-slate-600"
          >
            {hint}
          </div>
        ))}
      </div>
      <Skeleton active title={false} paragraph={{ rows: 4 }} />
    </Card>
  );
}

function svgDataUrl(svg: string): string {
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
}

/** 步骤页底部的日志框：默认隐藏，可手动显示/隐藏，只展示本步骤日志。 */
function StepLogPanel({
  title,
  lines,
  active,
  emptyHint = "暂无日志",
  progress,
  maxHeight = 200,
}: {
  title: string;
  lines: string[];
  active?: boolean;
  emptyHint?: string;
  progress?: { percent: number; message: string } | null;
  maxHeight?: number;
}) {
  const [visible, setVisible] = useState(false);
  return (
    <div className="rounded-md border border-slate-200 bg-slate-50 p-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <Space size={6}>
          <Text strong>{title}</Text>
          {active !== undefined && (
            <Tag color={active ? "processing" : "default"}>
              {active ? "进行中" : "已结束"}
            </Tag>
          )}
          <Text type="secondary" className="text-xs">
            {lines.length > 0 ? `${lines.length} 行` : "暂无日志"}
          </Text>
        </Space>
        <Button size="small" onClick={() => setVisible((value) => !value)}>
          {visible ? "隐藏日志" : "显示日志"}
        </Button>
      </div>
      {visible && (
        <>
          {active && progress && (
            <div className="mt-2">
              <Progress size="small" status="active" percent={progress.percent} />
              <Text type="secondary" className="text-xs">
                {progress.message}
              </Text>
            </div>
          )}
          <div
            className="mt-2 overflow-y-auto rounded border border-slate-200 bg-white p-2 font-mono text-xs"
            style={{ maxHeight }}
          >
            {lines.length === 0 ? (
              <Text type="secondary">{emptyHint}</Text>
            ) : (
              lines.map((line, index) => (
                <div
                  key={`${index}-${line.slice(0, 12)}`}
                  className="whitespace-pre-wrap break-all"
                >
                  {line}
                </div>
              ))
            )}
          </div>
        </>
      )}
    </div>
  );
}

/** 历史作业的模板预览缩略图：惰性读取首张 svg_preview，点击直达预览步骤。 */
function HistoryPreviewThumb({
  record,
  onOpen,
}: {
  record: PptJob;
  onOpen: () => void;
}) {
  const [svg, setSvg] = useState<string | null>(null);
  const [count, setCount] = useState(0);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const pages = await pptExtensionApi.listDraftPages(record.id, "preview");
        if (cancelled) return;
        setCount(pages.length);
        if (pages[0]) {
          const text = await pptExtensionApi.readDraftPage(
            record.id,
            pages[0].file,
            "preview",
          );
          if (!cancelled) setSvg(text);
        }
      } catch {
        // 预览可能已被模板变更清空，保持空态即可
      } finally {
        if (!cancelled) setLoading(false);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [record.id]);

  if (loading) {
    return <Text type="secondary" className="text-xs">加载中…</Text>;
  }
  if (!svg) {
    return <Text type="secondary" className="text-xs">无预览</Text>;
  }
  return (
    <button
      type="button"
      onClick={onOpen}
      className="flex items-center gap-2 rounded border border-slate-200 p-1 text-left transition hover:border-blue-300"
      title={`查看 ${count} 页模板预览`}
    >
      <img
        src={svgDataUrl(svg)}
        alt="模板预览"
        className="h-12 w-20 object-contain"
      />
      <span className="text-xs text-slate-500">{count} 页</span>
    </button>
  );
}

function chartMapOf(
  raw: PptTemplateCatalog["charts"] | undefined,
): Record<string, PptChartMeta> {
  if (!raw) return {};
  const nested = (raw as { charts?: Record<string, PptChartMeta> }).charts;
  if (nested && typeof nested === "object") return nested;
  return raw as Record<string, PptChartMeta>;
}

function newPlanningId(): string {
  if (typeof crypto !== "undefined" && "randomUUID" in crypto) {
    return crypto.randomUUID();
  }
  return `plan-${Date.now()}-${Math.random().toString(16).slice(2)}`;
}

export default function PptPage() {
  const navigate = useNavigate();
  const inTauri = isTauri();
  const [status, setStatus] = useState<PptExtensionStatus | null>(null);
  const [catalog, setCatalog] = useState<PptTemplateCatalog | null>(null);
  const [folders, setFolders] = useState<Folder[]>([]);

  // 文档默认分页展示，每页 5 篇；搜索时按关键词过滤
  const [searchKeyword, setSearchKeyword] = useState("");
  const [documents, setDocuments] = useState<Note[]>([]);
  const [docPage, setDocPage] = useState(1);
  const [docTotal, setDocTotal] = useState(0);
  const [searching, setSearching] = useState(false);
  const [selectedNotes, setSelectedNotes] = useState<Note[]>([]);

  // 本地文件素材（只保存路径/标题，正文在创建作业时由后端提取一次）
  const [localSources, setLocalSources] = useState<PptLocalFileSource[]>([]);
  /** 未创建作业前选择的配图（创建时随作业导入）。 */
  const [localImages, setLocalImages] = useState<PendingPptImage[]>([]);
  /** 已创建作业的配图清单。 */
  const [jobImages, setJobImages] = useState<PptImageAsset[]>([]);
  const [imageBusy, setImageBusy] = useState(false);
  const [autoAssigning, setAutoAssigning] = useState(false);
  /** 正在为大纲页选择配图的页号。 */
  const [imagePickerPage, setImagePickerPage] = useState<number | null>(null);
  /** 配图素材使用说明弹窗。 */
  const [imageHelpOpen, setImageHelpOpen] = useState(false);
  /** 视觉读图。 */
  const [analyzeBusy, setAnalyzeBusy] = useState(false);
  /** AI 生图弹窗。 */
  const [genOpen, setGenOpen] = useState(false);
  const [genBusy, setGenBusy] = useState(false);
  const [genPrompt, setGenPrompt] = useState("");
  const [genPage, setGenPage] = useState<number | null>(null);
  const [genBackend, setGenBackend] = useState("openai");
  const [genAspect, setGenAspect] = useState("16:9");
  const [genSize, setGenSize] = useState("1K");
  /** 网络搜图弹窗。 */
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchBusy, setSearchBusy] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [searchOrientation, setSearchOrientation] = useState("landscape");
  const [searchProvider, setSearchProvider] = useState<string | undefined>();
  const [searchResult, setSearchResult] = useState<PptSearchResponse | null>(
    null,
  );
  const [searchPage, setSearchPage] = useState<number | null>(null);
  const [searchImporting, setSearchImporting] = useState<string | null>(null);
  /** 打开历史作业时从 source_manifest.json 恢复的素材（只读展示） */
  const [restoredSources, setRestoredSources] = useState<PptSourceMeta[]>([]);
  /** 素材理解（understanding.md） */
  const [understanding, setUnderstanding] = useState("");
  const [understandingLoading, setUnderstandingLoading] = useState(false);
  /** 素材/理解阶段的截断与降级提示 */
  const [jobWarnings, setJobWarnings] = useState<string[]>([]);
  /** 网页演示脚本（P0） */
  const [webDeck, setWebDeck] = useState<WebDeckMeta | null>(null);
  const [webLoading, setWebLoading] = useState(false);
  const [webAudio, setWebAudio] = useState<WebAudioResult | null>(null);
  const [webAudioLoading, setWebAudioLoading] = useState(false);
  const [audioProgress, setAudioProgress] = useState<WebAudioProgress | null>(
    null,
  );
  const [audioPaused, setAudioPaused] = useState(false);
  const [webVideo, setWebVideo] = useState<WebVideoResult | null>(null);
  const [webVideoLoading, setWebVideoLoading] = useState(false);
  const [videoProgress, setVideoProgress] = useState<WebVideoProgress | null>(null);
  const [ttsVoices, setTtsVoices] = useState<WebTtsVoice[]>([]);
  const [ttsVoice, setTtsVoice] = useState<string | null>(null);
  const [ttsRate, setTtsRate] = useState(0);
  /** 补充素材文件 manual.md 的路径（存在时显示查看链接） */
  const [manualPath, setManualPath] = useState<string | null>(null);

  const [title, setTitle] = useState("");
  const [audience, setAudience] = useState("");
  const [suggestingMeta, setSuggestingMeta] = useState(false);
  const titleTouched = useRef(false);
  const audienceTouched = useRef(false);
  const suggestTimer = useRef<number | null>(null);
  const suggestSeq = useRef(0);
  const selectedNotesRef = useRef<Note[]>([]);
  const localSourcesRef = useRef<PptLocalFileSource[]>([]);
  const [layoutId, setLayoutId] = useState<string | undefined>();
  /** 列表中点选但尚未应用的模板；应用后才会同步到 layoutId。 */
  const [pendingLayoutId, setPendingLayoutId] = useState<string | undefined>();
  const [chartIds, setChartIds] = useState<string[]>([]);
  const [language, setLanguage] = useState("zh-CN");
  const [extraRequirements, setExtraRequirements] = useState("");
  const [manualText, setManualText] = useState("");
  const [exportDir, setExportDir] = useState<string | null>(null);
  const [modelId, setModelId] = useState<number | undefined>();
  const [models, setModels] = useState<Array<{ id: number; name: string }>>([]);

  const [running, setRunning] = useState(false);
  const [creating, setCreating] = useState(false);
  const [regenerating, setRegenerating] = useState(false);
  const [slideCount, setSlideCount] = useState<number | undefined>();
  const [planDirty, setPlanDirty] = useState(false);
  const [styleDirty, setStyleDirty] = useState(false);
  /** 后端按页级指纹判定的草稿状态；用于导出前置校验。 */
  const [draftStatus, setDraftStatus] = useState<PptDraftStatus | null>(null);
  // 引擎日志按运行类别分桶：每步只看自己的日志，避免互相污染。
  const [previewLogs, setPreviewLogs] = useState<string[]>([]);
  const [formalLogs, setFormalLogs] = useState<string[]>([]);
  const [exportLogs, setExportLogs] = useState<string[]>([]);
  /** 单页重生成日志：页号 → 行。 */
  const [pageLogs, setPageLogs] = useState<Record<number, string[]>>({});
  const [job, setJob] = useState<PptJob | null>(null);
  const [engineProgress, setEngineProgress] = useState(0);
  const [step, setStep] = useState(0);
  // 导航条展示的步骤。与真实流程步骤 step 分离：点击导航只切换视图，不推进流程。
  const [viewStep, setViewStep] = useState(0);
  const [plan, setPlan] = useState<PptPlan | null>(null);
  const [planningId, setPlanningId] = useState<string | null>(null);
  const [nativeCharts, setNativeCharts] = useState(false);
  /** 页内动画：auto = 按 SVG 分组自动入场；none = 仅页切换。 */
  const [animationMode, setAnimationMode] = useState<"auto" | "none">("auto");
  const [historyOpen, setHistoryOpen] = useState(false);
  const [history, setHistory] = useState<PptJob[]>([]);
  const [historyLoading, setHistoryLoading] = useState(false);
  const [layoutPreviews, setLayoutPreviews] = useState<Record<string, string>>({});
  const [previewFailed, setPreviewFailed] = useState<Record<string, true>>({});
  const previewLoaded = useRef<Set<string>>(new Set());
  const [draftSvgs, setDraftSvgs] = useState<Record<string, string>>({});
  const [draftLoading, setDraftLoading] = useState(false);
  // 步骤三模板预览（svg_preview），与正式草稿状态分离。
  const [previewPages, setPreviewPages] = useState<PptDraftPage[]>([]);
  const [previewSvgs, setPreviewSvgs] = useState<Record<string, string>>({});
  const [previewLoading, setPreviewLoading] = useState(false);
  const [previewSelectedFile, setPreviewSelectedFile] = useState<string | null>(null);
  const [previewStale, setPreviewStale] = useState(false);
  const [pageSelection, setPageSelection] = useState<PptPageSelection | null>(null);
  /** 模板预览的多版式候选（svg_preview） */
  const [pageCandidates, setPageCandidates] =
    useState<PptPageCandidatesResponse | null>(null);
  const [candidateLoading, setCandidateLoading] = useState(false);
  /** 正式草稿的 AI 多候选（svg_output） */
  const [formalCandidates, setFormalCandidates] =
    useState<PptPageCandidatesResponse | null>(null);
  const [formalCandidateLoading, setFormalCandidateLoading] = useState(false);
  const [regenPage, setRegenPage] = useState<number | null>(null);
  const [regenPromptPage, setRegenPromptPage] = useState<number | null>(null);
  const [regenInstruction, setRegenInstruction] = useState("");
  /** 草稿预览页内联提示词（按当前选中页） */
  const [inlineRegenText, setInlineRegenText] = useState("");
  const [regenProgress, setRegenProgress] = useState<PptPageRegenEvent | null>(null);
  const [selectedDraftFile, setSelectedDraftFile] = useState<string | null>(null);
  const [planProgress, setPlanProgress] = useState<PptPlanProgressEvent | null>(null);
  /** 大纲生成日志（仅 planning 阶段） */
  const [planLogs, setPlanLogs] = useState<string[]>([]);
  /** 素材处理日志（material / understanding 阶段） */
  const [materialLogs, setMaterialLogs] = useState<string[]>([]);
  /** 规划中的大纲快照：标题清单/逐页扩展，实时喂给左侧列表 */
  const [planningSlides, setPlanningSlides] = useState<PptSlide[]>([]);
  const [planningPaused, setPlanningPaused] = useState(false);
  const [draftProgress, setDraftProgress] = useState<PptDraftPageEvent | null>(null);
  const [draftDoneCount, setDraftDoneCount] = useState(0);
  const [clearingDraft, setClearingDraft] = useState(false);
  /** 清除草稿时是否一并删除导出的 PPT / 网页演示（视频）产物。 */
  const [clearExportedPpt, setClearExportedPpt] = useState(true);
  const [clearWebOutput, setClearWebOutput] = useState(true);
  /** 画面来源（网页工程 / 视频 / PPTX 导出共用）：formal / preview。 */
  const [videoSource, setVideoSource] = useState<"formal" | "preview">(
    "formal",
  );
  // 正式生成方式（正式草稿预览步骤）：快速预览固定使用程序化排版
  const [formalMode, setFormalMode] =
    useState<PptDraftGenerationMode>("oneShot");
  // 当前草稿是否已按模板/正式效果渲染，用于区分「快速预览草稿」与「正式草稿」
  const [formalized, setFormalized] = useState(false);
  // 用户是否暂停了本轮 AI 草稿生成（后端在页块边界生效）
  const [paused, setPaused] = useState(false);
  const renderPurposeRef = useRef<"preview" | "formal" | null>(null);
  /** 正在进行中的渲染产物类别，用于 done 事件分流。 */
  const renderKindRef = useRef<PptDraftKind>("formal");
  /** 已自动加载过模板预览的作业 id，避免 effect 循环触发。 */
  const previewAutoLoadedJob = useRef<string | null>(null);
  /** 最近一次保存/加载的每页大纲签名，用于内容级脏检测。 */
  const planBaselineRef = useRef<Map<number, string> | null>(null);
  const draftDonePages = useRef<Set<number>>(new Set());
  /** 用户是否手动点选过页面；未手动点选时，逐页生成会自动跟随最新完成页。 */
  const manualDraftPickRef = useRef(false);
  /** 只在首次挂载时恢复上次作业，避免重复触发 */
  const restoredActiveJob = useRef(false);
  /** 当前作业 id（事件监听闭包用 ref，避免滞后）。 */
  const currentJobIdRef = useRef<string | null>(null);
  /** 正在进行中的运行类别，用于给无 runKind 的系统日志归位。 */
  const activeRunKindRef = useRef<string | null>(null);
  /** 正在重新生成的页号，用于把单页日志归到对应页。 */
  const activePageRef = useRef<number | null>(null);

  /** 追加一行日志到指定通道（单通道最多保留 300 行）。 */
  const appendLogLine = useCallback(
    (kind: string | undefined, line: string, page?: number | null) => {
      const capped = (prev: string[]) =>
        prev.length >= 300
          ? [...prev.slice(prev.length - 299), line]
          : [...prev, line];
      const target = kind || activeRunKindRef.current || "formal";
      if (target === "preview") {
        setPreviewLogs(capped);
        return;
      }
      if (target === "export") {
        setExportLogs(capped);
        return;
      }
      if (target === "page-regen") {
        const pageNo = page ?? activePageRef.current;
        if (pageNo) {
          setPageLogs((prev) => ({ ...prev, [pageNo]: capped(prev[pageNo] ?? []) }));
          return;
        }
      }
      setFormalLogs(capped);
    },
    [],
  );

  useEffect(() => {
    currentJobIdRef.current = job?.id ?? null;
  }, [job?.id]);

  // 已应用的模板变化时（切作业/应用模板），点选状态跟随复位。
  useEffect(() => {
    setPendingLayoutId(layoutId);
  }, [layoutId]);

  const folderName = useMemo(() => {
    const map = new Map<number, string>();
    for (const folder of folders) map.set(folder.id, folder.name);
    return map;
  }, [folders]);

  const loadStatus = useCallback(async () => {
    // 浏览器里没有 Tauri IPC，直接跳过，避免弹出 "window.__TAURI_INTERNALS__ is undefined"
    if (!isTauri()) return;
    try {
      const next = await pptExtensionApi.status();
      setStatus(next);
      if (next.installed && next.enabled && next.supportsPpt) {
        setCatalog(await pptTemplateApi.catalog());
      }
    } catch (e) {
      message.error(`读取扩展状态失败：${String(e)}`);
    }
  }, []);

  useEffect(() => {
    void loadStatus();
    folderApi.list().then(setFolders).catch(() => undefined);
    aiModelApi
      .list()
      .then((list) => {
        setModels(list.map((m) => ({ id: m.id, name: m.name })));
        if (list.length > 0) setModelId((current) => current ?? list[0].id);
      })
      .catch(() => undefined);
  }, [loadStatus]);

  // 记住当前作业：离开页面后重新进入可以恢复上次流程
  useEffect(() => {
    if (!job?.id) return;
    try {
      localStorage.setItem(PPT_ACTIVE_JOB_KEY, job.id);
    } catch {
      // localStorage 不可用时忽略
    }
  }, [job?.id]);

  // 重新进入页面：恢复上次作业；若任务仍在后台运行或已暂停，界面直接接上
  useEffect(() => {
    if (restoredActiveJob.current) return;
    restoredActiveJob.current = true;
    let activeId: string | null = null;
    try {
      activeId = localStorage.getItem(PPT_ACTIVE_JOB_KEY);
    } catch {
      activeId = null;
    }
    if (!activeId) return;
    void (async () => {
      try {
        // listJobs 会顺手回收超时无进展的 running 作业；
        // recoverJob 再判断当前进程是否真的还有生成循环，没有就标记中断失败
        const jobs = await pptExtensionApi
          .listJobs(30)
          .catch(() => [] as PptJob[]);
        const recovered = await pptExtensionApi
          .recoverJob(activeId)
          .catch(() => null);
        const record =
          recovered ??
          jobs.find((item) => item.id === activeId) ??
          (await pptExtensionApi.getJob(activeId));
        if (!record) {
          try {
            localStorage.removeItem(PPT_ACTIVE_JOB_KEY);
          } catch {
            // ignore
          }
          return;
        }
        await resumeJob(record);
        if (record.status === "running") {
          setRunning(true);
          const isPaused = await pptExtensionApi
            .jobPaused(activeId)
            .catch(() => false);
          setPaused(isPaused);
        }
      } catch {
        // 恢复失败不阻塞新开作业
      }
    })();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // 生成中健康检查：若 Rust 侧生成循环已消失（应用重启/强杀），把界面从
  // 「永远卡在 5% 且没有日志」的假运行状态里拉回来，标记为中断。
  useEffect(() => {
    if (!running || !job?.id) return;
    const timer = setInterval(() => {
      void (async () => {
        try {
          const fresh = await pptExtensionApi.recoverJob(job.id);
          if (
            fresh &&
            fresh.status === "failed" &&
            fresh.errorCode === "interrupted"
          ) {
            setJob(fresh);
            setRunning(false);
            setPaused(false);
            message.error("生成进程已中断（应用可能已重启），请点击重试或重新生成");
          }
        } catch {
          // 查询失败不打断当前界面
        }
      })();
    }, 5000);
    return () => clearInterval(timer);
  }, [running, job?.id, message]);

  useEffect(() => {
    const handler = () => {
      previewLoaded.current.clear();
      setLayoutPreviews({});
      setPreviewFailed({});
      void loadStatus();
    };
    window.addEventListener("app:ppt-templates-changed", handler);
    return () =>
      window.removeEventListener("app:ppt-templates-changed", handler);
  }, [loadStatus]);

  useEffect(() => {
    let disposed = false;
    void loadLastExportDir().then((dir) => {
      if (!disposed && dir) setExportDir(dir);
    });
    return () => {
      disposed = true;
    };
  }, []);

  const layoutKey = useMemo(
    () => Object.keys(catalog?.layouts ?? {}).join("|"),
    [catalog],
  );

  useEffect(() => {
    if (!status?.installed || !status.enabled || !layoutKey) return;
    let disposed = false;
    // 记录本轮已发出但未完成的请求；StrictMode 的首次 effect 会被立即
    // 清理，若不释放标记，第二轮 effect 会跳过请求，封面将一直停在加载态。
    const pending = new Set<string>();
    for (const id of layoutKey.split("|")) {
      if (!id || previewLoaded.current.has(id)) continue;
      previewLoaded.current.add(id);
      pending.add(id);
      const meta = catalog?.layouts[id];
      const request =
        meta?.source === "user"
          ? pptTemplateApi.preview(id)
          : extensionApi.pptLayoutPreview(
              catalog?.extensionId ?? "ppt-master",
              id,
            );
      request
        .then((svg) => {
          pending.delete(id);
          if (!disposed) {
            setLayoutPreviews((prev) => ({ ...prev, [id]: svg }));
          }
        })
        .catch(() => {
          pending.delete(id);
          previewLoaded.current.delete(id);
          if (!disposed) {
            setPreviewFailed((prev) => ({ ...prev, [id]: true }));
          }
        });
    }
    return () => {
      disposed = true;
      for (const id of pending) {
        previewLoaded.current.delete(id);
      }
    };
  }, [catalog, layoutKey, status?.installed, status?.enabled]);

  useEffect(() => {
    pptWebApi
      .ttsVoices()
      .then(setTtsVoices)
      .catch(() => setTtsVoices([]));
  }, []);

  const refreshDraftStatus = useCallback(async (jobId: string) => {
    try {
      setDraftStatus(await pptExtensionApi.draftStatus(jobId));
    } catch {
      setDraftStatus(null);
    }
  }, []);

  const loadDraft = useCallback(async (jobId: string, kind: PptDraftKind = "formal") => {
    setDraftLoading(true);
    try {
      const pages = await pptExtensionApi.listDraftPages(jobId, kind);
      // 重新进入/续跑时：已落盘的页数就是当前完成数
      setDraftDoneCount(pages.length);
      const entries = await Promise.all(
        pages.map(
          async (page) =>
            [page.file, await pptExtensionApi.readDraftPage(jobId, page.file, kind)] as const,
        ),
      );
      const map = Object.fromEntries(entries);
      setDraftSvgs(map);
      if (kind === "formal") {
        try {
          setPageSelection(await pptExtensionApi.getPageSelection(jobId));
        } catch {
          setPageSelection(null);
        }
      }
      setSelectedDraftFile((current) =>
        current && map[current] ? current : pages[0]?.file ?? null,
      );
      if (kind === "formal") {
        void refreshDraftStatus(jobId);
      }
    } catch (e) {
      message.error(`加载草稿失败：${String(e)}`);
    } finally {
      setDraftLoading(false);
    }
  }, [refreshDraftStatus]);

  /** 加载步骤三的模板预览页（svg_preview）。`silent=true` 用于运行中轮询，
   *  不切换预览 loading 状态，避免打断进度条。 */
  const loadPreview = useCallback(async (jobId: string, silent = false) => {
    if (!silent) setPreviewLoading(true);
    try {
      const pages = await pptExtensionApi.listDraftPages(jobId, "preview");
      // 单页读取失败不能拖垮整批：能读到的先展示，坏页保持占位。
      const entries = await Promise.all(
        pages.map(async (page) => {
          try {
            const svg = await pptExtensionApi.readDraftPage(jobId, page.file, "preview");
            return [page.file, svg] as const;
          } catch {
            return [page.file, ""] as const;
          }
        }),
      );
      const map = Object.fromEntries(
        entries.filter(([, svg]) => svg && svg.length > 0),
      );
      setPreviewPages(pages);
      setPreviewSvgs(map);
      setPreviewSelectedFile((current) =>
        current && map[current] ? current : pages[0]?.file ?? null,
      );
      setPreviewStale(false);
    } catch (e) {
      if (!silent) message.error(`加载模板预览失败：${String(e)}`);
    } finally {
      if (!silent) setPreviewLoading(false);
    }
  }, []);

  const loadDocuments = useCallback(async (page: number, keyword: string) => {
    setSearching(true);
    try {
      const result = await noteApi.list({
        page,
        page_size: PAGE_SIZE,
        keyword: keyword.trim() || undefined,
      });
      // 列表接口不再返回正文：文档摘录与字数统计按当前页 id 单独取
      let items = result.items;
      if (items.length > 0) {
        try {
          const contents = await noteApi.getContents(items.map((n) => n.id));
          const byId = new Map(contents.map((c) => [c.id, c.content]));
          items = items.map((n) => ({ ...n, content: byId.get(n.id) ?? "" }));
        } catch {
          /* 正文拉取失败时摘录为空，不影响选择文档 */
        }
      }
      setDocuments(items);
      setDocTotal(result.total);
    } catch (e) {
      message.error(`加载文档失败：${String(e)}`);
    } finally {
      setSearching(false);
    }
  }, []);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      void loadDocuments(docPage, searchKeyword);
    }, 300);
    return () => window.clearTimeout(timer);
  }, [docPage, searchKeyword, loadDocuments]);

  useEffect(() => {
    selectedNotesRef.current = selectedNotes;
  }, [selectedNotes]);

  useEffect(() => {
    localSourcesRef.current = localSources;
  }, [localSources]);

  useEffect(
    () => () => {
      if (suggestTimer.current) window.clearTimeout(suggestTimer.current);
    },
    [],
  );

  const requestMetaSuggestion = useCallback(
    (notes: Note[], locals: PptLocalFileSource[]) => {
      const sources: PptMetaSource[] = [
        ...notes.map((note) => ({
          title: note.title || "无标题文档",
          sourceType: "note",
          excerpt: (note.content || "")
            .replace(/<[^>]+>/g, " ")
            .slice(0, 1200),
        })),
        ...locals.map((file) => ({
          title: file.title || baseName(file.path),
          sourceType: file.sourceType,
          excerpt: "",
        })),
      ].filter((source) => source.title.trim());
      if (sources.length === 0) {
        setSuggestingMeta(false);
        return;
      }
      if (titleTouched.current && audienceTouched.current) {
        return;
      }
      if (suggestTimer.current) window.clearTimeout(suggestTimer.current);
      const seq = ++suggestSeq.current;
      suggestTimer.current = window.setTimeout(async () => {
        setSuggestingMeta(true);
        try {
          const result = await pptExtensionApi.suggestMeta(
            sources,
            modelId ?? null,
          );
          if (seq !== suggestSeq.current) return;
          if (!titleTouched.current && result.title?.trim()) {
            setTitle(result.title.trim());
          }
          if (!audienceTouched.current && result.audience?.trim()) {
            setAudience(result.audience.trim());
          }
        } catch (e) {
          // AI 不可用时保持手动输入，不打断用户
          console.warn("PPT 素材识别失败", e);
        } finally {
          if (seq === suggestSeq.current) setSuggestingMeta(false);
        }
      }, 500);
    },
    [modelId],
  );

  useEffect(() => {
    let disposed = false;
    const unlisteners: UnlistenFn[] = [];
    const register = (unlisten: UnlistenFn) => {
      if (disposed) {
        unlisten();
        return;
      }
      unlisteners.push(unlisten);
    };

    void (async () => {
      register(
        await listen<PptLogEvent>("ppt-extension://log", (event) => {
          const payload = event.payload;
          // 只接受当前作业的日志；空 jobId 是系统级消息，按当前运行类别归位。
          if (
            payload.jobId &&
            currentJobIdRef.current &&
            payload.jobId !== currentJobIdRef.current
          ) {
            return;
          }
          const append = (line: string) => {
            appendLogLine(payload.runKind, line, payload.page);
          };
          try {
            const parsed = JSON.parse(payload.line);
            if (parsed && typeof parsed === "object") {
              if (parsed.type === "progress") {
                const percent = Number(parsed.percent);
                if (Number.isFinite(percent)) setEngineProgress(percent);
                append(
                  `[进度${parsed.stage ? `·${parsed.stage}` : ""}] ${
                    Number.isFinite(percent) ? `${percent}%` : ""
                  } ${parsed.message ?? ""}`.trim(),
                );
                return;
              }
              if (parsed.type === "log") {
                append(`[${parsed.level ?? "info"}] ${parsed.message ?? ""}`);
                return;
              }
              if (parsed.type === "artifact") {
                append(`[产物] ${parsed.path ?? ""}`);
                return;
              }
              if (parsed.type === "error") {
                append(`[错误] ${parsed.message ?? payload.line}`);
                return;
              }
            }
          } catch {
            // 非 JSON 行按原始流输出
          }
          append(
            payload.stream === "system"
              ? `[系统] ${payload.line}`
              : `[${payload.stream}] ${payload.line}`,
          );
        }),
      );
      // 大纲规划独立日志：快速预览页单独展示
      register(
        await listen<PptLogEvent>("ppt-extension://plan-log", (event) => {
          if (
            event.payload.jobId &&
            currentJobIdRef.current &&
            event.payload.jobId !== currentJobIdRef.current
          ) {
            return;
          }
          const append = (prev: string[]) => {
            const next = [...prev, event.payload.line];
            return next.length > 300 ? next.slice(next.length - 300) : next;
          };
          if (event.payload.phase === "planning") {
            setPlanLogs(append);
          } else {
            setMaterialLogs(append);
          }
        }),
      );
      // 大纲快照：标题清单/逐页扩展实时刷新左侧列表
      register(
        await listen<PptPlanSnapshotEvent>(
          "ppt-extension://plan-snapshot",
          (event) => {
            setPlanningSlides(event.payload.slides as PptSlide[]);
          },
        ),
      );
      const onJobEvent = (event: { payload: PptJobEvent }) => {
        const payload = event.payload;
        // 并行模板预览：只更新预览步骤状态，绝不改写作业/正式渲染的运行态。
        if (payload.kind === "preview") {
          if (payload.status === "running") {
            setPreviewLoading(true);
            return;
          }
          setPreviewLoading(false);
          if (activeRunKindRef.current === "preview") {
            activeRunKindRef.current = null;
          }
          if (payload.status === "succeeded") {
            setEngineProgress(100);
            message.success("模板预览已生成");
            if (payload.jobId) void loadPreview(payload.jobId);
          } else if (payload.status !== "cancelled") {
            message.error(payload.errorMessage ?? "模板预览生成失败");
          }
          return;
        }
        if (payload.job) {
          setJob(payload.job);
        } else {
          setJob((prev) =>
            prev
              ? {
                  ...prev,
                  status: payload.status,
                  stage: payload.stage ?? prev.stage,
                }
              : prev,
          );
        }
        if (payload.status === "running") {
          setRunning(true);
          return;
        }
        if (payload.status === "paused") {
          // 已暂停：释放 UI 锁，允许切换步骤、修改生成方式/模型后继续。
          setRunning(false);
          setDraftLoading(false);
          setPreviewLoading(false);
          setPaused(true);
          renderPurposeRef.current = null;
          message.info("已暂停：已完成页面已保存，可修改生成方式/模型后继续");
          if (payload.job?.id) void loadDraft(payload.job.id, "formal");
          return;
        }
        if (["succeeded", "failed", "cancelled"].includes(payload.status)) {
          setRunning(false);
          setPaused(false);
          setDraftLoading(false);
          setPreviewLoading(false);
          activeRunKindRef.current = null;
          activePageRef.current = null;
          const kind = payload.kind ?? renderKindRef.current;
          if (payload.status === "succeeded") {
            setEngineProgress(100);
            setPlanDirty(false);
            setStyleDirty(false);
            const stage = payload.job?.stage ?? payload.stage;
            const jobId = payload.job?.id;
            if (kind === "preview") {
              // 模板预览不推进流程，也不改正式草稿状态。
              message.success("模板预览已生成");
              if (jobId) void loadPreview(jobId);
              return;
            }
            if (stage === "draft_ready") {
              renderPurposeRef.current = null;
              setFormalized(true);
              message.success("正式 PPT 已生成，可预览后导出");
              // 正式草稿预览是独立步骤
              setStep(3);
              if (jobId) void loadDraft(jobId, "formal");
            } else {
              setFormalized(true);
              message.success("PPT 导出完成");
              setStep(4);
              if (jobId) void refreshDraftStatus(jobId);
            }
          } else {
            renderPurposeRef.current = null;
            message.error(
              payload.job?.errorMessage ??
                (payload.status === "cancelled" ? "已取消生成" : "PPT 生成失败"),
            );
          }
        }
      };
      register(
        await listen<PptPlanProgressEvent>("ppt-extension://plan-progress", (event) => {
          setPlanProgress(event.payload);
        }),
      );
      register(
        await listen<PptDraftPageEvent>("ppt-extension://draft-page", (event) => {
          const payload = event.payload;
          setDraftProgress(payload);
          if (["selected", "reused", "fallback", "failed"].includes(payload.status)) {
            if (!draftDonePages.current.has(payload.page)) {
              draftDonePages.current.add(payload.page);
              setDraftDoneCount(draftDonePages.current.size);
            }
          }
          if (payload.status === "selected" || payload.status === "reused") {
            const file = `P${String(payload.page).padStart(2, "0")}.svg`;
            void (async () => {
              try {
                const svg = await pptExtensionApi.readDraftPage(payload.jobId, file);
                setDraftSvgs((prev) => ({ ...prev, [file]: svg }));
                // 生成一页就自动展示该页（用户手动点过其他页则不打扰）。
                setSelectedDraftFile((current) =>
                  manualDraftPickRef.current ? current : file,
                );
              } catch {
                // 页面文件可能尚未落盘，完成事件会统一刷新
              }
            })();
          }
        }),
      );
      register(
        await listen<PptPageRegenEvent>(
          "ppt-extension://page-regenerate",
          (event) => {
            const payload = event.payload;
            if (
              payload.jobId &&
              currentJobIdRef.current &&
              payload.jobId !== currentJobIdRef.current
            ) {
              return;
            }
            setRegenProgress(payload);
            if (["scored", "selected", "failed"].includes(payload.status)) {
              appendLogLine(
                "page-regen",
                `[${payload.status}] ${payload.message}`,
                payload.page,
              );
            }
          },
        ),
      );
      register(await listen<PptJobEvent>("ppt-extension://job", onJobEvent));
      register(await listen<PptJobEvent>("ppt-extension://done", onJobEvent));
      register(await listen<PptJobEvent>("ppt-extension://error", onJobEvent));
      register(
        await listen<WebVideoProgress>("ppt-web://video-progress", (event) => {
          setVideoProgress(event.payload);
        }),
      );
    })();
    return () => {
      disposed = true;
      for (const unlisten of unlisteners) unlisten();
    };
  }, [loadDraft, loadPreview]);

  const selectedCount = selectedNotes.length + localSources.length;
  const selectedChars = selectedNotes.reduce(
    (sum, note) => sum + (note.word_count || note.content.length),
    0,
  );
  // 历史作业：没有新的临时选择时，展示从 source_manifest 恢复的原始素材
  const showRestoredSources =
    !!job &&
    selectedNotes.length === 0 &&
    localSources.length === 0 &&
    restoredSources.length > 0;
  const restoredSourceChars = showRestoredSources
    ? restoredSources.reduce((sum, source) => sum + (source.wordCount ?? 0), 0)
    : 0;
  const displaySelectedCount =
    selectedCount +
    (showRestoredSources ? restoredSources.length : 0) +
    (job && selectedCount === 0 && manualPath ? 1 : 0);
  const progressPercent = running
    ? Math.max(5, Math.min(95, engineProgress || 5))
    : job?.status === "succeeded"
      ? 100
      : 0;

  const selectedNoteIds = useMemo(
    () => new Set(selectedNotes.map((note) => note.id)),
    [selectedNotes],
  );

  function addNoteSource(note: Note) {
    if (job) {
      // 已存在作业：直接追加到作业素材并持久化。
      void (async () => {
        try {
          await pptExtensionApi.appendJobSources(job.id, [note.id], []);
          await refreshJobSources(job.id);
          message.success(`已加入作业：${note.title || "无标题"}`);
        } catch (e) {
          message.error(`添加素材失败：${String(e)}`);
        }
      })();
      return;
    }
    if (selectedNoteIds.has(note.id)) return;
    const next = [...selectedNotesRef.current, note];
    selectedNotesRef.current = next;
    setSelectedNotes(next);
    requestMetaSuggestion(next, localSourcesRef.current);
    message.success(`已添加：${note.title || "无标题"}`);
  }

  function removeNoteSource(id: number) {
    const next = selectedNotesRef.current.filter((note) => note.id !== id);
    selectedNotesRef.current = next;
    if (suggestTimer.current) window.clearTimeout(suggestTimer.current);
    suggestSeq.current += 1;
    setSuggestingMeta(false);
    setSelectedNotes(next);
  }

  function removeLocalSource(path: string) {
    const next = localSourcesRef.current.filter(
      (source) => source.path !== path,
    );
    localSourcesRef.current = next;
    if (suggestTimer.current) window.clearTimeout(suggestTimer.current);
    suggestSeq.current += 1;
    setSuggestingMeta(false);
    setLocalSources(next);
  }

  async function addLocalFiles() {
    let selected: string | string[] | null = null;
    try {
      selected = await openDialog({
        multiple: true,
        directory: false,
        filters: [
          {
            name: "文档",
            extensions: ["md", "markdown", "txt", "pdf", "doc", "docx", "xlsx"],
          },
        ],
      });
    } catch (e) {
      message.error(String(e));
      return;
    }
    if (!selected) return;
    const paths = Array.isArray(selected) ? selected : [selected];
    const existing = new Set([
      ...localSourcesRef.current.map((source) => source.path),
      ...restoredSources
        .map((source) => source.path)
        .filter((value): value is string => !!value),
    ]);
    const added = paths
      .filter((path) => !existing.has(path))
      .map(localFileSource);
    if (added.length === 0) return;
    if (job) {
      // 已存在作业：直接追加本地文件到作业素材。
      try {
        await pptExtensionApi.appendJobSources(
          job.id,
          [],
          added.map((item) => ({
            path: item.path,
            title: item.title,
            sourceType: item.sourceType,
          })),
        );
        await refreshJobSources(job.id);
        message.success(`已加入 ${added.length} 个本地文件`);
      } catch (e) {
        message.error(`添加本地文件失败：${String(e)}`);
      }
      return;
    }
    const next = [...localSourcesRef.current, ...added];
    localSourcesRef.current = next;
    setLocalSources(next);
    requestMetaSuggestion(selectedNotesRef.current, next);
  }

  /** 重新读取作业配图，并同步后端可能已改写的 plan.json。 */
  async function refreshJobImages(jobId: string, reloadPlan = true) {
    const [images, nextPlan] = await Promise.all([
      pptExtensionApi.listImages(jobId),
      reloadPlan ? pptExtensionApi.getPlan(jobId) : Promise.resolve(null),
    ]);
    setJobImages(images);
    if (nextPlan) applySavedPlan(nextPlan);
    return images;
  }

  async function handleAddImages() {
    let selected: string | string[] | null = null;
    try {
      selected = await openDialog({
        multiple: true,
        directory: false,
        filters: [
          { name: "图片", extensions: ["png", "jpg", "jpeg", "webp"] },
        ],
      });
    } catch (e) {
      message.error(String(e));
      return;
    }
    if (!selected) return;
    const paths = (Array.isArray(selected) ? selected : [selected]).filter(
      (path) =>
        !localImages.some((item) => item.path === path) &&
        !jobImages.some((item) => item.filename === baseName(path)),
    );
    if (paths.length === 0) return;
    setImageBusy(true);
    try {
      if (job) {
        await pptExtensionApi.importImages(job.id, paths);
        await refreshJobImages(job.id);
        message.success(`已导入 ${paths.length} 张配图`);
      } else {
        const previews = await Promise.all(
          paths.map((path) => pptExtensionApi.imagePreview(path)),
        );
        setLocalImages((prev) => [
          ...prev,
          ...previews.map((item) => ({
            path: item.path,
            filename: item.filename,
            width: item.width,
            height: item.height,
            bytes: item.bytes,
            dataUrl: item.dataUrl,
            page: null,
            caption: "",
          })),
        ]);
        message.success(`已添加 ${previews.length} 张配图`);
      }
    } catch (e) {
      message.error(`添加配图失败：${String(e)}`);
    } finally {
      setImageBusy(false);
    }
  }

  async function handleExtractDocxImages() {
    if (!job) return;
    let selected: string | string[] | null = null;
    try {
      selected = await openDialog({
        multiple: false,
        directory: false,
        filters: [{ name: "Word", extensions: ["docx", "docm", "doc"] }],
      });
    } catch (e) {
      message.error(String(e));
      return;
    }
    if (!selected) return;
    const path = Array.isArray(selected) ? selected[0] : selected;
    if (!path) return;
    setImageBusy(true);
    try {
      const before = jobImages.length;
      const images = await pptExtensionApi.extractDocxImages(job.id, path);
      setJobImages(images);
      const added = Math.max(0, images.length - before);
      message.success(
        added > 0
          ? `已从文档抽取 ${added} 张配图`
          : "文档中没有可用的新图片",
      );
    } catch (e) {
      message.error(`抽取失败：${String(e)}`);
    } finally {
      setImageBusy(false);
    }
  }

  async function handleRemoveImage(id: string) {
    if (job) {
      setImageBusy(true);
      try {
        await pptExtensionApi.removeImage(job.id, id);
        await refreshJobImages(job.id);
        clearImagePageCaches((plan?.slides ?? []).map((slide) => slide.page));
        message.success("已删除配图");
      } catch (e) {
        message.error(`删除配图失败：${String(e)}`);
      } finally {
        setImageBusy(false);
      }
      return;
    }
    setLocalImages((prev) => prev.filter((item) => item.path !== id));
  }

  /** 配图变化后丢弃对应页的前端预览缓存，避免继续显示旧画面。 */
  function clearImagePageCaches(pages: number[]) {
    if (pages.length === 0) return;
    const files = pages.map(
      (page) => `P${String(page).padStart(2, "0")}.svg`,
    );
    const without = (prev: Record<string, string>) => {
      const next = { ...prev };
      for (const file of files) delete next[file];
      return next;
    };
    setDraftSvgs(without);
    setPreviewSvgs(without);
    setPageCandidates(null);
    setPageSelection(null);
    setDraftStatus(null);
    setFormalized(false);
  }

  async function handleAssignImagePage(id: string, page: number | null) {
    if (job) {
      setImageBusy(true);
      const previousPage = jobImages.find((item) => item.id === id)?.page;
      try {
        await pptExtensionApi.assignImage(job.id, id, page);
        await refreshJobImages(job.id);
        clearImagePageCaches(
          [previousPage, page].filter(
            (value): value is number => typeof value === "number",
          ),
        );
      } catch (e) {
        message.error(`绑定配图失败：${String(e)}`);
      } finally {
        setImageBusy(false);
      }
      return;
    }
    setLocalImages((prev) =>
      prev.map((item) => (item.path === id ? { ...item, page } : item)),
    );
  }

  async function handleRemoveSlideImage(page: number, filename: string) {
    if (!job) return;
    const slide = plan?.slides.find((item) => item.page === page);
    if (!slide) return;
    const next = (slide.images ?? []).filter((name) => name !== filename);
    try {
      await pptExtensionApi.setSlideImages(job.id, page, next);
      await refreshJobImages(job.id);
      clearImagePageCaches([page]);
    } catch (e) {
      message.error(`移除本页配图失败：${String(e)}`);
    }
  }

  async function handlePickSlideImage(asset: PptImageAsset) {
    const page = imagePickerPage;
    if (!job || !page) return;
    const slide = plan?.slides.find((item) => item.page === page);
    if (!slide) return;
    const next = Array.from(
      new Set([...(slide.images ?? []), asset.filename]),
    );
    try {
      await pptExtensionApi.setSlideImages(job.id, page, next);
      await refreshJobImages(job.id);
      clearImagePageCaches([page]);
      setImagePickerPage(null);
    } catch (e) {
      message.error(`添加本页配图失败：${String(e)}`);
    }
  }

  /** 比较前后大纲，找出配图列表发生变化的页。 */
  function collectChangedImagePages(
    previous: PptPlan | null,
    next: PptPlan | null,
  ): number[] {
    if (!next) return [];
    const before = new Map(
      (previous?.slides ?? []).map((slide) => [
        slide.page,
        (slide.images ?? []).join("|"),
      ]),
    );
    return next.slides
      .filter(
        (slide) => before.get(slide.page) !== (slide.images ?? []).join("|"),
      )
      .map((slide) => slide.page);
  }

  async function handleSaveImageCaption(id: string, value: string) {
    const caption = value.trim();
    if (job) {
      const current = jobImages.find((item) => item.id === id)?.caption ?? "";
      if (caption === current) return;
      try {
        const next = await pptExtensionApi.updateImageCaption(
          job.id,
          id,
          caption,
        );
        setJobImages(next);
      } catch (e) {
        message.error(`保存图注失败：${String(e)}`);
      }
      return;
    }
    setLocalImages((prev) =>
      prev.map((item) => (item.path === id ? { ...item, caption } : item)),
    );
  }

  async function handleAutoAssignImages() {
    if (!job) return;
    setAutoAssigning(true);
    try {
      const previous = plan;
      const images = await pptExtensionApi.autoAssignImages(job.id, true);
      const nextPlan = await pptExtensionApi.getPlan(job.id);
      setJobImages(images);
      applySavedPlan(nextPlan);
      clearImagePageCaches(collectChangedImagePages(previous, nextPlan));
      const bound = images.filter((item) => item.page != null).length;
      message.success(
        bound > 0 ? `自动分配完成：${bound} 张已有页面` : "没有可自动分配的配图",
      );
    } catch (e) {
      message.error(`自动分配失败：${String(e)}`);
    } finally {
      setAutoAssigning(false);
    }
  }

  async function handleAnalyzeImages() {
    if (!job) return;
    setAnalyzeBusy(true);
    try {
      const images = await pptExtensionApi.analyzeImages(job.id);
      setJobImages(images);
      message.success("识图完成，已更新图注与标签");
    } catch (e) {
      message.error(`识图失败：${String(e)}`);
    } finally {
      setAnalyzeBusy(false);
    }
  }

  function openGenerateModal() {
    setGenPage(selectedDraftSlide?.page ?? null);
    setGenOpen(true);
  }

  async function handleGenerateImage() {
    if (!job) return;
    setGenBusy(true);
    try {
      await pptExtensionApi.generateImage(job.id, {
        prompt: genPrompt.trim() || null,
        page: genPage,
        backend: genBackend,
        aspectRatio: genAspect,
        imageSize: genSize,
      });
      await refreshJobImages(job.id);
      if (genPage) clearImagePageCaches([genPage]);
      setGenOpen(false);
      setGenPrompt("");
      message.success("AI 配图已生成");
    } catch (e) {
      message.error(`AI 生图失败：${String(e)}`);
    } finally {
      setGenBusy(false);
    }
  }

  function openSearchModal() {
    setSearchPage(selectedDraftSlide?.page ?? null);
    setSearchOpen(true);
  }

  async function handleSearchImages() {
    if (!job || !searchQuery.trim()) return;
    setSearchBusy(true);
    try {
      const result = await pptExtensionApi.searchImages(
        job.id,
        searchQuery.trim(),
        {
          orientation: searchOrientation,
          provider: searchProvider ?? null,
          maxCandidates: 8,
        },
      );
      setSearchResult(result);
      if (result.candidates.length === 0) {
        message.info("没有找到可用图片，可换关键词或 provider");
      }
    } catch (e) {
      message.error(`搜图失败：${String(e)}`);
    } finally {
      setSearchBusy(false);
    }
  }

  async function handleImportSearchCandidate(
    candidateFilename: string,
  ) {
    if (!job || !searchResult) return;
    setSearchImporting(candidateFilename);
    try {
      await pptExtensionApi.importSearchImage(
        job.id,
        searchResult.searchId,
        candidateFilename,
        searchPage,
      );
      await refreshJobImages(job.id);
      if (searchPage) clearImagePageCaches([searchPage]);
      message.success("已插入网络图片");
    } catch (e) {
      message.error(`插入失败：${String(e)}`);
    } finally {
      setSearchImporting(null);
    }
  }

  async function pickExportDir() {
    try {
      const selected = await openDialog({ directory: true, multiple: false });
      if (selected && !Array.isArray(selected)) {
        setExportDir(selected);
        void saveLastExportDir(selected);
      }
    } catch (e) {
      message.error(String(e));
    }
  }

  function validateSources(): boolean {
    if (!status?.installed || !status.enabled) {
      message.warning("请先安装并启用 PPT 扩展包");
      return false;
    }
    if (!title.trim()) {
      message.warning("请填写 PPT 标题");
      return false;
    }
    // 历史作业的素材已固化在 input/sources/ 中，无需重新选择文档。
    if (job && plan) {
      return true;
    }
    if (selectedCount === 0 && !manualText.trim()) {
      message.warning("请至少添加一个文档/本地文件，或填写补充素材");
      return false;
    }
    return true;
  }

  async function handleGenerate() {
    // 历史作业的素材已固化在 input/sources/，不能再走 createJob（否则没有可用正文）。
    // 这里改为“用现有素材重新生成大纲”。
    if (job) {
      await handleRegenerateOutline();
      return;
    }
    if (!validateSources()) return;
    setCreating(true);
    setPreviewLogs([]);
    setFormalLogs([]);
    setExportLogs([]);
    setPageLogs({});
    activeRunKindRef.current = null;
    activePageRef.current = null;
    setPlanLogs([]);
    setMaterialLogs([]);
    setPlanningSlides([]);
    setPlanningPaused(false);
    setPlanProgress(null);
    // 立即进入快速预览步骤，边生成大纲边展示日志与页面标题
    setStep(1);
    setJob(null);
    setPlan(null);
    planBaselineRef.current = null;
    setRestoredSources([]);
    setDraftSvgs({});
    setSelectedDraftFile(null);
    setEngineProgress(0);
    setPlanDirty(false);
    setStyleDirty(false);
    setFormalized(false);
    setJobWarnings([]);
    setWebDeck(null);
    setWebAudio(null);
    setWebVideo(null);
    setVideoProgress(null);
    setTtsVoice(null);
    setTtsRate(0);
    // 新作业从快速预览开始，模板与图表效果留到「效果与模板」步骤再选
    setLayoutId(undefined);
    setChartIds([]);
    setNativeCharts(false);
    setAnimationMode("auto");
    const requestId = newPlanningId();
    setPlanningId(requestId);
    try {
      const created = await pptExtensionApi.createJob({
        noteIds: selectedNotes.map((note) => note.id),
        mountNoteIds: [],
        localFiles: localSources.map((source) => ({
          path: source.path,
          title: source.title,
          sourceType: source.sourceType,
        })),
        manualText,
        title: title.trim(),
        audience,
        slideCount: slideCount ?? null,
        layoutId: null,
        chartIds: [],
        language,
        extraRequirements: extraRequirements.trim() || null,
        exportDir,
        modelId: modelId ?? null,
        planningId: requestId,
        nativeCharts: false,
        imagePaths: localImages.map((item) => item.path),
        imageAssignments: localImages.map((item) => ({
          path: item.path,
          page: item.page ?? null,
          caption: item.caption ?? "",
        })),
      });
      setJob(created);
      setLocalImages([]);
      const nextPlan = await pptExtensionApi.getPlan(created.id);
      applySavedPlan(nextPlan);
      setJobImages(
        await pptExtensionApi.listImages(created.id).catch(() => []),
      );
      setPlanningSlides([]);
      setPlanDirty(false);
      setStyleDirty(false);
      // 作业创建后素材以作业清单为准，清空临时选择并读取清单/理解。
      setRestoredSources(
        await pptExtensionApi.jobSources(created.id).catch(() => []),
      );
      selectedNotesRef.current = [];
      localSourcesRef.current = [];
      setSelectedNotes([]);
      setLocalSources([]);
      setManualText("");
      pptExtensionApi
        .readUnderstanding(created.id)
        .then(setUnderstanding)
        .catch(() => undefined);
      pptExtensionApi
        .jobWarnings(created.id)
        .then((result) => setJobWarnings(result.warnings ?? []))
        .catch(() => setJobWarnings([]));
      message.success("文案大纲已生成，请确认并编辑后进入下一步");
      setStep(1);
      void loadHistory();
    } catch (e) {
      message.error(`生成大纲失败：${String(e)}`);
      setStep(0);
    } finally {
      setCreating(false);
      setPlanningId(null);
      setPlanningPaused(false);
      setPlanProgress(null);
    }
  }

  /** 启动正式草稿渲染（AI 单候选/三候选，或模板生成预览）。 */
  function startDraftRender(jobId: string, mode: PptDraftGenerationMode) {
    renderPurposeRef.current = "formal";
    renderKindRef.current = "formal";
    // 新一轮生成重新启用"随生成自动翻页"。
    manualDraftPickRef.current = false;
    setRunning(true);
    setPaused(false);
    // 新一轮生成/续跑开始后，在完成前不再视为可导出的正式草稿。
    setFormalized(false);
    setFormalLogs([]);
    activeRunKindRef.current = "formal";
    activePageRef.current = null;
    setEngineProgress(0);
    setDraftSvgs({});
    setSelectedDraftFile(null);
    setPageCandidates(null);
    setPageSelection(null);
    draftDonePages.current = new Set();
    setDraftDoneCount(0);
    setDraftProgress(null);
    setDraftLoading(true);
    // 正式生成直接进入「正式草稿预览」步骤，边渲染边预览
    setStep(3);
    const effectiveCount = mode === "bestOf" ? 3 : 1;
    void pptExtensionApi
      .renderAiDraft(jobId, effectiveCount, mode)
      .catch((error) => {
        renderPurposeRef.current = null;
        activeRunKindRef.current = null;
        setRunning(false);
        setDraftLoading(false);
        message.error(`正式 PPT 生成失败：${String(error)}`);
      });
  }

  /** 启动步骤三的模板预览（引擎确定性填充，写入 svg_preview）。 */
  function startTemplatePreview(jobId: string) {
    renderKindRef.current = "preview";
    // 预览是独立并行任务：只占用预览状态，不锁正式渲染（running 保持原值）。
    setPreviewLoading(true);
    setPreviewLogs([]);
    activeRunKindRef.current = "preview";
    activePageRef.current = null;
    setEngineProgress(0);
    setPreviewPages([]);
    setPreviewSvgs({});
    setPreviewSelectedFile(null);
    void pptExtensionApi
      .renderDraft(jobId, { kind: "preview" })
      .catch((error) => {
        activeRunKindRef.current = null;
        setPreviewLoading(false);
        message.error(`模板预览生成失败：${String(error)}`);
      });
  }

  async function handleRegenerateOutline() {
    if (!job) {
      void handleGenerate();
      return;
    }
    const requestId = newPlanningId();
    setPlanningId(requestId);
    setRegenerating(true);
    setPreviewLogs([]);
    setFormalLogs([]);
    setExportLogs([]);
    setPageLogs({});
    activeRunKindRef.current = null;
    activePageRef.current = null;
    setPlanLogs([]);
    setMaterialLogs([]);
    setPlanningSlides([]);
    setPlanningPaused(false);
    setPlanProgress(null);
    setEngineProgress(0);
    // 无论从步骤 0 还是步骤 1 触发，都切到快速预览页展示日志与实时大纲
    setStep(1);
    try {
      const next = await pptExtensionApi.regeneratePlan(
        job.id,
        slideCount ?? null,
        modelId ?? null,
        requestId,
      );
      applySavedPlan(next);
      setPlanningSlides([]);
      setPlanDirty(false);
      setJob((prev) =>
        prev
          ? {
              ...prev,
              status: "ready",
              stage: "outline_ready",
              pptxPath: null,
              finalPptxPath: null,
              errorCode: null,
              errorMessage: null,
            }
          : prev,
      );
      message.success(`大纲已重新生成（${next.slides.length} 页）`);
      setStep(1);
    } catch (e) {
      setPlanningSlides([]);
      message.error(`重新生成大纲失败：${String(e)}`);
    } finally {
      setRegenerating(false);
      setPlanningId(null);
      setPlanningPaused(false);
      setPlanProgress(null);
    }
  }

  async function handleCancelPlanning() {
    if (!planningId) return;
    try {
      await pptExtensionApi.cancelPlanning(planningId);
      setPlanningPaused(false);
      message.info("已请求取消大纲生成");
    } catch (e) {
      message.error(String(e));
    }
  }

  /** 暂停 / 继续大纲生成（后端在当前阶段/分块结束后停止推进） */
  async function handleTogglePlanningPause() {
    if (!planningId) return;
    try {
      if (planningPaused) {
        await pptExtensionApi.resumePlanning(planningId);
        setPlanningPaused(false);
        message.success("已继续生成大纲");
      } else {
        await pptExtensionApi.pausePlanning(planningId);
        setPlanningPaused(true);
        message.info("已暂停：当前阶段完成后停止推进");
      }
    } catch (e) {
      message.error(`操作失败：${String(e)}`);
    }
  }

  /** 读取当前大纲并保存，返回可用于渲染的 plan。 */
  async function saveCurrentPlan(): Promise<PptPlan | null> {
    if (!job) return null;
    let currentPlan = plan;
    try {
      if (!currentPlan) {
        currentPlan = await pptExtensionApi.getPlan(job.id);
        applySavedPlan(currentPlan);
      }
    } catch (e) {
      message.error(`读取大纲失败：${String(e)}`);
      return null;
    }
    if (!currentPlan?.slides.length) {
      message.warning("大纲至少需要 1 页");
      return null;
    }
    try {
      const normalized = await pptExtensionApi.updatePlan(job.id, currentPlan);
      applySavedPlan(normalized);
      setPlanDirty(false);
      // 刷新 web 元信息，让“大纲/口播已修改”的过期警告立即出现。
      pptWebApi
        .getMeta(job.id)
        .then((meta) => setWebDeck(meta))
        .catch(() => undefined);
      return normalized;
    } catch (e) {
      message.error(`保存大纲失败：${String(e)}`);
      return null;
    }
  }

  /** 模板预览：保存文案与模板选项后，用引擎确定性填充写入 svg_preview。 */
  async function handleTemplatePreview() {
    if (!job) return;
    // 「模板生成预览」会一并应用当前点选的模板：点选后直接预览，无需先点应用。
    const effectiveLayoutId = pendingLayoutId;
    const layoutChanged = effectiveLayoutId !== layoutId;
    if (planDirty) {
      const saved = await saveCurrentPlan();
      if (!saved) {
        // AI 渲染进行中无法保存大纲：本次预览按已保存大纲执行，不阻断。
        if (!running) return;
      } else {
        // 大纲变化后后端会清空正式草稿，同步重置前端正式状态。
        setFormalized(false);
        setDraftSvgs({});
        setSelectedDraftFile(null);
        setPageSelection(null);
      }
    }
    if (styleDirty || layoutChanged) {
      if (running) {
        // 正式渲染进行中，后端不允许改渲染设置；预览使用当前已应用模板。
        message.info("AI 渲染进行中：模板修改将在完成后生效，本次预览使用当前已应用设置");
      } else {
        if (layoutChanged) {
          setLayoutId(effectiveLayoutId);
          setPreviewStale(true);
        }
        try {
          const updated = await pptExtensionApi.updateJobOptions(job.id, {
            // 空字符串表示显式清空模板，null 会被后端视为“保持原值”
            layoutId: effectiveLayoutId ?? "",
            chartIds,
            nativeCharts,
            animationMode,
          });
          setJob(updated);
          setStyleDirty(false);
          setFormalized(false);
          setDraftSvgs({});
          setSelectedDraftFile(null);
          setPageSelection(null);
        } catch (e) {
          message.error(`保存模板设置失败：${String(e)}`);
          return;
        }
      }
    }
    startTemplatePreview(job.id);
  }

  /** 正式生成/继续：应用模板、生成方式与模型，按所选效果渲染（暂停后复用已完成页）。 */
  async function handleRenderFormal() {
    if (!job) return;
    // 仅文案有改动才保存；否则保存会清空已完成草稿，破坏暂停续跑。
    if (planDirty) {
      const saved = await saveCurrentPlan();
      if (!saved) return;
    }
    try {
      const updatedJob = await pptExtensionApi.updateJobOptions(job.id, {
        // 空字符串表示显式清空模板，null 会被后端视为“保持原值”
        layoutId: layoutId ?? "",
        chartIds,
        nativeCharts,
        modelId: modelId ?? null,
        animationMode,
      });
      setJob(updatedJob);
      setStyleDirty(false);
      // 模板变化时后端会清空 svg_preview，前端同步重置，避免回到步骤三看到旧图。
      setPreviewPages([]);
      setPreviewSvgs({});
      setPreviewSelectedFile(null);
      setPreviewStale(true);
      // 草稿预览只走 AI 单候选/三候选，避免误用程序模板渲染。
      const mode: PptDraftGenerationMode =
        formalMode === "bestOf" ? "bestOf" : "oneShot";
      startDraftRender(updatedJob.id, mode);
    } catch (e) {
      message.error(`启动正式生成失败：${String(e)}`);
    }
  }

  /** 清除指定类别草稿（默认正式草稿），另一类产物保持不动。 */
  async function handleClearDraft(kind: PptDraftKind = "formal") {
    if (!job) return;
    setClearingDraft(true);
    try {
      const updated = await pptExtensionApi.clearDraft(job.id, {
        clearPptx: clearExportedPpt,
        clearWeb: clearWebOutput,
        kind,
      });
      setJob(updated);
      renderPurposeRef.current = null;
      activeRunKindRef.current = null;
      activePageRef.current = null;
      setRunning(false);
      setPaused(false);
      if (kind === "formal") {
        // 只清正式草稿：模板预览页与选中项保持不动。
        setFormalized(false);
        setDraftSvgs({});
        setDraftDoneCount(0);
        setSelectedDraftFile(null);
        setPageCandidates(null);
        setPageSelection(null);
        setDraftProgress(null);
        setDraftStatus(null);
      } else {
        // 只清模板预览：正式草稿页与选择保持不动。
        setPreviewPages([]);
        setPreviewSvgs({});
        setPreviewSelectedFile(null);
        setPreviewStale(true);
      }
      setWebDeck(null);
      setWebAudio(null);
      setWebVideo(null);
      message.success(
        kind === "formal"
          ? "已清除正式草稿，模板预览保持不变"
          : "已清除模板预览，正式草稿保持不变",
      );
    } catch (error) {
      message.error(`清除草稿失败：${String(error)}`);
    } finally {
      setClearingDraft(false);
    }
  }

  function getRegenModal() {
    return document.querySelector<HTMLElement>(".ppt-regen-modal");
  }

  function resetRegenModalPosition() {
    const modal = getRegenModal();
    if (modal) modal.style.transform = "";
  }

  function beginRegenModalDrag(event: ReactMouseEvent<HTMLDivElement>) {
    if (event.button !== 0) return;
    const modal = getRegenModal();
    if (!modal) return;
    event.preventDefault();
    const match = /translate\(([-\d.]+)px,\s*([-\d.]+)px\)/.exec(
      modal.style.transform,
    );
    const originX = match ? Number(match[1]) : 0;
    const originY = match ? Number(match[2]) : 0;
    const startX = event.clientX;
    const startY = event.clientY;
    const onMove = (moveEvent: MouseEvent) => {
      modal.style.transform = `translate(${originX + moveEvent.clientX - startX}px, ${originY + moveEvent.clientY - startY}px)`;
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  }

  async function handleConfirmRegenPrompt() {
    if (regenPromptPage == null) return;
    const page = regenPromptPage;
    const ok = await handleRegeneratePage(page, regenInstruction);
    if (ok) {
      setRegenPromptPage(null);
      setRegenProgress(null);
    }
  }

  async function handleRegeneratePage(page: number, instruction?: string) {
    if (!job) return false;
    setRegenPage(page);
    activeRunKindRef.current = "page-regen";
    activePageRef.current = page;
    setPageLogs((prev) => ({ ...prev, [page]: [] }));
    try {
      await pptExtensionApi.regenerateAiPage(
        job.id,
        page,
        3,
        null,
        instruction?.trim() || null,
      );
      const file = `P${String(page).padStart(2, "0")}.svg`;
      const svg = await pptExtensionApi.readDraftPage(job.id, file);
      setDraftSvgs((prev) => ({ ...prev, [file]: svg }));
      try {
        setPageSelection(await pptExtensionApi.getPageSelection(job.id));
      } catch {
        // 评分读取失败不影响预览刷新
      }
      setSelectedDraftFile(file);
      void refreshDraftStatus(job.id);
      message.success(`P${page} 已重新生成`);
      return true;
    } catch (e) {
      message.error(`重新生成第 ${page} 页失败：${String(e)}`);
      return false;
    } finally {
      setRegenPage(null);
      activeRunKindRef.current = null;
      activePageRef.current = null;
    }
  }

  /** 草稿预览页内联提示词重新生成本页。 */
  async function handleInlineRegen(slide: PptSlide) {
    if (!job) return;
    if (isSlideDirty(slide)) {
      try {
        // 先仅同步该页文案（不清空其他页草稿），再重生成，避免整页预览消失。
        await pptExtensionApi.patchPlanSlide(job.id, slide);
        const baseline = planBaselineRef.current;
        if (baseline) baseline.set(slide.page, slideSignature(slide));
        recomputePlanDirty(plan);
      } catch (e) {
        message.error(`保存本页文案失败：${String(e)}`);
        return;
      }
    }
    const ok = await handleRegeneratePage(slide.page, inlineRegenText);
    if (ok) setInlineRegenText("");
  }

  /** 由预览更新：把本页当前文案同步到后端，并按当前文案重新生成本页正式稿。 */
  async function handleApplyPreviewToFormal(slide: PptSlide) {
    if (!job) return;
    try {
      await pptExtensionApi.patchPlanSlide(job.id, slide);
      const baseline = planBaselineRef.current;
      if (baseline) baseline.set(slide.page, slideSignature(slide));
      recomputePlanDirty(plan);
    } catch (e) {
      message.error(`保存本页文案失败：${String(e)}`);
      return;
    }
    const ok = await handleRegeneratePage(slide.page);
    if (ok) message.success(`P${slide.page} 已按预览文案更新正式稿`);
  }

  /** 选择模板预览候选：写回 svg_preview，不影响正式草稿。 */
  async function handleSelectPreviewCandidate(index: number) {
    if (!job || !selectedDraftSlide) return;
    const page = selectedDraftSlide.page;
    const file = `P${String(page).padStart(2, "0")}.svg`;
    try {
      await pptExtensionApi.selectPreviewCandidate(job.id, page, index);
      const svg = await pptExtensionApi.readDraftPage(job.id, file, "preview");
      setPreviewSvgs((prev) => ({ ...prev, [file]: svg }));
      setPreviewSelectedFile(file);
      setPageCandidates((prev) => (prev ? { ...prev, selected: index } : prev));
      message.success("已切换预览版式");
    } catch (e) {
      message.error(`切换候选失败：${String(e)}`);
    }
  }

  /** 选择正式草稿候选：写回 svg_output，并刷新指纹/页选择。 */
  async function handleSelectFormalCandidate(index: number) {
    if (!job || !selectedDraftSlide) return;
    const page = selectedDraftSlide.page;
    const file = `P${String(page).padStart(2, "0")}.svg`;
    try {
      await pptExtensionApi.selectPageCandidate(job.id, page, index);
      const svg = await pptExtensionApi.readDraftPage(job.id, file);
      setDraftSvgs((prev) => ({ ...prev, [file]: svg }));
      setFormalCandidates((prev) => (prev ? { ...prev, selected: index } : prev));
      try {
        setPageSelection(await pptExtensionApi.getPageSelection(job.id));
      } catch {
        // 评分刷新失败不影响页面切换
      }
      void refreshDraftStatus(job.id);
      message.success("已切换正式草稿候选");
    } catch (e) {
      message.error(`切换候选失败：${String(e)}`);
    }
  }

  /** 生成网页工程（预览 + 可选 React 工程；音视频也不再依赖脚本文件）。 */
  async function handlePrepareWeb() {
    if (!job) return;
    setWebLoading(true);
    try {
      const deck = await pptWebApi.prepare(job.id, videoSource);
      setWebDeck(deck);
      setWebAudio(null);
      setWebVideo(null);
      message.success(`已生成网页工程：${deck.chapters.length} 章`);
    } catch (error) {
      message.error(`生成网页工程失败：${String(error)}`);
    } finally {
      setWebLoading(false);
    }
  }

  /** P3：按 step 合成口播音频（Windows 系统 TTS）。 */
  async function handleSynthesizeAudio() {
    if (!job) return;
    setWebAudioLoading(true);
    setAudioProgress(null);
    setAudioPaused(false);
    try {
      const result = await pptWebApi.synthesizeAudio(
        job.id,
        ttsVoice,
        ttsRate,
      );
      setWebAudio(result);
      if (result.cancelled) {
        message.info(
          `已取消合成（本次完成 ${result.synthesized} 段，跳过 ${result.skipped} 段）`,
        );
      } else if (result.failed > 0) {
        message.warning(
          `音频合成完成：成功 ${result.synthesized}，跳过 ${result.skipped}，失败 ${result.failed}`,
        );
      } else {
        message.success(
          `音频已合成：${result.synthesized} 段，跳过 ${result.skipped} 段`,
        );
      }
    } catch (error) {
      message.error(`合成音频失败：${String(error)}`);
    } finally {
      setWebAudioLoading(false);
      setAudioPaused(false);
    }
  }

  async function handleCancelAudio() {
    if (!job) return;
    try {
      await pptWebApi.cancelAudio(job.id);
      message.info("已请求取消合成");
    } catch (error) {
      message.error(`取消失败：${String(error)}`);
    }
  }

  async function handleTogglePauseAudio() {
    if (!job) return;
    try {
      if (audioPaused) {
        await pptWebApi.resumeAudio(job.id);
        setAudioPaused(false);
        message.success("已继续合成");
      } else {
        await pptWebApi.pauseAudio(job.id);
        setAudioPaused(true);
        message.info("已暂停：当前句完成后停止推进");
      }
    } catch (error) {
      message.error(`操作失败：${String(error)}`);
    }
  }

  /** 方案 B：逐帧渲染网页并合成 mp4。 */
  async function handleExportVideo() {
    if (!job) return;
    setWebVideoLoading(true);
    setVideoProgress(null);
    try {
      const result = await pptWebApi.exportVideo(
        job.id,
        exportDir ?? null,
        videoSource,
      );
      setWebVideo(result);
      message.success(
        `视频已生成：${result.frames} 帧 / 约 ${formatClock(Math.round(result.durationSeconds))}`,
      );
    } catch (error) {
      message.error(`导出视频失败：${String(error)}`);
    } finally {
      setWebVideoLoading(false);
    }
  }

  async function handleCancelVideo() {
    if (!job) return;
    try {
      await pptWebApi.cancelVideo(job.id);
      message.info("已请求取消视频导出");
    } catch (error) {
      message.error(`取消失败：${String(error)}`);
    }
  }

  async function handleExport() {
    if (!job) return;
    if (job.status === "paused") {
      message.warning("生成已暂停，请先继续生成并完成后再导出");
      return;
    }
    if (videoSource === "preview") {
      if (previewPages.length === 0) {
        message.warning("请先在「效果与模板」生成模板预览再导出");
        return;
      }
    } else {
      if (!formalized) {
        message.warning("请先在「AI渲染增强」生成正式草稿再导出");
        return;
      }
      // 以后端页级指纹状态为准：加页后又删页（内容未变）仍视为可导出。
      let status = draftStatus;
      try {
        status = await pptExtensionApi.draftStatus(job.id);
        setDraftStatus(status);
      } catch {
        // 状态读取失败时退回 formalized 检查，由后端导出前再次把关。
        status = draftStatus;
      }
      if (
        status &&
        status.status !== "fresh" &&
        status.status !== "order_stale"
      ) {
        const detail = status.pages
          .filter((page) => page.status !== "ready")
          .slice(0, 4)
          .map(
            (page) =>
              `P${String(page.page).padStart(2, "0")} ${page.message}`,
          )
          .join("；");
        message.warning(detail ? `草稿未就绪：${detail}` : "请先生成草稿后再导出");
        return;
      }
    }
    setRunning(true);
    setExportLogs([]);
    activeRunKindRef.current = "export";
    activePageRef.current = null;
    setEngineProgress(0);
    setStep(4);
    try {
      await pptExtensionApi.exportDraft(job.id, exportDir, videoSource);
    } catch (e) {
      setRunning(false);
      activeRunKindRef.current = null;
      message.error(`启动导出失败：${String(e)}`);
    }
  }

  /** 从历史作业素材中移除一项（同步 input/sources/ 与清单）。 */
  async function handleRemoveRestoredSource(source: PptSourceMeta) {
    if (!job || running) return;
    try {
      const next = await pptExtensionApi.removeJobSource(
        job.id,
        source.id,
        source.path ?? null,
      );
      setRestoredSources(next);
      const refreshed = await pptExtensionApi.getJob(job.id);
      if (refreshed) setJob(refreshed);
      // 素材变化后旧草稿与预览全部失效。
      setFormalized(false);
      setDraftSvgs({});
      setSelectedDraftFile(null);
      setPageSelection(null);
      setPreviewPages([]);
      setPreviewSvgs({});
      setPreviewSelectedFile(null);
      setPreviewStale(false);
      setUnderstanding("");
      message.success("已移除素材，重新生成大纲时将不再包含该文档");
      void loadHistory();
    } catch (e) {
      message.error(`移除素材失败：${String(e)}`);
    }
  }

  /** 生成 / 重新生成素材理解。 */
  async function handleUnderstand(force: boolean) {
    if (!job) {
      message.warning("请先在「制定大纲」生成作业，再分析素材");
      return;
    }
    setUnderstandingLoading(true);
    setMaterialLogs([]);
    try {
      const text = await pptExtensionApi.buildUnderstanding(
        job.id,
        modelId,
        force,
      );
      setUnderstanding(text);
      pptExtensionApi
        .jobWarnings(job.id)
        .then((result) => setJobWarnings(result.warnings ?? []))
        .catch(() => setJobWarnings([]));
      message.success(force ? "素材理解已重新生成" : "素材理解已就绪");
      Modal.confirm({
        title: "素材理解完成",
        content: "已理解素材，是否进入下一步「制定大纲」？",
        okText: "进入制定大纲",
        cancelText: "留在此页",
        onOk: () => setStep(1),
      });
    } catch (e) {
      message.error(`素材理解失败：${String(e)}`);
    } finally {
      setUnderstandingLoading(false);
    }
  }

  /** 把补充素材追加到当前历史作业。 */
  async function handleAppendManual() {
    if (!job || !manualText.trim()) return;
    try {
      await pptExtensionApi.appendJobSources(job.id, [], [], manualText.trim());
      // 保持输入框内容回显，仅刷新 manual.md 链接状态
      setManualPath(
        await pptExtensionApi.manualSourceFile(job.id).catch(() => null),
      );
      await refreshJobSources(job.id);
      message.success("补充素材已加入作业");
    } catch (e) {
      message.error(`追加素材失败：${String(e)}`);
    }
  }

  /** 打开素材理解文件。 */
  async function openUnderstandingFile(jobId: string) {
    try {
      const path = await pptExtensionApi.understandingFile(jobId);
      await openPath(path);
    } catch (e) {
      message.error(`打开素材理解失败：${String(e)}`);
    }
  }

  /** 打开补充素材文件 manual.md。 */
  async function openManualFile() {
    if (!job) return;
    try {
      const path = manualPath ?? (await pptExtensionApi.manualSourceFile(job.id));
      if (!path) {
        message.info("尚未追加过补充素材");
        return;
      }
      await openPath(path);
    } catch (e) {
      message.error(`打开补充素材失败：${String(e)}`);
    }
  }

  /** 查看某条历史素材的源文件。 */
  async function openSourceItem(source: PptSourceMeta) {
    if (!job) return;
    try {
      const path = await pptExtensionApi.sourceItemFile(
        job.id,
        source.id,
        source.path ?? null,
      );
      await openPath(path);
    } catch (e) {
      message.error(`查看素材失败：${String(e)}`);
    }
  }

  /** 删除补充素材 manual.md。 */
  async function handleDeleteManual() {
    if (!job) return;
    try {
      await pptExtensionApi.deleteManualSource(job.id);
      setManualPath(null);
      await refreshJobSources(job.id);
      message.success("已删除补充素材");
    } catch (e) {
      message.error(`删除补充素材失败：${String(e)}`);
    }
  }

  /** 历史作业追加素材后刷新清单与理解。 */
  async function refreshJobSources(jobId: string) {
    try {
      setRestoredSources(await pptExtensionApi.jobSources(jobId));
      setUnderstanding("");
      // 素材变化 → 理解/草稿/预览全部失效
      const refreshed = await pptExtensionApi.getJob(jobId);
      if (refreshed) setJob(refreshed);
      setFormalized(false);
      setDraftSvgs({});
      setSelectedDraftFile(null);
      setPageSelection(null);
      setPreviewPages([]);
      setPreviewSvgs({});
      setPreviewSelectedFile(null);
      setPreviewStale(false);
    } catch {
      // ignore
    }
  }

  async function resumeJob(
    record: PptJob,
    resumeOptions?: { focusPreview?: boolean },
  ) {
    try {
      const [nextPlan, options, sources, images, webMeta] = await Promise.all([
        pptExtensionApi.getPlan(record.id),
        pptExtensionApi.getJobOptions(record.id).catch(() => null),
        pptExtensionApi
          .jobSources(record.id)
          .catch(() => [] as PptSourceMeta[]),
        pptExtensionApi.listImages(record.id).catch(() => [] as PptImageAsset[]),
        pptWebApi.getMeta(record.id).catch(() => null),
      ]);
      setJob(record);
      setJobImages(images);
      setLocalImages([]);
      applySavedPlan(nextPlan);
      // 恢复历史作业的素材来源（只读展示），并清掉当前未提交的临时选择
      setSelectedNotes([]);
      setLocalSources([]);
      setRestoredSources(sources ?? []);
      pptExtensionApi
        .jobWarnings(record.id)
        .then((result) => setJobWarnings(result.warnings ?? []))
        .catch(() => setJobWarnings([]));
      setWebDeck(webMeta);
      setWebAudio(null);
      setWebVideo(null);
      setPlanDirty(false);
      setStyleDirty(false);
      setHistoryOpen(false);
      if (record.status === "running") setRunning(true);
      let generationMode: string | undefined;
      if (options) {
        const mode = options.generationMode;
        if (mode === "bestOf" || mode === "oneShot" || mode === "programmatic") {
          generationMode = mode;
        }
        if (typeof options.nativeCharts === "boolean") {
          setNativeCharts(options.nativeCharts);
        }
        if (options.animationMode === "auto" || options.animationMode === "none") {
          setAnimationMode(options.animationMode);
        }
        if (typeof options.ttsVoice === "string") {
          setTtsVoice(options.ttsVoice);
        }
        if (typeof options.ttsRate === "number") {
          setTtsRate(options.ttsRate);
        }
        if (typeof options.slideCount === "number") {
          setSlideCount(options.slideCount);
        }
        // 回填设置页字段，否则打开历史作业后返回风格/设置会显示为空。
        if (typeof options.title === "string" && options.title.trim()) {
          setTitle(options.title.trim());
          titleTouched.current = true;
        }
        if (typeof options.audience === "string") {
          setAudience(options.audience);
          audienceTouched.current = true;
        }
        const nextLayoutId =
          typeof options.layoutId === "string" && options.layoutId
            ? options.layoutId
            : undefined;
        setLayoutId(nextLayoutId);
        setChartIds(
          Array.isArray(options.chartIds)
            ? options.chartIds.filter(
                (id): id is string => typeof id === "string",
              )
            : [],
        );
        if (typeof options.language === "string" && options.language) {
          setLanguage(options.language);
        }
        if (typeof options.extraRequirements === "string") {
          setExtraRequirements(options.extraRequirements);
        }
        // 旧作业没有保存 manualText 时清空，避免沿用上一个作业的补充材料
        setManualText(
          typeof options.manualText === "string" ? options.manualText : "",
        );
        setModelId(
          typeof options.modelId === "number" ? options.modelId : undefined,
        );
      }
      // 草稿预览页只允许 AI 单/三候选；历史作业里的 programmatic 归一为单候选。
      const nextFormalMode: PptDraftGenerationMode =
        generationMode === "bestOf" ? "bestOf" : "oneShot";
      setFormalMode(nextFormalMode);
      const nextStep =
        record.stage === "done" || record.stage === "exporting"
          ? 4
          : record.stage === "draft_ready" || record.stage === "rendering_draft"
            ? 3
            : 1;
      setFormalized(
        record.stage === "done" ||
          record.stage === "exporting" ||
          record.stage === "draft_ready",
      );
      setStep(resumeOptions?.focusPreview ? 2 : nextStep);
      if (resumeOptions?.focusPreview) setViewStep(2);
      setPaused(record.status === "paused");
      if (record.status === "running" && record.stage === "rendering_draft") {
        renderPurposeRef.current = "formal";
        renderKindRef.current = "formal";
      }
      void loadPreview(record.id);
      if (
        ["rendering_draft", "draft_ready", "exporting", "done"].includes(
          record.stage,
        )
      ) {
        void loadDraft(record.id, "formal");
      }
    } catch (e) {
      message.error(`打开作业失败：${String(e)}`);
    }
  }

  function handleStepChange(next: number) {
    if (next === viewStep) return;
    // 生成中：允许只读浏览其它步骤（仅切换视图），不推进真实流程。
    if (!busy && next > step) {
      const reachable =
        next <= 1
          ? true
          : next <= 3
            ? !!plan
            : (formalized ||
                (videoSource === "preview" && previewPages.length > 0)) &&
              !planDirty &&
              !styleDirty;
      if (reachable) {
        setStep(next);
        return;
      }
    }
    setViewStep(next);
  }

  function updateSlide(index: number, patch: Partial<PptSlide>) {
    setPlan((prev) => (prev ? updatePlanSlide(prev, index, patch) : prev));
    setPlanDirty(true);
  }

  /** 载入/保存后的大纲作为基线，后续按内容差异判断是否改动。 */
  function applySavedPlan(next: PptPlan | null) {
    planBaselineRef.current = planBaselineOf(next);
    setPlan(next);
    setPlanDirty(false);
  }

  /** 某页内容是否与基线不同（新增页也视为有改动）。 */
  function isSlideDirty(slide: PptSlide): boolean {
    const baseline = planBaselineRef.current;
    if (!baseline) return false;
    return baseline.get(slide.page) !== slideSignature(slide);
  }

  function recomputePlanDirty(current: PptPlan | null) {
    const baseline = planBaselineRef.current;
    if (!current || !baseline) {
      setPlanDirty(false);
      return;
    }
    const dirty =
      baseline.size !== current.slides.length ||
      current.slides.some(
        (slide) => baseline.get(slide.page) !== slideSignature(slide),
      );
    setPlanDirty(dirty);
  }

  function addSlide(afterIndex?: number) {
    if (!plan) return;
    const insertAt =
      afterIndex == null || afterIndex < 0
        ? plan.slides.length
        : Math.min(afterIndex + 1, plan.slides.length);
    setPlan(addPlanSlide(plan, afterIndex));
    setPlanDirty(true);
    setSelectedDraftFile(
      `P${String(insertAt + 1).padStart(2, "0")}.svg`,
    );
    // 后端草稿未变；刷新状态用于提示「新增页未生成」。
    if (job) void refreshDraftStatus(job.id);
    message.info(
      `已在第 ${insertAt} 页后新增一页；左侧草稿仍是旧版本，点击「生成预览」后同步`,
    );
  }

  function removeSlide(index: number) {
    if (!plan) return;
    const nextPlan = removePlanSlide(plan, index);
    setPlan(nextPlan);
    setPlanDirty(true);
    // 删除后把选中项移到相邻有效页，避免停留在已不存在的 Pxx.svg。
    const fallback =
      nextPlan.slides[Math.min(index, nextPlan.slides.length - 1)];
    setSelectedDraftFile(
      fallback ? `P${String(fallback.page).padStart(2, "0")}.svg` : null,
    );
    // 仅改前端大纲时后端仍为 fresh；若此前保存过则会显示 stale。
    if (job) void refreshDraftStatus(job.id);
    message.info("已删除该页；点击「重新生成草稿」后左侧预览同步");
  }

  function moveSlide(index: number, delta: number) {
    if (!plan) return;
    const target = index + delta;
    if (target < 0 || target >= plan.slides.length) return;
    const nextPlan = movePlanSlide(plan, index, delta);
    setPlan(nextPlan);
    setPlanDirty(true);
    const moved = nextPlan.slides[target];
    if (moved) {
      setSelectedDraftFile(`P${String(moved.page).padStart(2, "0")}.svg`);
    }
    if (job) void refreshDraftStatus(job.id);
    message.info(
      `已将第 ${index + 1} 页${delta < 0 ? "上移" : "下移"}到第 ${target + 1} 页；左侧草稿是旧顺序，点击「重新生成草稿」后同步`,
    );
  }

  /** 列表中点选模板：只记入待应用状态，不改变已应用模板与脏标记。 */
  function changeLayout(next?: string) {
    setPendingLayoutId(next);
  }

  /** 应用当前点选的模板：此时才视为「模板已修改」。 */
  function applyPendingLayout() {
    if (pendingLayoutId === layoutId) return;
    setLayoutId(pendingLayoutId);
    setStyleDirty(true);
    setPreviewStale(true);
    message.success(
      pendingLayoutId ? "已应用所选的版式模板" : "已切换为中性模板",
    );
  }

  function changeChartIds(next: string[]) {
    setChartIds(next);
    setStyleDirty(true);
    setPreviewStale(true);
  }

  function changeNativeCharts(next: boolean) {
    setNativeCharts(next);
    setStyleDirty(true);
    setPreviewStale(true);
  }

  /** 页内动画开关：立即写回作业选项，仅影响导出。 */
  async function changeAnimationMode(next: boolean) {
    const mode: "auto" | "none" = next ? "auto" : "none";
    const previous = animationMode;
    setAnimationMode(mode);
    if (!job) return;
    try {
      const updated = await pptExtensionApi.updateJobOptions(job.id, {
        layoutId: layoutId ?? job.templateId ?? "",
        chartIds,
        nativeCharts,
        modelId: modelId ?? null,
        animationMode: mode,
      });
      setJob(updated);
    } catch (error) {
      setAnimationMode(previous);
      message.error(`保存页内动画设置失败：${String(error)}`);
    }
  }

  const loadHistory = useCallback(async () => {
    setHistoryLoading(true);
    try {
      setHistory(await pptExtensionApi.listJobs(50));
    } catch (e) {
      message.error(`加载历史作业失败：${String(e)}`);
    } finally {
      setHistoryLoading(false);
    }
  }, []);

  useEffect(() => {
    if (historyOpen && isTauri()) void loadHistory();
  }, [historyOpen, loadHistory]);

  // 右侧栏「最近 5 个历史 PPT」需要在页面加载时就拿到数据
  useEffect(() => {
    if (isTauri()) void loadHistory();
  }, [loadHistory]);

  // 打开作业时读取素材理解
  useEffect(() => {
    if (!job?.id || !isTauri()) {
      setUnderstanding("");
      return;
    }
    let cancelled = false;
    pptExtensionApi
      .readUnderstanding(job.id)
      .then((text) => {
        if (!cancelled) setUnderstanding(text);
      })
      .catch(() => {
        if (!cancelled) setUnderstanding("");
      });
    return () => {
      cancelled = true;
    };
  }, [job?.id]);

  // 打开作业时回填各步骤已保存的日志
  useEffect(() => {
    if (!job?.id || !isTauri()) return;
    let cancelled = false;
    pptExtensionApi
      .readStepLogs(job.id)
      .then((data) => {
        if (cancelled) return;
        setMaterialLogs([...data.material, ...data.understanding]);
        setPlanLogs(data.planning);
        setPreviewLogs(data.preview ?? []);
        // 旧作业没有分步日志，整体回退到正式草稿通道。
        setFormalLogs(
          data.formal && data.formal.length > 0 ? data.formal : data.engine ?? [],
        );
        setExportLogs(data.export ?? []);
        const pageMap: Record<number, string[]> = {};
        for (const [key, lines] of Object.entries(data.pageRegen ?? {})) {
          pageMap[Number(key)] = lines;
        }
        setPageLogs(pageMap);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [job?.id]);

  // 打开作业时探测补充素材文件
  useEffect(() => {
    if (!job?.id || !isTauri()) {
      setManualPath(null);
      return;
    }
    let cancelled = false;
    pptExtensionApi
      .manualSourceFile(job.id)
      .then((path) => {
        if (!cancelled) setManualPath(path);
      })
      .catch(() => {
        if (!cancelled) setManualPath(null);
      });
    return () => {
      cancelled = true;
    };
  }, [job?.id]);

  async function handleRetryJob(jobId: string) {
    try {
      const created = await pptExtensionApi.retryJob(jobId);
      const nextPlan = await pptExtensionApi.getPlan(created.id);
      setJob(created);
      applySavedPlan(nextPlan);
      setPlanDirty(false);
      setStyleDirty(false);
      setDraftSvgs({});
      setSelectedDraftFile(null);
      setHistoryOpen(false);
      message.success("已基于原素材和大纲创建新作业");
      setStep(1);
    } catch (e) {
      message.error(`重试失败：${String(e)}`);
    }
  }

  /** 新建 PPT 作业：清空当前编辑态，回到素材步骤。 */
  function handleNewJob() {
    if (running || creating || regenerating) {
      message.info("正在生成中，暂不能新建作业");
      return;
    }
    setJob(null);
    setPlan(null);
    planBaselineRef.current = null;
    setRestoredSources([]);
    setUnderstanding("");
    setSelectedNotes([]);
    setLocalSources([]);
    setLocalImages([]);
    setJobImages([]);
    setImagePickerPage(null);
    setManualText("");
    setTitle("");
    setAudience("");
    setExtraRequirements("");
    setSlideCount(undefined);
    setLayoutId(undefined);
    setChartIds([]);
    setNativeCharts(false);
    setAnimationMode("auto");
    setPlanDirty(false);
    setStyleDirty(false);
    setFormalized(false);
    setPaused(false);
    setStep(0);
    setPlanLogs([]);
    setMaterialLogs([]);
    setPlanningSlides([]);
    setPreviewLogs([]);
    setFormalLogs([]);
    setExportLogs([]);
    setPageLogs({});
    activeRunKindRef.current = null;
    activePageRef.current = null;
    setDraftSvgs({});
    setSelectedDraftFile(null);
    setPageSelection(null);
    setPageCandidates(null);
    setPreviewPages([]);
    setPreviewSvgs({});
    setPreviewSelectedFile(null);
    setPreviewStale(false);
    try {
      localStorage.removeItem(PPT_ACTIVE_JOB_KEY);
    } catch {
      // ignore
    }
    void loadHistory();
  }

  async function handleDeleteJob(jobId: string) {
    try {
      await pptExtensionApi.deleteJob(jobId);
      if (job?.id === jobId) {
        setJob(null);
        setPlan(null);
        planBaselineRef.current = null;
        setRestoredSources([]);
        setSlideCount(undefined);
        setPlanDirty(false);
        setStyleDirty(false);
        setFormalized(false);
        setPaused(false);
        setStep(0);
        try {
          localStorage.removeItem(PPT_ACTIVE_JOB_KEY);
        } catch {
          // ignore
        }
      }
      message.success("作业已删除");
      await loadHistory();
    } catch (e) {
      message.error(`删除失败：${String(e)}`);
    }
  }

  async function handleDiagnostics(jobId: string) {
    try {
      const selected = await openDialog({ directory: true, multiple: false });
      if (!selected || Array.isArray(selected)) return;
      const path = await pptExtensionApi.exportDiagnostics(jobId, selected);
      message.success(`诊断包已导出：${path}`);
      await revealItemInDir(path);
    } catch (e) {
      message.error(`导出诊断包失败：${String(e)}`);
    }
  }

  async function handleCleanupJobs() {
    try {
      const removed = await pptExtensionApi.cleanupJobs(10);
      message.success(`已清理 ${removed} 个旧作业`);
      await loadHistory();
    } catch (e) {
      message.error(`清理失败：${String(e)}`);
    }
  }

  /** 暂停 / 继续 AI 草稿生成（后端在页块边界生效，已完成页保留） */
  async function handleTogglePause() {
    if (!job) return;
    try {
      if (paused) {
        await pptExtensionApi.resumeJob(job.id);
        setPaused(false);
        message.success("已继续生成");
      } else {
        await pptExtensionApi.pauseJob(job.id);
        setPaused(true);
        message.info("已暂停：当前页块完成后停止推进");
      }
    } catch (e) {
      message.error(`操作失败：${String(e)}`);
    }
  }

  const layoutOptions = useMemo(
    () =>
      Object.entries(catalog?.layouts ?? {}).map(([id, meta]) => ({
        value: id,
        label: `${layoutDisplayName(id, meta)}${meta.page_count ? ` · ${meta.page_count} 页` : ""}`,
        description: layoutDescription(meta),
        source: meta.source,
        support: {
          supportsStructured: meta.supportsStructured,
          structured: meta.structured,
          supportsLegacy: meta.supportsLegacy,
          legacy: meta.legacy,
        },
      })),
    [catalog],
  );

  const selectedLayoutLabel = useMemo(() => {
    if (!layoutId) return "";
    return layoutDisplayName(layoutId, catalog?.layouts?.[layoutId]);
  }, [layoutId, catalog]);

  const pendingLayoutLabel = useMemo(() => {
    if (!pendingLayoutId) return "";
    return layoutDisplayName(pendingLayoutId, catalog?.layouts?.[pendingLayoutId]);
  }, [pendingLayoutId, catalog]);

  const selectedPageNumber = pageFromDraftFile(selectedDraftFile);
  const selectedDraftIndex =
    selectedPageNumber == null
      ? -1
      : (plan?.slides.findIndex((slide) => slide.page === selectedPageNumber) ?? -1);
  const selectedDraftSlide =
    selectedDraftIndex >= 0 ? plan?.slides[selectedDraftIndex] : undefined;
  // 制定大纲 / 模板预览页默认选中第一页，便于直接编辑
  useEffect(() => {
    if (
      (viewStep !== 1 && viewStep !== 2) ||
      !plan?.slides.length ||
      selectedDraftFile
    )
      return;
    setSelectedDraftFile(
      `P${String(plan.slides[0].page).padStart(2, "0")}.svg`,
    );
  }, [viewStep, plan, selectedDraftFile]);

  const previewCandidatePage = selectedDraftFile
    ? pageFromDraftFile(selectedDraftFile)
    : previewSelectedFile
      ? pageFromDraftFile(previewSelectedFile)
      : previewPages[0]?.page ?? null;
  const candidatePage =
    viewStep === 2 ? previewCandidatePage : selectedDraftSlide?.page;

  useEffect(() => {
    // 页面候选属于效果与模板页：按当前模板预览页读取「预览多版式候选」。
    if (!job?.id || viewStep !== 2 || !candidatePage || previewLoading) {
      if (!candidatePage || viewStep !== 2) setPageCandidates(null);
      return;
    }
    let cancelled = false;
    setCandidateLoading(true);
    void pptExtensionApi
      .getPreviewCandidates(job.id, candidatePage)
      .then((data) => {
        if (!cancelled) setPageCandidates(data);
      })
      .catch(() => {
        if (!cancelled) setPageCandidates(null);
      })
      .finally(() => {
        if (!cancelled) setCandidateLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [
    job?.id,
    viewStep,
    candidatePage,
    previewSelectedFile,
    previewLoading,
    previewPages.length,
  ]);

  // 正式草稿步骤：读取当前页的 AI 多候选。生成过程中每完成一页
  // （draftSvgs 更新）就刷新当前页候选，实现"生成一页即可选"。
  useEffect(() => {
    const pageNo = selectedDraftSlide?.page;
    if (!job?.id || viewStep !== 3 || !pageNo) {
      if (viewStep !== 3) setFormalCandidates(null);
      return;
    }
    let cancelled = false;
    setFormalCandidateLoading(true);
    void pptExtensionApi
      .getPageCandidates(job.id, pageNo)
      .then((data) => {
        if (!cancelled) setFormalCandidates(data);
      })
      .catch(() => {
        if (!cancelled) setFormalCandidates(null);
      })
      .finally(() => {
        if (!cancelled) setFormalCandidateLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [job?.id, viewStep, selectedDraftSlide?.page, draftSvgs]);
  const busy = running || creating || regenerating;
  const previewingFuture = viewStep > step;
  // 预览后续步骤时，隐藏会触发生成/导出的操作，避免误触
  // 预览后续步骤或生成进行中：大纲编辑字段只读，避免与生成中的写盘冲突；
  // 仅浏览/切换页面不受影响。
  const previewLock = previewingFuture || running ? { disabled: true } : {};

  // 真实流程推进时，视图自动跟随到该步骤
  useEffect(() => {
    setViewStep(step);
  }, [step]);

  // 监听口播音频合成进度事件。
  useEffect(() => {
    let unlisten: UnlistenFn | null = null;
    let cancelled = false;
    void listen<WebAudioProgress>("ppt-web://audio", (event) => {
      if (currentJobIdRef.current && event.payload.jobId === currentJobIdRef.current) {
        setAudioProgress(event.payload);
      }
    }).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });
    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  }, []);

  // 按内容签名判断大纲是否真的改动（增页后删回不再误判为已修改）。
  useEffect(() => {
    if (!plan) return;
    if (planBaselineRef.current == null) return;
    recomputePlanDirty(plan);
  }, [plan]);

  // 进入「效果与模板」时按需读取模板预览（以磁盘 svg_preview 为准）。
  // 离开该步骤时清空标记：下次进入若状态为空会重新加载，避免 HMR/重挂载后
  // 预览状态丢失却因为“已加载过”而一直显示空白。
  useEffect(() => {
    if (!job?.id || viewStep !== 2) {
      previewAutoLoadedJob.current = null;
      return;
    }
    if (previewLoading || previewPages.length > 0) return;
    if (previewAutoLoadedJob.current === job.id) return;
    previewAutoLoadedJob.current = job.id;
    void loadPreview(job.id);
  }, [job?.id, viewStep, previewLoading, previewPages.length, loadPreview]);

  // 模板预览运行中：每 2 秒静默刷新磁盘页面，做到"生成一页展示一页"。
  useEffect(() => {
    if (!previewLoading || !job?.id || viewStep !== 2) return;
    const timer = window.setInterval(() => {
      void loadPreview(job.id, true);
    }, 2000);
    return () => window.clearInterval(timer);
  }, [previewLoading, job?.id, viewStep, loadPreview]);

  const chartOptions = useMemo(() => {
    // charts_index.json 的结构是 { meta, aliases, charts: { area_chart: {...}, ... } }
    const chartMap = chartMapOf(catalog?.charts);
    return Object.entries(chartMap).map(([id, meta]) => ({
      value: id,
      label: chartDisplayName(id, meta),
      description: chartDescription(id, meta),
    }));
  }, [catalog]);

  if (status && (!status.installed || !status.enabled || !status.supportsPpt)) {
    return (
      <div className="mx-auto max-w-3xl p-8">
        <Card>
          <Space direction="vertical" size="middle" className="w-full">
            <Typography.Title level={3} className="!mb-0">
              PPT 生成需要扩展包
            </Typography.Title>
            <Alert
              type={status.installed ? "warning" : "info"}
              showIcon
              message={
                status.installed
                  ? status.enabled
                    ? "当前扩展包不提供 PPT 引擎"
                    : "PPT 扩展包已禁用"
                  : "尚未安装 PPT 扩展包"
              }
              description="扩展包按需安装，主程序不会内置 Python 引擎。安装并启用后即可在此通过文档生成 PPT。"
            />
            <Space>
              <Button type="primary" onClick={() => navigate("/extensions")}>
                前往扩展管理
              </Button>
              <Button onClick={() => void loadStatus()}>重新检测</Button>
            </Space>
          </Space>
        </Card>
      </div>
    );
  }

  /** 草稿工作区：左侧文案页列表，右侧预览与编辑。
   * showPreview=false 时用于「制定大纲」：只编辑文案，不展示任何 SVG 预览。 */
  function renderDraftWorkspace({
    mode,
    emptyHint,
    showPreview = true,
    source = "formal",
  }: {
    mode: "preview" | "formal";
    emptyHint: string;
    showPreview?: boolean;
    /** 视觉来源：模板预览(svg_preview) 或 正式草稿(svg_output)。 */
    source?: "preview" | "formal";
  }) {
    // 大纲规划中优先展示快照（标题清单/逐页扩展），不必等最终 plan
    const slides =
      (creating || regenerating) && planningSlides.length > 0
        ? planningSlides
        : plan?.slides ?? [];
    const stateVerb = mode === "preview" ? "快速排版" : "正式生成";
    const fileOf = (page: number) => `P${String(page).padStart(2, "0")}.svg`;
    // 还没选页时默认展示第一页的大纲，生成过程中也能先看到文案内容
    const activeFile = selectedDraftFile ?? (slides[0] ? fileOf(slides[0].page) : null);
    const activeSlide = activeFile
      ? slides.find((slide) => fileOf(slide.page) === activeFile)
      : undefined;
    // 只有当前页文案改动/新增页时才隐藏该页预览；其他页继续显示。
    const activeDirty = activeSlide ? isSlideDirty(activeSlide) : planDirty;
    const svgMap = source === "preview" ? previewSvgs : draftSvgs;
    // 模板预览与正式草稿是两条独立链路：预览工作区只认预览引擎的加载/进度状态，
    // 不能显示正式 AI 渲染的 draftProgress / 页级候选 / 暂停按钮。
    const isFormal = mode === "formal";
    const workspaceRunning = isFormal ? running : previewLoading;
    const activeSvg =
      activeFile && !activeDirty ? svgMap[activeFile] : undefined;
    const activeRendering =
      (isFormal &&
        !!activeSlide &&
        running &&
        draftProgress?.page === activeSlide.page) ||
      // 单页重新生成同样视为本页正在渲染
      (!!activeSlide && regenPage === activeSlide.page);
    // 候选条：只展示"其他"版式（当前选中版式已经在预览区展示）。
    const activeCandidates =
      source === "preview" ? pageCandidates : formalCandidates;
    const candidateBusy =
      source === "preview" ? candidateLoading : formalCandidateLoading;
    const otherCandidates =
      activeCandidates?.candidates.filter(
        (candidate) => candidate.index !== activeCandidates.selected,
      ) ?? [];
    return (
      <div className="space-y-3">
        {workspaceRunning && (
          <>
            <Progress
              percent={
                isFormal && draftProgress && draftProgress.total > 0
                  ? Math.round((draftDoneCount / draftProgress.total) * 100)
                  : isFormal
                    ? progressPercent
                    : engineProgress
              }
              status="active"
            />
            {isFormal && draftProgress && (
              <Text type="secondary">
                {`${stateVerb}中：${draftDoneCount}/${draftProgress.total} · 当前 P${draftProgress.page} · 候选 ${draftProgress.candidateCount || "…"} · ${draftProgress.status}`}
              </Text>
            )}
            {mode === "formal" && formalMode !== "programmatic" && (
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  size="small"
                  icon={paused ? <Play size={13} /> : <Pause size={13} />}
                  onClick={() => void handleTogglePause()}
                >
                  {paused ? "继续生成" : "暂停"}
                </Button>
                <Text type="secondary" className="text-xs">
                  {paused
                    ? "已暂停：当前批次完成后停止推进，已完成页面保留"
                    : "暂停在当前批次（2 页）结束后生效"}
                </Text>
              </div>
            )}
          </>
        )}
        {!workspaceRunning && job && ["failed", "cancelled"].includes(job.status) && (
          <Alert
            type="error"
            showIcon
            message={`${mode === "preview" ? "预览" : "正式 PPT"}生成${
              job.status === "cancelled" ? "已取消" : "失败"
            }`}
            description={job.errorMessage ?? job.errorCode ?? "未知错误"}
          />
        )}
        {!workspaceRunning && (isFormal ? draftLoading : false) ? (
          <Text type="secondary">
            {isFormal ? "正在加载草稿页面…" : "正在加载模板预览…"}
          </Text>
        ) : slides.length === 0 ? (
          <Empty description="暂无文案大纲" />
        ) : (
          <div className="grid grid-cols-1 gap-4 lg:grid-cols-[280px_minmax(0,1fr)]">
            <div className="max-h-[640px] overflow-y-auto rounded border border-slate-200">
              {planDirty && (
                <div className="sticky top-0 z-[1] border-b border-amber-200 bg-amber-50 px-3 py-1.5 text-xs text-amber-700">
                  文案已修改：预览仍是旧内容，重新生成后更新
                </div>
              )}
              <List
                size="small"
                dataSource={slides}
                renderItem={(slide) => {
                  const file = `P${String(slide.page).padStart(2, "0")}.svg`;
                  const rendered =
                    !isSlideDirty(slide) && Boolean(svgMap[file]);
                  // 评分只属于已渲染且未改动的页面；新增页/改动后不继承旧评分。
                  const selectionEntry = rendered
                    ? pageSelection?.pages.find(
                        (item) => item.page === slide.page,
                      )
                    : undefined;
                  const score = selectionEntry?.score;
                  const scoreIssues = selectionEntry?.issues ?? [];
                  // 单页重新生成时同样显示忙碌（regenerating 优先于已渲染状态）。
                  const regenerating = regenPage === slide.page;
                  const rendering =
                    regenerating ||
                    (!rendered &&
                      isFormal &&
                      running &&
                      draftProgress?.page === slide.page);
                  const statusLabel = rendering
                    ? regenerating
                      ? "重新生成中"
                      : "渲染中"
                    : rendered
                      ? "已完成"
                      : "未开始";
                  return (
                    <List.Item
                      className={`cursor-pointer !px-3 ${
                        selectedDraftFile === file ? "bg-blue-50" : ""
                      }`}
                      onClick={() => {
                        manualDraftPickRef.current = true;
                        setSelectedDraftFile(file);
                      }}
                    >
                      <div className="flex w-full items-center gap-2">
                        {showPreview && (
                          <Tooltip title={statusLabel}>
                            {rendering ? (
                              <Loader2
                                size={15}
                                className="shrink-0 animate-spin text-blue-500"
                              />
                            ) : rendered ? (
                              <CheckCircle2
                                size={15}
                                className="shrink-0 text-emerald-500"
                              />
                            ) : (
                              <Circle
                                size={15}
                                className="shrink-0 text-slate-300"
                              />
                            )}
                          </Tooltip>
                        )}
                        <Tag color="blue">P{slide.page}</Tag>
                        {(slide.images?.length ?? 0) > 0 && (
                          <Tooltip title={`本页配图 ${slide.images?.length} 张`}>
                            <ImageIcon
                              size={14}
                              className="shrink-0 text-emerald-600"
                            />
                          </Tooltip>
                        )}
                        <div className="min-w-0 flex-1">
                          <Text
                            ellipsis={{ tooltip: slide.title }}
                            className="block"
                          >
                            {slide.title}
                          </Text>
                          <Text
                            type="secondary"
                            className="block text-xs"
                            ellipsis
                          >
                            {slide.coreMessage || (showPreview ? (rendered ? file : statusLabel) : "")}
                          </Text>
                        </div>
                        {showPreview && score != null && (
                          <Tooltip
                            placement="left"
                            title={
                              <div className="max-w-[300px]">
                                <div>评分：{score}</div>
                                <div className="mt-1">扣分原因</div>
                                {scoreIssues.length > 0 ? (
                                  <ul className="mt-1 list-disc space-y-1 pl-4">
                                    {scoreIssues.map((issue, issueIndex) => (
                                      <li key={`${issueIndex}-${issue}`}>
                                        <div>{issue}</div>
                                        <div className="text-xs text-slate-300">
                                          建议：{scoreSuggestion(issue)}
                                        </div>
                                      </li>
                                    ))}
                                  </ul>
                                ) : (
                                  <div className="mt-1 text-xs">
                                    暂无扣分原因（旧评分，重新生成此页可获取明细）
                                  </div>
                                )}
                                {(slide.evidence?.length ?? 0) > 0 && (
                                  <div className="mt-2">
                                    <div>内容应包含（evidence）</div>
                                    <ul className="mt-1 list-disc pl-4 text-xs">
                                      {slide.evidence?.map((item, itemIndex) => (
                                        <li key={`${itemIndex}-${item}`}>
                                          {item}
                                        </li>
                                      ))}
                                    </ul>
                                  </div>
                                )}
                              </div>
                            }
                          >
                            <span className="cursor-help">
                              <Tag
                                color={
                                  score >= 70
                                    ? "green"
                                    : score >= 55
                                      ? "gold"
                                      : "red"
                                }
                              >
                                {score}
                              </Tag>
                            </span>
                          </Tooltip>
                        )}
                      </div>
                    </List.Item>
                  );
                }}
              />
            </div>
            <div className="space-y-3">
              {showPreview && activeSlide ? (
                <>
                  {/* 页面预览（未渲染时占位） */}
                  {activeSvg ? (
                    <div className="flex min-h-[320px] items-center justify-center rounded border border-slate-200 bg-slate-50 p-2">
                      <img
                        src={svgDataUrl(activeSvg)}
                        alt="页面预览"
                        className="max-h-[420px] w-full object-contain"
                      />
                    </div>
                  ) : (
                    <div className="flex min-h-[220px] items-center justify-center rounded border border-dashed border-slate-300 bg-slate-50 p-4">
                      <Empty
                        image={Empty.PRESENTED_IMAGE_SIMPLE}
                        description={
                          activeRendering
                            ? "正在渲染本页…"
                            : workspaceRunning
                              ? isFormal
                                ? "等待渲染…"
                                : "正在生成模板预览…"
                              : activeDirty
                                ? "本页文案已修改，点击「重新生成此页」后更新"
                                : "页面预览尚未生成"
                        }
                      />
                    </div>
                  )}
                  {showPreview && otherCandidates.length > 0 && (
                    <div className="space-y-1.5">
                      <div className="text-xs text-slate-500">
                        其他版式候选（点击切换）
                      </div>
                      <div className="grid grid-cols-2 gap-2">
                        {otherCandidates.map((candidate) => (
                          <button
                            key={candidate.index}
                            type="button"
                            disabled={previewingFuture || candidateBusy}
                            onClick={() =>
                              source === "preview"
                                ? void handleSelectPreviewCandidate(candidate.index)
                                : void handleSelectFormalCandidate(candidate.index)
                            }
                            className="rounded border border-slate-200 p-1 text-left transition-colors hover:border-blue-400 disabled:cursor-not-allowed disabled:opacity-60"
                          >
                            <img
                              src={svgDataUrl(candidate.svg)}
                              alt={pageTypeLabel(candidate.label || candidate.motif)}
                              className="w-full rounded"
                            />
                            <div className="mt-1 truncate text-xs text-slate-600">
                              {pageTypeLabel(candidate.label || candidate.motif)}
                            </div>
                          </button>
                        ))}
                      </div>
                    </div>
                  )}
                  {mode === "formal" && !running && (
                    <div className="flex items-end gap-2 rounded-md border border-slate-200 px-3 py-2">
                      <Input.TextArea
                        className="min-w-0 flex-1"
                        rows={2}
                        value={inlineRegenText}
                        onChange={(e) => setInlineRegenText(e.target.value)}
                        disabled={previewingFuture}
                        placeholder="输入本页修改提示词，例如：突出对比数据、减少文字、换用时间轴结构…"
                      />
                      <Button
                        type="primary"
                        className="shrink-0"
                        icon={<Sparkles size={14} />}
                        loading={regenPage === activeSlide.page}
                        disabled={previewingFuture}
                        onClick={() => void handleInlineRegen(activeSlide)}
                      >
                        重新生成此页
                      </Button>
                    </div>
                  )}
                </>
              ) : showPreview ? (
                <Empty
                  description={
                    workspaceRunning
                      ? isFormal
                        ? "正在渲染正式草稿…"
                        : "正在生成模板预览…"
                      : emptyHint
                  }
                />
              ) : null}
              {selectedDraftSlide && !workspaceRunning && (
                <Card
                  size="small"
                  title={`编辑 P${selectedDraftSlide.page}`}
                  extra={
                    previewingFuture ? (
                      <Tag color="blue">只读预览</Tag>
                    ) : (
                      <Space size={4}>
                        {source === "formal" && (
                          <Tooltip title="用预览中修改的文案重新生成此页正式稿（先保存本页文案）">
                            <Button
                              size="small"
                              icon={<Sparkles size={14} />}
                              loading={regenPage === selectedDraftSlide.page}
                              onClick={() =>
                                void handleApplyPreviewToFormal(
                                  selectedDraftSlide,
                                )
                              }
                            >
                              由预览更新
                            </Button>
                          </Tooltip>
                        )}
                        <Tooltip title="在当前页之后新增一页">
                          <Button
                            icon={<Plus size={14} />}
                            size="small"
                            type="text"
                            onClick={() =>
                              addSlide(selectedDraftIndex)
                            }
                          />
                        </Tooltip>
                        <Tooltip title="上移">
                          <Button
                            size="small"
                            type="text"
                            icon={<ArrowUp size={14} />}
                            disabled={selectedDraftIndex <= 0}
                            onClick={() => moveSlide(selectedDraftIndex, -1)}
                          />
                        </Tooltip>
                        <Tooltip title="下移">
                          <Button
                            size="small"
                            type="text"
                            icon={<ArrowDown size={14} />}
                            disabled={
                              !plan ||
                              selectedDraftIndex >= plan.slides.length - 1
                            }
                            onClick={() => moveSlide(selectedDraftIndex, 1)}
                          />
                        </Tooltip>
                        <Popconfirm
                          title="删除这一页？"
                          onConfirm={() => removeSlide(selectedDraftIndex)}
                          disabled={!!plan && plan.slides.length <= 1}
                        >
                          <Button
                            size="small"
                            type="text"
                            danger
                            icon={<Trash2 size={14} />}
                            disabled={!!plan && plan.slides.length <= 1}
                          />
                        </Popconfirm>
                      </Space>
                    )
                  }
                >
                  <Space direction="vertical" size="small" className="w-full">
                    <div>
                      <FieldLabel
                        label="页面标题"
                        tip="该页幻灯片的主标题，通常是一句结论或主题词。"
                      />
                      <Input
                        value={selectedDraftSlide.title}
                        {...previewLock}
                        onChange={(event) =>
                          updateSlide(selectedDraftIndex, {
                            title: event.target.value,
                          })
                        }
                        placeholder="例如：技术演进路线"
                      />
                    </div>
                    <div>
                      <FieldLabel
                        label="核心信息 / 副标题"
                        tip="一句话核心结论，用于补充主标题，常作为页面副标题或引语。"
                      />
                      <Input.TextArea
                        rows={2}
                        value={selectedDraftSlide.coreMessage}
                        {...previewLock}
                        onChange={(event) =>
                          updateSlide(selectedDraftIndex, {
                            coreMessage: event.target.value,
                          })
                        }
                        placeholder="例如：从规则驱动走向数据驱动"
                      />
                    </div>
                    <div>
                      <FieldLabel
                        label="要点（每行一条）"
                        tip="页面正文要点，建议 3–6 条短句；每行一条，空行会被忽略。"
                      />
                      <Input.TextArea
                        rows={4}
                        value={selectedDraftSlide.bullets.join("\n")}
                        {...previewLock}
                        onChange={(event) =>
                          updateSlide(selectedDraftIndex, {
                            bullets: event.target.value
                              .split("\n")
                              .map((value) => value.trim())
                              .filter(Boolean),
                          })
                        }
                        placeholder={"第一行一条要点\n第二条要点\n第三条要点"}
                      />
                    </div>
                    <div>
                      <FieldLabel
                        label="演讲备注（PPT）"
                        tip="写入 PPT 的演讲者备注；同时也是口播稿的默认来源。"
                      />
                      <Input.TextArea
                        rows={2}
                        value={selectedDraftSlide.speakerNote ?? ""}
                        {...previewLock}
                        onChange={(event) =>
                          updateSlide(selectedDraftIndex, {
                            speakerNote: event.target.value,
                          })
                        }
                        placeholder="例如：这页先讲输入边界，再说明三项输出…"
                      />
                    </div>
                    {(source === "preview" || mode === "formal") && (
                    <div>
                      <FieldLabel
                        label="语音讲稿（每行一步，可编辑）"
                        tip="驱动本页语音合成/视频口播；留空则按上方演讲备注自动拆分。"
                      />
                      <Input.TextArea
                        rows={3}
                        value={effectiveNarrationText(selectedDraftSlide).join(
                          "\n",
                        )}
                        {...previewLock}
                        onChange={(event) =>
                          updateSlide(selectedDraftIndex, {
                            narrations: event.target.value
                              .split("\n")
                              .map((value) => value.trim())
                              .filter(Boolean),
                          })
                        }
                        placeholder={"第一句口播\n第二句口播\n（留空则按上方演讲备注自动拆分）"}
                      />
                      <Space size={8} className="mt-1" wrap>
                        <Button
                          size="small"
                          disabled={
                            previewingFuture ||
                            !(selectedDraftSlide.speakerNote ?? "").trim()
                          }
                          onClick={() =>
                            updateSlide(selectedDraftIndex, {
                              narrations: splitNarrationSentences(
                                selectedDraftSlide.speakerNote ?? "",
                              ),
                            })
                          }
                        >
                          按演讲备注拆分
                        </Button>
                        <Text type="secondary" className="text-xs">
                          {effectiveNarrationText(selectedDraftSlide).length} 步 · 约{" "}
                          {effectiveNarrationText(selectedDraftSlide).reduce(
                            (sum, text) => sum + estimateSpeechSeconds(text),
                            0,
                          )}{" "}
                          秒
                        </Text>
                      </Space>
                    </div>
                    )}
                    <div>
                      <FieldLabel
                        label="本页配图"
                        tip="为本页添加用户配图；生成时会自动选择全幅、分栏或网格版式，导出时嵌入 PPT。"
                      />
                      <div className="flex flex-wrap items-center gap-2">
                        {(selectedDraftSlide.images ?? []).map((name) => {
                          const asset = jobImages.find(
                            (item) => item.filename === name,
                          );
                          return (
                            <div
                              key={name}
                              className="group relative h-20 w-28 overflow-hidden rounded border border-slate-200 bg-slate-100"
                            >
                              {asset?.previewDataUrl ? (
                                <img
                                  src={asset.previewDataUrl}
                                  alt={name}
                                  className="h-full w-full object-cover"
                                />
                              ) : (
                                <div className="flex h-full items-center justify-center text-slate-400">
                                  <ImageIcon size={18} />
                                </div>
                              )}
                              <button
                                type="button"
                                title="删除本页该配图"
                                aria-label="删除本页该配图"
                                disabled={previewingFuture}
                                onClick={() =>
                                  void handleRemoveSlideImage(
                                    selectedDraftSlide.page,
                                    name,
                                  )
                                }
                                className="absolute right-1 top-1 z-10 flex h-6 w-6 items-center justify-center rounded-full bg-red-500 text-white shadow-md transition hover:bg-red-600 disabled:cursor-not-allowed disabled:opacity-50"
                              >
                                <Trash2 size={13} />
                              </button>
                            </div>
                          );
                        })}
                        {job && jobImages.length > 0 ? (
                          <Button
                            size="small"
                            icon={<Plus size={14} />}
                            disabled={previewingFuture}
                            onClick={() =>
                              setImagePickerPage(selectedDraftSlide.page)
                            }
                          >
                            添加配图
                          </Button>
                        ) : (
                          <Text type="secondary" className="text-xs">
                            先在步骤 0 添加配图
                          </Text>
                        )}
                      </div>
                    </div>
                    {selectedDraftSlide.chart && (
                      <Tag color="purple">
                        图表：{selectedDraftSlide.chart.type} ·{" "}
                        {selectedDraftSlide.chart.categories.length} 类
                      </Tag>
                    )}
                    <Text type="secondary" className="text-xs">
                      {showPreview
                        ? "修改文案后，点击「重新生成此页」刷新；第一版不支持 SVG 元素拖拽。"
                        : "修改文案或页序后，进入下一步生成时会使用最新内容。"}
                    </Text>
                  </Space>
                </Card>
              )}
            </div>
          </div>
        )}
      </div>
    );
  }

  type SourceRow =
    | { key: string; kind: "source"; source: PptSourceMeta }
    | { key: string; kind: "manual" };
  const sourceRows: SourceRow[] = [
    ...restoredSources.map((source) => ({
      key: `source-${source.path ?? source.id}`,
      kind: "source" as const,
      source,
    })),
    ...(job && manualPath ? [{ key: "manual", kind: "manual" as const }] : []),
  ];

  const displayImages: PptImageCardItem[] = job
    ? jobImages.map((item) => ({
        id: item.id,
        filename: item.filename,
        originalName: item.originalName,
        width: item.width,
        height: item.height,
        bytes: item.bytes,
        caption: item.caption,
        source: item.source,
        tags: item.tags,
        page: item.page,
        previewDataUrl: item.previewDataUrl,
      }))
    : localImages.map((item) => ({
        id: item.path,
        filename: item.filename,
        originalName: item.filename,
        width: item.width,
        height: item.height,
        bytes: item.bytes,
        caption: item.caption ?? "",
        page: item.page,
        previewDataUrl: item.dataUrl,
      }));

  const totalDraftPages = plan?.slides.length ?? 0;
  const hasAnyFormalDraft = draftDoneCount > 0;
  // 清除草稿同时覆盖模板预览与正式草稿，因此预览页也算“有草稿”。
  const allDraftsDone =
    totalDraftPages > 0 && draftDoneCount >= totalDraftPages;
  const draftPrimaryLabel = running
    ? "生成中"
    : job?.status === "paused"
      ? "继续生成"
      : !hasAnyFormalDraft
        ? "开始生成"
        : allDraftsDone
          ? "已全部生成"
          : "继续生成";

  const stepItems: StepRailItem[] = [
    {
      title: PPT_STEP_TITLES[0],
      tip: PPT_STEP_META[0].tip,
      description: `${
        displaySelectedCount > 0
          ? `已选 ${displaySelectedCount} 项素材`
          : "选择文档 / 填写标题"
      }${displayImages.length > 0 ? ` · ${displayImages.length} 张配图` : ""}`,
    },
    {
      title: PPT_STEP_TITLES[1],
      tip: PPT_STEP_META[1].tip,
      description: plan
        ? `${plan.slides.length} 页大纲`
        : "生成并确认大纲",
    },
    {
      title: PPT_STEP_TITLES[2],
      tip: PPT_STEP_META[2].tip,
      description: previewLoading
        ? "正在生成模板预览"
        : previewStale
          ? "模板已改，需重新预览"
          : pendingLayoutId !== layoutId
            ? `待应用：${pendingLayoutLabel || "中性"}`
            : previewPages.length > 0
              ? `${previewPages.length} 页模板预览`
              : selectedLayoutLabel
                ? `版式：${selectedLayoutLabel}`
                : "选模板并生成预览",
    },
    {
      title: PPT_STEP_TITLES[3],
      tip: PPT_STEP_META[3].tip,
      description: formalized
        ? "正式草稿已生成，可预览后导出"
        : running
          ? "正在渲染正式草稿"
          : "生成并确认正式草稿",
    },
    {
      title: PPT_STEP_TITLES[4],
      tip: PPT_STEP_META[4].tip,
      description:
        job?.status === "succeeded" && job.stage === "done"
          ? "已导出"
          : "导出可编辑 PPTX",
    },
  ];

  return (
    // /ppt 走 ModuleViewFrame 的 fullscreen 布局（正文容器 overflow:hidden），
    // 主区独立滚动，右侧步骤列常驻。
    <div className="flex h-full w-full">
    <main className="min-w-0 flex-1 overflow-y-auto">
    <div className="mx-auto max-w-6xl p-6">
      {status?.platformCompatible === false && (
        <Alert
          className="mb-4"
          type="error"
          showIcon
          message="当前平台与扩展包不兼容"
          description={`扩展包支持的平台与当前平台 ${status.platform ?? ""} 不匹配，请安装对应平台的扩展包。`}
        />
      )}

      {status?.win7 && (
        <Alert
          className="mb-4"
          type="warning"
          showIcon
          message="检测到 Windows 7"
          description={
            status.embeddedPython
              ? "当前扩展包使用内嵌 Python。请先在目标机器上实测 Python 3.10+ 是否可运行；官方 CPython 3.10+ 不支持 Win7。"
              : "当前扩展包使用系统 Python。Win7 上请改用可在该平台运行的 Python 3.8.10 内嵌构建，或暂时不启用 PPT 生成。"
          }
        />
      )}

      {jobWarnings.length > 0 && (
        <Alert
          className="mb-4"
          type="warning"
          showIcon
          closable
          message="素材/理解阶段发生内容截断或降级"
          description={
            <ul className="list-disc space-y-1 pl-4">
              {jobWarnings.map((warning) => (
                <li key={warning}>{warning}</li>
              ))}
            </ul>
          }
        />
      )}

      {!inTauri && (
        <Alert
          className="mb-4"
          type="info"
          showIcon
          message="浏览器预览模式"
          description="当前页面运行在浏览器中，PPT 扩展与本地数据接口不可用，界面仅用于查看布局与导航。"
        />
      )}

      {running && step <= 1 && planProgress && (
        <Alert
          className="mb-4"
          type="info"
          showIcon
          message={planProgress.message}
          description={
            planProgress.total > 0
              ? `进度 ${planProgress.current}/${planProgress.total} · 阶段 ${planProgress.stage}`
              : `阶段：${planProgress.stage}`
          }
        />
      )}

      {viewStep === 0 && (
      <div className="space-y-4">
        <Card
          title={
            <StepTitle
              title="PPT设置"
              tip="先选择素材后，系统会自动识别并填充 PPT 标题与汇报对象。"
            />
          }
          extra={
            <ModelPicker
              models={models}
              value={modelId}
              onChange={setModelId}
              disabled={busy}
            />
          }
        >
          <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
            <div>
              <FieldLabel
                label="PPT 标题"
                tip="作为主题参与大纲规划，同时用于导出文件名。"
              />
              <Input
                value={title}
                onChange={(e) => {
                  titleTouched.current = true;
                  setTitle(e.target.value);
                }}
                placeholder="例如：技术研究及发展趋势分析"
              />
              {suggestingMeta && (
                <Text type="secondary" className="mt-1 block text-xs">
                  AI 正在根据素材识别标题与汇报对象…
                </Text>
              )}
            </div>
            <div>
              <FieldLabel
                label="汇报对象"
                tip="告诉 AI 讲给谁听，会影响内容深度与语气。"
              />
              <Input
                value={audience}
                onChange={(e) => {
                  audienceTouched.current = true;
                  setAudience(e.target.value);
                }}
                placeholder="例如：本科教学、企业客户、技术评审"
              />
            </div>
            <div>
              <Text className="mb-1 block">语言</Text>
              <Select
                className="w-full"
                value={language}
                onChange={setLanguage}
                options={[
                  { value: "zh-CN", label: "简体中文" },
                  { value: "en-US", label: "English" },
                ]}
              />
            </div>
            <div className="md:col-span-3">
              <FieldLabel
                label="生成要求（结构 / 风格）"
                tip="仅作为规划指令使用，不参与素材理解：只约束大纲结构与风格，不替代素材内容。"
              />
              <div className="flex items-end gap-3">
                <Input.TextArea
                  className="min-w-0 flex-1"
                  rows={2}
                  value={extraRequirements}
                  onChange={(e) => setExtraRequirements(e.target.value)}
                  placeholder="例如：偏重工艺流程图、少用文字；只约束大纲结构与风格，不替代素材内容"
                />
                <Tooltip
                  title={!job ? "生成大纲后可理解素材" : undefined}
                  placement="topRight"
                >
                  <Button
                    className="shrink-0 font-medium"
                    type={job ? "primary" : "default"}
                    size="large"
                    icon={<Sparkles size={16} />}
                    loading={understandingLoading}
                    disabled={running}
                    onClick={() =>
                      void handleUnderstand(Boolean(understanding.trim()))
                    }
                  >
                    理解素材
                  </Button>
                </Tooltip>
              </div>
            </div>
          </div>
        </Card>
        <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <Card
          title={`素材来源（已选 ${displaySelectedCount} 项）`}
          extra={
            <Text type="secondary">
              {showRestoredSources ? (
                <span>
                  历史素材 {restoredSources.length} 项 · 约{" "}
                  {restoredSourceChars.toLocaleString()} 字（只读）
                </span>
              ) : (
                <>
                  {selectedChars > 0
                    ? `文档约 ${selectedChars.toLocaleString()} 字符`
                    : ""}
                  {localSources.length > 0
                    ? `${selectedChars > 0 ? " · " : ""}本地文件 ${localSources.length} 个（生成时读取）`
                    : ""}
                </>
              )}
            </Text>
          }
        >
          <div className="mb-3 flex items-center gap-2">
            <Input.Search
              allowClear
              loading={searching}
              placeholder="搜索文档"
              value={searchKeyword}
              onChange={(e) => {
                setSearchKeyword(e.target.value);
                setDocPage(1);
              }}
              className="min-w-0 max-w-[320px] flex-1"
            />
            <Button
              icon={<FilePlus2 size={14} />}
              onClick={() => void addLocalFiles()}
              className="shrink-0"
            >
              添加本地文件
            </Button>
          </div>

          <List
            size="small"
            loading={searching}
            dataSource={documents}
            locale={{
              emptyText: (
                <Empty
                  image={Empty.PRESENTED_IMAGE_SIMPLE}
                  description={
                    searchKeyword.trim() ? "没有匹配的文档" : "暂无文档"
                  }
                />
              ),
            }}
            className="max-h-[260px] overflow-y-auto"
            renderItem={(note) => {
              const added =
                selectedNoteIds.has(note.id) ||
                restoredSources.some((source) => source.id === note.id);
              const encrypted = note.is_encrypted;
              return (
                <List.Item
                  className="!px-1"
                  actions={[
                    <Tooltip
                      key="add"
                      title={
                        encrypted
                          ? "已加密，无法添加"
                          : added
                            ? "已添加"
                            : "添加到素材源"
                      }
                    >
                      <span>
                        <Button
                          size="small"
                          type="text"
                          aria-label="添加到素材源"
                          icon={<ChevronRight size={16} />}
                          disabled={added || encrypted}
                          onClick={() => addNoteSource(note)}
                        />
                      </span>
                    </Tooltip>,
                  ]}
                >
                  <List.Item.Meta
                    avatar={<FileText size={16} className="text-blue-600" />}
                    title={
                      <div className="flex min-w-0 items-center gap-1">
                        <Text
                          className="min-w-0 flex-1"
                          style={{ maxWidth: "100%" }}
                          ellipsis={{ tooltip: note.title || "无标题" }}
                        >
                          {note.title || "无标题"}
                        </Text>
                        {note.folder_id != null && (
                          <Tag className="shrink-0">
                            {folderName.get(note.folder_id) ?? "文件夹"}
                          </Tag>
                        )}
                        {encrypted && (
                          <Tag color="red" className="shrink-0">
                            已加密
                          </Tag>
                        )}
                      </div>
                    }
                    description={
                      <Text type="secondary" className="text-xs">
                        {note.word_count ?? note.content.length} 字 ·{" "}
                        {note.updated_at?.slice(0, 16).replace("T", " ") ?? ""}
                      </Text>
                    }
                  />
                </List.Item>
              );
            }}
          />

          <div className="mt-3 flex justify-center">
            <Pagination
              size="small"
              current={docPage}
              pageSize={PAGE_SIZE}
              total={docTotal}
              showSizeChanger={false}
              showTotal={(total) => `共 ${total} 篇`}
              onChange={(page) => setDocPage(page)}
            />
          </div>

        </Card>

        <Card title="素材源">
          <Space direction="vertical" size="middle" className="w-full">
            <div>
              <div className="mb-1 flex items-center justify-between gap-2">
                <Text>已选素材（{displaySelectedCount}）</Text>
                <Text type="secondary" className="text-xs">
                  {showRestoredSources
                    ? restoredSourceChars > 0
                      ? `约 ${restoredSourceChars.toLocaleString()} 字符（只读）`
                      : ""
                    : selectedChars > 0
                      ? `约 ${selectedChars.toLocaleString()} 字符`
                      : ""}
                </Text>
              </div>
              {displaySelectedCount === 0 ? (
                <Text type="secondary" className="text-xs">
                  从「素材来源」添加文档或本地文件
                </Text>
              ) : selectedCount === 0 ? null : (
                <div className="max-h-[160px] overflow-y-auto rounded-md border border-slate-200">
                  <List
                    size="small"
                    dataSource={[
                      ...selectedNotes.map((note) => ({
                        key: `note-${note.id}`,
                        title: note.title || "无标题",
                        tag: "文档",
                        detail: `${note.word_count ?? note.content.length} 字`,
                        onRemove: () => removeNoteSource(note.id),
                      })),
                      ...localSources.map((source) => ({
                        key: `file-${source.path}`,
                        title: source.title || baseName(source.path),
                        tag: sourceTypeLabel(source.sourceType),
                        detail: "",
                        onRemove: () => removeLocalSource(source.path),
                      })),
                    ]}
                    renderItem={(item) => (
                      <List.Item
                        className="!px-3"
                        actions={[
                          <Button
                            key="remove"
                            type="text"
                            danger
                            size="small"
                            icon={<Trash2 size={14} />}
                            onClick={item.onRemove}
                          />,
                        ]}
                      >
                        <div className="flex min-w-0 flex-1 items-center gap-1">
                          <FileText size={14} className="shrink-0 text-slate-500" />
                          <Text
                            className="min-w-0 flex-1"
                            style={{ maxWidth: "100%" }}
                            ellipsis={{ tooltip: item.title }}
                          >
                            {item.title}
                          </Text>
                          <Tag color="blue" className="shrink-0">
                            {item.tag}
                          </Tag>
                          {item.detail && (
                            <Text type="secondary" className="shrink-0 text-xs">
                              {item.detail}
                            </Text>
                          )}
                        </div>
                      </List.Item>
                    )}
                  />
                </div>
              )}
            </div>
            <div>
              <div className="mb-1 flex items-center justify-between gap-2">
                <Text type="secondary">
                  补充素材（可选，作为正文素材参与大纲）
                </Text>
                {job && (
                  <Button
                    size="small"
                    disabled={!manualText.trim() || running || previewingFuture}
                    onClick={() => void handleAppendManual()}
                  >
                    追加到作业
                  </Button>
                )}
              </div>
              <Input.TextArea
                rows={3}
                value={manualText}
                onChange={(e) => setManualText(e.target.value)}
                placeholder="粘贴需要纳入的正文/资料；会作为素材写入作业，与所选文档同等参与理解与规划"
              />
            </div>
            {job &&
              selectedNotes.length === 0 &&
              localSources.length === 0 &&
              (showRestoredSources || manualPath) && (
              <div className="rounded-md border border-slate-200 bg-slate-50 p-2">
                <Text type="secondary" className="mb-1 block text-xs">
                  历史作业素材（只读）
                </Text>
                <List
                  size="small"
                  rowKey={(row) => row.key}
                  dataSource={sourceRows}
                  renderItem={(row) =>
                    row.kind === "manual" ? (
                      <List.Item
                        className="!px-2 !py-1"
                        actions={[
                          <Tooltip key="view" title="查看补充素材">
                            <Button
                              size="small"
                              type="text"
                              aria-label="查看补充素材"
                              icon={<Eye size={14} />}
                              onClick={() => void openManualFile()}
                            />
                          </Tooltip>,
                          <Popconfirm
                            key="remove"
                            title="删除补充素材？"
                            description="将删除 manual.md，并让素材理解与草稿失效。"
                            onConfirm={() => void handleDeleteManual()}
                            disabled={running || previewingFuture}
                          >
                            <Button
                              size="small"
                              type="text"
                              danger
                              aria-label="删除补充素材"
                              icon={<Minus size={14} />}
                              disabled={running || previewingFuture}
                            />
                          </Popconfirm>,
                        ]}
                      >
                        <div className="flex w-full min-w-0 items-center gap-2">
                          <Tag color="purple">补充</Tag>
                          <Text ellipsis className="min-w-0 flex-1">
                            追加素材 manual.md
                          </Text>
                        </div>
                      </List.Item>
                    ) : (
                      <List.Item
                        className="!px-2 !py-1"
                        actions={[
                          <Tooltip key="view" title="查看素材文件">
                            <Button
                              size="small"
                              type="text"
                              aria-label="查看素材"
                              icon={<Eye size={14} />}
                              onClick={() => void openSourceItem(row.source)}
                            />
                          </Tooltip>,
                          <Tooltip key="remove" title="从作业素材中移除">
                            <Button
                              size="small"
                              type="text"
                              danger
                              disabled={running || previewingFuture}
                              aria-label="移除素材"
                              icon={<Minus size={14} />}
                              onClick={() =>
                                void handleRemoveRestoredSource(row.source)
                              }
                            />
                          </Tooltip>,
                        ]}
                      >
                        <div className="flex w-full min-w-0 items-center gap-2">
                          <Tag
                            color={row.source.id > 0 ? "blue" : "geekblue"}
                          >
                            {row.source.id > 0 ? "文档" : "本地文件"}
                          </Tag>
                          <Text ellipsis className="min-w-0 flex-1">
                            {row.source.title || "未命名素材"}
                          </Text>
                          <Text type="secondary" className="shrink-0 text-xs">
                            {(row.source.wordCount ?? 0).toLocaleString()} 字
                          </Text>
                        </div>
                      </List.Item>
                    )
                  }
                />
              </div>
            )}
            {job &&
              plan &&
              selectedNotes.length === 0 &&
              localSources.length === 0 &&
              !manualText.trim() && (
                <Alert
                  type="info"
                  showIcon
                  message="当前打开的是历史作业"
                  description={
                    understanding.trim() ? (
                      <span>
                        当前作业素材已提炼为{" "}
                        <Button
                          type="link"
                          size="small"
                          className="!h-auto !p-0 align-baseline"
                          onClick={() => void openUnderstandingFile(job.id)}
                        >
                          understanding.md
                        </Button>
                        ，生成大纲时会复用；素材变化后需再次理解。
                      </span>
                    ) : (
                      "当前作业尚未生成素材理解。"
                    )
                  }
                />
              )}
          </Space>
        </Card>
        </div>
        <Card
          title={
            <span className="flex items-center gap-1">
              {`配图素材（可选${displayImages.length > 0 ? ` · ${displayImages.length} 张` : ""}）`}
              <Tooltip title="配图素材使用说明">
                <Button
                  type="text"
                  size="small"
                  aria-label="配图素材使用说明"
                  className="!h-6 !min-w-6 !px-1 text-slate-500"
                  icon={<CircleHelp size={15} />}
                  onClick={() => setImageHelpOpen(true)}
                />
              </Tooltip>
            </span>
          }
          extra={
            <Space size={8} wrap>
              <Text type="secondary" className="hidden text-xs md:inline">
                PNG / JPG / WebP，单张 ≤20MB，最多 50 张
              </Text>
              <Button
                icon={<ImageIcon size={14} />}
                loading={imageBusy}
                disabled={running || previewingFuture}
                onClick={() => void handleAddImages()}
              >
                添加图片
              </Button>
              <Dropdown
                disabled={!job || running || previewingFuture}
                menu={{
                  items: [
                    {
                      key: "docx",
                      icon: <FilePlus2 size={14} />,
                      label: "从 Word 抽图",
                    },
                    {
                      key: "analyze",
                      icon: <Sparkles size={14} />,
                      label: analyzeBusy ? "AI 识别中…" : "AI 识别配图",
                      disabled: analyzeBusy || displayImages.length === 0,
                    },
                    {
                      key: "generate",
                      icon: <Wand2 size={14} />,
                      label: "AI 生成配图",
                    },
                    {
                      key: "search",
                      icon: <Search size={14} />,
                      label: "网络搜图",
                    },
                    {
                      key: "assign",
                      icon: <Sparkles size={14} />,
                      label: autoAssigning ? "正在分配…" : "自动分配页面",
                      disabled:
                        autoAssigning || displayImages.length === 0,
                    },
                  ],
                  onClick: ({ key }) => {
                    if (key === "docx") void handleExtractDocxImages();
                    if (key === "analyze") void handleAnalyzeImages();
                    if (key === "generate") openGenerateModal();
                    if (key === "search") openSearchModal();
                    if (key === "assign") void handleAutoAssignImages();
                  },
                }}
              >
                <Button>更多操作</Button>
              </Dropdown>
            </Space>
          }
        >
          {displayImages.length === 0 ? (
            <button
              type="button"
              disabled={running || previewingFuture}
              onClick={() => void handleAddImages()}
              className="flex w-full flex-col items-center justify-center gap-2 rounded-lg border border-dashed border-slate-300 bg-slate-50 px-4 py-8 text-center transition hover:border-blue-400 hover:bg-blue-50 disabled:cursor-not-allowed disabled:opacity-60"
            >
              <ImageIcon size={26} className="text-slate-400" />
              <span className="text-sm text-slate-600">
                点击选择图片，作为页面配图
              </span>
              <span className="text-xs text-slate-400">
                封面页会优先使用图片背景；内容页自动选择图文分栏或网格版式
              </span>
            </button>
          ) : (
            <div className="grid grid-cols-2 gap-3 sm:grid-cols-3 lg:grid-cols-4">
              {displayImages.map((item) => (
                <div
                  key={item.id}
                  className="group overflow-hidden rounded-lg border border-slate-200 bg-white"
                >
                  <div className="relative aspect-[4/3] bg-slate-100">
                    {item.previewDataUrl ? (
                      <img
                        src={item.previewDataUrl}
                        alt={item.filename}
                        className="h-full w-full object-cover"
                      />
                    ) : (
                      <div className="flex h-full items-center justify-center text-slate-400">
                        <ImageIcon size={22} />
                      </div>
                    )}
                    <div className="absolute right-1 top-1 opacity-0 transition group-hover:opacity-100">
                      <Popconfirm
                        title="删除这张配图？"
                        description="会同时从所有页面移除。"
                        onConfirm={() => void handleRemoveImage(item.id)}
                        disabled={running || previewingFuture}
                      >
                        <Button
                          size="small"
                          danger
                          icon={<Trash2 size={12} />}
                          disabled={running || previewingFuture}
                        />
                      </Popconfirm>
                    </div>
                  </div>
                  <div className="space-y-1 p-2">
                    <Text
                      className="block text-xs"
                      ellipsis={{
                        tooltip: item.originalName
                          ? `${item.originalName}（${item.filename}）`
                          : item.filename,
                      }}
                    >
                      {item.originalName || item.filename}
                    </Text>
                    <Text type="secondary" className="block text-[11px]">
                      {item.width}×{item.height} · {formatFileSize(item.bytes)}
                    </Text>
                    {(imageSourceLabel(item.source) ||
                      (item.tags?.length ?? 0) > 0) && (
                      <div className="flex flex-wrap gap-1">
                        {imageSourceLabel(item.source) && (
                          <Tag
                            className="!me-0 text-[10px]"
                            color={
                              item.source === "docx"
                                ? "blue"
                                : item.source === "ai"
                                  ? "purple"
                                  : "orange"
                            }
                          >
                            {imageSourceLabel(item.source)}
                          </Tag>
                        )}
                        {item.tags?.slice(0, 3).map((tag) => (
                          <Tag
                            key={tag}
                            className="!me-0 text-[10px]"
                            color="default"
                          >
                            {tag}
                          </Tag>
                        ))}
                      </div>
                    )}
                    <Input
                      key={item.caption}
                      size="small"
                      defaultValue={item.caption}
                      placeholder="图注（可选）"
                      maxLength={60}
                      disabled={running || previewingFuture}
                      onPressEnter={(event) =>
                        (event.target as HTMLInputElement).blur()
                      }
                      onBlur={(event) =>
                        void handleSaveImageCaption(
                          item.id,
                          event.target.value,
                        )
                      }
                    />
                    {job ? (
                      <Select
                        size="small"
                        className="w-full"
                        value={item.page ?? "none"}
                        disabled={running || previewingFuture}
                        onChange={(value) =>
                          void handleAssignImagePage(
                            item.id,
                            value === "none" ? null : Number(value),
                          )
                        }
                        options={[
                          { value: "none", label: "未分配" },
                          ...(plan?.slides ?? []).map((slide) => ({
                            value: slide.page,
                            label: `P${slide.page} ${slide.title || ""}`.slice(
                              0,
                              22,
                            ),
                          })),
                        ]}
                      />
                    ) : (
                      <Tag color="default" className="!me-0 text-[11px]">
                        生成大纲后分配页面
                      </Tag>
                    )}
                  </div>
                </div>
              ))}
              <button
                type="button"
                disabled={running || previewingFuture}
                onClick={() => void handleAddImages()}
                className="flex min-h-[140px] flex-col items-center justify-center gap-1 rounded-lg border border-dashed border-slate-300 bg-slate-50 text-slate-500 transition hover:border-blue-400 hover:bg-blue-50 disabled:cursor-not-allowed disabled:opacity-60"
              >
                <Plus size={18} />
                <span className="text-xs">添加图片</span>
              </button>
            </div>
          )}
        </Card>
        <StepLogPanel
          title="素材处理日志"
          lines={materialLogs}
          active={creating || regenerating || understandingLoading}
          emptyHint="等待素材处理日志…"
        />
      </div>
      )}

      {viewStep === 1 && (
        <Card
          className="mt-4"
          title={
            <StepTitle
              title={
                creating || regenerating
                  ? "大纲生成 · AI 逐页扩展"
                  : `制定大纲${plan ? `（${plan.slides.length} 页）` : ""}`
              }
              short={
                creating || regenerating
                  ? "AI 正在分块理解素材并逐页扩展，可随时暂停/继续"
                  : PPT_STEP_META[1].short
              }
              tip={PPT_STEP_META[1].tip}
            />
          }
          extra={
            <Space size={8} wrap>
              {previewingFuture && <Tag color="blue">只读预览</Tag>}
              <ModelPicker
                models={models}
                value={modelId}
                onChange={setModelId}
                disabled={busy}
              />
            </Space>
          }
        >
          <Space direction="vertical" size="middle" className="w-full">
            <div className="flex flex-wrap items-center gap-3 rounded-md border border-slate-200 px-3 py-2">
              <Text>目标页数</Text>
              <InputNumber
                min={1}
                max={40}
                value={slideCount}
                placeholder="自动"
                disabled={running || creating || regenerating}
                {...previewLock}
                onChange={(value) =>
                  setSlideCount(typeof value === "number" ? value : undefined)
                }
              />
              <Text type="secondary" className="text-xs">
                留空由 AI 决定；修改页数后重新生成
              </Text>
              <span className="flex-1" />
              {(creating || regenerating) && (
                <>
                  <Button
                    icon={planningPaused ? <Play size={14} /> : <Pause size={14} />}
                    disabled={!planningId}
                    onClick={() => void handleTogglePlanningPause()}
                  >
                    {planningPaused ? "继续大纲" : "暂停大纲"}
                  </Button>
                  <Button
                    danger
                    icon={<Square size={14} />}
                    onClick={() => void handleCancelPlanning()}
                  >
                    取消规划
                  </Button>
                </>
              )}
              <Button
                type="primary"
                size="large"
                icon={<Sparkles size={16} />}
                loading={regenerating || creating}
                disabled={running || previewingFuture}
                onClick={() => void handleRegenerateOutline()}
              >
                {job ? "重新生成大纲" : "生成大纲"}
              </Button>
            </div>
            {planDirty && (
              <Alert
                type="warning"
                showIcon
                message="文案已修改"
                description="下一步生成模板预览或正式 PPT 时会使用最新文案。"
              />
            )}
            {renderDraftWorkspace({
              mode: "preview",
              emptyHint:
                creating || regenerating
                  ? "正在生成大纲，页面会陆续出现在左侧列表…"
                  : "在左侧选择页面，右侧编辑标题与要点",
              showPreview: false,
            })}
            <StepLogPanel
              title="大纲生成日志"
              lines={planLogs}
              active={creating || regenerating}
              emptyHint="等待大纲日志…"
              progress={
                creating || regenerating
                  ? {
                      percent:
                        planProgress && planProgress.total > 0
                          ? Math.min(
                              100,
                              Math.round(
                                (planProgress.current / planProgress.total) *
                                  100,
                              ),
                            )
                          : 0,
                      message: planningPaused
                        ? "已暂停：当前阶段完成后停止推进"
                        : (planProgress?.message ??
                          "暂停在当前阶段/分块结束后生效"),
                    }
                  : null
              }
            />
          </Space>
        </Card>
      )}

      {viewStep === 2 && (
        <Card
          className="mt-4"
          title={
            <StepTitle
              title={
                (selectedLayoutLabel
                  ? `模板预览 · ${selectedLayoutLabel}`
                  : "模板预览 · 中性") +
                (pendingLayoutId !== layoutId
                  ? `　待应用：${pendingLayoutLabel || "中性"}`
                  : "")
              }
              short={PPT_STEP_META[2].short}
              tip={PPT_STEP_META[2].tip}
            />
          }
          extra={
            <Space size={8} wrap>
              {previewingFuture && <Tag color="blue">只读预览</Tag>}
              <ModelPicker
                models={models}
                value={modelId}
                onChange={setModelId}
                disabled={busy}
              />
            </Space>
          }
        >
          <div className="space-y-3">
            {/* 工具栏：模板下拉 + 应用此模板（位于图表模板之前） */}
            <div className="flex flex-wrap items-center gap-3 rounded-md border border-slate-200 px-3 py-2">
              <Text className="shrink-0 text-sm">页面模板</Text>
              <Select
                className="min-w-[225px] max-w-[315px]"
                listHeight={420}
                popupMatchSelectWidth={false}
                value={pendingLayoutId ?? ""}
                onChange={(value) =>
                  changeLayout(value ? String(value) : undefined)
                }
                disabled={running || previewingFuture}
                optionFilterProp="label"
                options={[
                  {
                    value: "",
                    label: "不使用模板（中性）",
                    description: "内置结构与配色",
                  },
                  ...layoutOptions.map((option) => ({
                    value: option.value,
                    label: option.label,
                    description: option.description,
                  })),
                ]}
                optionRender={(option) => {
                  const value = String(option.value ?? "");
                  const preview = layoutPreviews[value];
                  const description = (option.data as { description?: string })
                    .description;
                  return (
                    <div className="flex items-start gap-3 py-2">
                      <span className="flex h-24 w-40 shrink-0 items-center justify-center overflow-hidden rounded border border-slate-100 bg-slate-50">
                        {preview ? (
                          <img
                            src={svgDataUrl(preview)}
                            alt=""
                            className="h-full w-full object-contain"
                          />
                        ) : (
                          <span className="text-xs text-slate-400">
                            {value && previewFailed[value] ? "无图" : "…"}
                          </span>
                        )}
                      </span>
                      <span className="w-40 shrink-0">
                        <span className="block truncate text-sm text-slate-700">
                          {String(option.label)}
                        </span>
                        {description && (
                          <span className="mt-0.5 line-clamp-3 break-words text-xs text-slate-400">
                            {description}
                          </span>
                        )}
                      </span>
                    </div>
                  );
                }}
              />
              {pendingLayoutId !== layoutId ? (
                <Button
                  type="primary"
                  disabled={running || previewingFuture}
                  onClick={applyPendingLayout}
                >
                  应用此模板
                </Button>
              ) : (
                <Button disabled>已应用</Button>
              )}
              <Text className="shrink-0 text-sm">图表模板</Text>
              <Select
                mode="multiple"
                allowClear
                className="min-w-[180px] max-w-[320px] flex-1"
                placeholder={
                  chartOptions.length ? "选择图表模板（可选）" : "无图表索引"
                }
                options={chartOptions}
                value={chartIds}
                onChange={changeChartIds}
                disabled={running}
                optionFilterProp="label"
                optionRender={(option) => {
                  const data = option.data as {
                    label: string;
                    description?: string;
                  };
                  return (
                    <div className="py-0.5">
                      <div>{data.label}</div>
                      {data.description && (
                        <div className="text-xs text-slate-500">
                          {data.description}
                        </div>
                      )}
                    </div>
                  );
                }}
              />
              <Tooltip title="开启后优先用 python-pptx 生成可编辑图表；图表页可能不沿用版式模板">
                <span className="flex shrink-0 items-center gap-1 text-xs text-slate-500">
                  原生图表
                  <Switch
                    size="small"
                    checked={nativeCharts}
                    onChange={changeNativeCharts}
                    disabled={running || previewingFuture}
                  />
                </span>
              </Tooltip>
              <Button
                className="ml-auto"
                type="primary"
                size="large"
                icon={<Sparkles size={16} />}
                loading={previewLoading}
                disabled={previewingFuture || previewLoading || !job}
                onClick={() => void handleTemplatePreview()}
              >
                模板生成预览
              </Button>
            </div>

            {running && previewLoading && (
              <Alert
                type="info"
                showIcon
                message="模板预览与 AI 渲染正在并行执行"
                description="两者产物互不影响：预览写入 svg_preview，正式草稿写入 svg_output。"
              />
            )}

            {styleDirty && job && !running && (
              <Alert
                type="warning"
                showIcon
                message="模板或效果已修改"
                description="点击「模板生成预览」按新模板刷新；正式草稿需在下一步重新生成。"
              />
            )}

            {/* 与 AI渲染增强 一致：复用工作区（源=模板预览），含预览 + 逐页编辑 + 语音讲稿 */}
            {renderDraftWorkspace({
              mode: "preview",
              source: "preview",
              showPreview: true,
              emptyHint: "选择模板后点击「模板生成预览」查看效果",
            })}

          </div>
          <StepLogPanel
            title="模板预览日志"
            lines={previewLogs}
            active={previewLoading}
            emptyHint="等待引擎输出…"
          />
        </Card>
      )}

      {viewStep === 3 && (job || running || formalized) && (
        <Card
          className="mt-4"
          title={
            <StepTitle
              title="AI渲染增强"
              short={PPT_STEP_META[3].short}
              tip={PPT_STEP_META[3].tip}
            />
          }
          extra={
            <Space size={8} wrap>
              {previewingFuture && <Tag color="blue">只读预览</Tag>}
              <ModelPicker
                models={models}
                value={modelId}
                onChange={setModelId}
                disabled={busy}
              />
            </Space>
          }
        >
          <Space direction="vertical" size="middle" className="w-full">
            <div className="flex flex-wrap items-center gap-3 rounded-md border border-slate-200 px-3 py-2">
              <Text strong>生成方式</Text>
              <Segmented
                value={formalMode === "programmatic" ? "oneShot" : formalMode}
                disabled={running || previewingFuture}
                onChange={(value) =>
                  setFormalMode(value as PptDraftGenerationMode)
                }
                options={[
                  { label: "单候选页", value: "oneShot" },
                  { label: "三候选页", value: "bestOf" },
                ]}
              />
              <Text type="secondary" className="text-xs">
                {formalMode === "bestOf"
                  ? "每页最多生成 3 个候选，质量优先、耗时最长"
                  : "每页生成 1 个候选，速度与质量平衡"}
              </Text>
              {job?.status === "paused" && <Tag color="gold">已暂停</Tag>}
              <Text type="secondary" className="ml-auto text-xs">
                已完成 {draftDoneCount}/{totalDraftPages || "-"} 页
              </Text>
              <Button
                type="primary"
                size="large"
                icon={<Sparkles size={16} />}
                loading={running}
                disabled={
                  previewingFuture ||
                  (allDraftsDone && job?.status !== "paused")
                }
                onClick={() => void handleRenderFormal()}
              >
                {draftPrimaryLabel}
              </Button>
              <Popconfirm
                title="清除正式草稿？"
                description={
                  <div className="w-64 space-y-2">
                    <div>
                      只删除正式草稿（AI 渲染页）、候选与草稿指纹；
                      模板预览、素材、大纲与素材理解都会保留。
                    </div>
                    <Checkbox
                      checked={clearExportedPpt}
                      onChange={(event) =>
                        setClearExportedPpt(event.target.checked)
                      }
                    >
                      同时删除已导出的 PPT
                    </Checkbox>
                    <Checkbox
                      checked={clearWebOutput}
                      onChange={(event) =>
                        setClearWebOutput(event.target.checked)
                      }
                    >
                      同时删除网页演示/视频产物
                    </Checkbox>
                  </div>
                }
                okText="清除"
                cancelText="取消"
                okButtonProps={{ danger: true }}
                disabled={!hasAnyFormalDraft || running || previewingFuture}
                onConfirm={() => void handleClearDraft("formal")}
              >
                <Button
                  danger
                  size="large"
                  icon={<Trash2 size={16} />}
                  loading={clearingDraft}
                  disabled={!hasAnyFormalDraft || running || previewingFuture}
                >
                  清除正式草稿
                </Button>
              </Popconfirm>
            </div>
            {renderDraftWorkspace({
              mode: "formal",
              emptyHint: "选择生成方式后点击「开始生成」开始渲染",
            })}
            <StepLogPanel
              title="正式草稿日志"
              lines={formalLogs}
              active={running}
              emptyHint="等待引擎输出…"
            />
            {selectedDraftSlide && (
              <StepLogPanel
                title={`P${String(selectedDraftSlide.page).padStart(2, "0")} 本页日志`}
                lines={pageLogs[selectedDraftSlide.page] ?? []}
                active={regenPage === selectedDraftSlide.page}
                emptyHint="本页尚未单独重新生成过"
                maxHeight={160}
              />
            )}
          </Space>
        </Card>
      )}

      {viewStep === 3 && !(job || running || formalized) && (
        <StepPreviewPlaceholder
          step={3}
          description="先完成「设置与素材」并生成大纲；进入本步骤后选择生成方式，点击「开始生成」按正式模板逐页渲染草稿，确认后再进入导出。"
          hints={["选择生成方式", "正式模板逐页预览", "确认后进入导出"]}
        />
      )}

      {viewStep === 4 && (running || job) && (
        <Card
          className="mt-4"
          title="导出网页工程、音视频、PPTX文件"
          extra={
            <Space size={8}>
              <ModelPicker
                models={models}
                value={modelId}
                onChange={setModelId}
                disabled={busy}
              />
              <Segmented
                size="small"
                value={videoSource}
                onChange={(value) =>
                  setVideoSource(value as "formal" | "preview")
                }
                disabled={!job || previewingFuture || webLoading}
                options={[
                  {
                    value: "formal",
                    label: (
                      <Tooltip title="按正式草稿渲染网页/视频；需先在「AI渲染增强」生成正式草稿">
                        <span>正式草稿</span>
                      </Tooltip>
                    ),
                    disabled: !(
                      formalized || Object.keys(draftSvgs).length > 0
                    ),
                  },
                  {
                    value: "preview",
                    label: (
                      <Tooltip title="按模板预览稿渲染网页/视频；需先在「模板预览」生成预览">
                        <span>模板预览</span>
                      </Tooltip>
                    ),
                    disabled: previewPages.length === 0,
                  },
                ]}
              />
            </Space>
          }
        >
          <Space direction="vertical" size="small" className="w-full">
            <div className="flex flex-wrap items-center gap-2">
              <Text type="secondary" className="text-xs">
                按所选画面来源生成网页工程
              </Text>
              {webDeck && (
                <Space size={8} wrap>
                  <Tag color="blue">{webDeck.chapters.length} 章</Tag>
                  <Tag>
                    {webDeck.chapters.reduce(
                      (total, chapter) => total + chapter.steps,
                      0,
                    )}{" "}
                    步
                  </Tag>
                  <Tag>约 {formatClock(webDeck.totalSeconds)}</Tag>
                  {webDeck.visualSource === "formal" && (
                    <Tag color="green">按正式草稿渲染</Tag>
                  )}
                  {webDeck.visualSource === "preview" && (
                    <Tag color="gold">按预览稿渲染</Tag>
                  )}
                  {webDeck.animation?.enabled && (
                    <Tag color="blue">页内动画</Tag>
                  )}
                  {webDeck.capacity.truncated && (
                    <Tag color="orange">理解阶段有截断</Tag>
                  )}
                </Space>
              )}
              <Space size={8} wrap className="ml-auto">
                <Button
                  size="small"
                  icon={<Sparkles size={14} />}
                  loading={webLoading}
                  disabled={!job || previewingFuture}
                  onClick={() => void handlePrepareWeb()}
                >
                  生成网页工程
                </Button>
                <Tooltip title="打开自包含网页预览（视频帧渲染面）。自动播放：打开网页预览后按 A（或地址加 ?auto=1），按音频结束自动推进；按 ← → 手动切换。">
                  <Button
                    size="small"
                    type="primary"
                    style={{ width: 150 }}
                    icon={<Eye size={14} />}
                    disabled={!webDeck}
                    onClick={() => {
                      if (webDeck) void openPath(webDeck.files.previewPath);
                    }}
                  >
                    打开网页预览
                  </Button>
                </Tooltip>
              </Space>
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <Text type="secondary" className="text-xs">
                为网页工程和PPT添加语音
              </Text>
              <Text className="text-xs">音色</Text>
                  <Select
                    size="small"
                    allowClear
                    value={ttsVoice ?? undefined}
                    placeholder="系统默认"
                    style={{ minWidth: 220 }}
                    disabled={webAudioLoading || webVideoLoading}
                    onChange={(value) => {
                      const next = value ?? null;
                      setTtsVoice(next);
                      setWebAudio(null);
                      if (job) {
                        void pptWebApi
                          .setTtsConfig(job.id, next, ttsRate)
                          .catch(() => undefined);
                      }
                    }}
                    options={[
                      {
                        label: "本地（系统）",
                        options: ttsVoices
                          .filter(
                            (voice) =>
                              voice.enabled && voice.kind !== "online",
                          )
                          .map((voice) => ({
                            value: voice.name,
                            label: `${voice.name}（${voice.culture}）`,
                          })),
                      },
                      {
                        label: "在线（Edge 神经语音）",
                        options: ttsVoices
                          .filter(
                            (voice) =>
                              voice.enabled && voice.kind === "online",
                          )
                          .map((voice) => ({
                            value: voice.name,
                            label: `${voice.name}（${voice.culture}）`,
                          })),
                      },
                    ].filter((group) => group.options.length > 0)}
                  />
                  <Text className="text-xs">语速</Text>
                  <Select
                    size="small"
                    style={{ width: 92 }}
                    value={
                      ttsRate >= 5 ? "fast" : ttsRate >= 2 ? "slight" : "normal"
                    }
                    disabled={webAudioLoading || webVideoLoading}
                    onChange={(value) => {
                      const next =
                        value === "fast" ? 6 : value === "slight" ? 3 : 0;
                      setTtsRate(next);
                      setWebAudio(null);
                      if (job) {
                        void pptWebApi
                          .setTtsConfig(job.id, ttsVoice, next)
                          .catch(() => undefined);
                      }
                    }}
                    options={[
                      { value: "fast", label: "快" },
                      { value: "slight", label: "稍快" },
                      { value: "normal", label: "正常" },
                    ]}
                  />
                  <div className="ml-auto flex items-center gap-2">
                    <Button
                      size="small"
                      icon={<Play size={14} />}
                      loading={webAudioLoading}
                      disabled={webVideoLoading}
                      onClick={() => void handleSynthesizeAudio()}
                    >
                      合成口播音频
                    </Button>
                    <Tooltip title="把当前网页工程导出为 mp4；需已合成口播音频">
                      <Button
                        size="small"
                        type="primary"
                        style={{ width: 150 }}
                        icon={<Video size={14} />}
                        loading={webVideoLoading}
                        disabled={!webDeck}
                        onClick={() => void handleExportVideo()}
                      >
                        导出视频
                      </Button>
                    </Tooltip>
                  </div>
                </div>
                {webAudioLoading && (
                  <div className="space-y-1 rounded-md border border-slate-200 bg-slate-50 p-2">
                    <Progress
                      size="small"
                      percent={
                        audioProgress && audioProgress.total > 0
                          ? Math.round(
                              (audioProgress.done / audioProgress.total) * 100,
                            )
                          : 0
                      }
                      status={audioPaused ? "normal" : "active"}
                    />
                    <Text type="secondary" className="block text-xs">
                      {audioPaused ? "已暂停" : "正在合成口播音频"}：
                      {audioProgress
                        ? `${audioProgress.done}/${audioProgress.total}（成功 ${audioProgress.synthesized} · 跳过 ${audioProgress.skipped} · 失败 ${audioProgress.failed}）`
                        : "准备中…"}
                    </Text>
                    <Space size={8} wrap>
                      <Button
                        size="small"
                        icon={
                          audioPaused ? (
                            <Play size={14} />
                          ) : (
                            <Pause size={14} />
                          )
                        }
                        onClick={() => void handleTogglePauseAudio()}
                      >
                        {audioPaused ? "继续" : "暂停"}
                      </Button>
                      <Button
                        size="small"
                        danger
                        onClick={() => void handleCancelAudio()}
                      >
                        取消合成
                      </Button>
                    </Space>
                  </div>
                )}
                <div className="flex flex-wrap items-center gap-2">
                  <Text type="secondary" className="text-xs">
                    可直接导出PPTX文件，无需先建网页工程
                  </Text>
                  <Text className="shrink-0 text-xs">导出目录</Text>
                  <Space.Compact className="min-w-[240px] flex-1">
                    <Input
                      value={exportDir ?? ""}
                      readOnly
                      placeholder="默认保存在作业目录的 output/ 下"
                    />
                    <Button
                      icon={<FolderOpen size={14} />}
                      disabled={running || previewingFuture}
                      onClick={() => void pickExportDir()}
                    >
                      选择
                    </Button>
                  </Space.Compact>
                  <Tooltip title="导出时按 SVG 顶层分组依次入场。需要草稿包含 <g id> 分组：新生成的草稿会自动分组，旧草稿请重新生成后再启用。">
                    <span className="flex items-center gap-1 text-xs text-slate-500">
                      页内动画
                      <Switch
                        size="small"
                        checked={animationMode === "auto"}
                        onChange={(checked) => void changeAnimationMode(checked)}
                        disabled={running || previewingFuture}
                      />
                    </span>
                  </Tooltip>
                  <Button
                    size="small"
                    type="primary"
                    style={{ width: 150 }}
                    icon={<Download size={14} />}
                    disabled={
                      running ||
                      (previewingFuture &&
                        !(
                          videoSource === "preview" &&
                          previewPages.length > 0
                        ))
                    }
                    onClick={() => void handleExport()}
                  >
                    {job?.stage === "done" ? "重新导出 PPTX" : "导出 PPTX"}
                  </Button>
                </div>
                <Progress
                  percent={progressPercent}
                  status={
                    running
                      ? "active"
                      : job?.status === "failed"
                        ? "exception"
                        : "normal"
                  }
                />
                {webDeck && planDirty && (
                  <Alert
                    type="warning"
                    showIcon
                    message="大纲/口播已修改"
                    description="请重新生成网页工程，再合成音频/导出视频，避免内容不一致。"
                  />
                )}
                {webVideoLoading && (
                  <div className="space-y-1">
                    <Progress
                      size="small"
                      percent={videoProgress?.percent ?? 0}
                      status="active"
                    />
                    <Text type="secondary" className="block text-xs">
                      {videoProgress?.message ?? "正在导出视频…"}
                      {videoProgress?.durationSeconds
                        ? ` · 预计 ${formatClock(Math.round(videoProgress.durationSeconds))}`
                        : ""}
                    </Text>
                    <Button size="small" danger onClick={() => void handleCancelVideo()}>
                      取消导出
                    </Button>
                  </div>
                )}
                {webAudio && (
                  <Space size={8} wrap>
                    <Tag color="green">已合成 {webAudio.synthesized}</Tag>
                    <Tag>跳过 {webAudio.skipped}</Tag>
                    {webAudio.failed > 0 && (
                      <Tag color="red">失败 {webAudio.failed}</Tag>
                    )}
                    <Button
                      size="small"
                      onClick={() => void openPath(webAudio.directory)}
                    >
                      打开音频目录
                    </Button>
                  </Space>
                )}
                {webVideo && (
                  <Space size={8} wrap>
                    <Tag color="purple">
                      视频 {formatClock(Math.round(webVideo.durationSeconds))}
                    </Tag>
                    <Tag>{webVideo.frames} 帧</Tag>
                    <Button
                      size="small"
                      onClick={() => void openPath(webVideo.path)}
                    >
                      打开视频
                    </Button>
                    <Button
                      size="small"
                      onClick={() => void revealItemInDir(webVideo.path)}
                    >
                      在目录中显示
                    </Button>
                    {webVideo.exportedPath && (
                      <Button
                        size="small"
                        type="link"
                        onClick={() =>
                          void openPath(webVideo.exportedPath as string)
                        }
                      >
                        打开导出目录中的视频
                      </Button>
                    )}
                  </Space>
                )}
          </Space>
        </Card>
      )}

      {viewStep === 4 && (running || job) && (
        <Card className="mt-4" title="工程信息">
          <Space direction="vertical" size="small" className="w-full">
            {job?.projectPath ? (
              <div className="flex items-center gap-1">
                <Paragraph
                  className="!mb-0 !mr-0 min-w-0"
                  copyable={{ text: job.projectPath }}
                  type="secondary"
                >
                  工程目录：{job.projectPath}
                </Paragraph>
                <Tooltip title="打开工程目录">
                  <Button
                    size="small"
                    type="text"
                    icon={<FolderOpen size={14} />}
                    onClick={() => {
                      if (job?.projectPath)
                        void revealItemInDir(job.projectPath);
                    }}
                  />
                </Tooltip>
              </div>
            ) : (
              <Text type="secondary" className="block text-xs">
                工程目录将在生成后显示
              </Text>
            )}
            {webDeck && (
              <>
                <div className="flex items-center gap-1">
                  <Paragraph
                    className="!mb-0 !mr-0 min-w-0"
                    copyable={{ text: webDeck.files.directory }}
                    type="secondary"
                  >
                    网页工程目录：{webDeck.files.directory}
                  </Paragraph>
                  <Tooltip title="打开网页工程目录">
                    <Button
                      size="small"
                      type="text"
                      icon={<FolderOpen size={14} />}
                      onClick={() => void openPath(webDeck.files.directory)}
                    />
                  </Tooltip>
                </div>
                <div className="flex items-center gap-1">
                  <Paragraph
                    className="!mb-0 !mr-0 min-w-0"
                    copyable={{ text: webDeck.files.siteDirectory }}
                    type="secondary"
                  >
                    React 工程目录：{webDeck.files.siteDirectory}
                  </Paragraph>
                  <Tooltip title="打开 React 工程目录">
                    <Button
                      size="small"
                      type="text"
                      icon={<FolderOpen size={14} />}
                      onClick={() => void openPath(webDeck.files.siteDirectory)}
                    />
                  </Tooltip>
                </div>
              </>
            )}
            <StepLogPanel
              title="导出日志"
              lines={exportLogs}
              active={running && job?.stage === "exporting"}
              emptyHint="等待引擎输出…"
              maxHeight={240}
            />
          </Space>
        </Card>
      )}

      {viewStep === 4 && !(running || job) && (
        <StepPreviewPlaceholder
          step={4}
          description="正式草稿确认后可导出为可编辑 PPTX。这里显示导出进度、输出路径，以及打开 PPT / 工程目录的操作。"
          hints={["导出目录选择", "导出进度与日志", "打开 PPT / 工程目录"]}
        />
      )}

      <Drawer
        title="历史PPT作业"
        width={820}
        open={historyOpen}
        onClose={() => setHistoryOpen(false)}
        extra={
          <Button size="small" onClick={() => void handleCleanupJobs()}>
            清理旧作业
          </Button>
        }
      >
        <Table<PptJob>
          rowKey="id"
          size="small"
          loading={historyLoading}
          dataSource={history}
          pagination={{ pageSize: 10, hideOnSinglePage: true }}
          locale={{ emptyText: "暂无历史作业" }}
          columns={[
            {
              title: "标题",
              dataIndex: "title",
              render: (value: string, record) => (
                <div className="min-w-0">
                  <Text ellipsis={{ tooltip: value }}>{value}</Text>
                  {record.errorMessage && (
                    <Text type="danger" className="block text-xs">
                      {record.errorMessage}
                    </Text>
                  )}
                </div>
              ),
            },
            {
              title: "模板预览",
              width: 160,
              render: (_, record) => (
                <HistoryPreviewThumb
                  record={record}
                  onOpen={() => {
                    setHistoryOpen(false);
                    void resumeJob(record, { focusPreview: true });
                  }}
                />
              ),
            },
            {
              title: "状态",
              dataIndex: "status",
              width: 110,
              render: (value: string, record) =>
                jobStatusTag(value, record.stage),
            },
            {
              title: "创建时间",
              dataIndex: "createdAt",
              width: 150,
              render: (value: string) => value?.slice(0, 16).replace("T", " "),
            },
            {
              title: "操作",
              width: 390,
              render: (_, record) => (
                <Space size={4} wrap>
                  <Button
                    size="small"
                    onClick={() => void resumeJob(record)}
                  >
                    继续
                  </Button>
                  <Button
                    size="small"
                    onClick={() => {
                      setHistoryOpen(false);
                      void resumeJob(record, { focusPreview: true });
                    }}
                  >
                    查看预览
                  </Button>
                  <Button
                    size="small"
                    disabled={
                      record.stage !== "done" ||
                      (!record.finalPptxPath && !record.pptxPath)
                    }
                    onClick={() => {
                      const path = record.finalPptxPath ?? record.pptxPath;
                      if (path) void openPath(path);
                    }}
                  >
                    打开 PPT
                  </Button>
                  <Button
                    size="small"
                    disabled={!record.projectPath}
                    onClick={() => {
                      if (record.projectPath) void revealItemInDir(record.projectPath);
                    }}
                  >
                    工程目录
                  </Button>
                  <Button
                    size="small"
                    icon={<RotateCcw size={12} />}
                    onClick={() => void handleRetryJob(record.id)}
                  >
                    重试
                  </Button>
                  <Button
                    size="small"
                    icon={<Download size={12} />}
                    onClick={() => void handleDiagnostics(record.id)}
                  >
                    诊断
                  </Button>
                  <Popconfirm
                    title="删除该作业及工作目录？"
                    onConfirm={() => void handleDeleteJob(record.id)}
                  >
                    <Button size="small" danger icon={<Trash2 size={12} />}>
                      删除
                    </Button>
                  </Popconfirm>
                </Space>
              ),
            },
          ]}
        />
      </Drawer>

      <Modal
        open={regenPromptPage !== null}
        className="ppt-regen-modal"
        title={
          <div
            onMouseDown={beginRegenModalDrag}
            style={{ cursor: "move", userSelect: "none" }}
            title="按住标题可拖动窗口"
          >
            {regenPromptPage !== null
              ? `重新生成 P${regenPromptPage}`
              : "重新生成此页"}
          </div>
        }
        okText="重新生成"
        cancelText="取消"
        confirmLoading={regenPage !== null && regenPage === regenPromptPage}
        maskClosable={false}
        onOk={() => void handleConfirmRegenPrompt()}
        onCancel={() => {
          if (regenPage === regenPromptPage) return;
          setRegenPromptPage(null);
          resetRegenModalPosition();
        }}
        afterOpenChange={(open) => {
          if (!open) {
            resetRegenModalPosition();
            setRegenProgress(null);
          }
        }}
      >
        <Space direction="vertical" size="small" className="w-full">
          <Text type="secondary">
            可描述希望 AI 如何修改本页，例如“改成左右对比布局，突出转化率数据”或“减少文字，用三段流程箭头表达”。留空则按当前内容重新生成。
          </Text>
          <Input.TextArea
            rows={4}
            maxLength={500}
            showCount
            autoFocus
            value={regenInstruction}
            onChange={(event) => setRegenInstruction(event.target.value)}
            placeholder="例如：改成左右对比布局，左侧列问题，右侧列解决方案"
            disabled={regenPage !== null && regenPage === regenPromptPage}
          />
          {regenPromptPage !== null &&
            ((regenPage !== null && regenPage === regenPromptPage) ||
              regenProgress !== null) && (
              <div className="rounded border border-slate-200 bg-slate-50 p-3">
              <Progress
                size="small"
                status={
                  regenProgress?.status === "failed" ? "exception" : "active"
                }
                percent={
                  regenProgress && regenProgress.total > 0
                    ? Math.min(
                        100,
                        Math.round(
                          (regenProgress.current / regenProgress.total) * 100,
                        ),
                      )
                    : 0
                }
              />
              <Text type="secondary" className="mt-1 block text-xs">
                {regenProgress?.message ?? "正在准备重新生成…"}
              </Text>
            </div>
          )}
        </Space>
      </Modal>

      <Modal
        open={imagePickerPage !== null}
        title={
          imagePickerPage ? `为 P${imagePickerPage} 选择配图` : "选择配图"
        }
        footer={null}
        width={720}
        onCancel={() => setImagePickerPage(null)}
      >
        {(() => {
          const page = imagePickerPage;
          const slide = page
            ? plan?.slides.find((item) => item.page === page)
            : undefined;
          const used = new Set(slide?.images ?? []);
          const available = jobImages.filter(
            (item) => !used.has(item.filename),
          );
          if (available.length === 0) {
            return (
              <Empty
                image={Empty.PRESENTED_IMAGE_SIMPLE}
                description="没有可添加的配图，请先在步骤 0 添加"
              />
            );
          }
          return (
            <div className="grid grid-cols-2 gap-3 sm:grid-cols-3">
              {available.map((item) => (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => void handlePickSlideImage(item)}
                  className="overflow-hidden rounded-lg border border-slate-200 bg-white text-left transition hover:border-blue-400 hover:shadow"
                >
                  <div className="aspect-[4/3] bg-slate-100">
                    {item.previewDataUrl ? (
                      <img
                        src={item.previewDataUrl}
                        alt={item.filename}
                        className="h-full w-full object-cover"
                      />
                    ) : (
                      <div className="flex h-full items-center justify-center text-slate-400">
                        <ImageIcon size={20} />
                      </div>
                    )}
                  </div>
                  <div className="p-2">
                    <Text
                      className="block text-xs"
                      ellipsis={{
                        tooltip: item.originalName
                          ? `${item.originalName}（${item.filename}）`
                          : item.filename,
                      }}
                    >
                      {item.originalName || item.filename}
                    </Text>
                    <Text type="secondary" className="block text-[11px]">
                      {item.caption || `${item.width}×${item.height}`}
                    </Text>
                  </div>
                </button>
              ))}
            </div>
          );
        })()}
      </Modal>

      <Modal
        open={imageHelpOpen}
        title="配图素材使用说明"
        width={720}
        onCancel={() => setImageHelpOpen(false)}
        footer={
          <Button type="primary" onClick={() => setImageHelpOpen(false)}>
            知道了
          </Button>
        }
      >
        <div className="space-y-4 text-sm">
          <Alert
            type="info"
            showIcon
            message="基础配图不需要视觉模型"
            description="按文件名/图注分配页面只需文本模型；「AI 识别配图」需要支持视觉的模型，AI 生图与网络搜图需要对应的服务配置。"
          />

          <section>
            <div className="mb-1.5 font-medium text-slate-800">使用流程</div>
            <ol className="list-decimal space-y-1 pl-5 text-slate-600">
              <li>
                在步骤 0 点击「添加图片」，支持 PNG / JPG / WebP，单张
                ≤20MB，最多 50 张。
              </li>
              <li>
                在图片卡片里填写图注，例如「产品架构图：三层微服务架构」。
                图注和原始文件名是自动分配的主要依据。
              </li>
              <li>
                点击「生成大纲」后，规划 prompt 会带上配图清单，AI
                在合适的页面写入配图引用。
              </li>
              <li>
                生成后可用图片卡片的下拉框逐张指定页面，或点「自动分配」让
                AI 处理所有未绑定图片；手动绑定不会被覆盖。
              </li>
              <li>
                在步骤 1「本页配图」可逐页增删；配图页会优先使用全幅、分栏或网格图文版式。
              </li>
              <li>
                更多操作里还可以：从 Word 抽图、AI 识别配图、AI 生成配图、网络搜图。
              </li>
              <li>
                导出时图片会嵌入 PPTX 的媒体文件；修改配图后，对应页草稿会失效，需要重新生成该页。
              </li>
            </ol>
          </section>

          <section>
            <div className="mb-1.5 font-medium text-slate-800">
              提高 AI 分配准确率
            </div>
            <ul className="list-disc space-y-1 pl-5 text-slate-600">
              <li>图注写清「主体 + 用途」，不要只写“图片 1”。</li>
              <li>
                页标题或主题里出现相同关键词（如“架构”“现场”“对比”）时匹配更好。
              </li>
              <li>文件名尽量保留可读名称，例如「产品架构图.png」。</li>
              <li>分配不理想时手动指定，或修改图注后重新点「自动分配」。</li>
            </ul>
          </section>

          <section>
            <div className="mb-1.5 font-medium text-slate-800">常见情况</div>
            <div className="space-y-2 text-slate-600">
              <div className="rounded-md border border-slate-200 bg-slate-50 px-3 py-2">
                <span className="font-medium text-slate-700">AI 没有分配：</span>
                检查图注是否为空、页标题是否包含对应主题、模型是否可用；也可以手动绑定或点「自动分配」补漏。
              </div>
              <div className="rounded-md border border-slate-200 bg-slate-50 px-3 py-2">
                <span className="font-medium text-slate-700">显示未分配但页面已有图：</span>
                通常是大纲重新生成后尚未同步；点一次「自动分配」或在下拉框重新选择页面即可。
              </div>
              <div className="rounded-md border border-slate-200 bg-slate-50 px-3 py-2">
                <span className="font-medium text-slate-700">配图页没有更新：</span>
                配图变化会让该页草稿失效，请在步骤 3 点击「重新生成此页」。
              </div>
              <div className="rounded-md border border-slate-200 bg-slate-50 px-3 py-2">
                <span className="font-medium text-slate-700">想让 AI 理解图片内容：</span>
                在「更多操作 → AI 识别配图」中使用支持视觉的模型；不支持的模型会提示更换。
              </div>
            </div>
          </section>
        </div>
      </Modal>

      <Modal
        open={genOpen}
        title="AI 生成配图"
        width={560}
        confirmLoading={genBusy}
        okText="生成"
        onOk={() => void handleGenerateImage()}
        onCancel={() => setGenOpen(false)}
      >
        <Space direction="vertical" size="middle" className="w-full">
          <Alert
            type="warning"
            showIcon
            message="需要 Python 3.10+ 与生图 API Key"
            description="在扩展脚本目录或系统环境变量中配置 OPENAI_API_KEY / GEMINI_API_KEY；生成按张计费。"
          />
          <div>
            <Text className="mb-1 block">提示词</Text>
            <Input.TextArea
              rows={3}
              value={genPrompt}
              onChange={(event) => setGenPrompt(event.target.value)}
              placeholder="留空则根据页面标题与核心信息自动生成"
            />
          </div>
          <div className="grid grid-cols-2 gap-3">
            <div>
              <Text className="mb-1 block">绑定页面</Text>
              <Select
                allowClear
                className="w-full"
                placeholder="生成后不绑定"
                value={genPage ?? undefined}
                onChange={(value) => setGenPage(value ?? null)}
                options={(plan?.slides ?? []).map((slide) => ({
                  value: slide.page,
                  label: `P${slide.page} ${slide.title || ""}`.slice(0, 24),
                }))}
              />
            </div>
            <div>
              <Text className="mb-1 block">服务商</Text>
              <Select
                className="w-full"
                value={genBackend}
                onChange={setGenBackend}
                options={[
                  { value: "openai", label: "OpenAI" },
                  { value: "gemini", label: "Gemini" },
                  { value: "qwen", label: "通义千问" },
                  { value: "zhipu", label: "智谱" },
                ]}
              />
            </div>
            <div>
              <Text className="mb-1 block">比例</Text>
              <Select
                className="w-full"
                value={genAspect}
                onChange={setGenAspect}
                options={["16:9", "4:3", "1:1", "3:4", "9:16"].map(
                  (value) => ({ value, label: value }),
                )}
              />
            </div>
            <div>
              <Text className="mb-1 block">尺寸</Text>
              <Select
                className="w-full"
                value={genSize}
                onChange={setGenSize}
                options={["1K", "2K", "4K"].map((value) => ({
                  value,
                  label: value,
                }))}
              />
            </div>
          </div>
        </Space>
      </Modal>

      <Modal
        open={searchOpen}
        title="网络搜图"
        width={860}
        footer={null}
        onCancel={() => setSearchOpen(false)}
      >
        <Space direction="vertical" size="middle" className="w-full">
          <Alert
            type="info"
            showIcon
            message="只展示许可明确的图片"
            description="Openverse / Wikimedia 无需 Key；Pexels / Pixabay 需对应 API Key。需署名的图片会在导出时保留署名信息。"
          />
          <div className="flex flex-wrap items-end gap-2">
            <Input
              className="min-w-[220px] flex-1"
              value={searchQuery}
              onChange={(event) => setSearchQuery(event.target.value)}
              onPressEnter={() => void handleSearchImages()}
              placeholder="例如：海上风电 航拍"
            />
            <Select
              className="w-28"
              value={searchOrientation}
              onChange={setSearchOrientation}
              options={[
                { value: "landscape", label: "横图" },
                { value: "portrait", label: "竖图" },
                { value: "square", label: "方图" },
                { value: "any", label: "不限" },
              ]}
            />
            <Select
              className="w-32"
              allowClear
              placeholder="自动 provider"
              value={searchProvider}
              onChange={setSearchProvider}
              options={[
                { value: "openverse", label: "Openverse" },
                { value: "wikimedia", label: "Wikimedia" },
                { value: "pexels", label: "Pexels" },
                { value: "pixabay", label: "Pixabay" },
              ]}
            />
            <Button
              type="primary"
              icon={<Search size={14} />}
              loading={searchBusy}
              disabled={!searchQuery.trim()}
              onClick={() => void handleSearchImages()}
            >
              搜索
            </Button>
          </div>
          <div className="flex items-center gap-2">
            <Text type="secondary">插入到</Text>
            <Select
              className="w-56"
              allowClear
              placeholder="不绑定页面"
              value={searchPage ?? undefined}
              onChange={(value) => setSearchPage(value ?? null)}
              options={(plan?.slides ?? []).map((slide) => ({
                value: slide.page,
                label: `P${slide.page} ${slide.title || ""}`.slice(0, 24),
              }))}
            />
          </div>
          {searchResult ? (
            searchResult.candidates.length === 0 ? (
              <Empty
                image={Empty.PRESENTED_IMAGE_SIMPLE}
                description="没有可用的候选图片"
              />
            ) : (
              <div className="grid max-h-[420px] grid-cols-2 gap-3 overflow-y-auto sm:grid-cols-3">
                {searchResult.candidates.map((candidate) => (
                  <div
                    key={candidate.filename}
                    className="overflow-hidden rounded-lg border border-slate-200 bg-white"
                  >
                    <div className="aspect-[4/3] bg-slate-100">
                      {candidate.previewDataUrl ? (
                        <img
                          src={candidate.previewDataUrl}
                          alt={candidate.title || candidate.filename}
                          className="h-full w-full object-cover"
                        />
                      ) : (
                        <div className="flex h-full items-center justify-center text-slate-400">
                          <ImageIcon size={20} />
                        </div>
                      )}
                    </div>
                    <div className="space-y-1 p-2">
                      <Text
                        className="block text-xs"
                        ellipsis={{ tooltip: candidate.title }}
                      >
                        {candidate.title || candidate.filename}
                      </Text>
                      <Text type="secondary" className="block text-[11px]">
                        {candidate.provider}
                        {candidate.author ? ` · ${candidate.author}` : ""}
                      </Text>
                      <div className="flex items-center gap-1">
                        <Tag
                          className="!me-0 text-[10px]"
                          color={
                            candidate.licenseTier === "attribution-required"
                              ? "gold"
                              : "green"
                          }
                        >
                          {candidate.licenseTier === "attribution-required"
                            ? "需署名"
                            : "免署名"}
                        </Tag>
                        <Button
                          size="small"
                          type="primary"
                          loading={searchImporting === candidate.filename}
                          onClick={() =>
                            void handleImportSearchCandidate(candidate.filename)
                          }
                        >
                          插入
                        </Button>
                      </div>
                    </div>
                  </div>
                ))}
              </div>
            )
          ) : (
            <Empty
              image={Empty.PRESENTED_IMAGE_SIMPLE}
              description="输入关键词后搜索"
            />
          )}
        </Space>
      </Modal>

    </div>
    </main>
    <StepRail
      items={stepItems}
      current={step}
      viewStep={viewStep}
      onSelect={handleStepChange}
      onNewJob={handleNewJob}
      onOpenHistory={() => setHistoryOpen(true)}
      recentJobs={history.slice(0, 5)}
      currentJobId={job?.id}
      onOpenJob={(record) => {
        setHistoryOpen(false);
        void resumeJob(record);
      }}
    />
    </div>
  );
}
