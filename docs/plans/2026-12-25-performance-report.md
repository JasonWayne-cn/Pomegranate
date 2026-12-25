# 2026-12-25 性能验证报告

## 验证环境

- 数据库：生产库快照（`edu.bit.inb/app.db` 1.67GB + WAL 119MB，`user_version=109`，35,025 篇文档 / 35,003 有效 / 6 篇日记）
- 基准测试：Python sqlite3 在快照副本上执行「优化前 v109 SQL」→ 执行 v110 迁移 → 执行「优化后新 SQL」
- 运行验证：`pnpm tauri dev`（debug 构建 + Vite dev，速度慢于 release）连接同一份生产库快照，逐帧截屏测量界面；验证结束后已停止进程并恢复原 `edu.bit.inb-dev` 数据库

## 一、数据库查询（生产库快照）

迁移耗时（建 4 个索引 + `ANALYZE notes`）：**1.45s**（一次性）

| 查询 | 优化前 | 优化后 | 执行计划变化 |
|---|---:|---:|---|
| `get_dashboard_stats` | 136.1 ms | **0.1 ms** | `SCAN notes` → `COVERING INDEX idx_notes_stats` |
| `get_writing_trend(364)` | 138.9 ms | **0.1 ms** | `idx_notes_deleted` → `COVERING INDEX idx_notes_written` |
| `list_notes_written_on(某天)` | 136.3 ms | **0.1 ms** | `idx_notes_deleted` + 全扫 → `idx_notes_written` 区间命中 |
| `list_daily_note_tasks(today)` | 129.9 ms | **0.0 ms** | `idx_notes_scratch` 全扫 → `idx_notes_daily_active` |
| `list_daily_note_tasks_range(月)` | 133.1 ms（全量） | **0.0 ms** | 按月历可见区间 + `idx_notes_daily_active` |
| `list_notes` count | 126.7 ms | **0.0 ms** | `idx_notes_scratch` → `COVERING INDEX idx_notes_stats` |
| `list_notes` 分页 20 条 | 133.0 ms | **0.5 ms** | 直接按新索引过滤，结果集大幅缩小 |

## 二、应用运行验证（dev 构建，生产库快照）

> debug 构建 + Vite 开发模式会放大前端开销，release 构建应优于以下数字。

- **启动/迁移**：应用启动日志显示数据库初始化完成于同一秒（快照已为 v110；全新 v109 库首次迁移约 1.45s）。
- **首页「今日任务」**：从日记切回首页，`加载中…` 出现于 325ms，任务渲染完成于 435ms → 等待约 **0.1s**（优化前生产版实测 1.3~1.6s）。
- **首页 → 日记页**：
  - 首次（模块冷加载，Vite dev）：点击后约 700ms 出现编辑区骨架，约 1.7s 显示正文（优化前生产版约 1.9s；dev 更慢仍持平/略优）。
  - 二次（热）：约 700ms 出现骨架，约 **0.8s** 显示正文；loading 遮罩持续约 0.1s，Tiptap 保持挂载不再销毁重建。
- **卡片视图**：改为调用 `get_notes_previews` 后端截断摘要（单元测试验证 Markdown 剥离/标题去重/按字符截断），前端不再拉取整页正文。

## 三、结论

- 本次瓶颈的数据库部分已全部消除：首页统计/趋势/写作活力/今日任务/文档列表从 130~140ms 级降到 **亚毫秒级**，且热点 Command 已异步化，不再占用主线程。
- 「今日任务」加载等待从 1.3~1.6s 降到约 0.1s；日记页热切换约 0.8s（含 dev 开销），并保留编辑器实例、悬停预取日期内容。
- 后续可选项（读写连接池、首页 API 合并、图谱改走 `note_links`、汇总表、后台任务隔离）见 `2026-12-25-performance-optimization.md`。
