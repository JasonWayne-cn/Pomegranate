# KB 功能全面对比：参考 KB v3.9.0 vs Pomegranate v2.3.3

> 对比日期：2026-12-21\
> 参考 KB：`D:\AI\W-Pomegranate\_Refer\knowledge-base`（v3.9.0，`496a946b`，已 `git pull --ff-only` 为最新）\
> POM：`D:\AI\W-Pomegranate`（v2.3.3，`e2aa8d2`）\
> 方法：静态代码对比（路由 / 前端源码文件 / 注册命令 / Rust 模块 / 设置分区）\
> 说明：参考 KB 的 macOS 标题栏、iOS/Android 签名脚本、skills 文档等平台/流程类提交不计入功能对比。

## 一、总览

| 维度 | 参考 KB 3.9.0 | POM 2.3.3 |
| --- | --- | --- |
| 注册 Tauri 命令（函数名去重） | 410 | 651 |
| 前端源码文件 | 基线 | 多 476 个（POM 独有），少 84 个（KB 独有） |
| Rust 源文件 | 基线 | 少 11 个（KB 独有） |
| 设置页分区 | 25 个 | 12 个 |
| 关系 | 上游同源 | KB 2.0 合并 + 后续手工分批同步 |

已对齐的主干能力：笔记/标签/链接基础能力、模板、回收站、快照、白板、图谱、思维导图、待办基础、笔记任务看板（`NoteTasksKanban` 完全一致）、项目/任务附件、sync_v1、局域网同步（含指定网卡 `lan_sync_set_interface`）、vault/加密/应用锁、DeepSeek Harness 一键接入、更新后「新功能」弹窗（`WhatsNewModal`）、便签贴边隐藏。

## 二、断链问题（最高优先级：前端已 invoke，后端无命令或未在 `lib.rs` 注册）

| 领域 | 命令 | POM 现状 |
| --- | --- | --- |
| AI 模型配置 | `list_ai_provider_presets`、`verify_ai_model_endpoint`、`parse_ai_profile_text`、`ai_model_to_ai_profile`、`fix_legacy_ai_model`、`test_saved_ai_model`、`get_ai_model_api_key` | 7 个全无定义未注册；前端 `api/index.ts`、`aiProviderPresets.ts`、`configShare.ts`、`MobileAi.tsx` 在调用 |
| AI 任务识别 | `ai_recognize_task` | 后端缺失，`CreateTaskModal.tsx` 在调用 |
| 待办 | `abandon_task`、`restore_abandoned_task`、`set_task_kanban_stage`、`restore_deleted_tasks` | DB 层已有方法，`commands/tasks.rs` 无包装、`lib.rs` 未注册；`KanbanView.tsx` 已调用 |
| 同步 | `sync_{get,set,delete,has}_backup_password` | `commands/sync.rs` 已实现但未注册，前端在调用 |
| 笔记 | `get_notes_images`、`list_note_ids_for_reorder`、`list_scratch_notes`、`set_note_scratch`、`open_mindmap_in_new_window` | 函数已存在但未注册 |
| 导出 | `export_png_to_file` | `commands/export.rs` 有函数未注册 |
| 文件夹 | `cleanup_empty_folders`、`delete_folder_cascade`、`folder_subtree_stats`、`list_empty_folders`、`set_folder_color`、`sort_child_folders` | 全部缺失，前端 `folderApi` 已有封装 |
| 链接 | `get_backlink_counts`、`get_note_link_summary`、`rebuild_note_links` | 缺失，前端 `linkApi` 已声明 |
| 附件预览 | `preview_excel_attachment`、`preview_text_attachment` | 缺失，`XlsxPreview`/`TextPreview` 在调用 |
| 模板 | `render_template_content` | 缺失，日记页 `templateApi.renderContent` 在调用 |
| 系统 | `path_exists`、`read_text_file`、`write_binary_file`、`resolve_content_asset_rel`、`copy_theme_bg`、`clear_theme_bg` | 缺失，前端仍在 invoke |
| MCP | `mcp_get/set_tool_whitelist`、`mcp_plugin_install_*`、`mcp_plugin_scaffold` | 函数在 `commands/mcp.rs` 有定义但未注册；`mcp_get/set_external_writable` 完全缺失 |

## 三、POM 功能缺失（KB 有、POM 无对应实现）

### 3.1 AI

- **AI 导入识别全链路**：`services/ai_import.rs`、`ai_resolve_import` 命令、`AiImportRequestHost.tsx`
- **引用来源校验**：`services/citations.rs` + 回答末尾 refs 校验 + `RefSourceCards.tsx`（POM 仅显示"参考了 N 篇文档"，refs 为旧逻辑挂在 user 消息上）
- **模型服务层**：`services/model_service.rs`、`services/anthropic.rs`（POM 用自研 `provider_registry` + 等价 Anthropic 实现，ai-profile 预置/验证能力未接）
- `get_ai_conversation_markdown`、`services/plain_text.rs`、`services/img_tag_repair.rs`、`MobileAiModelsSheet.tsx`
- 内置 MCP 工具面：KB 约 27 个，POM 约 12 个（需进一步核实实际 surface 注册数）

### 3.2 编辑器 / 笔记

- 表格列对齐 `tableAlign` + 表格放大 `TableZoomViewer`
- `useCollapseOnWrap`（顶栏换行自动收起）、`hardBreakEscape`、`imgAltRepair`、`freshVideos`（HEVC 自动转 H.264，联动 `probe_video`/`transcode_video`）
- 列表面板：`NotesTagPills` 标签胶囊、`listDensity` 密度切换、`folderPath`/`folderSort` 文件夹排序
- `notePreview` 预览清洗（POM 仅 `stripHtml`，会露出 Markdown/双链/白板 JSON）
- `AskNav` 仅短横线版，缺当前项高亮与 `Alt+↑↓` 跳转；`highlight.tsx` 的 `focusSnippet`
- `promptIcons.tsx`、`tagColor.ts` 旧色名兼容、`lunarLabel` 农历/节日、`trashPurge` 逐条剩余天数规则（POM 写死 30 天）

### 3.3 搜索

- 活动栏**搜索面板** `SearchPanel`（最近搜索、单条删除、清空）——POM 无该活动栏视图
- `searchBrowse` 空关键词三列发现页（POM PC 仅内联简化版）
- `searchFilters` 时间/文件夹/标签/仅标题筛选（手机端 POM 完全没有）
- `MobileHidden`、`MobileAbout` 专用移动页面（POM 手机端仍渲染 antd Table）

### 3.4 移动端（差距最大）

POM 移动端基本停留在 KB 旧版；KB 已 v4 重写：

- 缺失 `EditorInsertSheet`、`NoteHistorySheet`、`NoteOutlineSheet`、`NotePickerSheet`、`NoteTagsSheet`、`RepeatSheet`、`KingKongIcons`、`primitives`、`DesktopOnlyPage` 等整套 sheet
- `QuickCreate`：POM `/quick-create` 多项仍标"待开发"
- `MobileTaskDetail` 重复/提醒设置：POM 标"待开发"（`RepeatSheet` 缺失）
- `useSwipeNoteNav` + `noteSequence` 阅读左右滑切上下篇
- `dailyTimeline` + `mobileQuickNote` 日记时间线/记一笔；`MobileNotes` 标签 Tab/入链数/文件夹加密；`MobileNoteEditor` 大纲/历史/标签/分享导出/移动文件夹
- `syncGuards`（大量删除/整包推送二次确认）、`sidePanelLayout`（窄窗自动收起/overlay）、`systemBars`（安卓系统栏跟主题）

### 3.5 设置 / 系统

- **设置页分区**：KB 25 个，POM 12 个（关于/启动/扩展组件/侧边栏/数据目录/文档/同步备份/笔记列表/外观自定义/模板/快捷键/社区）。POM 已有 `AiModelsSection`、`AsrSection`、`OcrSection`、`MCPServerSection`、`SnapshotSection`、`OrphanAssetsPanel`、`ReminderSoundSection`、`HiddenPin` 等组件文件但**未挂载到设置导航**，KB 对应分区都在
- **主题选择器** `ThemePicker`（亮/暗分别持久化多主题色卡）：POM store 有字段，设置页无 UI
- **数据目录向导**：`FirstRunDataHint`、`DataDirMissingNotice`、`dataDirChoice` 四选一、`retry_pending_migration`
- **功能开关粒度**：KB 9 项（含 tags/graph/prompts），POM `OPTIONAL_VIEWS` 6 项、桌面设置页仅 3 项
- `show_main_window`、`close_watchdog.rs`、`services/video_probe.rs`/`video_transcode.rs`
- 同步 v1：KB 有 `allow_mass_delete`/`deletions_held`，POM 有 scope 白黑名单（各有取舍）

### 3.6 其他

`database/fusion.rs`（融合表）、`daily::append_quick_capture`/`scan_daily_convert`/`apply_daily_convert`、`copy_image_to_clipboard` 命令（POM 仅编辑器右键内联实现）。

## 四、POM 独有 / 强于 KB

- **Agent 内核**：审批（`respond_ai_approval`）、计划模式、上下文压缩、工具溢写 `ai_spill`、steer、子代理、hooks、权限检查、自动化定时 Agent
- **Embedding + 向量 RAG** 与 reindex（KB 仅关键词 RAG）
- **学术 Research**：OpenAlex/Crossref/arXiv/Semantic Scholar、RIS/BibTeX 导入、`claude_agent` CLI Runner
- **LLM 图谱混合抽取**、`web_search`/`web_fetch` 工具
- **插件/组件/扩展体系**：`plugins`、`extension`、`plugin_proxy`、`component`、PPT 扩展/模板/web/渲染、`genoffice` 工作区
- **archify 框图**、`mounts` 外部挂载、`print` 打印窗、`epub`/ZIP 导出、`dataset`/Excel 导入
- **projects / task-session**、multi-instance 锁、`feedback`、`edit_log`、`package`
- ASR 增强（纠错词表/本地模型）、Prompt 分组排序、`clone_ai_conversation`、Win32 窗口最大化判定

## 五、修复优先级

1. **补齐未注册命令的 `generate_handler!` 注册**，消除断链（多数函数已存在，只差接线）
2. **AI 导入 `ai_import` + `citations` 引用卡片** + ai-profile 模型服务命令
3. **设置页挂载已有分区 + `ThemePicker`**（组件都在，只差导航接入）
4. **移动端 v4 组件同步**（工作量最大，分批：日记时间线/插入面板/标签/大纲 → QuickCreate/RepeatSheet）
5. 编辑器细节（表格对齐/放大、列表密度、文件夹排序、`notePreview` 清洗、`plain_text`）
6. 数据目录首次运行引导与同步安全守卫 `syncGuards`

## 六、修复进度

### 2026-12-21 已完成：断链修复 + 缺失命令补齐

- 在 `lib.rs` 注册 17 个「已实现未注册」命令（notes scratch/images、export_png_to_file、sync 备份密码、MCP 白名单与插件安装/scaffold、open_mindmap_in_new_window 等）
- 补齐 40 项缺失命令：folders 子树统计/级联删除/空文件夹清理/排序/颜色、links 入链统计/链接全貌/重建、attachment 文本与 Excel 预览、template 渲染（含 for_date）、system 文件读写/主题背景/内容资产解析、daily 快速记一笔与历史日记转换、source_writeback 解除关联、copy_image_to_clipboard、retry_pending_migration、ai_recognize_task
- 新增 `services/model_service.rs`，补齐 ai-profile 7 命令：list_ai_provider_presets / verify_ai_model_endpoint / parse_ai_profile_text / ai_model_to_ai_profile / fix_legacy_ai_model / test_saved_ai_model / get_ai_model_api_key
- 前端悬空 invoke：43 → **0**
- 门禁：`cargo check --lib` 通过；`cargo test --lib` 1322 通过 + 1 既有失败（`services::pptx_spike::tests::validate_rejects_non_pptx_extension`，非本次改动）；`npx tsc --noEmit` 通过

### 2026-12-21 第二批：ai_import + citations

- 后端：移植 `services/citations.rs`（13 测试）与 `services/ai_import.rs`（4 测试）；新增 `ai_resolve_import` 命令；`skills::tool_schemas_with_mcp` 暴露 `request_import`（桌面）；`agent/turn_loop.rs` 挂起等待用户确认并响应停止；RAG `chat_stream` 接入引用编号 `[n]`、`<!--refs:[..]-->` 解析/白名单校验/剥标记，引用改挂 assistant 消息
- 前端：新增 `lib/folderPath.ts`、`components/ai/RefSourceCards.tsx`、`components/ai/AiImportRequestHost.tsx`（App.tsx 主窗口挂载）、`aiImportApi` 与 `AiImport*` 类型、出处卡片样式；`TurnCard` 渲染出处编号卡片
- 门禁：`cargo check --lib` ✅；`cargo test --lib` citations 13 passed + ai_import 4 passed；`tsc` ✅

### 2026-12-21 第三批：设置页分区挂载 + ThemePicker

- `SettingsNav` 分区 12 → 23：新增 隐藏文档 PIN / 导入文档 / 导出文档 / 编辑器外观 / 模型服务 / 语音识别 / MCP 服务器 / 本地 OCR / 待办提醒 / 历史版本 / 孤儿素材清理
- `pages/settings/index.tsx` 挂载已有组件：HiddenPinSection、ImportSection、ExportSection、EditorTypographySection、AiModelsSection、EmbeddingSection、WebSearchSection、AsrSection、MCPServerSection、OcrSection、ReminderSoundSection、SnapshotSection、OrphanAssetsPanel
- 新增 `components/settings/ThemePicker.tsx`（9 套主题色卡，亮/暗分别持久化）并接入外观自定义分区顶部；补齐 `.kb-theme-pick/.kb-theme-tile` 样式
- 校验：23 个 nav id 与 DOM 全部对应；`tsc` ✅

### 2026-12-21 第四批：移动端 v4 同步

- 同步 KB 移动端 v4 全套：`components/mobile/*`（primitives / MSheet / QuickCreate / EditorInsertSheet / NoteTagsSheet / NoteOutlineSheet / NoteHistorySheet / NotePickerSheet / CardCreateSheet / RepeatSheet / TaskCreateSheet / DesktopOnlyPage / KingKongIcons 等）、`styles/mobile.css`、`pages/*/Mobile*.tsx`、`pages/quick-create`、`lib/{mobileInsertGroups,mobileQuickNote,noteSequence,dailyTimeline,mobileSyncBackends,folderSort,lunarLabel,notePreview,searchBrowse,searchFilters,syncGuards,tagColor,taskFilters,taskForm}.ts`、`hooks/{useSwipeNoteNav,useDailyTasks,useSheetDragToClose}.ts`
- 适配 POM 差异：待办「分类」→ 标签（tag_ids / tag_id / untagged），MobileMe 导航本地化（不依赖 ActivityBar 导出），MobileSync 暂不接 `deletionsHeld` 守卫（POM 后端无该能力，归入数据安全待办），`TiptapEditor` 补 `hideToolbar / readingMode / initialSearch / openSearchRequest` props
- 后端补齐：`TaskQuery.day/include_overdue` 过滤、`DailyEntry.word_count`、`get_ai_conversation_markdown` 命令 + `usable_in_history`、`lib/taskRepeat` 循环预设、前端 API 封装（`getBacklinkCounts` / `sortChildrenByTime` / `setPinned` / `getConversationMarkdown`）、新增依赖 `lunar-javascript@1.7.8`
- 接入：`pages/about` 与 `pages/hidden` 增加移动端分支
- 门禁：`tsc` ✅；`vitest` 77 文件 / 769 测试全过；`cargo check --lib` ✅；新增 `task_query_day_filters_and_includes_overdue` 测试（当前 fresh DB 缺 `tasks.category_id` 导致 `database::tasks` 既有 8 个测试同时失败，来自并行会话的 schema v108/109 改造未完成，非本批改动）

### 2026-12-21 第五批：编辑器细节同步

- 新增/移植：`components/editor/{tableAlign.ts,TableZoomViewer.tsx,TableBubbleMenu.tsx}`（表格列对齐、全屏放大、行距密度切换、导出 PNG）、`lib/{hardBreakEscape,imgAltRepair,freshVideos,listDensity,promptIcons}`、`components/layout/panels/NotesTagPills.tsx`、`hooks/useCollapseOnWrap.ts`；`lib/highlight.tsx` 补 `focusSnippet` / `highlightFocusedSnippet`
- Store：新增 `editorTableDensity`（类型/标签/默认值/读写/持久化/`applyEditorLayout` data 属性）
- 样式：合并 KB `data-editor-table-density` 与 `.kb-table-zoom*` 样式
- TiptapEditor：读入前 `repairBrokenImgTags` + `escapeBlockMarkersAfterHardBreak`，读出 `escapeBlockMarkersAfterHardBreak`；AiWriteMenu 图标改用共享 `renderPromptIcon`
- 门禁：`tsc` ✅；`vitest` 769 全过
- 未接入项（留待后续）：`listDensity` 页面选择器与 `data-list-density` CSS、`NotesTagPills` 接入 NotesPanel（该文件被并行会话修改中）、`useCollapseOnWrap` 接入编辑页、AskNav v4、`freshVideos`（依赖尚未实现的 videos probe/transcode 后端）、`notePreview` 全面替换


### 2026-12-21 第六批：数据目录引导 + syncGuards + 失败用例
- 数据目录：`ResolvedDataDir.missing_dir`、`needs_first_run_hint` + 测试、`get_first_run_data_hint` / `dismiss_first_run_data_hint` 命令（注册）；前端 `FirstRunDataHint` / `DataDirMissingNotice` 挂到 App.tsx，`dataDirApi.getFirstRunHint/dismissFirstRunHint`、`ResolverDataDir.missingDir` 类型
- 同步安全守卫：`sync_v1_pull` 增加 `allow_mass_delete`（`is_mass_delete` 阈值 20 篇且 >30%），`SyncPullResult` 增 `deletions_held/local_notes`；`sync_webdav_push` 增 `force` 与 `PUSH_SAFETY:` 前缀错误（`push_safety_issue` 拆出）；前端 `syncGuards` 在两处拉取（SyncV1Section/SyncStatusButton/MobileSync）与 SyncSection 推送接入，api 封装加参；补 `syncGuards.test.ts`（4 测试）
- 失败用例：`pptx_spike::validate_rejects_non_pptx_extension` 改用 `.txt`（docx/xlsx/pdf 已是 genoffice 支持格式）；`data_dir` 指针丢失测试改断言 `missing_dir` 且 `pending_dir` 为 None
- 门禁：`cargo check --lib` ✅；`tsc` ✅；`vitest` 78 文件 / 773 测试全过；相关 Rust 测试（first_run_hint 2、mass_delete 1、sync_scheduler 3、pptx_spike 3）全过；全量 cargo test 曾达 1335 通过/2 失败（即上述两处，已修），再次全量运行时与并行会话并发出现挂起而中止


### 2026-12-21 第七批：视频 HEVC 自动转 H.264（freshVideos）+ notePreview 替换
- 后端：移植 `services/video_probe.rs`（MP4 box 头解析，8 测试）与 `services/video_transcode.rs`（Windows 按需下载 ffmpeg + SHA-256 校验 + H.264 编码器回退），`commands/videos.rs` 增加 `probe_video` / `transcode_video` 并注册；`video-transcode-progress` 事件回报进度
- 前端：`videoApi.probe/transcode`；`VideoNodeView` 同步 KB v4（HEVC 无画面提示、一键转换、进度条、刚插入自动转换、转码去重）；`.tiptap-video-issue*` 样式
- notePreview：`pages/notes/index.tsx` 列表预览由 `stripHtml` 换为 `notePreviewText`（剥 Markdown/双链/白板 JSON），`pages/graph/index.tsx` 摘要同步改用；移动端此前已用
- 门禁：`cargo check --lib` ✅；`services::video_*` 测试 8 passed（1 ignored）；`tsc` ✅；`vitest` 78 文件全过（770 tests）

### 待办（按优先级）

- [x] 1\. `ai_import` 全链路 + `citations` 引用校验与 `RefSourceCards`（`get_ai_conversation_markdown` 仍未实现）

- [x] 2\. 设置页挂载已有分区（AI/ASR/OCR/MCP/快照/孤儿素材/提醒音/隐藏 PIN）+ `ThemePicker`

- [x] 3\. 移动端 v4 组件同步（日记时间线/插入面板/标签/大纲/QuickCreate/RepeatSheet 等）

- [x] 4\. 编辑器细节：表格对齐/放大/行距密度与导出 PNG、硬换行转义、图片 alt 修复、highlight focusSnippet、promptIcons 共享（listDensity 页面接入、NotesTagPills/useCollapseOnWrap 接入、AskNav v4、freshVideos 仍待后续）

- [ ] 5\. 数据目录首次运行引导（FirstRunDataHint/DataDirMissingNotice）+ `syncGuards`

- [ ] 6\. 修复既有失败用例 `services::pptx_spike::tests::validate_rejects_non_pptx_extension`

<p></p>