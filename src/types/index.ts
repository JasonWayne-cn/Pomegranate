/** 应用配置 */
export interface AppConfig {
  key: string;
  value: string;
}

// ─── 插件系统 ───────────────────────────────────

export interface PluginCommandContribution {
  id: string;
  title: string;
}

export interface PluginViewContribution {
  id: string;
  title: string;
}

export interface PluginContributes {
  commands: PluginCommandContribution[];
  sidebarViews: PluginViewContribution[];
  settings: boolean;
}

export interface PluginManifest {
  id: string;
  name: string;
  version: string;
  description: string | null;
  author: string | null;
  main: string;
  styles: string | null;
  minAppVersion: string | null;
  permissions: string[];
  contributes: PluginContributes;
}

export interface PluginInfo {
  id: string;
  name: string;
  version: string;
  description: string | null;
  author: string | null;
  path: string;
  main: string;
  styles: string | null;
  minAppVersion: string | null;
  enabled: boolean;
  status: string;
  permissions: string[];
  grantedPermissions: string[];
  manifest: PluginManifest;
  installedAt: string;
  updatedAt: string;
  /** 入口文件 SHA-256（向后兼容） */
  contentHash: string;
  /** 安装来源：local-dir / local-zip / bundled / scan / restore / rollback */
  installSource: string;
  /** 整目录哈希（pom-dir-sha256-v1） */
  packageHash: string;
  /** 安装/审核时锁定的哈希 */
  approvedHash: string;
}

/** 插件运行状态（代际 + 活跃会话） */
export interface PluginActivationState {
  pluginId: string;
  generation: number;
  enabled: boolean;
  activeSessions: number;
  activatedAt: string | null;
  deactivatedAt: string | null;
}

/** 插件版本记录（当前 + 已归档） */
export interface PluginVersionEntry {
  version: string;
  isCurrent: boolean;
  archived: boolean;
}

/** 卸载隔离区条目（可恢复） */
export interface PluginQuarantineEntry {
  id: number;
  pluginId: string;
  version: string;
  quarantinePath: string;
  packageHash: string;
  quarantinedAt: string;
  restoredAt: string | null;
}

/** 安装包类型（由 zip 清单自动识别） */
export type PackageKind = "plugin" | "extension";

/** 插件 zip 预检结果（安装前展示） */
export interface PluginInspection {
  manifest: PluginManifest;
  fileCount: number;
  uncompressedBytes: number;
}

/** 插件审计日志（T25） */
export interface PluginAuditLogEntry {
  id: number;
  pluginId: string;
  operation: string;
  target: string | null;
  timestamp: string;
}

// ═══════════════════════════════════════════════════════
// 插件运行时 — AppAPI v1.0.0（T11: TypeScript 类型草案）
// ═══════════════════════════════════════════════════════

/** AppAPI 版本号（与 Rust 侧固定字符串保持一致） */
export const PLUGIN_API_VERSION = "1.2.0" as const;

/** 插件暴露的模块约定：module.exports = { onLoad, onUnload } */
export interface PluginModule {
  onLoad?: (ctx: PluginContext) => void | Promise<void>;
  onUnload?: (ctx: PluginContext) => void | Promise<void>;
}

/**
 * 插件 onLoad / onUnload 回调的上下文
 *
 * v1.0.0: 移除顶层 register* 方法，统一通过 ctx.app.* 子 API 操作。
 */
export interface PluginContext {
  app: PluginAppAPI;
  meta: Readonly<PluginMeta>;
}

/** 插件元信息（精简版） */
export interface PluginMeta {
  id: string;
  name: string;
  version: string;
  dir: string;
}

/** 插件命令面板项 */
export interface PluginCommandDef {
  /** 命令 ID（不含 pluginId 前缀，PluginManager 自动加） */
  id: string;
  name: string;
  group?: string;
  hotkey?: string;
  callback: () => void | Promise<void>;
}

/** 插件侧边栏条目 */
export interface PluginSidebarItemDef {
  id: string;
  icon: string;
  label: string;
  viewId?: string;
  onClick?: () => void;
  group?: "ai" | "workflow" | "search" | "bottom";
  /** PluginManager 填充，插件不应设置 */
  pluginId?: string;
}

/** 插件面板视图 */
export interface PluginPanelViewDef {
  id: string;
  title: string;
  layout?: "default" | "fullscreen";
  /** 返回 cleanup 函数（可选） */
  render: (container: HTMLElement) => void | (() => void);
  /** PluginManager 填充，插件不应设置 */
  pluginId?: string;
}

/**
 * 插件功能区（Ribbon）按钮 — 1.1.0 新增
 *
 * 渲染在主窗 Header 右侧，常用于"全局快捷动作"（例如"快速捕获"、"导出当前文档"）。
 * 与 sidebar 的区别：Ribbon 是动作触发器（点完就走），不持有视图路由。
 */
export interface PluginRibbonItemDef {
  id: string;
  /** Lucide 图标名（不区分大小写、忽略 -_ 空格） */
  icon: string;
  tooltip: string;
  onClick: () => void | Promise<void>;
  /** PluginManager 填充，插件不应设置 */
  pluginId?: string;
}

/**
 * 编辑器右键菜单项 — 1.1.0 新增
 *
 * 触发：用户在 Tiptap 编辑器内右键时检查注册表，按 `when` 过滤后追加到菜单末尾。
 *
 * `when` 决定显示条件：
 * - `"always"`        - 任何位置右键都显示（默认）
 * - `"has-selection"` - 仅当有非空选区时显示
 * - `"cursor"`        - 仅当光标无选区时显示
 *
 * 触发 callback 时会传入 EditorActionCtx，提供对当前编辑器的受控操作（不暴露 Tiptap editor 实例）。
 */
export interface PluginEditorContextMenuItemDef {
  id: string;
  label: string;
  /** Lucide 图标名（可选） */
  icon?: string;
  when?: "always" | "has-selection" | "cursor";
  callback: (ctx: EditorActionCtx) => void | Promise<void>;
  /** PluginManager 填充，插件不应设置 */
  pluginId?: string;
}

/**
 * 编辑器动作上下文 — 1.1.0 新增
 *
 * 传给插件 callback 的受控接口。不暴露 Tiptap editor 实例，避免插件直接调内部命令。
 */
export interface EditorActionCtx {
  /** 当前文档 ID；新建文档 / 未保存时为 null */
  noteId: number | null;
  /** 当前选中的纯文本（无选区时为空字符串） */
  selection: string;
  /** 用选中文本替换；无选区时插入到光标位置 */
  replaceSelection(text: string): void;
  /** 在光标位置插入文本（保留选区，不删除） */
  insertText(text: string): void;
  /** 取整篇内容为 markdown 文本（只读） */
  getContent(): string;
}

// ─── 子 API 接口 ─────────────────────────────────

/** 命令注册子 API */
export interface PluginCommandsAPI {
  addCommand(def: PluginCommandDef): () => void;
  removeCommand(id: string): void;
  executeCommand(fullId: string): void | Promise<void>;
}

/** 侧边栏注册子 API */
export interface PluginSidebarAPI {
  addItem(def: PluginSidebarItemDef): void;
  removeItem(id: string): void;
}

/** 面板视图注册子 API */
export interface PluginPanelViewsAPI {
  register(def: PluginPanelViewDef): void;
  unregister(id: string): void;
}

/** Ribbon 功能区注册子 API — 1.1.0 新增 */
export interface PluginRibbonAPI {
  addItem(def: PluginRibbonItemDef): void;
  removeItem(id: string): void;
}

/**
 * 编辑器工具栏按钮 — 1.1.0 新增
 *
 * 渲染在编辑器顶部工具栏末尾，与内置按钮以细分隔线隔开。
 * callback 收到 EditorActionCtx，与右键菜单项共用同一受控接口。
 */
export interface PluginEditorToolbarButtonDef {
  id: string;
  /** Lucide 图标名 */
  icon: string;
  tooltip: string;
  callback: (ctx: EditorActionCtx) => void | Promise<void>;
  /** PluginManager 填充，插件不应设置 */
  pluginId?: string;
}

/** 编辑器扩展点子 API — 1.1.0 新增 */
export interface PluginEditorAPI {
  addContextMenuItem(def: PluginEditorContextMenuItemDef): void;
  removeContextMenuItem(id: string): void;
  addToolbarButton(def: PluginEditorToolbarButtonDef): void;
  removeToolbarButton(id: string): void;
  /**
   * 同步查询当前激活编辑器的选区文本。
   * 返回 null = 当前没有激活的编辑器（用户不在文档页 / 编辑器未就绪）。
   * 返回空字符串 = 编辑器存在但无选区。
   */
  getCurrentSelection(): string | null;
}

/** 插件任务 CRUD API */
export interface PluginTasksAPI {
  list(filter?: PluginTaskFilter): Promise<PluginTaskView[]>;
  get(id: number): Promise<PluginTaskView | null>;
  create(input: PluginCreateTaskInput): Promise<PluginTaskView>;
  update(id: number, patch: PluginUpdateTaskInput): Promise<void>;
  complete(id: number): Promise<void>;
  delete(id: number): Promise<void>;
}

/** 插件任务视图注册 API */
export interface PluginTaskViewsAPI {
  register(def: {
    id: string;
    label: string;
    icon: string;
    render: (container: HTMLElement, props: TaskViewProps) => void | (() => void);
  }): () => void;
}

/** 插件事件类型清单 */
export interface PluginEvents {
  "workspace:active-note-changed": { noteId: number | null };
  "workspace:editor-saved": { noteId: number };
  "settings:changed": { key: string };
  // ─── 待办事件（阶段 1 事件总线）─────────────
  "task:created": Task;
  "task:updated": Task;
  "task:completed": Task;
  "task:deleted": Task;
  "task:reminded": Task;
}

/** 插件事件总线 */
export interface PluginEventBus {
  on<K extends keyof PluginEvents>(
    event: K,
    handler: (data: PluginEvents[K]) => void,
  ): () => void;
  emit<K extends keyof PluginEvents>(event: K, data: PluginEvents[K]): void;
}

export interface PluginAiMessage {
  role: "system" | "user" | "assistant";
  content: string;
}

export interface PluginAiChatCallbacks {
  onToken?: (token: string, fullText: string) => void;
  onDone?: (fullText: string) => void;
  onError?: (error: string) => void;
}

export interface PluginAiChatOptions {
  modelId?: number;
  conversationId?: number;
}

export interface PluginAiModelInfo {
  id: number;
  name: string;
  provider: string;
  protocol: string;
  apiUrl: string;
  modelId: string;
  isDefault: boolean;
  maxContext: number;
  supportsTools: boolean;
  supportsVision: boolean;
  maxOutputTokens: number | null;
}

export interface PluginAiTokenPayload {
  token: string;
  fullText: string | null;
  done: boolean;
  error: string | null;
}

export interface PluginAiAPI {
  chat(
    messages: PluginAiMessage[],
    callbacks: PluginAiChatCallbacks,
    options?: PluginAiChatOptions,
  ): Promise<() => void>;
  chatSync(messages: PluginAiMessage[], options?: PluginAiChatOptions): Promise<string>;
  listModels(): Promise<PluginAiModelInfo[]>;
}

/** 工作区子 API */
export interface PluginWorkspaceAPI {
  getActiveNoteId(): number | null;
  getActiveNote(): Promise<Note | null>;
}

/** 通知子 API */
export interface PluginNoticesAPI {
  show(message: string, duration?: number): void;
  error(message: string): void;
}

/** 设置子 API */
export interface PluginSettingsTabDef {
  id: string;
  title: string;
  /** 返回 cleanup 函数（可选） */
  render: (container: HTMLElement) => void | (() => void);
  /** PluginManager 填充，插件不应设置 */
  pluginId?: string;
}

/** 设置表单字段 schema（createForm 用） — 1.1.0 新增 */
export type SettingsFormField =
  | {
      kind: "text";
      key: string;
      label: string;
      default?: string;
      placeholder?: string;
    }
  | {
      kind: "number";
      key: string;
      label: string;
      default?: number;
      min?: number;
      max?: number;
    }
  | {
      kind: "boolean";
      key: string;
      label: string;
      default?: boolean;
    }
  | {
      kind: "select";
      key: string;
      label: string;
      options: Array<{ value: string; label: string }>;
      default?: string;
    };

export interface PluginSettingsFormSchema {
  fields: SettingsFormField[];
}

export interface PluginSettingsAPI {
  get<T = unknown>(key: string): Promise<T | undefined>;
  set(key: string, value: unknown): Promise<void>;
  getAll(): Promise<Record<string, unknown>>;
  /** 在应用设置页注册一个独立 Tab — 1.1.0 新增 */
  registerTab(def: PluginSettingsTabDef): void;
  unregisterTab(id: string): void;
  /**
   * 基于 schema 自动生成 antd Form，自动 get/set 到插件自身设置。
   * 返回 cleanup 函数（调用即卸载 React 树 + 清理 DOM）。
   * — 1.1.0 新增
   */
  createForm(container: HTMLElement, schema: PluginSettingsFormSchema): () => void;
}

/** 受控网络请求（network:request） */
export interface PluginHttpRequest {
  url: string;
  method?: "GET" | "POST";
  headers?: Record<string, string>;
  body?: string;
  timeoutMs?: number;
}

export interface PluginHttpResponse {
  status: number;
  body: string;
}

export interface PluginHttpAPI {
  request(input: PluginHttpRequest): Promise<PluginHttpResponse>;
}

/** 文档子 API */
export interface PluginNotesAPI {
  list(query?: NoteQuery): Promise<Note[]>;
  get(id: number): Promise<Note | null>;
  search(keyword: string, limit?: number): Promise<SearchResult[]>;
  create(input: NoteInput): Promise<Note>;
  update(id: number, input: NoteInput): Promise<Note>;
  delete(id: number): Promise<void>;
}

/** AppAPI v1.0.0 */
export interface PluginAppAPI {
  readonly version: typeof PLUGIN_API_VERSION;
  workspace: PluginWorkspaceAPI;
  notes: PluginNotesAPI;
  tasks: PluginTasksAPI;
  taskViews: PluginTaskViewsAPI;
  settings: PluginSettingsAPI;
  notices: PluginNoticesAPI;
  commands: PluginCommandsAPI;
  sidebar: PluginSidebarAPI;
  panelViews: PluginPanelViewsAPI;
  events: PluginEventBus;
  /** Ribbon 功能区 — 1.1.0 新增 */
  ribbon: PluginRibbonAPI;
  /** 编辑器扩展点 — 1.1.0 新增 */
  editor: PluginEditorAPI;
  /** AI 对话能力 — 1.2.0 新增 */
  ai: PluginAiAPI;
  /** 受控网络请求 — network:request */
  http: PluginHttpAPI;
  /**
   * 通用 invoke 桥接（Phase 1 轻量方案，供插件调用现有 Rust Command）。
   * 直接透传 Tauri invoke，不做令牌/权限校验。
   */
  invoke: <T = unknown>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
  /**
   * 监听 Tauri 全局事件（Phase 1 轻量方案）。
   * 返回取消监听函数。
   */
  onTauriEvent: <T = unknown>(event: string, handler: (payload: T) => void) => Promise<() => void>;
}

// ═══════════════════════════════════════════════════════
// 旧版兼容类型（T4 完成后可移除）
// ═══════════════════════════════════════════════════════

/** @deprecated 使用 PluginContext（无 register* 方法） */
export interface PluginContextLegacy {
  app: PluginAppAPI;
  meta: Readonly<PluginMeta>;
  registerCommand?: (cmd: PluginCommandDef) => void;
  registerSidebarItem?: (item: PluginSidebarItemDef) => void;
  registerPanelView?: (def: PluginPanelViewDef) => void;
  registerSettings?: (render: () => void) => void;
}

/** 用户导入的自定义待办提醒提示音（文件落在 app_data_dir/reminder-sounds/） */
export interface CustomReminderSound {
  /** 落盘文件名（含扩展名），也是配置里 `custom:<file_name>` 存的句柄 */
  file_name: string;
  /** 去掉扩展名的展示名 */
  display_name: string;
  /** 绝对路径，前端 convertFileSrc 后喂 <audio> */
  path: string;
  /** 字节数 */
  size: number;
}

/** 全局快捷键绑定（仅 global scope，由 Rust 侧 global-shortcut 插件管理） */
export interface ShortcutBinding {
  /** 内部唯一 ID（如 'global.quickCapture'） */
  id: string;
  /** 当前生效的 accelerator；空字符串 = 已禁用 */
  accel: string;
  /** 默认 accelerator */
  defaultAccel: string;
  /** 用户已改键 / 已禁用 */
  isCustom: boolean;
  /** 是否被禁用（accel 为空） */
  disabled: boolean;
}

/** 系统信息 */
export interface SystemInfo {
  os: string;
  arch: string;
  appVersion: string;
  /** 当前数据根目录（用户改自定义目录 / KB_DATA_DIR / 便携模式后为对应路径） */
  dataDir: string;
  imagesDir: string;
  /** 多开实例 ID（None/undefined = 默认实例） */
  instanceId?: number | null;
  /** 是否 dev 构建 */
  isDev?: boolean;
}

/** 数据库文本体检：单个含非法 UTF-8 的 cell */
export interface TextHealthIssue {
  table: string;
  column: string;
  /** 该行主键值（notes.id 等），用于定位是哪条文档 */
  rowId: number;
  /** 修正后的内容预览（截断到 80 字符） */
  preview: string;
  /** 是否已写回修复（体检模式恒为 false） */
  repaired: boolean;
}

/**
 * 数据库文本体检报告。
 *
 * 非法 UTF-8 不是应用写出来的（Rust String 写不出），而是 db 文件被外部拷坏：
 * 跨平台直接拷 app.db 漏了 -wal、数据目录放网盘双向同步、磁盘坏道 / 异常断电。
 * 症状是同步报 `Conversion error from type Text at index: N`。
 */
export interface TextHealthReport {
  /** 实际扫过的 TEXT cell 数 */
  scannedCells: number;
  issues: TextHealthIssue[];
  /** 成功写回修复的 cell 数 */
  repairedCells: number;
  /** 修复过程中写回失败的说明（不中断整体流程） */
  errors: string[];
}

// ─── 文档 ─────────────────────────────────────

/** 文档 */
export interface Note {
  id: number;
  title: string;
  content: string;
  folder_id: number | null;
  is_daily: boolean;
  daily_date: string | null;
  is_pinned: boolean;
  /** T-003: 是否"隐藏"（主列表/搜索/反链/图谱/RAG 全部过滤；wiki 跳转仍可访问）*/
  is_hidden: boolean;
  /** T-007: 是否加密。content 字段会是占位符，真实内容需调 decryptNote */
  is_encrypted: boolean;
  word_count: number;
  created_at: string;
  updated_at: string;
  /** 关联的原始文件相对路径（相对 app_data_dir），纯文档为 null */
  source_file_path: string | null;
  /** 原始文件类型："pdf" / "docx" / "doc" / null */
  source_file_type: string | null;
  /** 同 folder 内的自定义排序值，越小越靠前；只在 NoteQuery.sort_by="custom" 时生效 */
  sort_order: number;
  /** 文档类型：普通 Markdown 文档 or 白板。决定点开时进哪个编辑器 */
  note_type: NoteType;
}

/** 批量取文档正文的返回项（卡片视图 / 移动端预览等按需查询） */
export interface NoteContentItem {
  id: number;
  content: string;
}

/** 文档卡片预览摘要（后端纯文本提取 + 截断） */
export interface NotePreviewItem {
  id: number;
  preview: string;
}

/** 文档在列表中的轻量存在性标识（不读正文） */
export interface NotePresence {
  note_id: number;
  has_llm_graph: boolean;
  has_archify: boolean;
}

/**
 * 文档类型（对齐 Rust `models::note_type`）。
 *
 * - `markdown`：普通文档，`content` 是 Markdown 正文
 * - `whiteboard`：白板，`content` 是 Excalidraw 场景 JSON（别拿去当正文渲染）
 */
export type NoteType = "markdown" | "whiteboard";

/**
 * 文档内嵌白板保存后的资源路径（相对 data_dir 的 POSIX 路径）。
 * 场景文件与预览图配对命名，改同一块白板永远覆盖这两个文件。
 */
export interface EmbeddedWhiteboardSaved {
  scene_path: string;
  preview_path: string;
}

/**
 * 快照来源（对齐 Rust `services::snapshot::reason`）。
 *
 * - `auto`：自动保存覆盖前留的底
 * - `manual`：用户主动存档
 * - `before_restore`：回滚前对当前版本的兜底，让"恢复"本身也能撤销
 */
export type SnapshotReason = "auto" | "manual" | "before_restore";

/**
 * 历史版本元信息（列表用，不含画布正文）。与 Rust `models::NoteSnapshotMeta` 对齐。
 *
 * 正文按需单条取（`whiteboardApi.getSnapshotScene`）—— 一块白板的快照几十 KB 起步，
 * 列表连正文一起拉就是几 MB 的 IPC 负担。
 */
export interface NoteSnapshotMeta {
  id: number;
  note_id: number;
  byte_size: number;
  reason: SnapshotReason;
  created_at: string;
}

/** 历史版本的完整内容（预览 / 回滚用）。与 Rust `models::NoteSnapshot` 对齐 */
export interface NoteSnapshot extends NoteSnapshotMeta {
  content: string;
}

/** 单条文档的历史版本占用（设置页"占用最大的文档"列表）。与 Rust `models::SnapshotNoteUsage` 对齐 */
export interface SnapshotNoteUsage {
  note_id: number;
  title: string;
  /** 决定点进去跳编辑器还是白板页 */
  note_type: NoteType;
  count: number;
  byte_size: number;
}

/**
 * 白板「文档卡片」要显示的文档摘要。与 Rust `models::NoteExcerpt` 对齐。
 *
 * 卡片是活的：每次打开白板都重新取一次，文档改了卡片跟着变。
 */
export interface NoteExcerpt {
  note_id: number;
  title: string;
  /** 已转纯文本并截断的正文；文档不存在 / 已加密时是提示文案 */
  excerpt: string;
  /** 文档已删除 —— 卡片显示成失效样式 */
  missing: boolean;
}

/** 全库历史版本用量总览。与 Rust `models::SnapshotUsage` 对齐 */
export interface SnapshotUsage {
  total_count: number;
  total_bytes: number;
  /** 占用最大的前 N 条（不是全量） */
  top_notes: SnapshotNoteUsage[];
}

/**
 * AI 引用文档里抽出的图片清单（回答下方"溯源"挂缩略图）。
 * 与 Rust models::NoteImageRef 对齐。
 * images 是相对 data_dir 的 POSIX 路径，前端 `toKbAsset` 拼 `kb-asset://` 后渲染。
 */
export interface NoteImageRef {
  note_id: number;
  title: string;
  images: string[];
}

/** PDF 导入结果（单个文件） */
export interface PdfImportResult {
  sourcePath: string;
  noteId: number | null;
  title: string | null;
  error: string | null;
  /** 成功保留的图片数量 */
  imageCount: number;
  /** 非致命警告（图片跳过、上限截断等） */
  warnings: string[];
  /** structured = PDFium 结构化抽取；text = 回退纯文本；ocr = 扫描件本地 OCR */
  extraction: "structured" | "text" | "ocr";
}

/** EPUB 导入结果（单个文件，与 Rust `EpubImportResult` 对齐） */
export interface EpubImportResult {
  sourcePath: string;
  noteId: number | null;
  title: string | null;
  error: string | null;
  /** 成功抽取的图片数量 */
  imageCount: number;
  /** 非致命警告（章节缺失、图片跳过等） */
  warnings: string[];
  /** 成功解析的 spine 章节数 */
  chapterCount: number;
}

/** Excel / ODS / CSV 导入单个文件的结果（与 Rust `ExcelImportResult` 对齐） */
export interface ExcelImportResult {
  sourcePath: string;
  noteId: number | null;
  title: string | null;
  error: string | null;
  /** 因行数超限被截断的工作表名；正文不全，完整数据在源文件里 */
  truncatedSheets: string[];
}

/** .doc 转换器探测结果（serde kebab-case） */
export type DocConverter = "libre-office" | "windows-com" | "none";

/** 单个 ProgId 的实测结果 */
export interface ComProgIdAttempt {
  progid: string;
  ok: boolean;
  error: string | null;
}

/** 转换器完整诊断报告 */
export interface ConverterDiagnostic {
  libreOfficePath: string | null;
  comAttempts: ComProgIdAttempt[];
  active: DocConverter;
}

/** 创建/更新文档入参 */
export interface NoteInput {
  title: string;
  content: string;
  folder_id?: number | null;
}

/** 文档列表查询参数 */
export interface NoteQuery {
  folder_id?: number | null;
  keyword?: string | null;
  page?: number;
  page_size?: number;
  /** true 时只返回 folder_id IS NULL 的文档（"未分类"虚拟文件夹） */
  uncategorized?: boolean;
  /** true 时点父文件夹连同所有子孙文件夹的文档一起返回（默认 true，符合"文件夹=容器"直觉） */
  include_descendants?: boolean;
  /** 排序模式：默认按 is_pinned DESC, updated_at DESC；"tasks" = 按未完成任务数 */
  sort_by?: "default" | "custom" | "created" | "title" | "tasks";
  /** 排序方向：true = 倒序；省略时标题升序、时间降序、自定义升序 */
  sort_desc?: boolean;
  /** 是否包含外部二进制文档（PDF/Word/Excel）；文档树传 true */
  include_external_docs?: boolean;
  /** true 时 keyword 同时匹配标题与正文；默认只匹配标题 */
  search_content?: boolean;
  /**
   * 按文件类型筛选：md / office / pdf / txt / html。
   * 省略 = 不过滤；空数组 = 明确不返回任何文档。
   */
  file_kinds?: string[];
  /** false 时排除只读源文件（Office / PDF / EPUB）；省略或 true 不过滤 */
  include_readonly?: boolean;
}

// ─── 文件夹 ───────────────────────────────────

/** 某文件夹下的隐藏文档数量（folderId 为 null = 未分类） */
export interface HiddenFolderCount {
  folderId: number | null;
  count: number;
}

/** 文件夹（树形结构） */
export interface Folder {
  id: number;
  name: string;
  parent_id: number | null;
  sort_order: number;
  children: Folder[];
  note_count: number;
  /** 外部 Office 文档数（Word / PowerPoint / Excel / CSV，仅索引） */
  office_count?: number;
  /** 外部 PDF 文档数（仅索引） */
  pdf_count?: number;
  /** 自定义图标颜色（hex `#RRGGBB`）；null = 默认主题色 */
  color: string | null;
  /** 非空表示这是外部目录挂载的镜像文件夹（目录树显示同步文件夹图标） */
  mount_id?: number | null;
  /** 加密文件夹：里面（含子文件夹）的文档一律加密。只看自身标记 */
  is_encrypted?: boolean;
}

/**
 * 一个「空文件夹」——子树内（含自身）没有任何未回收文档。
 * 「导入历史日记」会建出成百上千个日期文件夹，日记摘走后就成了空壳，靠清理功能批量删。
 */
export interface EmptyFolderInfo {
  id: number;
  /** 从根到该文件夹的完整路径（`日记/2020/2020-05-26`） */
  path: string;
}

// ─── 标签 ─────────────────────────────────────

/** 标签 */
export interface Tag {
  id: number;
  name: string;
  color: string | null;
  note_count: number;
  /** 父标签 id，null = 顶层。v39 schema 引入的树形层级 */
  parent_id: number | null;
  /** v109：'tag' 普通标签 / 'project' 项目类标签（待办项目已并入统一标签） */
  kind?: "tag" | "project";
  description?: string | null;
  start_date?: string | null;
  end_date?: string | null;
  archived?: boolean;
}

/** 文档列表「标签」列用的轻量标签（不含 note_count），与 Rust `NoteTagBrief` 对齐 */
export interface NoteTagBrief {
  id: number;
  name: string;
  color: string | null;
}

/** 创建/更新标签入参 */
export interface TagInput {
  name: string;
  color?: string | null;
}

// ─── 搜索 ─────────────────────────────────────

/** 全文搜索结果 */
export interface SearchResult {
  id: number;
  title: string;
  snippet: string;
  updated_at: string;
  folder_id: number | null;
  /** 文档类型：搜索结果据此换图标（白板点开是画布，不是编辑器） */
  note_type: NoteType;
  /** 外部挂载文件的磁盘绝对路径；普通文档为 null */
  abs_path: string | null;
  /** 外部二进制文档仅作索引：点击直接进 Office 工作台 */
  ext_index_only: boolean;
  /** 所在挂载点是否只读 */
  read_only: boolean;
}


// ─── Excel 二维数据集（P1-3b）────────────────────

/** 字段推断出的数据类型 */
export type DatasetFieldType = "number" | "date" | "boolean" | "text";

/**
 * 字段的语义角色。
 * - `identifier` 是标识列（编号 / ID），**不该被求和**
 * - `measure` 是度量列（金额 / 数量），适合聚合
 * - `category` 适合分组
 */
export type DatasetSemanticRole =
  | "time"
  | "measure"
  | "identifier"
  | "status"
  | "category";

/**
 * 一个数据集 = Excel 某个 sheet 里的一个「数据区域」。
 *
 * 同一个 sheet 可能有多个区域（主表 + 下方小计表），
 * 靠 `(sourcePath, sheetName, regionIndex)` 区分。
 */
export interface Dataset {
  id: number;
  /** 相对 data_dir 的附件路径 */
  sourcePath: string;
  sheetName: string;
  regionIndex: number;
  /** 表头在原始行里的下标；null = 无表头（列名是 A列/B列） */
  headerRow: number | null;
  rowCount: number;
  colCount: number;
  createdAt: string;
}

/** 列画像 */
export interface DatasetField {
  colIndex: number;
  name: string;
  inferredType: DatasetFieldType;
  semanticRole: DatasetSemanticRole | null;
  /** 非空率 0.0~1.0 */
  completeness: number;
  distinctCount: number;
}

/** 数据集详情 = 元信息（扁平展开）+ 列画像 */
export type DatasetSchema = Dataset & {
  fields: DatasetField[];
};

/**
 * 搜索筛选条件（P1-2）。与 Rust 侧 `models::SearchFilters` 对齐（camelCase）。
 *
 * 只传用户真正勾选的维度，没勾的字段**省略**（不要传 `undefined` 之外的值）。
 *
 * 🔴 **传空数组 = 零结果**：后端 fail-closed，`folderIds: []` 表示
 * "勾了文件夹维度但一个都没选" → 返回空。这是防御性设计：
 * 一个前端状态 bug 不该把"筛选到零结果"变成"把整个知识库倒出来"。
 * 所以清空筛选时请**删掉该字段**，而不是传 `[]`。
 */
export interface SearchFilters {
  /** 限定文件夹（需前端展开成含子孙的完整 id 列表） */
  folderIds?: number[];
  /** true 时只匹配未分类文档（folder_id IS NULL） */
  uncategorized?: boolean;
  /** true 时排除日记（文档页全文检索与列表口径保持一致） */
  excludeDaily?: boolean;
  /** 限定标签，文档需**同时**含全部所选标签（AND 语义） */
  tagIds?: number[];
  /** 更新时间下界（含），格式与 notes.updated_at 一致 */
  updatedAfter?: string;
  /** 更新时间上界（含） */
  updatedBefore?: string;
  /** 限定文档类型 */
  noteTypes?: NoteType[];
  /** 创建时间下界（含），格式与 notes.created_at 一致 */
  createdAfter?: string;
  /** 创建时间上界（含） */
  createdBefore?: string;
  /** 仅在标题里搜（不看正文）。不勾选时请省略，不要传 false */
  titleOnly?: boolean;
}

// ─── 回收站 ───────────────────────────────────

/** 回收站文档查询参数 */
export interface TrashQuery {
  page?: number;
  page_size?: number;
}

// ─── 文档链接 ─────────────────────────────────

/** 反向链接 */
export interface NoteLink {
  source_id: number;
  source_title: string;
  context: string | null;
  updated_at: string;
}

/** 与当前文档相连的一篇文档（出链 / 入链共用；字段名中性，不叫 source/target） */
export interface LinkedNote {
  id: number;
  title: string;
  updatedAt: string;
}

/** 当前文档的链接全貌，编辑器底部状态条一次取回 */
export interface NoteLinkSummary {
  /** 本篇链出去的文档（我引用了谁） */
  outgoing: LinkedNote[];
  /** 链进来的文档（谁引用了我） */
  incoming: LinkedNote[];
  /** 断链：正文写了 [[X]] 但 X 不存在 / 已删 / 已隐藏，按原文标题去重 */
  broken: string[];
}

/** wiki 链接候选项（`[[` 补全下拉用，带 folder 名做重名消歧义） */
export interface WikiLinkSuggestItem {
  id: number;
  title: string;
  /** 直接父文件夹名；无父文件夹为 null */
  folderName: string | null;
}

// ─── 文档关系 ─────────────────────────────────

/** 图谱节点 */
export interface GraphNode {
  id: number;
  title: string;
  /** 节点类型："note" = 文档，"folder" = 文件夹 */
  node_type: "note" | "folder";
  is_daily: boolean;
  is_pinned: boolean;
  tag_count: number;
  link_count: number;
  /** 文件夹自定义颜色（仅 folder 节点可能有；note 恒为 null） */
  color: string | null;
  /** 按文件夹限定范围时：范围外但与范围内文档有链接的边界节点 */
  is_boundary?: boolean;
}

/** 图谱边 */
export interface GraphEdge {
  source: number;
  target: number;
  /**
   * 边类型：
   * - "link"         = wiki 双链（note → note，实线带箭头）
   * - "folder_child" = 父子文件夹（folder → folder，虚线无箭头）
   * - "folder_note"  = 文件夹归属（folder → note，虚线无箭头）
   */
  edge_type: "link" | "folder_child" | "folder_note";
}

/** 文档关系数据 */
export interface GraphData {
  nodes: GraphNode[];
  edges: GraphEdge[];
}

// ─── LLM 文档图谱（P1） ───────────────────────

export interface LlmGraphNode {
  id: number;
  name: string;
  entity_type: string;
  description: string;
  note_ids: number[];
  degree: number;
}

export interface LlmGraphEdge {
  source: number;
  target: number;
  description: string;
  keywords: string;
  note_ids: number[];
}

export interface LlmGraphData {
  nodes: LlmGraphNode[];
  edges: LlmGraphEdge[];
  /** 本次结果覆盖的文档数 */
  note_count: number;
  /** 来源文档标题（去重，最多 20 条） */
  note_titles: string[];
}

export interface LlmExtractResult {
  note_id: number;
  entity_count: number;
  relation_count: number;
  chunks: number;
  model_id: string;
  prompt_version: number;
}

export interface LlmExtractionStatus {
  note_id: number;
  status: string;
  entity_count: number;
  relation_count: number;
  model_id: string;
  prompt_version: number;
  error: string | null;
  updated_at: string;
  /** 文档正文在抽取后是否已更新（需重新抽取）；后端缺省为 false */
  is_stale?: boolean;
}

/** 图谱作用域状态（文件夹子树 / 全库） */
export interface LlmGraphScopeStatus {
  /** full = 全建图，partial = 部分建图，none = 未建图，stale = 有更新 */
  state: "full" | "partial" | "none" | "stale" | string;
  /** 范围内可建图的文档总数（不含回收站 / 隐藏） */
  total: number;
  built: number;
  partial: number;
  stale: number;
  failed: number;
}

export interface LlmExtractBatchItem {
  note_id: number;
  ok: boolean;
  error: string | null;
  result: LlmExtractResult | null;
}

/** 实体关联的文档（相关文档列表） */
export interface LlmEntityNote {
  note_id: number;
  note_title: string;
  entity_type: string;
  description: string;
}

/** 抽取进度事件（llm-graph:progress） */
export interface LlmGraphProgress {
  scope: "note" | "folder" | string;
  phase: "note-start" | "chunk" | "note-done" | "note-error" | string;
  note_id: number;
  note_title: string;
  note_index: number;
  note_total: number;
  chunk: number;
  chunks: number;
  elapsed_ms: number;
  entities: number;
  relations: number;
  error: string | null;
}

// ─── Archify 文档适用性分析 ───────────────────

export type ArchifySuitability =
  | "recommended"
  | "maybe"
  | "not_suitable"
  | "not_applicable";

export interface ArchifyTypeSuggestion {
  diagram_type: string;
  score: number;
}

/** 单篇文档的 Archify 适用性分析状态 */
export interface ArchifyAnalysisStatus {
  note_id: number;
  has_archify: boolean;
  archify_block_count: number;
  suitability: ArchifySuitability | string;
  score: number;
  suggested_types: ArchifyTypeSuggestion[];
  reasons: string[];
  /** 正文或分析引擎版本相对分析时已变化 */
  is_stale: boolean;
  engine_version: string;
  analyzed_at: string;
}

/** AI 生成的 Archify 框图（architecture IR 的 pretty JSON） */
export interface ArchifyGeneratedDiagram {
  note_id: number;
  diagram_type: string;
  title: string;
  archify_json: string;
}

/** 独立保存的 Archify 框图（note_archify_diagrams 表，不写入原文档正文） */
export interface ArchifyDiagram {
  id: number;
  note_id: number;
  title: string;
  diagram_type: string;
  /** architecture IR 的 JSON 字符串 */
  ir_json: string;
  /** saved | draft */
  status: "saved" | "draft" | string;
  created_at: string;
  updated_at: string;
}

// ─── AI 知识问答 ─────────────────────────────

/** AI 模型配置 */
export interface AiModel {
  id: number;
  name: string;
  /**
   * 服务商预置 key（ai-profile crate 的 `ProviderPreset.key`，如 `deepseek` / `ollama` /
   * `openai_compatible_custom`）。schema v62 起不再是本项目自己的厂商 id。
   */
  provider: string;
  protocol: string;
  /** 接口地址，**原样使用、不推断版本段**（含 `/v1` 等，不含 `/chat/completions`） */
  api_url: string;
  /**
   * 🔴 **恒为 null** —— Command 层会擦掉明文（P0-1b）。
   * 判断"配没配"用 {@link has_api_key}；需要明文（分享配置）走
   * `aiModelApi.getApiKey(id)`，那是明文离开进程的唯一入口。
   */
  api_key: string | null;
  /** 是否已配置 API Key */
  has_api_key: boolean;
  /** 模型标识 (如 gpt-4o-mini, claude-sonnet-4-20250514, llama3) */
  model_id: string;
  is_default: boolean;
  /**
   * 已存的上下文窗口（token）。**0 = 未设置**，对话时回落到端点上报 / 预置值
   * （生效值由后端 `effective_limits` 算，决定 RAG 与挂载文档的预算）。
   */
  max_context: number;
  supports_tools: boolean;
  supports_vision: boolean;
  max_output_tokens: number | null;
  /** `max_context` / `max_output` 的来源：`user` 手填、`endpoint`「获取」时端点上报；null = 没存 */
  limits_source: "user" | "endpoint" | null;
  /** 端点上报的模型输出上限，用来给 `max_tokens` 封顶；null = 不知道 */
  max_output: number | null;
  /**
   * 单次回答的 token 上限。**null = 不传该参数**，用服务商默认值。
   *
   * 与 {@link max_context} 是两回事：那个管"输入能塞多少"，
   * 这个管"输出最多写多长"，两者之和不能超过模型窗口。
   * Ollama 用 -1 表示无限生成。
   */
  max_tokens: number | null;
  created_at: string;
}

/** 创建/更新 AI 模型入参 */
export interface AiModelInput {
  name: string;
  provider: string;
  protocol?: string;
  api_url: string;
  /**
   * API Key，**更新时是三态**：
   * - 字段缺失 / `undefined` → 保持原值不变
   * - `""` → 清除
   * - 其它 → 替换
   *
   * 🔴 因为 Key 不回显，用户只改模型名时表单里的 Key 是空的 ——
   * 此时必须**省略该字段**，传空串会把 Key 清掉。
   */
  api_key?: string | null;
  model_id: string;
  supports_tools?: boolean;
  supports_vision?: boolean;
  max_output_tokens?: number | null;
  /** 上下文窗口；缺省 / null / 0 = 未设置（回落端点上报 / 预置） */
  max_context?: number | null;
  /** 限额来源，与 `max_context` / `max_output` 一起传；null = 清除 */
  limits_source?: "user" | "endpoint" | null;
  /** 端点上报的输出上限（「获取」时带回） */
  max_output?: number | null;
  /**
   * 单次回答 token 上限，**三态**（与 `api_key` 同理）：
   * - 字段缺失 / `undefined` → 保持原值不变
   * - `null` → 清空，回到"不传该参数、用服务商默认"
   * - 数字 → 设为该值（Ollama 可用 -1 表示无限）
   */
  max_tokens?: number | null;
}

/** 服务商预置里的一个模型候选（ai-profile `ModelOption` 的线格式）。 */
export interface AiPresetModel {
  value: string;
  label: string;
  /** 预置静态限额；null = 官方文档没写，不猜 */
  contextWindow: number | null;
  maxOutput: number | null;
}

/**
 * 服务商预置（ai-profile `ProviderPreset` 的线格式，camelCase）。
 *
 * 🔴 清单本体在 **ai-profile crate**（`E:/my/桌面软件tauri/ai-profile`），后端只暴露
 * OpenAI 兼容协议的那些 —— 加服务商 / 加模型去那个仓库改，本项目只升依赖。
 * 本项目没有多语言，用纯文本的 `label` / `hint` / `groupLabel`。
 */
export interface AiProviderPreset {
  key: string;
  groupKey: string;
  groupLabel: string;
  label: string;
  /** 一句「选择的依据」，下拉副文本 */
  hint: string | null;
  /** 预填地址（含版本段）；null = 该档不预填 */
  baseUrl: string | null;
  /** 默认模型；空串 = 让用户自己填 */
  model: string;
  models: AiPresetModel[];
  /** 本机推理服务（Ollama / LM Studio / vLLM），通常不需要密钥 */
  isLocal: boolean;
  /** 对话协议：Anthropic 走 /v1/messages，其余走 OpenAI 兼容 /chat/completions */
  protocol: "anthropic" | "openai_compatible";
}

/** ai-profile 的 token 限额（线格式） */
export interface TokenLimits {
  contextWindow: number | null;
  maxOutput: number | null;
  source: "user" | "endpoint" | "preset";
}

/** 零成本验证失败的结构化原因。🔴 字段是 snake_case，每个 code 对应一个界面动作 */
export type VerifyError =
  | { code: "auth_failed"; detail: string }
  | { code: "not_found"; requested_url: string; suggested_url: string | null }
  | { code: "unreachable"; proxy_hint: boolean }
  | { code: "model_not_found"; available: string[] }
  | { code: "protocol_mismatch"; expect: string }
  | { code: "missing_extra_field"; key: string }
  | { code: "malformed"; detail: string };

export interface VerifyOk {
  latencyMs: number;
  /** 已清洗（去重 + 滤掉向量 / 重排 / 语音等）的对话模型清单 */
  models: string[];
  /** 清洗时滤掉的条数 */
  dropped: number;
  modelInList: boolean;
  limits: TokenLimits | null;
  /** 端点逐个模型上报的限额 */
  modelLimits: [string, TokenLimits][];
}

/** 「获取」的结果。`ok: false` 不是调用失败 —— 连不上本身就是验证结果 */
export interface VerifyOutcome {
  ok: boolean;
  result: VerifyOk | null;
  error: VerifyError | null;
  /** 失败能否靠改配置解决；false = 只能重试 */
  actionable: boolean;
}

/** ai.profile 解析出的一条配置（已换成 ai_models 字段口径）。🔴 含明文密钥 */
export interface ImportedAiModel {
  name: string;
  provider: string;
  api_url: string;
  api_key: string | null;
  model_id: string;
}

export interface ImportedAiModels {
  models: ImportedAiModel[];
  /** 跳过的条数（设备绑定的 OAuth 档案 / 没有模型名的） */
  skipped: number;
  bundle: boolean;
}

/** 旧版本导出的模型配置换成新口径后的字段 */
export interface LegacyAiModelFix {
  provider: string;
  api_url: string;
  max_context: number | null;
}

/** AI 模型连通性测试结果 */
export interface AiModelTestResult {
  ok: boolean;
  /** 端到端往返耗时（毫秒） */
  latency_ms: number;
  /** 服务端样本：成功时为模型回复前 40 字 */
  sample: string | null;
}

/** Embedding 模型配置（对应 ai_embedding_config 单行表） */
export interface EmbeddingConfig {
  api_url: string;
  api_key: string | null;
  model_id: string;
  /** 向量维度（0 = 未探测） */
  dim: number;
  is_enabled: boolean;
}

/** 保存/测试 Embedding 配置入参 */
export interface EmbeddingConfigInput {
  api_url: string;
  /** 三态：undefined 保持原值，"" 清除，其它替换 */
  api_key?: string | null;
  model_id: string;
  is_enabled: boolean;
}

/** 全量重建向量结果 */
export interface ReindexResult {
  total: number;
  done: number;
  failed: number;
}

// ─── AI Provider 注册表 ───────────────────────

/** AI Provider 能力描述 */
export interface AiCapabilities {
  supports_streaming: boolean;
  supports_vision: boolean;
  supports_function_calling: boolean;
  supports_json_mode: boolean;
  max_output_tokens: number | null;
}

/** AI Provider 元数据（前端选择列表用） */
export interface AiProviderMetadata {
  provider_type: string;
  display_name: string;
  description: string;
  default_base_url: string;
  default_model: string;
  capabilities: AiCapabilities;
}

/** 切换 Provider 入参 */
export interface SwitchProviderInput {
  provider_type: string;
  model_id: number;
}

/** 活跃 Provider 信息（不含 api_key） */
export interface ActiveProviderInfo {
  provider_type: string;
  display_name: string;
  model_id: string;
  capabilities: AiCapabilities;
}

/** 进程内 AI 调用指标 */
export interface AiMetricsSnapshot {
  requests: number;
  errors: number;
  avg_latency_ms: number;
  last_latency_ms: number;
  last_error: string | null;
}

/** 计划模式中的一条待办 */
export interface AgentPlanItem {
  content: string;
  status: "pending" | "in_progress" | "done";
}

/** AI 写工具审批请求（事件 ai:approval_request 的 payload） */
export interface AiApprovalRequest {
  id: string;
  conversationId: number;
  toolCallId: string;
  toolName: string;
  argsJson: string;
  kind: "write_tool";
  expiresInSecs: number;
}

/** 计划状态更新事件（ai:plan_updated） */
export interface AiPlanUpdated {
  conversationId: number;
  active: boolean;
  items: AgentPlanItem[];
}

/** AI 对话 */
export interface AiConversation {
  id: number;
  title: string;
  model_id: number;
  /** 附加给本对话的文档 ID 列表，整个对话共享 */
  attached_note_ids: number[];
  /** 兼容字段：RAG 范围的首个文件夹（旧单选取值）；null = 全库 */
  scope_folder_id: number | null;
  /** RAG 检索范围限定的文件夹列表（每个均含子孙）；空数组 = 全库 */
  scope_folder_ids: number[];
  /** 角色预设：提示词库里的一条（prompt_templates.id）；null = 不套角色 */
  preset_id: number | null;
  /** Agent 工具调用轮数上限（1-30） */
  agent_max_rounds: number;
  /** 单个工具调用超时（秒，5-300） */
  agent_tool_timeout: number;
  /** 是否启用外部 MCP 工具 */
  agent_mcp_enabled: boolean;
  /** 写工具审批策略：ask / auto / never */
  agent_approval_mode: "ask" | "auto" | "never";
  /** 是否处于计划模式 */
  agent_plan_mode: boolean;
  /** 会话级计划/待办清单 */
  agent_plan: AgentPlanItem[];
  /** 是否置顶（置顶会话排在最前） */
  is_pinned: boolean;
  created_at: string;
  updated_at: string;
}

/** AI 消息 */
export interface AiMessage {
  id: number;
  conversation_id: number;
  /** 角色: user / assistant */
  role: string;
  content: string;
  /** 引用的文档 ID 列表 (JSON 字符串) */
  references: string | null;
  /** T-004: Skills 框架下 AI 调用的工具记录（JSON 字符串，反序列化后是 SkillCall[]）*/
  skill_calls: string | null;
  /** v63：一轮回复的收尾信息（JSON 字符串，反序列化后是 TurnMeta）；存量消息为 null */
  turn_meta?: string | null;
  created_at: string;
}

/** 一轮回复的收尾信息（与 Rust `models::TurnMeta` 对齐）*/
export interface TurnMeta {
  endReason: "done" | "stopped" | "error" | "max_rounds";
  /** endReason = "error" 时的错误原文 */
  error?: string;
  /** 从收到提问到这一轮结束的耗时 */
  durationMs?: number;
  /** 智能模式下各轮调工具前模型说的话，下标 = 轮次 */
  roundTexts?: string[];
  /** 推理模型走 reasoning_content 的思考过程 */
  reasoning?: string;
}

/** AI Skill 调用记录（T-004）*/
export interface SkillCall {
  id: string;
  name: string;
  /** 参数 JSON 字符串（展示给用户看） */
  argsJson: string;
  /** Skill 执行结果文本（可能是 JSON 或截断的文本） */
  result: string;
  /** 'running' | 'ok' | 'error' */
  status: "running" | "ok" | "error";
  /** 第几轮发起的调用（从 0 开始）；v63 前的存量记录没有，按 0 处理 */
  round?: number;
  /** 工具执行耗时；running 时没有 */
  durationMs?: number;
}

// ─── AI 规划今日待办（T-005） ────────────

export interface PlanTodayRequest {
  /** 用户输入的"今日目标"，可留空 */
  goal?: string | null;
  /** 是否把昨日未完成/过期任务一起带进 AI 的上下文；默认 true */
  includeYesterdayUnfinished?: boolean;
}

/** AI 对一条待办的建议；尚未写入 DB */
/** AI 识别通知得到的待办（ai_recognize_task）：比 TaskSuggestion 多时间段、地点、子任务 */
export interface AiRecognizedTask {
  title: string;
  /** 'YYYY-MM-DD HH:MM:SS' 或 'YYYY-MM-DD'；时间段时为结束时间 */
  dueDate?: string | null;
  /** 时间段起始日 'YYYY-MM-DD' */
  startDate?: string | null;
  remindBefore?: number | null;
  /** 0=紧急 / 1=历史遗留(按不紧急处理) / 2=不紧急 */
  priority?: number | null;
  important?: boolean | null;
  location?: string | null;
  subtasks?: { title: string; dueDate?: string | null }[];
}

export interface TaskSuggestion {
  title: string;
  /** 0=紧急 / 1=普通 / 2=低 */
  priority?: number | null;
  important?: boolean | null;
  /** 'YYYY-MM-DD' 或 'YYYY-MM-DD HH:MM:SS' */
  dueDate?: string | null;
  /** AI 自动判断的提醒时间（分钟）：null=不提醒；0=准时；正数=提前 N 分钟。
   *  推荐值：null / 0 / 15 / 30 / 60 / 180 / 1440 / 10080 */
  remindBefore?: number | null;
  /** AI 给出的推荐理由，UI 折叠展示 */
  reason?: string | null;
}

export interface PlanTodayResponse {
  tasks: TaskSuggestion[];
  summary?: string | null;
}

// ─── AI 智能规划（目标驱动）────────────

export interface PlanFromGoalRequest {
  /** 用户描述的目标，例如"180 天减肥到 55 公斤" */
  goal: string;
  /** 计划周期天数，默认 30，最大 365 */
  horizonDays?: number;
  /** 起始日期 'YYYY-MM-DD'；缺省=今天 */
  startDate?: string | null;
  /** 用户额外补充信息（作息/兴趣/约束） */
  profileHint?: string | null;
}

export interface MilestoneDraft {
  title: string;
  /** 自然语言日期范围，如 "5月1日-5月31日" */
  dateRange?: string | null;
  description?: string | null;
}

export interface PlanFromGoalResponse {
  tasks: TaskSuggestion[];
  milestones: MilestoneDraft[];
  summary?: string | null;
  /** 服务端生成的批次 ID，前端落库时每条任务都要透传到 source_batch_id */
  batchId: string;
  /** 服务端友好警告（如 Excel 体积大被截断）；UI 在预览页顶部展示 */
  warnings?: string[];
}

export interface PlanFromExcelRequest {
  /** Excel/ODS 文件绝对路径（来自 Tauri dialog） */
  filePath: string;
  /** 计划周期天数，默认 30，最大 365 */
  horizonDays?: number;
  /** 起始日期 'YYYY-MM-DD'；缺省=今天 */
  startDate?: string | null;
  /** 用户对 Excel 内容的额外说明（可选），如"重点关注健身部分" */
  extraGoal?: string | null;
}

// ─── AI 会话附件（路线 A） ────────────

/** Excel/ODS 附件解析预览。 */
export interface ExcelPreview {
  filePath: string;
  displayName: string;
  /** calamine 解析后的多 sheet markdown 全文 */
  markdown: string;
  totalRows: number;
  /** 因体积过大被截断的 sheet 名（空数组=未截断） */
  truncatedSheets: string[];
  /** markdown 字符数（用于 UI 提示"占用约 12k 上下文"） */
  charsEstimated: number;
}

/** 文本类附件（md / txt / json / 代码等）解析预览。 */
export interface TextPreview {
  filePath: string;
  displayName: string;
  content: string;
  totalLines: number;
  charsEstimated: number;
  /** 单文件超 60k 字符时尾部被截断 */
  truncated: boolean;
}

/** PDF 附件解析预览（仅文字层抽取，扫描件会报错）。 */
export interface PdfPreview {
  filePath: string;
  displayName: string;
  content: string;
  charsEstimated: number;
  truncated: boolean;
}

/**
 * 统一附件预览：后端按扩展名自动分发到 Excel/Text/PDF 解析器返回。
 * tagged union 用 kind 区分，对应后端 AttachmentPreview enum。
 */
export type AttachmentPreview =
  | ({ kind: "excel" } & ExcelPreview)
  | ({ kind: "text" } & TextPreview)
  | ({ kind: "pdf" } & PdfPreview);

/**
 * 发送给 AI 的消息附件。每种 kind 字段不同（参考后端 MessageAttachment）。
 */
export type MessageAttachment =
  | {
      kind: "excel";
      filePath: string;
      displayName: string;
      markdown: string;
      totalRows: number;
      truncatedSheets: string[];
    }
  | {
      kind: "text";
      filePath: string;
      displayName: string;
      content: string;
      truncated: boolean;
    }
  | {
      kind: "pdf";
      filePath: string;
      displayName: string;
      content: string;
      truncated: boolean;
    };

// ─── AI 写文档并归档（T-006） ────────────

export type TargetLength = "short" | "medium" | "long";

export interface DraftNoteRequest {
  topic: string;
  reference?: string | null;
  /** short=100~300 / medium=300~800 / long=800~2000 */
  targetLength?: TargetLength;
}

/** AI 生成的文档草稿（未落库，Modal 里用户确认后才写入）*/
export interface DraftNoteResponse {
  title: string;
  /** Markdown 正文 */
  content: string;
  /** 建议目录路径，如 "工作/周报"；空串 = 根目录 */
  folderPath: string;
  reason?: string | null;
}

// ─── T-007 文档加密 / Vault ─────────────────────

/** Vault 整体状态（三态机）*/
export type VaultStatus = "notset" | "locked" | "unlocked";

/** 文件夹批量加 / 解密结果 */
export interface FolderEncryptResult {
  done: number;
  failed: number;
}

/**
 * 应用启动锁状态（软锁 / 全局进入密码，非真加密）。
 * 与 Rust models::AppLockStatus 对齐。
 */
export interface AppLockStatus {
  /** 是否已设置进入密码（= 锁是否开启） */
  enabled: boolean;
  /** 闲置自动锁定分钟数；0 = 关闭自动锁定 */
  autoLockMinutes: number;
}

// ─── 导入 ─────────────────────────────────────

/** 扫描到的文件在库中的匹配类型（后端扫描时判定） */
export type ImportMatchKind = "new" | "path" | "fuzzy";

/** 扫描到的文件条目 */
export interface ScannedFile {
  path: string;
  /** 相对扫描根的父目录，斜杠统一；根层文件为空串 */
  relative_dir: string;
  name: string;
  size: number;
  /**
   * 去重匹配结果：
   * - "new"   全新文件
   * - "path"  按 source_file_path 精确命中（已导入过）
   * - "fuzzy" 按 (title, content_hash) 兜底命中（用户可能搬动过源文件）
   */
  match_kind: ImportMatchKind;
  /** match_kind 非 "new" 时，指向已存在文档的 id */
  existing_note_id: number | null;
  /** 从所在文件夹名（优先）或文件名识别出的日期 YYYY-MM-DD；不像日记则为 null */
  detected_date: string | null;
  /** 文件夹名与文件名都解析出日期但不一致（以文件夹为准） */
  date_conflict: boolean;
}

/** 历史日记转换：一天对应的候选（可能由多篇文档合并而来） */
export interface DailyCandidate {
  /** 目标日期 YYYY-MM-DD */
  date: string;
  /** 参与这一天的文档 id（与 titles 同序，合并时按此顺序拼接） */
  noteIds: number[];
  titles: string[];
  /** 该日期已存在日记时，指向那条已有日记的 id */
  existingDailyId: number | null;
}

/** 历史日记转换计划（只读扫描结果，给用户预览用） */
export interface DailyConvertPlan {
  /** 单文件日期：直接认领，无损 */
  single: DailyCandidate[];
  /** 多文件日期：按策略合并 / 选主 */
  multi: DailyCandidate[];
  /** 与已有日记冲突的日期 */
  conflicts: DailyCandidate[];
  /** 名字不像日期、被跳过的文件夹名（去重，最多 50 条） */
  skippedFolders: string[];
  dateFrom: string | null;
  dateTo: string | null;
}

/** 一天有多篇文档时怎么办 */
export type MultiFileStrategy = "merge" | "keepFirst" | "skip";
/** 该日期已有日记时怎么办 */
export type DailyConflictStrategy = "skip" | "append";

export interface DailyConvertOptions {
  multiFile: MultiFileStrategy;
  conflict: DailyConflictStrategy;
}

export interface DailyConvertResult {
  convertedDays: number;
  /** 因合并而并入其它文档、随后进回收站的文档数 */
  mergedNotes: number;
  appendedDays: number;
  skippedDays: number;
  /** 日记摘出日期文件夹后，被顺手清掉的空文件夹数 */
  foldersRemoved: number;
  errors: string[];
}

/**
 * 导入冲突策略：遇到已存在的文件怎么处理
 * - "skip"      跳过（默认，最安全）
 * - "duplicate" 创建副本（标题加 " (2)"）
 */
export type ImportConflictPolicy = "skip" | "duplicate";

/** 导入结果 */
export interface ImportResult {
  imported: number;
  skipped: number;
  duplicated: number;
  errors: string[];
  /** T-009: 自动关联的 frontmatter tag 条数（文档 × 标签 笛卡尔次数） */
  tags_attached?: number;
  /** T-009: 解析到 frontmatter 的文档数 */
  frontmatter_parsed?: number;
  /** T-009 Commit 2: 复制到 kb_assets/images 的图片张数 */
  attachments_copied?: number;
  /** T-009 Commit 2: 缺失的图片清单（"文档标题: 原始引用"，已去重） */
  attachments_missing?: string[];
  /** 本次新建的文档 ID（按文件参数顺序，含 Duplicate 副本） */
  noteIds?: number[];
  /** 命中已有文档并按 Skip 策略跳过时记录的现有文档 ID */
  existingNoteIds?: number[];
  /** 按「日期文件夹」识别并标记为日记的篇数（dailyMode 开启时才非 0） */
  daily_marked?: number;
  /** 同一天有多篇、只有第一篇成了日记，其余仍是普通文档的篇数 */
  daily_extra_notes?: number;
}

/** 导入进度 */
export interface ImportProgress {
  current: number;
  total: number;
  file_name: string;
}

/** "打开单个 md 文件"返回结果 */
export interface OpenMarkdownResult {
  noteId: number;
  /** 检测到源文件有变化并已同步回文档 */
  wasSynced: boolean;
}

/** 外部 Markdown「仅浏览」预览结果（只读，不写入数据库） */
export interface MarkdownFilePreview {
  /** 规范化后的绝对路径 */
  path: string;
  /** 文件显示名（含扩展名） */
  fileName: string;
  /** 标题（取正文首个 H1，否则用文件名去扩展名） */
  title: string;
  /** 原始 Markdown 文本 */
  content: string;
  /** 最后修改时间（秒级 unix timestamp） */
  modifiedAt: number | null;
  /** 文件字节数 */
  size: number;
}

/** 孤儿素材类型 */
export type OrphanKind = "image" | "video" | "attachment" | "pdf" | "source" | "task_file";

/** 孤儿原因 */
export type OrphanReason = "notePurged" | "taskPurged" | "unreferenced";

/** 单条孤儿素材 */
export interface OrphanItem {
  kind: OrphanKind;
  /** 绝对路径 */
  path: string;
  /** 按 note_id 分目录的素材有；纯平铺的 images 没有 */
  noteId: number | null;
  size: number;
  reason: OrphanReason;
}

/** 单类素材的孤儿组（UI Tab 内） */
export interface OrphanGroup {
  count: number;
  totalBytes: number;
  /** 实际明细（最多 500 条）*/
  items: OrphanItem[];
  truncated: boolean;
}

/** 全量孤儿扫描结果 */
export type OrphanScanStatus = "ok" | "warn" | "blocked";

export interface OrphanAssetScan {
  images: OrphanGroup;
  videos: OrphanGroup;
  attachments: OrphanGroup;
  pdfs: OrphanGroup;
  sources: OrphanGroup;
  /** 待办附件（v65） */
  taskFiles: OrphanGroup;
  /** 当前库里的未删除笔记数 */
  noteCount: number;
  /** 本次扫描到的孤儿总数 */
  orphanCount: number;
  /** 安全状态：空库禁止清理 / 孤儿多于笔记时警告 */
  status: OrphanScanStatus;
}

/** 孤儿素材清理结果 */
export interface OrphanAssetClean {
  deleted: number;
  freedBytes: number;
  failed: string[];
}

/** 附件信息（save_note_attachment 返回） */
export interface AttachmentInfo {
  /** 绝对路径（前端用来构造 file:// 链接给 opener 打开） */
  path: string;
  /** 原始文件名（展示用） */
  fileName: string;
  /** 字节数（用于显示 "1.2 MB"） */
  size: number;
  /** MIME 类型 */
  mime: string;
}

// ─── 外部 .md 双向同步（写回原文件） ─────────────

/**
 * 文档保存后写回原 .md 文件的结果。
 *
 * - `ok`：写回成功；`assets_copied` = 用户在编辑器里新插入的图被复制到 `<basename>.assets/` 的张数
 * - `skipped`：文档不是从外部 .md 打开的，没什么可写回（默认情况）
 * - `conflict`：原文件 mtime 与上次写回时不一致 = 外部编辑器（VSCode 等）改过文件，
 *   前端应弹 Modal 让用户选「覆盖外部 / 取消」（"覆盖外部" 后端再调一次 `force=true`）
 * - `missing`：原文件被删/移走/挂网盘断开
 */
export type WriteBackResult =
  | { kind: "ok"; assets_copied: number; file_path: string }
  | { kind: "skipped"; reason: string }
  | { kind: "conflict"; external_mtime: number; last_known_mtime: number | null; file_path: string }
  | { kind: "missing"; file_path: string };

// ─── 导出 ─────────────────────────────────────

/** 导出结果 */
export interface ExportResult {
  exported: number;
  errors: string[];
  /** 用户选择的父目录 */
  output_dir: string;
  /** 实际创建的导出根目录（在 output_dir 下自动包一层 Pomegranate导出_YYYYMMDD_HHmmss） */
  root_dir: string;
  /** 拷贝到 .assets/ 的资产文件总数（图片+附件，按物理文件去重） */
  assets_copied: number;
}

/** 单篇导出结果 */
export interface SingleExportResult {
  /** 实际创建的文档根目录（含 .md 与 assets/） */
  root_dir: string;
  /** .md 文件绝对路径 */
  file_path: string;
  /** 拷贝到 assets/ 的资产文件数 */
  assets_copied: number;
}

/** T-020 Word 导出结果 */
export interface WordExportResult {
  filePath: string;
  imagesEmbedded: number;
  imagesMissing: number;
  /** 拷贝到 `<docx 同名>.attachments/` 旁挂目录里的非图片附件数 */
  attachmentsCopied: number;
  /** 转换器路径中直接内嵌为 data: 链接的非图片附件数 */
  attachmentsInlined: number;
  /** 实际使用的生成引擎：structured = 编辑器 JSON 结构化渲染；converter = 本机 Office/WPS/LibreOffice；native = HTML/Markdown 兜底 */
  engine: "structured" | "converter" | "native";
}

/** T-020 HTML 导出结果（单文件，图片 + 非图片附件均内嵌） */
export interface HtmlExportResult {
  filePath: string;
  imagesInlined: number;
  imagesMissing: number;
  /** 内嵌为 data: 下载链接的非图片附件数 */
  attachmentsInlined: number;
  /** 解析失败的附件链接数 */
  attachmentsMissing: number;
}

/** EPUB 导出结果（单篇 / 合并共用） */
export interface EpubExportResult {
  filePath: string;
  /** 合并进 EPUB 的章节数 */
  chapters: number;
  /** 复制进 EPUB 的图片数 */
  imagesEmbedded: number;
  imagesMissing: number;
  /** 成功转为 MathML 的公式数 */
  mathConverted: number;
  /** 转换失败、降级为文本的公式数 */
  mathFailed: number;
}

/** 合并导出的目标格式（与 Rust 侧 MergeFormat 对齐） */
export type MergeFormat = "markdown" | "html" | "epub" | "word";

/** 合并导出结果：一个文件夹合成的单个文件 */
export interface MergeExportResult {
  filePath: string;
  /** 实际合并进文档的文档篇数 */
  notesMerged: number;
  imagesInlined: number;
  imagesMissing: number;
}

/** 导出进度 */
export interface ExportProgress {
  current: number;
  total: number;
  file_name: string;
}

// ─── 首页统计 ─────────────────────────────────

/** 首页统计数据 */
export interface DashboardStats {
  total_notes: number;
  total_folders: number;
  total_tags: number;
  total_links: number;
  today_updated: number;
  total_words: number;
  /** 最后一次「写作」时间（含日记，排除导入文档）；无手写文档时为 null */
  last_written_at: string | null;
}

// ─── 日记中心 ─────────────────────────────────

/** 日记列表项（前端按年月分组渲染用） */
export interface DailyEntry {
  id: number;
  title: string;
  /** YYYY-MM-DD */
  daily_date: string;
  updated_at: string;
  /** 正文字数（notes.word_count）；加密日记为 0 */
  word_count: number;
}

// ─── 写作趋势 ─────────────────────────────────

/** 每日写作统计 */
export interface DailyWritingStat {
  date: string;
  note_count: number;
  word_count: number;
}

/** 某天编辑过的一篇笔记（首页热力图点开当天时列出） */
export interface DayNoteItem {
  id: number;
  title: string;
  word_count: number;
  is_daily: boolean;
  note_type: NoteType;
  updated_at: string;
}

/** 某天编辑过的笔记 */
export interface NotesOnDay {
  notes: DayNoteItem[];
  /** 隐藏笔记只报数量 */
  hidden_count: number;
}

// ─── 文档模板 ─────────────────────────────────

/** 文档模板 */
export interface NoteTemplate {
  id: number;
  name: string;
  description: string;
  content: string;
  created_at: string;
}

/** 创建/更新模板入参 */
export interface NoteTemplateInput {
  name: string;
  description: string;
  content: string;
}

// ─── 通用 ─────────────────────────────────────

/** 分页响应 */
export interface PageResult<T> {
  items: T[];
  total: number;
  page: number;
  page_size: number;
}

/**
 * 批量恢复文档的结果（与后端 RestoreBatchResult 对齐，serde camelCase）
 *
 * `toRoot` = 其中因原文件夹已被删除而落到根目录的条数
 */
export interface RestoreBatchResult {
  restored: number;
  toRoot: number;
}

/** 回收站自动清理设置（与后端 TrashAutoPurge 对齐） */
export interface TrashAutoPurge {
  /** 删除满多少天自动永久删除；0 = 从不 */
  days: number;
  /** 规则生效时间（本地时间 YYYY-MM-DD HH:MM:SS） */
  since: string;
}

// ─── 同步 ─────────────────────────────────────

/** 同步范围：控制本次同步包含哪些数据 */
export interface SyncScope {
  notes: boolean;
  images: boolean;
  pdfs: boolean;
  sources: boolean;
  settings: boolean;
}

export const DEFAULT_SYNC_SCOPE: SyncScope = {
  notes: true,
  images: true,
  pdfs: true,
  sources: true,
  settings: true,
};

/** 导入模式 */
export type SyncImportMode = "merge" | "overwrite";

/** WebDAV 配置 */
export interface WebDavConfig {
  url: string;
  username: string;
  /** 前端传入时使用；后端读取时从 keyring 取 */
  password?: string;
  /** DAO 解不开库里的凭据密文时打的标记（不是真实配置字段，导出前需剥离） */
  _secretUnreadable?: boolean;
}

/** 同步数据统计 */
export interface SyncStats {
  notesCount: number;
  foldersCount: number;
  tagsCount: number;
  imagesCount: number;
  pdfsCount: number;
  sourcesCount: number;
  /** 资产总大小（字节）*/
  assetsSize: number;
}

/** 云端快照条目（多设备场景，一台一个 kb-sync-<device>.zip） */
export interface RemoteSnapshot {
  filename: string;
  device: string;
}

/** 云端 manifest（快照元信息） */
export interface SyncManifest {
  /** 同步包**格式**版本（与数据库结构无关，恒为 1） */
  schemaVersion: number;
  device: string;
  exportedAt: string;
  appVersion: string;
  scope: SyncScope;
  stats: SyncStats;
  /** 导出端是否为 dev build；导入端据此拒绝跨 dev/prod 导入。老包无此字段 */
  isDev?: boolean;
  /**
   * 导出时 app.db 的 schema 版本（`PRAGMA user_version`）。
   * 导入端用它做前置拦截：高于当前应用支持的版本直接拒绝，
   * 否则导入后应用下次启动会打不开数据库。老包无此字段（改由实读库文件兜底校验）。
   */
  dbUserVersion?: number;
}

/** 同步操作结果 */
export interface SyncResult {
  stats: SyncStats;
  finishedAt: string;
}

/** 同步历史记录 */
export interface SyncHistoryItem {
  id: number;
  direction: string;
  startedAt: string;
  finishedAt: string | null;
  success: boolean;
  error: string | null;
  statsJson: string;
}

// ─── 待办任务 ───────────────────────────────────

export type TaskPriority = 0 | 1 | 2; // 0=urgent / 1=normal / 2=low
/**
 * 任务状态：0=未完成 / 1=已完成 / 2=已放弃
 *
 * 「放弃」区别于「删除」：留在库里可查可恢复，但不进待办列表、不提醒、
 * 不计入完成率。事情黄了是常态——删掉会丢历史，标记完成会污染统计。
 */
export type TaskStatus = 0 | 1 | 2;
/** 已放弃：判断时用这个常量，别散落魔法数字 2 */
export const TASK_STATUS_ABANDONED = 2 as const;
/** 任务是否已放弃 */
export function isAbandoned(t: { status: TaskStatus }): boolean {
  return t.status === TASK_STATUS_ABANDONED;
}
export type TaskLinkKind = "note" | "path" | "url";
/** 循环规则：不循环 / 每天 / 每周 / 每月 */
export type TaskRepeatKind = "none" | "daily" | "weekly" | "monthly";

export interface TaskLink {
  id: number;
  task_id: number;
  kind: TaskLinkKind;
  target: string;
  label: string | null;
}

/** 任务附件（v65 task_attachments）：图片显示缩略图，其它文件显示文件条 */
/** 粘贴 HTML 里引用的图片读出来的字节（load_paste_image），草稿预览用 */
export interface PasteImage {
  file_name: string;
  mime: string;
  base64: string;
}

export interface TaskAttachment {
  id: number;
  task_id: number;
  /** 相对数据目录的 POSIX 路径；显示时拼 kb-asset:// 走 resolveAssetSrc */
  rel_path: string;
  file_name: string;
  mime: string;
  size: number;
  sort_order: number;
  created_at: string;
}

export interface Task {
  id: number;
  title: string;
  description: string | null;
  priority: TaskPriority;
  important: boolean;
  status: TaskStatus;
  /** 'YYYY-MM-DD' 或 'YYYY-MM-DD HH:MM:SS'；前者视作当天 23:59:59 */
  due_date: string | null;
  completed_at: string | null;
  created_at: string;
  updated_at: string;
  /** 提前 N 分钟提醒；null=不提醒 */
  remind_before_minutes: number | null;
  /** 上次已触发提醒的时刻，去重用 */
  reminded_at: string | null;
  /** 循环规则 */
  repeat_kind: TaskRepeatKind;
  /** 每 N 个单位 */
  repeat_interval: number;
  /** ISO 1..7（Mon..Sun）逗号分隔；仅 weekly 有意义 */
  repeat_weekdays: string | null;
  /** 循环截止日期 'YYYY-MM-DD' */
  repeat_until: string | null;
  /** 总触发次数上限（含首次） */
  repeat_count: number | null;
  /** 已触发次数 */
  repeat_done_count: number;
  /** AI 智能规划批次 ID（手动创建为 null） */
  source_batch_id: string | null;
  /** 标签 ID 列表（v108 起与文档标签共用 tags 表；旧「分类」已合并至此）；空 = 未分类 */
  tag_ids: number[];
  /** 父任务 ID；null = 主任务，非 null = 子任务 */
  parent_task_id: number | null;
  /** 已完成子任务数（仅主任务有意义；子任务恒为 0） */
  subtask_done: number;
  /** 总子任务数 */
  subtask_total: number;
  /** 附件数（v65；列表 / 子任务列表才填，其它接口恒为 0） */
  attachment_count?: number;
  /** 稍后提醒的再次提醒时刻（v67）；推迟不改 due_date，只写这里。null = 没在推迟 */
  snooze_until?: string | null;
  links: TaskLink[];
  /** 工作流看板列归属：'todo' / 'doing' / 'done'（v40 引入） */
  kanban_stage: KanbanStage;
  /** 所属项目 ID（v41 引入）；null = 无项目 */
  project_id: number | null;
  /** 甘特图开始日期 'YYYY-MM-DD'（v41 引入）；null = 没指定开始时间 */
  start_date: string | null;
}

/** 工作流看板的列归属 */
export type KanbanStage = "todo" | "doing" | "done";

// ─── 项目（v41） ──────────────────────────────────

/** 项目（工作流容器，含时间维度和归档状态） */
export interface Project {
  id: number;
  name: string;
  description: string | null;
  color: string;
  /** 计划开始日期 'YYYY-MM-DD' */
  startDate: string | null;
  /** 计划结束日期 'YYYY-MM-DD' */
  endDate: string | null;
  archived: boolean;
  sortOrder: number;
  createdAt: string;
  updatedAt: string;
  /** 项目下未完成任务数（status=0，只计主任务） */
  activeTaskCount: number;
  /** 项目下已完成任务数（status=1，只计主任务） */
  doneTaskCount: number;
}

export interface CreateProjectInput {
  name: string;
  description?: string | null;
  color?: string | null;
  startDate?: string | null;
  endDate?: string | null;
}

// ─── Dataview 块（v1.12） ──────────────────────────

/** Dataview 块内存储的配置（在 content 里以 JSON 形式编码到 data-dataview 属性） */
export type DataviewKind =
  | "recent-notes"
  | "notes-by-tag"
  | "notes-by-folder"
  | "pending-tasks"
  | "tasks-by-project";

export interface DataviewConfig {
  kind: DataviewKind;
  /** 各模板自己用：tag / folderId / projectId */
  tag?: string;
  folderId?: number;
  projectId?: number;
  limit?: number;
  /** 可选自定义标题；不填则按 kind 显示默认标题 */
  title?: string;
}

/** 后端 DataviewRow 的前端表示（驼峰对齐 #[serde(rename_all = "camelCase")]） */
export interface DataviewRow {
  title: string;
  subtitle: string | null;
  linkKind: "note" | "task";
  linkId: number;
  updatedAt: string;
  extra?: unknown;
}

export interface UpdateProjectInput {
  name?: string;
  description?: string;
  clearDescription?: boolean;
  color?: string;
  startDate?: string;
  clearStartDate?: boolean;
  endDate?: string;
  clearEndDate?: boolean;
  archived?: boolean;
  sortOrder?: number;
}

export interface TaskLinkInput {
  kind: TaskLinkKind;
  target: string;
  label?: string | null;
}

export interface CreateTaskInput {
  title: string;
  description?: string | null;
  priority?: TaskPriority;
  important?: boolean;
  due_date?: string | null;
  remind_before_minutes?: number | null;
  links?: TaskLinkInput[];
  repeat_kind?: TaskRepeatKind;
  repeat_interval?: number;
  repeat_weekdays?: string | null;
  repeat_until?: string | null;
  repeat_count?: number | null;
  /** AI 智能规划批次 ID（同次生成共享一个 UUID，可一键撤销整批） */
  source_batch_id?: string | null;
  /** 标签 ID 列表（v108 起与文档标签共用 tags 表）；不传 = 无标签 */
  tag_ids?: number[];
  /** 父任务 ID；传则创建为该任务的子任务，不传 = 创建主任务 */
  parent_task_id?: number | null;
  /** 所属项目 ID（v41 引入）；不传或 null = 无项目 */
  project_id?: number | null;
  /** 甘特图开始日期 'YYYY-MM-DD'（v41 引入） */
  start_date?: string | null;
}

export interface UpdateTaskInput {
  title?: string;
  description?: string | null;
  priority?: TaskPriority;
  important?: boolean;
  due_date?: string | null;
  clear_due_date?: boolean;
  remind_before_minutes?: number | null;
  clear_remind_before_minutes?: boolean;
  repeat_kind?: TaskRepeatKind;
  repeat_interval?: number;
  repeat_weekdays?: string | null;
  clear_repeat_weekdays?: boolean;
  repeat_until?: string | null;
  clear_repeat_until?: boolean;
  repeat_count?: number | null;
  clear_repeat_count?: boolean;
  /** 整体替换任务的标签；不传 = 不动，空数组 = 清空（落到未分类） */
  tag_ids?: number[];
  /** 改所属项目；不传 = 不动 */
  project_id?: number | null;
  /** 传 true 显式清空 project_id（落到"无项目"） */
  clear_project_id?: boolean;
  /** 甘特图开始日期 'YYYY-MM-DD'；不传 = 不动 */
  start_date?: string | null;
  /** 传 true 显式清空 start_date */
  clear_start_date?: boolean;
}

export interface TaskQuery {
  status?: TaskStatus;
  /** 多状态筛选（非空时优先于 status） */
  statuses?: TaskStatus[];
  keyword?: string;
  priority?: TaskPriority;
  /** 某个标签（含其所有子孙标签）过滤 */
  tag_id?: number | null;
  /** 多个标签（含各自子孙标签；非空时优先于 tag_id） */
  tag_ids?: number[];
  /** 只看归属该项目（tags.id，kind='project'）的任务 */
  project_id?: number | null;
  /** 多个项目（非空时优先于 project_id） */
  project_ids?: number[];
  /** true 时只看没有任何标签的任务（"未分类"） */
  untagged?: boolean;
  /** 日记页「当天待办」：'YYYY-MM-DD'，截止在这天或这天完成的待办（不含已放弃） */
  day?: string;
  /** 配合 day：再带上截止早于这天、仍未完成的 */
  include_overdue?: boolean;
}

// ─── 文档任务（正文 - [ ] / - [x] 汇总） ─────────

/** 文档正文里的一条 Markdown 任务（Rust services::note_tasks::NoteTask） */
export interface NoteTask {
  note_id: number;
  note_title: string;
  folder_id: number | null;
  is_daily: boolean;
  /** 日记对应的日期（yyyy-mm-dd）；非日记为 null */
  daily_date: string | null;
  note_updated_at: string;
  /** 0 起的行号；勾选时和 text 一起回传做双重定位 */
  line: number;
  checked: boolean;
  text: string;
  /** 缩进层级，子任务用 */
  depth: number;
}

export interface NoteTaskToggleResult {
  /** 外部 .md 写回结果；null = 笔记没关联外部文件 */
  writeback: WriteBackResult | null;
}

// ─── 待办分类（v108 已合并进文档「标签」tags 表，使用 Tag 类型 + tagApi） ───

export interface TaskStats {
  totalTodo: number;
  totalDone: number;
  urgentTodo: number;
  overdue: number;
  dueToday: number;
}

/** 顶栏 Ctrl+K 搜索的待办命中（轻量结果，与 SearchResult 对齐风格） */
export interface TaskSearchHit {
  id: number;
  title: string;
  /** description 截断 */
  snippet: string;
  /** 0=todo / 1=done */
  status: TaskStatus;
  /** 0=urgent / 1=normal / 2=low */
  priority: TaskPriority;
  dueDate: string | null;
}

// ─── AI 提示词库 ───────────────────────────────

/**
 * AI 写作结果插入模式
 * - `replace`：用结果替换选中的文本（默认；改写/扩展/翻译等）
 * - `append`：在选区末尾追加（续写场景）
 * - `popup`：只展示给用户看，不自动插入（总结场景）
 */
export type PromptOutputMode = "replace" | "append" | "popup";

export interface PromptTemplate {
  id: number;
  title: string;
  description: string;
  prompt: string;
  outputMode: PromptOutputMode;
  icon: string | null;
  isBuiltin: boolean;
  builtinCode: string | null;
  /** 所属分组；null 视为默认组（快捷指令） */
  groupId: number | null;
  /** 组内排序 */
  sortOrder: number;
  enabled: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface PromptTemplateInput {
  title: string;
  description?: string | null;
  prompt: string;
  outputMode?: PromptOutputMode;
  icon?: string | null;
  /** 所属分组；新建缺省落到默认组（快捷指令） */
  groupId?: number | null;
  sortOrder?: number | null;
  enabled?: boolean | null;
}

/** AI 提示词分组：划词快捷框为每组渲染一个折叠下拉 */
export interface PromptGroup {
  id: number;
  name: string;
  isBuiltin: boolean;
  /** 'quick' | 'translate' | null（用户自建） */
  builtinCode: string | null;
  sortOrder: number;
  createdAt: string;
  updatedAt: string;
}

// ─── T-024 同步 V1 ─────────────────────────────

export type SyncBackendKind = "local" | "webdav" | "s3" | "lan";

/** 局域网同步（手机 ↔ 本机）状态，对应 Rust `services::lan_sync::LanSyncStatus` */
export interface LanSyncStatus {
  enabled: boolean;
  running: boolean;
  port: number;
  /** 本机局域网地址，手机连这些 */
  hosts: string[];
  deviceName: string;
  /** 证书指纹（可与手机上显示的核对） */
  fingerprint: string | null;
  /** 「本机中转」同步源 id */
  backendId: number | null;
  /** 最近一次收到手机改动的时间（本地时间 YYYY-MM-DD HH:MM:SS） */
  lastClientSync: string | null;
  /** 「本机中转」源最近一次同步失败的错误 */
  hostLastError: string | null;
  /** 本机所有可选的 IPv4 网卡（已按自动模式的推荐顺序排好） */
  interfaces: LanInterface[];
  /** 用户指定的网卡名；null = 自动 */
  selectedIface: string | null;
  /** 指定的网卡当前不在（拔了网线 / 关了虚拟机），已临时退回自动 */
  selectedIfaceMissing: boolean;
}

/** 一块带 IPv4 的网卡，对应 Rust `services::lan_sync::LanInterface` */
export interface LanInterface {
  name: string;
  ip: string;
  /** 按网卡名判断的虚拟网卡（虚拟机 / WSL / Docker / VPN 等） */
  isVirtual: boolean;
  /** 私网地址（10/8、172.16/12、192.168/16） */
  isPrivate: boolean;
  /** 出口网卡（默认路由） */
  isDefaultRoute: boolean;
}

export interface SyncBackend {
  id: number;
  kind: SyncBackendKind;
  name: string;
  configJson: string;
  enabled: boolean;
  autoSync: boolean;
  syncIntervalMin: number;
  lastPushTs: string | null;
  lastPullTs: string | null;
  createdAt: string;
  updatedAt: string;
  /** 最近一次同步（pull / push）失败的错误，成功后由后端清空 */
  lastError?: string | null;
  /** lastError 发生时间（本地时间 YYYY-MM-DD HH:MM:SS） */
  lastErrorAt?: string | null;
}

export interface SyncBackendInput {
  kind: SyncBackendKind;
  name: string;
  configJson: string;
  enabled?: boolean | null;
  autoSync?: boolean | null;
  syncIntervalMin?: number | null;
}

/** 多端同步范围模式；三者互斥 */
export type SyncScopeMode = "all" | "include" | "exclude";

/** 同步范围设置页的文件夹节点 */
export interface SyncScopeNode {
  id: number;
  /** 跨端稳定 ID；null = 不参与同步（外部挂载 / 未分配） */
  stableUuid: string | null;
  name: string;
  parentId: number | null;
  /** 子树内（含自身）活跃文档数 */
  noteCount: number;
  syncable: boolean;
  mountId: number | null;
  children: SyncScopeNode[];
}

/** 同步范围完整视图 */
export interface SyncScopeView {
  mode: SyncScopeMode;
  /** 归一化后的白名单 / 黑名单顶层节点；全部同步时为空 */
  roots: string[];
  uncategorizedAllowed: boolean;
  uncategorizedNoteCount: number;
  totalNoteCount: number;
  tree: SyncScopeNode[];
}

export interface ManifestEntry {
  stableId: string;
  title: string;
  contentHash: string;
  updatedAt: string;
  remotePath: string;
  tombstone: boolean;
  folderPath: string;
  /** 是否每日笔记（旧 manifest 无此字段；修复日记跨端重复 bug 时加入） */
  isDaily?: boolean;
  /** 每日笔记的日期 YYYY-MM-DD（isDaily=true 时有值） */
  dailyDate?: string | null;
  /** 是否隐藏文档（旧 manifest 无此字段；修复隐藏文档跨端变可见时加入） */
  isHidden?: boolean;
  /**
   * Bug 12a: 文档标签名列表（按 name 跨端，不带 id/color）。
   * - undefined / null：旧客户端 manifest / 加密文档 / tombstone → pull 端不动本地
   * - []：该文档当前无标签 → pull 端清空本地
   * - ["a", "b"]：替换为该列表
   */
  tags?: string[] | null;
}

export interface SyncManifestV1 {
  manifestVersion: number;
  appVersion: string;
  device: string;
  generatedAt: string;
  entries: ManifestEntry[];
}

export interface SyncPushResult {
  uploaded: number;
  deletedRemote: number;
  skipped: number;
  /** T-S024: 上传的附件数（远端原先没有，本机新传） */
  attachmentsUploaded?: number;
  /** T-S024: 跳过的附件数（has_attachment=true，远端已存在） */
  attachmentsSkipped?: number;
  errors: string[];
}

export interface SyncPullResult {
  downloaded: number;
  deletedLocal: number;
  conflicts: number;
  /** T-S024: 下载的附件数（远端 manifest 列了但本机没有的） */
  attachmentsDownloaded?: number;
  /**
   * 因 vault meta 不匹配 / 缺失而被跳过的加密文档数。
   * >0 时前端弹提示告知用户（避免"加密文档看着同步了实则被静默跳过"）。
   * 旧后端无此字段 → undefined，按 0 处理。
   */
  encryptedSkipped?: number;
  /** 远端要求删除但数量异常大而暂停的文档数；>0 时问用户确认后带 allowMassDelete 再拉一次 */
  deletionsHeld?: number;
  /** 拉取前本机未删除的文档数 */
  localNotes?: number;
  errors: string[];
}

/** T-S025: 孤儿附件 GC 结果 */
export interface SyncGcResult {
  /** 本次真删除的孤儿附件数（超过宽限期） */
  deleted: number;
  /** 本次新打标记的孤儿数（还在宽限期内，未删） */
  newlyMarked: number;
  /** 之前被标记但现在又被引用 → 移除标记的数量 */
  unmarked: number;
  /** 远端 attachments/ 下的附件总数 */
  remoteTotal: number;
  /** 单个文件删除失败的错误清单 */
  errors: string[];
}

/** T-S051: 一条待解决的同步冲突（本地/远端各改各的那条文档） */
export interface SyncConflictItem {
  /** 所属同步源 id */
  backendId: number;
  /** 同步源名字（"我的坚果云"等） */
  backendName: string;
  /** 文档 stable_uuid */
  stableId: string;
  /** 本地文档 id；本地已无此文档 → null */
  noteId: number | null;
  /** 文档标题 */
  title: string;
  /** 冲突文件绝对路径（resolve 时回传） */
  conflictFilePath: string;
  /** 冲突文件名（仅展示） */
  conflictFileName: string;
  /** 冲突文件创建时间（≈ 远端冲突版本被拉下来的时间），best-effort，可能为 null */
  detectedAt: string | null;
  /** 本地文档当前正文（加密文档 / 本地已无 → 空串） */
  localContent: string;
  /** 远端冲突版本正文（已去掉 # 标题前缀；加密文档 → 空串） */
  remoteContent: string;
  /** 是否加密文档（加密文档不支持在此合并，UI 只给"忽略"） */
  encrypted: boolean;
  /** 本地是否已无此文档（只能"用远端（重建）"或"忽略"） */
  noteMissingLocally: boolean;
}

/** T-S051: 冲突解决方式 */
export type SyncConflictResolution = "keep_local" | "use_remote" | "merged";

export interface SyncV1ProgressEvent {
  backendId: number;
  /** "compute" | "diff" | "upload" | "download" | "manifest" | "apply" | "done" */
  phase: string;
  current: number;
  total: number;
  message: string;
}

// ─── T-013 自定义数据目录 ──────────────────────

/** 数据目录来源
 *
 * - `env`：环境变量 `KB_DATA_DIR` 临时覆盖
 * - `portable`：exe 同级 `portable.txt` 哨兵（便携模式 / portable.zip 发行包）
 * - `pointer`：用户在 UI 改路径写入的指针文件 `data_dir.txt`
 * - `default`：默认 framework_app_data_dir（C 盘 AppData）
 */
export type DataDirSource = "env" | "portable" | "pointer" | "default";

/** 当前数据目录解析结果 */
export interface ResolvedDataDir {
  /** 框架默认 app_data_dir（OS 给的固定位置）*/
  defaultDir: string;
  /** 当前生效的数据根目录 */
  currentDir: string;
  /** 来源（env / portable / pointer / default）*/
  source: DataDirSource;
  /** 指针文件里写的路径（可能与 current 不一致：env 临时覆盖时；portable 模式下为 null） */
  pendingDir: string | null;
  /** 指针指向的目录不存在时回落默认目录，并在此返回丢失的路径 */
  missingDir?: string | null;
}

/** 数据库文件来源：pointer = 用户在设置中选择的 app.db 文件；default = <数据目录>/app.db */
export type DbFileSource = "pointer" | "default";

/** 当前数据库文件解析结果（可选自定义 app.db 文件） */
export interface ResolvedDbFile {
  /** 默认数据库文件路径（当前数据目录下） */
  defaultFile: string;
  /** 当前实际打开的数据库文件 */
  currentFile: string;
  source: DbFileSource;
  /** 待生效（已写入指针、重启后使用）的自定义文件路径 */
  pendingFile: string | null;
  /** 指针指向但不可用（不存在/无效）的文件路径 */
  missingFile?: string | null;
  /** 多开实例下不支持自定义数据库文件 */
  customSupported: boolean;
}

/** 选择数据库文件前的只读探查结果 */
export interface DbFileInspect {
  path: string;
  exists: boolean;
  isFile: boolean;
  isSqlite: boolean;
  /** 主文件 + WAL + SHM 总字节数 */
  size: number;
  modifiedAt: string | null;
}

/** 启动期数据库恢复提示 */
export interface DbRecoveryNotice {
  recoveredAt: string;
  /** 用来顶替的自动备份路径；空库启动时为 null */
  usedBackup: string | null;
}

/** 切换数据目录前的只读探查结果 */
export interface DataDirInspect {
  dir: string;
  exists: boolean;
  /** 目录里是否已有知识库（含仅 WAL 存在的情况） */
  hasDb: boolean;
  dbFile: string | null;
  /** 笔记数（副本上统计；打不开时为 null） */
  noteCount: number | null;
  /** 数据库组（主文件 + WAL + SHM）字节数 */
  size: number;
  modifiedAt: string | null;
}

/** 迁移 marker 状态 */
export type MigrationStatus = "pending" | "in_progress" | "crashed" | "done";

/** 迁移 marker（启动期检测） */
export interface MigrationMarker {
  from: string;
  to: string;
  status: MigrationStatus;
  /** rust 是 snake_case，serde 默认序列化保持 snake；这里用相同字段名 */
  started_at: string;
  updated_at: string;
  completed_items: string[];
  /** 上次失败原因（status="crashed" 时有值） */
  last_error?: string | null;
}

/** 迁移进度事件（splash 窗口监听用）*/
export interface MigrationProgress {
  /** "scan" | "copy_file" | "copy_dir" | "verify" | "done" | "error" */
  phase: string;
  currentFile: string;
  itemIndex: number;
  itemTotal: number;
  bytesDone: number;
  bytesTotal: number;
  message: string;
}

// ─── M5-2: 外部 MCP Server ─────────────────────────────────────

export interface McpServer {
  id: number;
  name: string;
  transport: string;
  command: string;
  args: string[];
  env: Record<string, string>;
  enabled: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface McpServerInput {
  name: string;
  transport?: string;
  command: string;
  args?: string[];
  env?: Record<string, string>;
  enabled?: boolean;
}

// ─── 语音识别（ASR）─────────────────────────────

/** ASR 服务商。当前只支持阿里云 DashScope；后续接入新厂商时在这里加值。 */
export type AsrProviderKind = "dashscope" | "local";

/**
 * ASR 配置（与 Rust `AsrConfig` 对齐，camelCase 序列化）。
 *
 * 配置存到后端 `app_config` 表 `asr.*` KV，不走独立表。
 * `apiKey` 明文保存（与 ai_models.api_key 风格一致）。
 */
export interface AsrConfig {
  provider: AsrProviderKind;
  apiKey: string;
  /** 模型 ID，如 `qwen3-asr-flash-filetrans` / `paraformer-v2` */
  model: string;
  /** 区域："beijing"（默认）/ "singapore" */
  region: string;
  enabled: boolean;
  /** 识别后是否调用默认 AI 模型纠正术语（只发文本，不发音频） */
  correctionEnabled: boolean;
}

/** ASR 术语词表条目（后端 `asr_vocabulary` 表） */
export interface AsrVocabularyTerm {
  id: number;
  /** 标准写法，如 "Tauri" */
  term: string;
  /** 常被听错的写法，如 ["涛瑞", "陶瑞"] */
  aliases: string[];
  createdAt: string;
}

/** 一处被采纳的术语替换 */
export interface AsrTextChange {
  from: string;
  to: string;
}

/** 识别文本纠错结果 */
export interface AsrCorrectionResult {
  original: string;
  corrected: string;
  /** 为空表示未改动 */
  changes: AsrTextChange[];
}

/**
 * 本地离线识别资源状态。
 *
 * 引擎（sherpa-onnx CLI）与模型（SenseVoice Small INT8）都按需下载，
 * 不随安装包分发；`ready = engineReady && modelReady`。
 */
export interface AsrLocalModelStatus {
  modelId: string;
  modelName: string;
  ready: boolean;
  engineReady: boolean;
  modelReady: boolean;
  /** 已占用磁盘字节数（引擎 + 模型） */
  bytesOnDisk: number;
  /** 预估值（下载前提示用） */
  approxBytes: number;
  /** 不可用原因，就绪时为 null */
  message: string | null;
}

/** `asr-local:progress` 事件负载 */
export interface AsrLocalProgress {
  modelId: string;
  /** engine / model / extracting / done */
  stage: string;
  file: string;
  downloaded: number;
  total: number;
  /** 0-100；total 未知时为 0 */
  percent: number;
}

/** 转录请求：把录音 base64 + MIME 提交给后端 */
export interface TranscribeRequest {
  /** 音频 base64（不含 data:xxx;base64, 前缀） */
  audioBase64: string;
  /** 音频 MIME，如 "audio/wav" / "audio/webm;codecs=opus" */
  mime: string;
  /** 语言提示（zh / en / auto），缺省让模型自动检测 */
  language?: string;
}

/** 转录结果 */
export interface TranscribeResult {
  text: string;
  latencyMs: number;
  model: string;
}

/** 「测试连接」结果 */
export interface AsrTestResult {
  ok: boolean;
  latencyMs: number;
  /** 失败时的简短中文原因；成功时为 null */
  message: string | null;
}

// ─── 闪卡 + FSRS 复习 ────────────────────────────────────────

/**
 * 闪卡。
 *
 * FSRS state：0=New, 1=Learning, 2=Review, 3=Relearning
 *   与 ts-fsrs 的 State 枚举值一致；写入/读出都用整数。
 *
 * Rust 侧字段名用 snake_case，serde 默认不改名，所以这里 TS 也保持 snake_case
 * （与 Note 等老类型风格一致）。
 */
export interface Card {
  id: number;
  note_id: number | null;
  front: string;
  back: string;
  deck: string;

  // FSRS 调度状态
  due: string;
  stability: number;
  difficulty: number;
  elapsed_days: number;
  scheduled_days: number;
  reps: number;
  lapses: number;
  state: number;
  last_review: string | null;

  is_deleted: boolean;
  created_at: string;
  updated_at: string;
}

export interface CreateCardInput {
  front: string;
  back: string;
  deck?: string;
  noteId?: number | null;
}

/** ts-fsrs 算好的新调度状态 + 用户评分，提交给后端 review_card */
export interface ReviewCardInput {
  cardId: number;
  /** 1=Again, 2=Hard, 3=Good, 4=Easy（与 ts-fsrs Rating 枚举一致） */
  rating: number;
  state: number;
  due: string;
  stability: number;
  difficulty: number;
  elapsedDays: number;
  lastElapsedDays: number;
  scheduledDays: number;
}

export interface CardReviewLog {
  id: number;
  cardId: number;
  rating: number;
  state: number;
  due: string;
  stability: number;
  difficulty: number;
  elapsedDays: number;
  lastElapsedDays: number;
  scheduledDays: number;
  review: string;
}

export interface CardStats {
  dueToday: number;
  learning: number;
  review: number;
  newCards: number;
  total: number;
}

// ─── 插件化待办（阶段 2）─────────────────────────

/** 插件可见的任务过滤条件 */
export interface PluginTaskFilter {
  tagId?: number | null;
  status?: 'pending' | 'completed' | 'archived';
  parentTaskId?: number | null;
  dueBefore?: string;
  dueAfter?: string;
  limit?: number;
  offset?: number;
}

/** 插件可见的任务对象（脱敏，不含 sourceBatchId 等内部字段） */
export interface PluginTaskView {
  id: number;
  title: string;
  description: string | null;
  status: 'pending' | 'completed' | 'archived';
  priority: number;
  important: boolean;
  dueAt: string | null;
  remindBeforeMinutes: number | null;
  tagIds: number[];
  parentTaskId: number | null;
  createdAt: string;
  updatedAt: string;
}

/** 插件视图 render 函数接收的 props */
export interface TaskViewProps {
  tasks: PluginTaskView[];
  filter: PluginTaskFilter;
  api: {
    complete(id: number): Promise<void>;
    openDetail(id: number): void;
    update(id: number, patch: Partial<PluginTaskView>): Promise<void>;
  };
}

/** 插件创建任务入参 */
export interface PluginCreateTaskInput {
  title: string;
  description?: string | null;
  priority?: number;
  important?: boolean;
  dueAt?: string | null;
  remindBeforeMinutes?: number | null;
  tagIds?: number[];
  parentTaskId?: number | null;
}

// ─── 任务执行会话 ─────────────────────────────────

export type SessionStatus = "idle" | "running" | "waiting_confirm" | "paused" | "completed";
export type PhaseStatus = "pending" | "running" | "waiting_confirm" | "completed" | "skipped" | "failed";

export interface TaskSession {
  id: string;
  plan_path: string;
  plan_name: string;
  status: SessionStatus;
  current_phase_index: number;
  total_phases: number;
  created_at: string;
  updated_at: string;
}

export interface ExecutionPhase {
  id: string;
  session_id: string;
  index_num: number;
  name: string;
  description: string;
  status: PhaseStatus;
  files_modified?: string | null;
  result_summary?: string | null;
  started_at?: string | null;
  finished_at?: string | null;
}

export interface ExecutionLog {
  id: number;
  session_id: string;
  phase_id?: string | null;
  level: string;
  message: string;
  created_at: string;
}

export interface CreateExecutionLogInput {
  session_id: string;
  phase_id?: string | null;
  level: string;
  message: string;
}

export interface ParsedPlan {
  name: string;
  phases: PhaseDraft[];
}

export interface PhaseDraft {
  id: string;
  name: string;
  description: string;
}

export interface TaskSessionDetail {
  session: TaskSession;
  phases: ExecutionPhase[];
}

/** 插件更新任务入参 */
export interface PluginUpdateTaskInput {
  title?: string;
  description?: string;
  priority?: number;
  important?: boolean;
  dueAt?: string | null;
  remindBeforeMinutes?: number | null;
  tagIds?: number[];
  clearDueAt?: boolean;
  clearRemindBeforeMinutes?: boolean;
}

// ─── 项目文件夹会话 ─────────────────────────────────

export interface ProjectSession {
  id: string;
  projectName: string;
  projectPath: string;
  status: string;
  gitBranch?: string | null;
  isOpen: boolean;
  lastActiveAt: string;
  createdAt: string;
}

// ─── Claude Code Agent Runner ────────────────────

export type ClaudeAgentStatus =
  | "pending"
  | "running"
  | "completed"
  | "failed"
  | "cancelled";

export type ClaudeAgentPermissionMode =
  | "readonly"
  | "ask"
  | "workspace_write";

export interface StartClaudeAgentInput {
  project_path: string;
  prompt: string;
  permission_mode: string;
  session_name?: string;
}

export interface ClaudeAgentSession {
  id: string;
  project_path: string;
  prompt: string;
  session_name?: string | null;
  permission_mode: string;
  status: string;
  pid?: number | null;
  exit_code?: number | null;
  error_message?: string | null;
  created_at: string;
  updated_at: string;
  started_at?: string | null;
  finished_at?: string | null;
}

export interface ClaudeAgentEvent {
  id: number;
  session_id: string;
  kind: string;
  content: string;
  created_at: string;
}

export interface ClaudeAgentEventPayload {
  sessionId: string;
  kind: string;
  content: string;
  createdAt: string;
}

export interface ProjectSessionContext {
  sessionId: string;
  projectPath: string;
  gitBranch?: string | null;
  changedFiles: string[];
  pinnedFiles: string[];
  recentFiles: string[];
  currentTask?: string | null;
  updatedAt: string;
}

export interface ProjectSessionMessage {
  id: string;
  sessionId: string;
  role: string;
  content: string;
  createdAt: string;
}

// ─── 桌面端更新（Rust `services::updater_download`） ──────────

export type UpdaterPhase =
  | "idle"
  | "checking"
  | "available"
  | "downloading"
  | "paused"
  | "verifying"
  | "ready"
  | "installing"
  | "error";

/** 某个下载源的失败原因 */
export interface UpdaterSourceFailure {
  source: string;
  reason: string;
}

/** 桌面端更新状态快照（与 Rust `UpdaterSnapshot` 对齐），也是 `updater://state` 事件的载荷 */
export interface UpdaterSnapshot {
  phase: UpdaterPhase;
  /** 新版本号；没有可用更新时为 null */
  version: string | null;
  /** 更新说明 */
  body: string | null;
  /** 已下载字节数（含续传前已有的部分） */
  downloaded: number;
  /** 总字节数，服务器没给长度时为 0 */
  total: number;
  /** 下载速度，字节 / 秒 */
  speed: number;
  /** 当前下载源（GitHub / Gitee …） */
  source: string | null;
  /** 自动换源这类提示，不影响状态 */
  notice: string | null;
  error: string | null;
  failures: UpdaterSourceFailure[];
  /** 已就绪的包是本次启动从磁盘恢复的（上次就下好了） */
  restored: boolean;
}

/**
 * 移动端"检查更新"结果（与 Rust `MobileUpdateInfo` 对齐）。
 * 桌面端更新已下沉到 Rust（见 `UpdaterSnapshot`）；移动端只能"检查 → 引导用户去下载新 APK"。
 */
export interface MobileUpdateInfo {
  has_update: boolean;
  current_version: string;
  latest_version: string;
  notes: string;
  /** APK 直链（优先）或 release 发布页（回落） */
  download_url: string;
}

/**
 * APK 下载进度（与 Rust `DownloadProgress` 对齐）。
 * 后端节流推送（每 ~300ms 或每 512KB 一帧），不是每个 chunk 都发。
 */
export interface MobileDownloadProgress {
  downloaded: number;
  /** 服务端没给 Content-Length 时为 0，此时 percent 恒为 0，前端应显示不确定进度 */
  total: number;
  percent: number;
}

/** APK 下载进度事件名（与 Rust `EVENT_DOWNLOAD_PROGRESS` 对齐） */
export const MOBILE_UPDATE_PROGRESS_EVENT = "mobile-update://download-progress";

// ─── 定时推送（v47） ──────────────────────────────
// 独立子系统：用户维护多条「推送」，每条 = 提示词 +（可选）数据源 + 定时规则 + 推送方式。
// 字段与 Rust models::PushJob 逐字对齐（snake_case）。

/** 循环规则 */
export type PushRepeatKind = "daily" | "weekly";

/** 一条定时推送 */
export interface PushJob {
  id: number;
  /** 展示名，如"每日励志" */
  name: string;
  /** ★核心：到点交给 AI 执行的提示词 */
  prompt: string;
  /** 用哪个 AI 模型；null = 默认模型 */
  model_id: number | null;
  /** 数据源类型：MVP 固定 "none"；预留 "rss" / "notes" */
  source_kind: string;
  /** 数据源配置 JSON 字符串；MVP "{}" */
  source_config: string;
  /** 触发时刻 "HH:MM" */
  schedule_time: string;
  /** 循环规则 */
  repeat_kind: PushRepeatKind;
  /** 每周哪几天，ISO 1=Mon..7=Sun 逗号分隔；仅 weekly 有意义 */
  repeat_weekdays: string | null;
  /** 推送方式 JSON 数组字符串，如 ["notification"] */
  channels: string;
  enabled: boolean;
  /** 上次实际运行时刻；null = 从未运行 */
  last_run_at: string | null;
  /** 下次预计运行时刻；null = 未启用/无计划 */
  next_run_at: string | null;
  created_at: string;
  updated_at: string;
}

/** 新建推送入参（可选字段后端有默认值） */
export interface CreatePushJobInput {
  name: string;
  prompt: string;
  model_id?: number | null;
  source_kind?: string | null;
  source_config?: string | null;
  schedule_time: string;
  repeat_kind?: PushRepeatKind | null;
  repeat_weekdays?: string | null;
  channels?: string | null;
  enabled?: boolean | null;
}

/** 更新推送入参（与新建同构） */
export type UpdatePushJobInput = CreatePushJobInput;

/** 一次推送执行记录 */
export interface PushRunLog {
  id: number;
  job_id: number;
  run_at: string;
  /** "success" / "failed" / "empty" */
  status: string;
  item_count: number;
  payload: string | null;
  error: string | null;
}

/** 居中弹窗页所需数据（按 run_log id 取） */
export interface PushPopupData {
  /** 推送名（弹窗标题） */
  name: string;
  /** 展示内容：成功为 AI 输出，失败为错误提示 */
  content: string;
  /** "success" / "failed" / "empty" */
  status: string;
  run_at: string;
}

// ─── 外部目录挂载 ─────────────────────────────

/** 按文件类别开关同步 */
export interface SyncTypeSettings {
  text: boolean;
  pdf: boolean;
  epub: boolean;
  word: boolean;
  slide: boolean;
  sheet: boolean;
  /** 扫描件 PDF 是否用本地 OCR 补索引（默认关闭） */
  ocr: boolean;
}

/** 外部文件同步状态 */
export type ExternalSyncState =
  | "synced"
  | "stale"
  | "failed"
  | "missing"
  | "paused";

/** 外部挂载子文件夹同步模式；三者互斥 */
export type MountScopeMode = "all" | "include" | "exclude";

/** 外部挂载子文件夹同步范围 */
export interface MountSyncScope {
  mode: MountScopeMode;
  /** 相对挂载根的子目录路径（`工作/项目A`），只保留最顶层选中/排除项 */
  paths: string[];
  /** 根目录直属文件是否同步 */
  rootFiles: boolean;
}

/** 懒加载浏览子文件夹的一层结果 */
export interface MountSubdir {
  name: string;
  relPath: string;
  hasChildren: boolean;
}

/** 一个外部目录挂载点 */
export interface ExternalMount {
  id: number;
  name: string;
  rootPath: string;
  rootFolderId: number | null;
  readOnly: boolean;
  indexEnabled: boolean;
  dailyMode: boolean;
  scanInterval: number;
  /** 按文件类别开关同步 */
  syncTypes: SyncTypeSettings;
  /** 子文件夹同步范围 */
  syncScope: MountSyncScope;
  createdAt: string;
  lastScanAt: string | null;
  noteCount: number;
  missingCount: number;
  /** 根目录当前是否可访问 */
  available: boolean;
}

/** 新增挂载点入参 */
export interface ExternalMountInput {
  name: string;
  rootPath: string;
  readOnly?: boolean;
  indexEnabled?: boolean;
  dailyMode?: boolean;
  scanInterval?: number;
  syncTypes?: SyncTypeSettings;
  syncScope?: MountSyncScope;
}

/** 更新挂载点入参（只传需要修改的字段） */
export interface ExternalMountUpdate {
  name?: string;
  readOnly?: boolean;
  indexEnabled?: boolean;
  dailyMode?: boolean;
  scanInterval?: number;
  syncTypes?: SyncTypeSettings;
  syncScope?: MountSyncScope;
}

/** 一次扫描结果 */
export interface MountScanResult {
  mountId: number;
  scanned: number;
  added: number;
  updated: number;
  unchanged: number;
  /** 原文件已更新，但影子文档有本地编辑，未自动覆盖 */
  stale: number;
  missing: number;
  errors: string[];
}

/** 扫描进度事件 payload */
export interface MountScanProgress {
  mountId: number;
  current: number;
  total: number;
  fileName: string;
}

/** 挂载内的一个文件条目 */
export interface ExternalEntry {
  noteId: number;
  relPath: string;
  title: string;
  missing: boolean;
  mtime: number;
  /** 原文件已更新，但影子文档有本地编辑 */
  stale: boolean;
  /** 抽取状态：ok / failed / scanned / encrypted / unsupported */
  status: string | null;
  error: string | null;
  /** 原文件类型：md / txt / pdf / docx / doc / xlsx / csv ... */
  sourceType: string | null;
  /** 原文件大小（字节） */
  size: number;
  /** 影子文档是否被本地编辑过 */
  userEdited: boolean;
  /** 上次抽取时间 */
  lastSyncedAt: string | null;
  /** 统一同步状态 */
  syncState: ExternalSyncState;
  /** text / pdf / word / sheet */
  typeCategory: "text" | "pdf" | "epub" | "word" | "slide" | "sheet" | null;
  /** 原文件绝对路径（挂载根 + 相对路径），供 Office 工作台直接打开 */
  absPath: string;
}

/** 导入前预检命中项：待导入文件已在挂载目录中被索引 */
export interface MountedDuplicate {
  /** 用户选择导入的原始路径 */
  inputPath: string;
  noteId: number;
  title: string;
  mountId: number;
  mountName: string;
  /** 相对挂载根的 POSIX 路径 */
  relPath: string;
  /** 原文件绝对路径 */
  absPath: string;
  sourceType: string | null;
  typeCategory: "text" | "pdf" | "epub" | "word" | "slide" | "sheet" | null;
  /** 索引-only（二进制外部文档，不在文档列表展示） */
  indexOnly: boolean;
  readOnly: boolean;
}

/** 可选组件（OCR / PPT 扩展 / 助研插件）的状态 */
export interface ComponentInfo {
  id: string;
  name: string;
  description: string;
  installed: boolean;
  installedVersion: string | null;
  latestVersion: string | null;
  updateAvailable: boolean;
  platformSupported: boolean;
  size: number | null;
  status: "not_installed" | "installed" | "update_available" | "unsupported";
}

/** 挂载影子文档对应的原文件引用（批量「导入为原生文档」用） */
export interface MountedSourceRef {
  noteId: number;
  sourceType: string | null;
  absPath: string;
  mountId: number;
  mountName: string;
  readOnly: boolean;
}

/** 打开外部文件的结果 */
export interface MountOpenResult {
  noteId: number;
  content: string;
  relPath: string;
  readOnly: boolean;
  missing: boolean;
  /** 原文件已更新，但影子文档有本地编辑，未自动覆盖 */
  stale: boolean;
  /** 影子文档是否被用户编辑过 */
  userEdited: boolean;
  status: string | null;
  error: string | null;
  sourceType: string | null;
}

/** 影子文档相对原文件的陈旧状态 */
export interface MountNoteStatus {
  noteId: number;
  external: boolean;
  /** 挂载点是否只读（只读时不能写回标签 / 内容） */
  readOnly: boolean;
  stale: boolean;
  userEdited: boolean;
  status: string | null;
  error: string | null;
  sourceType: string | null;
  /** 源文件扩展名（小写）；只读挂载点 sourceType 为空时靠它判断是否 Markdown */
  sourceExt: string | null;
  indexedAt: string | null;
  sourceMtime: number;
  indexedMtime: number | null;
}

/** 保存外部文件的结果 */
export interface MountSaveResult {
  noteId: number;
  mtime: number;
  size: number;
  hash: string;
}

// ─── 问题反馈 ───────────────────────────────────

/** 反馈类型 */
export type FeedbackKind = "bug" | "feature" | "other";

/** 提交反馈的入参 */
export interface FeedbackInput {
  kind: FeedbackKind;
  title: string;
  body: string;
  contact?: string;
  /** 运行环境文本（版本 / 系统 / 架构），由前端整理后附带 */
  envInfo?: string;
}

/** 当前可用的反馈渠道 */
export interface FeedbackChannels {
  /** 已配置钉钉群机器人 */
  dingtalk: boolean;
}

/** 钉钉通道配置（Webhook 只回传掩码） */
export interface DingTalkConfig {
  configured: boolean;
  webhookMasked?: string | null;
  hasSecret: boolean;
}

// ─── 桌面待办便签 ─────────────────────────────
export type TaskWidgetView = "today" | "important" | "todo" | "category" | "page";
export type TaskWidgetViewMode = "list" | "kanban" | "quadrant" | "calendar" | "gantt";

/** 整页待办便签的页面状态快照 */
export interface TaskWidgetPage {
  filters: string[];
  category: string | null;
  project: string | null;
  archive: string | null;
  keyword: string;
  viewMode: TaskWidgetViewMode;
}
export type TaskWidgetColor =
  | "yellow"
  | "blue"
  | "green"
  | "pink"
  | "purple"
  | "dark";
/** 置顶 / 普通 / 贴桌面（永远在其它窗口下面） */
export type TaskWidgetLayer = "top" | "normal" | "bottom";
/** 贴边自动隐藏的停靠边 */
export type TaskWidgetEdgeSide = "left" | "right" | "top" | "bottom";
/** 窗口风格：glass = 半透明毛玻璃，classic = 经典浅色 */
export type TaskWidgetStyle = "glass" | "classic";
/** 玻璃主题 */
export type TaskWidgetTheme = "blue" | "midnight" | "teal" | "violet";

/** 一张便签的配置（Rust services::task_widget::TaskWidget，存本机 JSON，不同步） */
export interface TaskWidget {
  id: number;
  view: TaskWidgetView;
  categoryId: number | null;
  color: TaskWidgetColor;
  layer: TaskWidgetLayer;
  x: number | null;
  y: number | null;
  width: number;
  height: number;
  visible: boolean;
  showDone: boolean;
  /** 是否开启贴边自动隐藏（配合 edgeSide；未选边时不生效） */
  edgeHide: boolean;
  /** 固定停靠的边：left / right / top / bottom */
  edgeSide?: TaskWidgetEdgeSide | null;
  /** 窗口风格：glass（半透明毛玻璃）/ classic（经典浅色） */
  style: TaskWidgetStyle;
  /** 玻璃主题：blue / midnight / teal / violet */
  theme: TaskWidgetTheme;
  /** 窗口内容不透明度 0.4 ~ 1.0（默认 1.0，前端 CSS opacity 实现） */
  opacity: number;
  /** 是否按内容自动调整窗口大小（满足内容所需的宽高） */
  autoSize: boolean;
  /** 是否铺满屏幕工作区高度（满高） */
  fullHeight: boolean;
  /** view = page 时的页面状态快照 */
  page?: TaskWidgetPage | null;
}

/** 改便签设置：不传的字段不动 */
export interface TaskWidgetPatch {
  view?: TaskWidgetView;
  categoryId?: number;
  color?: TaskWidgetColor;
  layer?: TaskWidgetLayer;
  showDone?: boolean;
  edgeHide?: boolean;
  edgeSide?: TaskWidgetEdgeSide;
  style?: TaskWidgetStyle;
  theme?: TaskWidgetTheme;
  opacity?: number;
  autoSize?: boolean;
  fullHeight?: boolean;
  page?: TaskWidgetPage;
}

// ─── AI 导入请求（AI 调 request_import 工具 → 前端弹窗确认） ─────

export interface AiImportRequest {
  requestId: string;
  conversationId: number;
  /** 本地绝对路径（文件夹或单个 .md 文件） */
  path: string;
  isDir: boolean;
  /** 导入到哪个文件夹；null = 根目录 */
  folderId: number | null;
}

/** 回传给 `ai_resolve_import` 的处理结果，与 Rust `ai_import::ImportOutcome` 对齐 */
export interface AiImportOutcome {
  status: "done" | "cancelled" | "error";
  imported?: number;
  duplicated?: number;
  skipped?: number;
  noteIds?: number[];
  errors?: string[];
  message?: string;
}

// ─── 互联网渠道（Agent-Reach 零依赖原生版） ─────

export interface WebReachParamSpec {
  name: string;
  help: string;
  required: boolean;
  type: string;
  default: unknown;
}

export interface WebReachActionSpec {
  name: string;
  help: string;
  backends: string[];
  has_live_test: boolean;
  params: WebReachParamSpec[];
}

export interface WebReachChannelSpec {
  name: string;
  description: string;
  level: string;
  note: string;
  prerequisites_met: boolean;
  unavailable_reason: string | null;
  cooldown_remaining_seconds: number | null;
  actions: WebReachActionSpec[];
}

export interface WebReachChannelList {
  schema_version: number;
  enabled: boolean;
  web_search_enabled: boolean;
  channels: WebReachChannelSpec[];
}

export interface WebReachAttempt {
  backend: string;
  result: string;
  message?: string | null;
  skipped?: boolean;
  retry_after_seconds?: number | null;
}

export interface WebReachErrorInfo {
  code: string;
  message: string;
  hint: string;
}

export interface WebReachProbeRow {
  action: string;
  ok: boolean;
  backend?: string | null;
  elapsed_ms?: number;
  item_count?: number;
  attempts?: WebReachAttempt[];
  error?: WebReachErrorInfo | null;
}

export interface WebReachProbeResult {
  schema_version: number;
  ok: boolean;
  channel: string;
  results: WebReachProbeRow[];
}

// ─── SAG 双轨文档索引（fs:* / chunk 检索）────────────────────

/** 外部文档元数据（documents 表） */
export interface DocumentRecord {
  note_id: number;
  root_id: number | null;
  rel_path: string;
  source_path: string;
  source_type: string;
  source_hash: string;
  mtime: number;
  size: number;
  /** ok / missing */
  status: string;
  /** pending / ok / failed / unsupported */
  index_status: string;
  index_error: string | null;
  indexed_at: string | null;
}

/** chunk 级检索命中（带定位与 <mark> 摘要） */
export interface ChunkSearchHit {
  chunk_id: number;
  note_id: number;
  title: string;
  heading: string;
  snippet: string;
  start_line: number | null;
  end_line: number | null;
}

/** 导入资料为 external 文档的结果 */
export interface ExternalImportOutcome {
  note_id: number;
  root_id: number;
  rel_path: string;
  source_path: string;
  source_type: string;
  /** true = 命中已有同内容资料（复用，不新建文档） */
  deduplicated: boolean;
}

/** 根目录全量/增量扫描统计 */
export interface FsScanReport {
  files: number;
  indexed: number;
  updated: number;
  skipped: number;
  touched: number;
  missing: number;
  failed: number;
}
