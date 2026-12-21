# KB 功能全面对比：参考 KB v3.9.0 vs Pomegranate v2.3.3

> 对比日期：2026-12-21
> 参考 KB：`D:\AI\W-Pomegranate\_Refer\knowledge-base`（v3.9.0，`496a946b`，已 `git pull --ff-only` 为最新）
> POM：`D:\AI\W-Pomegranate`（v2.3.3，`e2aa8d2`）
> 方法：静态代码对比（路由 / 前端源码文件 / 注册命令 / Rust 模块 / 设置分区）
> 说明：参考 KB 的 macOS 标题栏、iOS/Android 签名脚本、skills 文档等平台/流程类提交不计入功能对比。

## 一、总览

| 维度 | 参考 KB 3.9.0 | POM 2.3.3 |
|---|---|---|
| 注册 Tauri 命令（函数名去重） | 410 | 651 |
| 前端源码文件 | 基线 | 多 476 个（POM 独有），少 84 个（KB 独有） |
| Rust 源文件 | 基线 | 少 11 个（KB 独有） |
| 设置页分区 | 25 个 | 12 个 |
| 关系 | 上游同源 | KB 2.0 合并 + 后续手工分批同步 |

已对齐的主干能力：笔记/标签/链接基础能力、模板、回收站、快照、白板、图谱、思维导图、待办基础、笔记任务看板（`NoteTasksKanban` 完全一致）、项目/任务附件、sync_v1、局域网同步（含指定网卡 `lan_sync_set_interface`）、vault/加密/应用锁、DeepSeek Harness 一键接入、更新后「新功能」弹窗（`WhatsNewModal`）、便签贴边隐藏。

## 二、断链问题（最高优先级：前端已 invoke，后端无命令或未在 `lib.rs` 注册）

| 领域 | 命令 | POM 现状 |
|---|---|---|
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

### 待办（按优先级）
- [ ] 1. `ai_import` 全链路 + `citations` 引用校验与 `RefSourceCards`
- [ ] 2. 设置页挂载已有分区（AI/ASR/OCR/MCP/快照/孤儿素材/提醒音/隐藏 PIN）+ `ThemePicker`
- [ ] 3. 移动端 v4 组件同步（日记时间线/插入面板/标签/大纲 → QuickCreate/RepeatSheet）
- [ ] 4. 编辑器细节（tableAlign/TableZoomViewer、listDensity、folderSort、notePreview、plain_text、promptIcons）
- [ ] 5. 数据目录首次运行引导（FirstRunDataHint/DataDirMissingNotice）+ `syncGuards`
- [ ] 6. 修复既有失败用例 `services::pptx_spike::tests::validate_rejects_non_pptx_extension`
