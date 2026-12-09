/** 功能扩展包（Engine Pack）类型 */

export interface ExtensionPythonRuntime {
  min?: string | null;
  max?: string | null;
  path?: string | null;
}

export interface ExtensionRuntime {
  type: string;
  entry: string;
  protocol?: string | null;
  python?: ExtensionPythonRuntime | null;
}

export interface ExtensionManifest {
  schemaVersion: number;
  apiVersion: number;
  protocolVersion: number;
  id: string;
  name: string;
  version: string;
  kind: string;
  minAppVersion?: string | null;
  platforms: string[];
  runtime: ExtensionRuntime;
  permissions: string[];
  contributes: Record<string, unknown>;
  integrity?: { sha256?: string | null; signature?: string | null } | null;
}

export interface ExtensionVersionInfo {
  version: string;
  path: string;
  contentHash: string;
  isCurrent: boolean;
  installedAt: string;
}

export interface ExtensionInfo {
  id: string;
  name: string;
  version: string;
  kind: string;
  path: string;
  enabled: boolean;
  status: string;
  contentHash: string;
  permissions: string[];
  supportsPpt: boolean;
  installedAt: string;
  updatedAt: string;
  manifest: ExtensionManifest;
}

export interface ExtensionInspection {
  manifest: ExtensionManifest;
  compatible: boolean;
  reason?: string | null;
  fileCount: number;
  uncompressedBytes: number;
  contentHash: string;
  rootPrefix?: string | null;
}

export interface PptExtensionStatus {
  installed: boolean;
  enabled: boolean;
  version?: string | null;
  supportsPpt: boolean;
  path?: string;
  integrityOk?: boolean;
  platform?: string;
  platformCompatible?: boolean;
  win7?: boolean;
  apiVersion?: number;
  protocolVersion?: number;
  embeddedPython?: boolean;
}

export interface PptLocalFileSource {
  path: string;
  title: string;
  sourceType: string;
  text: string;
  wordCount: number;
}

export interface PptLocalFileInput {
  path: string;
  title: string;
  sourceType: string;
  text?: string;
}

export interface PptMetaSource {
  title: string;
  sourceType: string;
  excerpt: string;
}

/** 历史作业固化下来的素材条目（source_manifest.json）。 */
export interface PptSourceMeta {
  id: number;
  sourceType: string;
  title: string;
  wordCount: number;
  updatedAt: string;
  path?: string;
  originalChars?: number;
  truncated?: boolean;
}

export interface PptMetaSuggestion {
  title: string;
  audience: string;
}

/** 创建作业时的配图绑定。 */
export interface PptImageAssignmentInput {
  path: string;
  page?: number | null;
  caption?: string;
}

/** 作业配图资产（input/images_manifest.json）。 */
export interface PptImageAsset {
  id: string;
  filename: string;
  /** 用户原始文件名，用于自动分配与界面提示 */
  originalName?: string;
  width: number;
  height: number;
  bytes: number;
  caption: string;
  /** 来源：user / docx / ai / web */
  source?: string;
  sourceUrl?: string | null;
  author?: string | null;
  licenseName?: string | null;
  attributionText?: string | null;
  /** 视觉识别标签 */
  tags?: string[];
  suggestedPage?: number | null;
  page?: number | null;
  /** 缩略图 data URL，仅列表响应返回 */
  previewDataUrl?: string | null;
}

/** 网络搜图候选。 */
export interface PptSearchCandidate {
  filename: string;
  title: string;
  author: string;
  provider: string;
  sourcePageUrl: string;
  licenseName: string;
  licenseUrl: string;
  licenseTier: string;
  attributionText: string;
  width: number;
  height: number;
  previewDataUrl?: string | null;
}

/** 一次网络搜图结果。 */
export interface PptSearchResponse {
  searchId: string;
  targetFilename: string;
  candidates: PptSearchCandidate[];
}

/** 上传前的图片预览元信息。 */
export interface PptImagePreview {
  path: string;
  filename: string;
  width: number;
  height: number;
  bytes: number;
  dataUrl: string;
}

export interface PptJobInput {
  noteIds: number[];
  mountNoteIds: number[];
  localFiles: PptLocalFileInput[];
  manualText: string;
  title: string;
  audience: string;
  slideCount?: number | null;
  layoutId?: string | null;
  chartIds: string[];
  language?: string | null;
  extraRequirements?: string | null;
  exportDir?: string | null;
  modelId?: number | null;
  planningId?: string | null;
  timeoutSecs?: number | null;
  nativeCharts?: boolean | null;
  /** 步骤 0 选择、创建作业时一并导入的图片路径 */
  imagePaths?: string[];
  /** 图片与页面的初始绑定 */
  imageAssignments?: PptImageAssignmentInput[];
}

export interface PptChartData {
  type: string;
  categories: string[];
  series: Array<{ name: string; values: number[] }>;
}

export interface PptContentBlock {
  label: string;
  text: string;
  detail: string;
}

export interface PptSlide {
  page: number;
  title: string;
  coreMessage: string;
  bullets: string[];
  chart?: PptChartData | null;
  images?: string[];
  /** 页面主题，相邻页不重复 */
  pageTheme?: string;
  /** 本页一句话主张 */
  mainClaim?: string;
  /** 本页内容范围 */
  contentScope?: string;
  /** 结构化内容块 */
  contentBlocks?: PptContentBlock[];
  /** 来自素材的证据或事实 */
  evidence?: string[];
  /** timeline | category | compare | cause | process | none */
  relation?: string;
  /** cards | timeline | process | matrix | compare | highlight | summary */
  chartType?: string;
  /** anchor | dense | breathing | balanced */
  density?: string;
  /** 视觉意图说明 */
  visualIntent?: string;
  /** 演讲备注 */
  speakerNote?: string;
  /** 页面内节拍口播（每项一个 step） */
  narrations?: string[];
}

export interface PptPlan {
  title: string;
  slides: PptSlide[];
}

export type PptJobStage =
  | "style"
  | "outline_ready"
  | "rendering_draft"
  | "draft_ready"
  | "exporting"
  | "done";

export interface PptDraftPage {
  file: string;
  page: number;
  title: string;
}

export interface PptPageCandidateScore {
  score: number;
  issues: string[];
  /** 候选方向：structure / visual / narrative（程序化候选为空） */
  direction?: string | null;
  label?: string | null;
  note?: string | null;
}

export interface PptPageSelectionEntry {
  page: number;
  /** 被选中的候选序号（当前恒为 0，候选已按分数排序） */
  selected: number;
  score: number;
  issues: string[];
  candidates: PptPageCandidateScore[];
}

export interface PptPageSelection {
  pages: PptPageSelectionEntry[];
}

export interface PptPageCandidate {
  index: number;
  motif: string;
  /** 候选展示名：方向标签或 motif 的中文名 */
  label?: string | null;
  /** 候选差异说明 */
  note?: string | null;
  score: number;
  issues: string[];
  svg: string;
}

export interface PptPageCandidatesResponse {
  page: number;
  selected: number;
  candidates: PptPageCandidate[];
}

export interface PptPlanProgressEvent {
  jobId: string;
  stage: "understanding" | "planning" | "validating" | "repairing";
  current: number;
  total: number;
  message: string;
}

export type PptDraftGenerationMode = "bestOf" | "oneShot" | "programmatic";

/** 草稿产物类别：preview 写 svg_preview，formal 写 svg_output。 */
export type PptDraftKind = "preview" | "formal";

/** 页级草稿状态：以大纲/选项/SVG 指纹判定。 */
export type PptDraftPageStatus =
  | "ready"
  | "outline_changed"
  | "options_changed"
  | "missing";

export type PptDraftOverallStatus =
  | "fresh"
  | "order_stale"
  | "partial"
  | "stale"
  | "missing";

export interface PptDraftPageState {
  page: number;
  status: PptDraftPageStatus;
  message: string;
}

export interface PptDraftStatus {
  status: PptDraftOverallStatus;
  orderChanged: boolean;
  deckHash?: string | null;
  exportedDeckHash?: string | null;
  pages: PptDraftPageState[];
}

export interface PptDraftPageEvent {
  jobId: string;
  page: number;
  total: number;
  status: "generating" | "selected" | "reused" | "fallback" | "failed";
  score: number;
  candidateCount: number;
  issues: string[];
}

/** 单页按提示词重新生成时的候选进度。 */
export interface PptPageRegenEvent {
  jobId: string;
  page: number;
  current: number;
  total: number;
  status: "preparing" | "generating" | "scored" | "selected" | "failed";
  message: string;
}

/** 素材/理解阶段的截断与降级提示。 */
export interface PptJobWarnings {
  warnings: string[];
}

/** 网页演示（P0）容量信息。 */
export interface WebCapacity {
  understandingChars: number;
  understandingBudget: number;
  sourceChars: number;
  truncated: boolean;
}

/** 网页演示章节（章 = 页，默认 1 step）。 */
export interface WebChapterMeta {
  id: string;
  title: string;
  page: number;
  steps: number;
  estimatedSeconds: number;
  summary: string;
}

/** 文件位置；meta 等为相对 project/web/ 的路径。 */
export interface WebDeckFiles {
  directory: string;
  meta: string;
  /** 自包含网页预览（相对路径） */
  preview: string;
  /** 网页预览绝对路径，供“打开网页预览”使用 */
  previewPath: string;
  /** 主题 token */
  theme: string;
  tokens: string;
  /** 可运行 React 工程目录（绝对路径） */
  siteDirectory: string;
  /** 口播音频目录（绝对路径） */
  audioDirectory: string;
}

/** 口播音频合成结果。 */
export interface WebAudioResult {
  synthesized: number;
  skipped: number;
  failed: number;
  directory: string;
  warnings: string[];
  cancelled: boolean;
}

/** 口播音频合成进度事件（ppt-web://audio）。 */
export interface WebAudioProgress {
  jobId: string;
  done: number;
  total: number;
  synthesized: number;
  skipped: number;
  failed: number;
}

/** 网页演示视频导出结果。 */
export interface WebVideoResult {
  path: string;
  exportedPath?: string | null;
  frames: number;
  durationSeconds: number;
  warnings: string[];
}

/** 视频导出进度事件。 */
export interface WebVideoProgress {
  jobId: string;
  stage: string;
  current: number;
  total: number;
  percent: number;
  message: string;
  durationSeconds?: number | null;
}

/** 系统 TTS 音色。 */
export interface WebTtsVoice {
  name: string;
  culture: string;
  gender: string;
  age: string;
  enabled: boolean;
  /** local = 系统桌面 SAPI；online = Edge 神经语音。 */
  kind: "local" | "online";
}

/** 页内动画参数（与 PPT animations.json 同源）。 */
export interface WebAnimation {
  enabled: boolean;
  duration: number;
  stagger: number;
  effect: string;
}

/** 网页演示脚本元信息。 */
export interface WebDeckMeta {
  jobId: string;
  title: string;
  generatedAt: string;
  totalSeconds: number;
  chapters: WebChapterMeta[];
  warnings: string[];
  capacity: WebCapacity;
  /** formal / preview / none */
  visualSource: string;
  animation: WebAnimation;
  planHash?: string;
  files: WebDeckFiles;
}

export interface PptJob {
  id: string;
  extensionId: string;
  status: string;
  stage: PptJobStage | string;
  title: string;
  templateId?: string | null;
  workspacePath: string;
  projectPath?: string | null;
  pptxPath?: string | null;
  finalPptxPath?: string | null;
  errorCode?: string | null;
  errorMessage?: string | null;
  logTail?: string | null;
  createdAt: string;
  startedAt?: string | null;
  finishedAt?: string | null;
}

export interface PptLayoutMeta {
  nameZh?: string;
  descriptionZh?: string;
  summary?: string;
  canvas_format?: string;
  page_count?: number;
  page_types?: string[];
}

export interface PptLayoutSupport {
  pageCount: number;
  pageTypes: string[];
  structured: number;
  legacy: number;
  supportsStructured: boolean;
  supportsLegacy: boolean;
}

export interface PptChartMeta {
  nameZh?: string;
  descriptionZh?: string;
  summary?: string;
}

export interface PptChartsIndex {
  meta?: Record<string, unknown>;
  aliases?: Record<string, string>;
  charts?: Record<string, PptChartMeta>;
}

export interface PptCatalog {
  extensionId: string;
  extensionVersion: string;
  layouts: Record<string, PptLayoutMeta> | null;
  charts: PptChartsIndex | Record<string, PptChartMeta> | null;
  layoutSupport: Record<string, PptLayoutSupport> | null;
}

export interface PptLogEvent {
  jobId: string;
  /** 引擎运行的唯一标识；系统级日志可能为空。 */
  runId?: string;
  /** 运行类别：preview / formal / export / page-regen，用于步骤级日志分流。 */
  runKind?: "preview" | "formal" | "export" | "page-regen" | string;
  /** 单页运行关联的页号。 */
  page?: number | null;
  stream: string;
  /** 日志通道：system = 引擎/系统，plan = 素材理解/大纲规划（按 phase 分流） */
  channel?: "system" | "plan" | string;
  /** plan 通道的阶段：material 素材处理，understanding 素材理解，planning 大纲生成 */
  phase?: "material" | "understanding" | "planning" | string;
  line: string;
}

/** 一次引擎/单页运行在 logs/index.json 中的记录。 */
export interface PptRunRecord {
  id: string;
  kind: "preview" | "formal" | "export" | "page-regen" | string;
  step: number;
  page?: number | null;
  status: "running" | "succeeded" | "failed" | "cancelled" | string;
  startedAt: string;
  finishedAt?: string | null;
  logFile: string;
  artifacts: string[];
  summary?: string | null;
}

/** 大纲快照：标题清单完成 / 每扩展一批页面后推送，用于左侧列表实时增长。 */
export interface PptPlanSnapshotEvent {
  jobId: string;
  title: string;
  slides: Array<{
    page: number;
    title: string;
    coreMessage: string;
    bullets: string[];
  }>;
}

export interface PptJobEvent {
  jobId: string;
  status: string;
  stage?: string;
  /** 本次渲染产物类别；导出等非草稿事件为空。 */
  kind?: PptDraftKind;
  /** 失败/取消原因（并行预览任务的 done 事件直接携带） */
  errorMessage?: string | null;
  job?: PptJob;
}
