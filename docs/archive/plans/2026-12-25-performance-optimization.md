# 2026-12-25 性能优化方案（日记页 / 首页今日任务 / 文档列表 / 数据库）

## 背景与实测基线

生产库：`edu.bit.inb/app.db`（约 1.4GB，35,000+ 有效文档，正文合计约 1GB，WAL 46MB）。

排查结论：

| 现象 | 实测 | 根因 |
|---|---:|---|
| 首页「今日任务」加载等待 | 1.3~1.6s | `get_dashboard_stats` 全表 SCAN ~250ms + `get_writing_trend` ~200ms + `list_notes` count/分页合计 ~300ms 全是同步 Command + 单连接串行；`list_daily_note_tasks` 无统计信息时误选 `idx_notes_scratch`，扫 3 万行 175ms |
| 文档列表卡顿 | 每次 `list_notes` count 142ms + 分页 154ms | `notes` 无 `sqlite_stat1`，误选 `idx_notes_deleted` / `idx_notes_scratch`，`ORDER BY is_pinned, updated_at` 走临时 B-Tree |
| 日记页加载等待 | 0.5~1.9s 波动；页内切日期 <400ms | 14 条 IPC 重复（`get_daily`×2、`list_daily_dates`×2、`list_tasks`×2、`asr_get_config`×2）；`loading` 门控每次卸载重挂 Tiptap；被首页/后台长查询排队阻塞 |
| 写作活力点某天 | ~116ms | `DATE(updated_at) = ?` 列上套函数，索引失效全表扫 |
| 写作活力趋势 | ~200ms | 缺范围 + 覆盖索引，优化器走 `idx_notes_deleted` 扫全部活跃文档 |
| 图谱页 | 主 SQL 10.3s + 1GB 正文进内存 | `get_graph_data` 全量读 `notes.content` 用 Rust 解析 wiki 链接；`note_links` 表为空；文件夹作用域读完再内存过滤 |
| 日历日记任务 | 随历史日记数线性增长 | `CalendarView` 调 `listDaily(true)` 不传日期，扫描全部历史日记 |

另外确认：`is_scratch` 是无 UI 入口的死字段（库中 0 条），本次不删除；`llm_graph`（图谱）列只读 `llm_graph_runs` / `archify` 索引表，不读正文，删除对性能收益小，本次保留。

## 本次已实施

### 1. 数据库：迁移 v110 + 统计信息（`src-tauri/src/database/schema.rs`）

- 新增部分索引：
  - `idx_notes_written ON notes(updated_at, word_count) WHERE is_deleted=0 AND ext_index_only=0`（写作活力 / 趋势）
  - `idx_notes_daily_active ON notes(daily_date, updated_at DESC) WHERE is_daily=1 AND is_deleted=0`（日记任务）
  - `idx_notes_active_pinned ON notes(is_pinned DESC, updated_at DESC, id DESC) WHERE is_deleted=0 AND is_hidden=0 AND is_scratch=0 AND is_daily=0 AND ext_missing=0`（文档列表）
  - `idx_notes_stats ON notes(is_hidden, is_scratch, is_daily, ext_missing, word_count, updated_at) WHERE is_deleted=0 AND ext_index_only=0`（首页 Dashboard 覆盖索引）
- 迁移内执行 `ANALYZE notes;`，修复优化器误选低选择性布尔索引的问题（dev 库副本验证：执行后 `list_daily_note_tasks` 计划切换为 `idx_notes_daily`）。

### 2. 查询改写与错误索引修复

- `get_dashboard_stats`（`database/mod.rs`）：把 `is_deleted=0 AND ext_index_only=0` 下推到 WHERE，使用 `INDEXED BY idx_notes_stats`，走覆盖索引 index-only scan。
- `get_writing_trend`：`INDEXED BY idx_notes_written`，仅扫最近 N 天范围。
- `list_notes_written_on`：去掉 `DATE(updated_at)=?`，改为 `updated_at >= 'YYYY-MM-DD 00:00:00' AND updated_at < '次日 00:00:00'` 半开区间 + `INDEXED BY idx_notes_written`。
- `list_daily_task_note_candidates(Some(date))`：`INDEXED BY idx_notes_daily_active`，不再误选 `idx_notes_scratch`。
- 新增 `list_daily_task_note_candidates_range(start, end)`，按日期范围走 `idx_notes_daily_active`。

### 3. 日历日记任务按可见范围查询

- 新增 Command `list_daily_note_tasks_range(include_done, start_date, end_date)`（`commands/note_tasks.rs`，已在 `lib.rs` 注册）。
- 前端 `noteTaskApi.listDailyRange`（`src/lib/api/index.ts`）；`CalendarView.tsx` 按当前月历 `grid` 的起止日期（最多 6 周）查询，不再扫全部历史日记。

### 4. 卡片视图预览改为后端截断摘要

- 新增 Command `get_notes_previews(note_ids, max_chars)`（`commands/notes.rs`）+ Service `NoteService::previews` + DB `get_note_preview_sources`。
- 后端使用 `kb_core::plain_text::markdown_to_plain` 去 Markdown/HTML 标记，标题重复时跳过首行，按字符截断（默认 360，上限 2000）；白板返回「白板」。
- 前端 `pages/notes/index.tsx` 卡片视图改调 `noteApi.getPreviews(ids, CARD_PREVIEW_ROWS * 60)`，不再 `getContents` 拉整篇正文 + `notePreviewText` 解析。
- 新增类型 `NotePreviewItem`（`src/types/index.ts`）。

### 5. Command 异步化（不占主线程）

以下热点 DB Command 改为 `#[tauri::command(async)]`：

- `commands/system.rs`：`get_dashboard_stats`、`get_writing_trend`、`list_notes_written_on`
- `commands/daily.rs`：`list_all_dailies`、`get_daily`、`get_or_create_daily`、`list_daily_dates`、`get_daily_neighbors`、`append_quick_capture`
- `commands/tasks.rs`：`list_tasks`、`get_task_stats`

### 6. 日记页：保持 Tiptap 挂载 + 悬停预取

- `pages/daily/index.tsx`：`loading` 不再卸载 `<TiptapEditor>`，改为在其上覆盖加载遮罩；切换日期通过 `TiptapEditor` 已有的 `content → setContent` effect（`TiptapEditor.tsx:1718`）同步内容，避免每次重建 50+ 扩展。
- `TiptapEditor.tsx`：`HeadingFold` 的 `noteId` 改用 ref 读取，避免跨日期复用编辑器时折叠状态使用旧 noteId。
- 新增 `src/lib/dailyPrefetch.ts`：悬停预取 `dailyApi.get(date)`，只缓存最近 32 个日期、消费即删、失败自动移除。
- 接入悬停预取：`pages/daily/index.tsx` 的 DatePicker `cellRender`、`DailyMonthCalendar`（新增 `onHoverDate`）、`DailyPanel`。
- `notesRefreshTick` 时清空预取缓存，避免读到过期内容。

### 7. 保留项

- `is_scratch` 已确认废弃：v110→v111 迁移已删除 `is_scratch` 列、`idx_notes_scratch` 索引及相关前后端代码（重建 `idx_notes_active_pinned` / `idx_notes_stats` 时去掉 `is_scratch` 谓词）。
- 不删除 `llm_graph` 状态列（不读正文，删除收益小）。
- 后端 `list_notes` 的 `mode == "tasks"` 分支仍保留但前端入口已下掉，后续可删。

## 后续可选（P1/P2，未在本次实施）

1. **读写连接分离**：`Database` 当前仍为单 `Mutex<Connection>`；WAL 支持多读，可增加只读连接池，避免长查询阻塞 `get_daily` 等小查询。
2. **首页/日记 API 合并**：`get_home_dashboard(today)`、`get_daily_page(date)` 单次 IPC 聚合，减少 10+ 次往返；前端 memo/cache 去重 `get_daily`、`list_daily_dates`、`asr_get_config`。
3. **图谱页**：回填 `note_links`（当前 0 行）后改读链接表，节点只取元数据；文件夹作用域下推 SQL；默认加载子图/ego graph，限制节点上限。
4. **首页聚合物化**：若 35k 文档下 `idx_notes_stats` 仍不够快，可建 `writing_daily_stats` 汇总表 + 触发器增量维护。
5. **后台任务隔离**：mount-watch 5s 巡检、同步/索引队列走独立只读连接并错峰。
6. **慢查询日志**：在 DB 层统一计时，>50ms 记录 SQL 名称。

## 验收

- 开发库验证：新索引 + `ANALYZE notes` 后，`list_daily_note_tasks` / `written_on` / `trend` / `dashboard stats` 均命中预期索引。
- 运行 `cargo check` / `cargo test`、`npx tsc --noEmit`、`pnpm test` 通过。
