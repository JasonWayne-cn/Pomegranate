# 待办整页贴到桌面（方案 C）实现方案

日期：2026-12-22
状态：已完成（首版）

## 目标

在待办页（含日记页嵌入待办视图）点击「贴到桌面」时，可以把**当前整页待办视图**
（含当前筛选条件、搜索词与视图模式：列表 / 看板 / 四象限 / 日历 / 甘特图）
作为一个整体贴成一张桌面窗口，而不是只贴「今天 / 重要 / 全部未完成 / 某分类」的轻量便签。

- 窗口内就是完整的待办页组件（`DesktopTasksPage`），支持勾选完成、新建、编辑、
  筛选下拉、搜索、视图切换，数据实时刷新。
- 复用现有桌面便签的窗口基础设施：`task-widget-{id}` 无边框小窗、位置/尺寸记忆、
  层级（置顶 / 普通 / 贴桌面）、贴边自动隐藏、托盘「显示/收起全部便签」、
  启动恢复、`MAX_WIDGETS = 8` 上限。
- 配置仍存 `{data_dir}/task-widgets(.dev).json`，不进数据库、不参与同步。

## 非目标

- 不改变轻量便签（今天 / 重要 / 全部未完成 / 某分类）的现有行为。
- 不在便签窗口内提供 plugin 自定义任务视图（回退为列表视图）。
- 不把便签里所有链接跳转都重定向到主窗口（「AI 执行」「贴到桌面」「返回日记」在
  窗口模式下隐藏；其余弹窗类交互在窗口内完成）。

## 架构设计

### 1. Rust 配置模型（`src-tauri/src/services/task_widget.rs`）

- `TaskWidget.view` 新增 `"page"`。
- 新增 `TaskWidgetPage`（camelCase 序列化）：

```rust
pub struct TaskWidgetPage {
    pub filters: Vec<String>,       // all/todo/overdue/today/week/no-date
    pub category: Option<String>,   // 标签 id 列表（逗号分隔）或 "none"
    pub project: Option<String>,    // 项目 id 列表（逗号分隔）
    pub archive: Option<String>,    // todo/done/abandoned（逗号分隔）
    pub keyword: String,            // 搜索词
    pub view_mode: String,          // list/kanban/quadrant/calendar/gantt
}
```

- `TaskWidget` / `TaskWidgetPatch` 增加 `page: Option<TaskWidgetPage>`（`serde(default)`，
  兼容旧 `task-widgets.json`）。
- `normalize_page()`：
  - 白名单校验 `filters` / `archive` / `view_mode`，排序去重做规范化；
  - `category` / `project` 只允许数字 id、逗号与 `none`（category）；
  - `view_mode` 非法时回退 `list`；`keyword` 去首尾空白并限制 200 字符。
- `find_same()`：`view == "page"` 时按规范化后的 `TaskWidgetPage` 相等去重；
  相同页面状态复用同一张便签并前置。
- `create()` 增加 `page: Option<TaskWidgetPage>` 参数：
  - `view == "page"` 必须提供 `page`；
  - 默认窗口尺寸 560×680（普通便签仍是 300×380），最小尺寸 360×420；
  - 窗口 title 为「待办」，URL 为 `index.html#/task-page-widget/{id}`；
  - 普通便签 URL 保持 `index.html#/task-widget/{id}`。
- `apply_patch()` 支持 `patch.page`：更新为 page 视图并保存新的筛选/视图状态。
- 仍使用 `task-widget-{id}` label，复用 `capabilities/task-widget.json`，不新增权限。

### 2. Command / API（`commands/task_widget.rs`、`src/lib/api/index.ts`）

- `task_widget_create` 增加 `page: Option<TaskWidgetPage>`。
- `taskWidgetApi.create(view, categoryId, color, page?)`。
- `src/types/index.ts`：新增 `TaskWidgetPage`、`TaskWidgetViewMode`；`TaskWidgetView`
  增 `"page"`；`TaskWidget` / `TaskWidgetPatch` 增 `page` 字段。
- `src/lib/taskWidget.ts`：`widgetTitle` 支持 page；新增 `taskPagePath(page)`
  生成主窗口 `/daily?date=...&taskFilter=...&taskCategory=...&taskProject=...&taskArchive=...`。

### 3. 待办页支持窗口嵌入（`src/pages/tasks/index.tsx`）

为 `DesktopTasksPage` 增加可选 props：

| prop | 作用 |
|---|---|
| `initialViewMode` | 初始视图模式（从便签配置恢复） |
| `onViewModeChange` | 视图模式变化回调（便签持久化） |
| `initialKeyword` / `onKeywordChange` | 初始/变化搜索词 |
| `hideExitButton` | 隐藏「返回日记」（桌面窗口内） |
| `inWidget` | 隐藏「贴到桌面」「AI 执行」、过滤插件视图选项 |

- `PinToDesktopButton` 增加 `pageState` 入参：当前页签选项列表顶部新增
  「当前待办页（含筛选与当前视图）」（`view: "page"`），存在页面上下文时默认选中；
  普通固定视图选项保留。
- `TaskQuickQueries` 的 `setMultiParam` 改为跳转当前 `location.pathname`（而非写死
  `/daily`），使筛选下拉在桌面窗口路由 `/task-page-widget/:id?taskFilter=...` 下也生效。
- 当前页状态快照：`filters`（日期筛选）、`category`、`project`、`archive`、
  `keyword`、`viewMode`。

### 4. 整页桌面窗口（`src/pages/task-page-widget/index.tsx` + Router）

- 新路由 `/task-page-widget/:id`（独立顶层路由，不挂 `AppLayout`）。
- 首次加载：`taskWidgetApi.get(id)` → 首帧渲染完成后 `getCurrentWindow().show()`。
- 顶部 32px 自定义标题栏：
  - 左侧标题「待办」，按住拖动窗口（`startDragging`）；
  - 右侧「在主窗口打开」按钮（`taskWidgetApi.openMain(taskPagePath(page))`）与关闭（✕）。
- 内容区渲染 `<DesktopTasksPage embedded inWidget hideExitButton ... />`：
  - URL query 为筛选真相源：`taskFilter / taskCategory / taskProject / taskArchive`；
    首次进入时用便签 `page` 初始化 URL；之后筛选变化（`TaskQuickQueries`）更新 URL，
    并防抖写回 `task_widget_update({ page })` 持久化。
  - `viewMode` / `keyword` 由 `TaskPageWidget` 持有，初始化自 `page`，变化时持久化。
- 窗口行为复用：
  - 拖动/缩放防抖 `task_widget_save_bounds`；
  - 输入聚焦 / 弹层打开时 `task_widget_set_dock_busy`；
  - 监听 `tasks:changed`、窗口聚焦、60s 轮询刷新待办；
  - 关闭调用 `task_widget_close`。

### 5. 数据刷新与联动

- Rust 所有待办写操作广播 `tasks:changed` → 窗口内 `bumpTasksListRefresh()` +
  `refreshTaskStats()`。
- 窗口内修改任务后主窗口通过现有事件/同步机制刷新；同一配置再次点「贴到桌面」
  时后端 `find_same` 复用并前置已有窗口。

## 实施清单

1. [x] 写实现方案文档（本文件）
2. [x] Rust：`TaskWidgetPage` 模型、白名单校验、去重、默认尺寸、窗口 URL/标题、单测
3. [x] Command / TS 类型 / API 封装 / `lib/taskWidget`
4. [x] `TaskQuickQueries` 适配当前路径
5. [x] `DesktopTasksPage` 新 props 与 `PinToDesktopButton` 整页选项
6. [x] 新增 `TaskPageWidget` 页面与路由
7. [x] `npx tsc --noEmit`、`cargo test task_widget --lib`（11 passed）
8. [x] 运行验证：贴整页窗口正常打开（待办页头 / 筛选栏 / 视图切换齐全）、无「返回日记 / 贴到桌面 / AI 执行」残留

## 风险与边界

- 窗口内页面组件若触发外部路由跳转（如笔记链接），会在小窗内走到 AppLayout 路由；
  首版以隐藏主要外跳入口为主，后续可统一拦截到主窗口。
- 整页视图在小尺寸窗口下布局较紧凑，默认 560×680 并允许用户拖大；最小 360×420。
- 旧配置文件无 `page` 字段，`serde(default)` 兼容，不影响现有便签。
