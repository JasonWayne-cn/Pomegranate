# 标签页统一管理「标签 + 项目」实现方案

> 状态：已实现（Phase 1 + Phase 2 + 移动端标签过滤，2026-12-21）\
> &gt; 日期：2026-12-21\
> &gt; 目标页面：标签面板 `src/components/layout/panels/TagsPanel.tsx`、标签主区 `src/pages/tags/index.tsx`\
> &gt; 关联：v109 项目并入统一标签（`src-tauri/src/database/schema.rs:4017`）、`docs/kb-feature-comparison.md`

## 1\. 背景与现状

v108/v109 已把待办「分类」「项目」并入统一 `tags` 表：项目 = `kind = 'project'` 的标签，额外携带 `description / start_date / end_date / archived`（`src-tauri/src/models/mod.rs:442-463`）。数据层已经统一，**但 UI 层尚未收口**，现状如下：

| 项 | 现状 | 位置 |
| --- | --- | --- |
| 标签列表接口 | `list_tags` 返回**全部 kind**（标签 + 项目混在一起） | `src-tauri/src/database/tags.rs:131-168` |
| 左侧标签面板 | `TagsPanel` 直接渲染 `tagApi.list()`，**项目被当成标签展示在标签树里** | `src/components/layout/panels/TagsPanel.tsx:83-90, 682-694` |
| 标签主区 | `/tags?tagId=` 找到 `selectedTag` 后一律显示「关联文档 + 编辑标签」；选中项目时也是如此 | `src/pages/tags/index.tsx:50-333` |
| 项目管理入口 | 仍在待办侧栏 `TasksPanel` 的「分类」小节右侧的 `FolderKanban` 按钮 → `ProjectManageModal` | `src/components/layout/panels/TasksPanel.tsx:518-525, 649-653` |
| 项目 CRUD 接口 | 已完整：`list_projects / get_project / create_project / update_project / delete_project`，且 `list_projects` 已带未完成/已完成任务计数 | `src-tauri/src/commands/projects.rs`、`src-tauri/src/database/projects.rs:23-70` |
| 项目删除语义 | 软删项目标签（tombstone），并把关联任务 `project_id` 置 NULL | `src-tauri/src/database/tags.rs:313-336`、`src-tauri/src/database/projects.rs:394-416` |
| 任务按项目筛选 | **不支持**：`TaskQuery` 无 `project_id`，`list_tasks` 无项目过滤条件；只有甘特图在前端本地过滤 | `src-tauri/src/models/mod.rs:1391-1406`、`src-tauri/src/database/tasks.rs:56-122`、`src/components/tasks/GanttView.tsx:44-53` |
| 标签选择器混入项目 | 多处 `tagApi.list()` 未过滤 `kind`：编辑器的标签选择器会把项目列为可选标签 | `src/components/editor/DataviewBlockModal.tsx:117`、`src/pages/notes/editor.tsx:1271`、`src/components/mobile/NoteTagsSheet.tsx:36`、`src/lib/noteCreator.tsx:92`、`src/pages/tags/MobileTags.tsx:49`、`src/pages/search/index.tsx:327`；`CreateTaskModal`/`TasksPanel`/`TaskCategoryManageModal` 已有 `kind !== "project"` 过滤 |
| 刷新机制 | `tagsRefreshTick`（标签）+ `tasksListRefreshTick`（任务），无独立 project tick | `src/store/index.ts:371-384, 1155-1159` |

结论：数据统一已经完成，本次工作的本质是**UI 信息架构收口 + 少量查询能力补齐**，不需要新的数据库表或迁移。

## 2\. 目标与非目标

### 目标

1. **标签页成为标签与项目的统一管理入口**：左侧面板「标签列表」下方新增独立「项目」分区；主区支持项目详情与编辑。
2. 左侧标签树**只展示普通标签**（`kind = 'tag'`），项目集中显示在其下方的「项目」列表（`kind = 'project'`）。
3. 项目列表支持：新建、点击选中、右键菜单（编辑 / 归档 / 新建任务 / 删除）、已归档折叠分组、任务进度计数；保留现有 `projectApi` 全部能力。
4. 主区 `/tags?projectId=N` 展示项目详情：项目元信息 + 项目任务列表（可勾选）+ 项目编辑表单（名称 / 描述 / 颜色 / 计划起止 / 归档）。
5. 清理待办侧栏里重复的「项目管理」入口，统一到标签页；任务创建/详情里的项目选择器保留。
6. 补齐「按项目筛选任务」能力（后端 `TaskQuery.project_id` + 待办页 `?project=`）与标签选择器的项目过滤。

### 非目标

- 不改变项目与任务的一对多关系（`tasks.project_id` 仍为单选）。
- 不改 `tags` 表结构、不加数据库迁移；项目依然通过 `kind='project'` 与普通标签共存。
- 不重写甘特图 / 看板内部的项目分组逻辑。
- 本方案不改动同步协议（sync v1 已按 tags kind 同步项目）。
- 移动端只做“标签页不混入项目”的最小过滤，项目管理界面后续单独排期（见 Phase 3）。

## 3\. 方案对比

### 方案 A：标签面板双分区 + 主区项目详情（推荐）

- 左侧 `TagsPanel`：上半普通标签树，下半独立「项目」列表；点击项目跳 `/tags?projectId=N`，主区渲染项目详情/编辑 + 项目任务。
- 复用 `projectApi`（列表自带任务计数）与现有 `Tag`/`Project` 类型；后端只补 `list_tags(kind)` 与 `TaskQuery.project_id`。
- 改动集中在 `TagsPanel.tsx`、`src/pages/tags/index.tsx`、新增项目子组件与少量后端查询。

### 方案 B：项目列表点击后跳转到待办页 `/tasks?project=N`

- 左侧面板同样增加项目列表，但主区不做项目详情，点击直接离开标签页进入待办列表按项目过滤。
- 改动更小，但项目编辑/归档仍需弹窗，且「标签页管理项目」的体验割裂。

### 方案 C：仅把 `ProjectManageModal` 按钮移到标签面板

- 在 `TagsPanel` 下方加一个「项目管理」按钮打开现有弹窗，不做列表与主区详情。
- 改动最小，但用户要求的“在标签列表下面增加项目列表”没有真正落地，项目仍不可见。

### 评估矩阵

| 方案 | 复用度(15%) | 可行性(20%) | 开发量(20%) | 跨平台(15%) | 安全性(15%) | UI一致性(15%) | 加权总分 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| A | 4 | 5 | 3 | 5 | 5 | 5 | **4.45** |
| B | 4 | 5 | 4 | 5 | 5 | 4 | 4.40 |
| C | 5 | 5 | 5 | 5 | 5 | 3 | 4.70（但未满足核心诉求） |

> 说明：C 分数高是因为几乎不改代码，但不满足“标签列表下面增加项目列表”的产品诉求，不采纳。A 与 B 分数接近，A 更符合“都纳入到标签页管理”，且项目详情的编辑表单可复用 `ProjectManageModal` 的既有字段与逻辑，故推荐 **方案 A**。

**推荐方案：A**（Phase 1 先做面板分区与入口收口，Phase 2 补主区项目详情与任务筛选）。

## 4\. 交互与信息架构设计

### 4.1 左侧面板（TagsPanel）

```
┌──────────────────────────────┐
│ 🏷 标签 · 12          [+]     │  ← 头部：计数只数 kind='tag'
├──────────────────────────────┤
│ [ 筛选标签 / 项目...      🔍 ] │  ← 搜索框同时过滤两个分区
├──────────────────────────────┤
│ ▾ 工作                        │
│    ▸ 周报                     │  ← 标签树（仅 kind='tag'）
│ ▸ 学习                        │     拖拽/右键/inline 重命名逻辑不变
│ ...                          │
│        （弹性滚动，min-height:0）│
├──────────────────────────────┤
│ 📁 项目 · 4    [+] [归档▾]    │  ← 新增分区头（固定在下半区）
│ ● 项目A            3/8        │  ← 项目行：色点 + 名称 + 未完成/总数
│ ● 项目B            0/5        │
│ ▸ 已归档 (2)                  │  ← 可折叠，默认收起
└──────────────────────────────┘
```

要点：

- **分区布局**：面板主体为纵向 flex。标签树容器 `flex: 1; min-height: 0; overflow: auto`；项目分区在下方，`max-height: 45%; overflow: auto`，两区之间以 1px 分隔线区分，保证项目列表始终可见又不挤占标签树。
- **标签树过滤**：`tags` 只保留 `kind !== "project"`；`buildTreeData` 对 `parent_id` 指向已隐藏项目的孤儿标签会自动当作顶层（当前 `buildTreeData` 已有 `byId.has(parent_id)` 兜底，见 `TagsPanel.tsx:762-765`），无需额外迁移。
- **项目行**：
  - 色点：`project.color`（`projectApi.list` 已 `COALESCE(color, '#1677ff')`）；
  - 名称截断 + title 悬浮全文；
  - 右侧进度：`activeTaskCount / (activeTaskCount + doneTaskCount)`（`Project` 类型现有字段）；
  - 选中态：`projectId === selectedProjectId` 高亮，样式复用 `.tag-row.is-active`；
  - 单击：`navigate(/tags?projectId=${p.id})`；
  - 双击：进入 inline 重命名（复用 `tagApi.rename(p.id, name)`；名称全局唯一，冲突时后端已有可读错误）。
- **项目分区头部**：
  - `+`：打开「新建项目」轻量 Modal（名称 + 颜色，可选起止日期；直接调用 `projectApi.create`），创建后 `bumpTagsRefresh()`；
  - 归档过滤开关/折叠：`projectApi.list(true)` 拿全量后前端分组，已归档默认折叠显示计数；
  - 右键项目行菜单：`新建任务`（跳 `/tasks?new=1&projectId=<id>`）、`重命名`（inline）、`编辑详情`（跳主区 `?projectId=`）、`归档/恢复`（`projectApi.update(id,{archived})`）、`删除`（`Modal.confirm` 提示"项目下的任务会落到无项目，不会被删除" → `projectApi.delete`）。
- **搜索**：`filter` 同时作用于标签名与项目名；某区无命中时显示对应空态，不清空另一区；命中项目时自动展开项目区。
- **不要**把项目放进 antd `Tree`：项目不允许父子嵌套/拖拽排序，避免误操作为普通标签层级。

### 4.2 主区（/tags 页面）

URL 契约：

| URL | 含义 |
| --- | --- |
| `/tags` | 空态：`共 N 个标签 · M 个项目`（N 不含项目） |
| `/tags?tagId=N` | 选中普通标签：保持现有「关联文档 + 编辑标签」不变 |
| `/tags?projectId=N` | 选中项目：渲染项目详情视图（新增） |
| `/tags?tagId=N` 且 N 是项目 | 兼容旧链接：首次加载识别 `kind === 'project'` 后 `navigate(/tags?projectId=N, {replace:true})` |

项目详情视图布局（与标签视图同构，沿用 `.kb-tags-page / .kb-tag-head / .kb-tags-main / .kb-cards-panel` 样式）：

```
┌──────────────────────────────────────────────────────────────┐
│ [📁色块] 项目名称                              [归档] [删除]  │
│          计划 2026-12-01 ~ 2026-12-31 · 进行中 3 / 已完成 5  │
├───────────────────────────────────┬──────────────────────────┤
│ 项目任务                   [新建]  │ 编辑项目                  │
│ ☑ 任务标题 A          截止 12-25  │ 项目名称 [            ]  │
│ ☐ 任务标题 B          优先级 ●    │ 描述     [            ]  │
│ ☐ 任务标题 C                      │ 颜色     [色板]           │
│ ...（虚拟滚动/分页，同关联文档）   │ 计划时间 [起] ~ [止]      │
│              [在待办中查看全部 →]  │           [保存]          │
└───────────────────────────────────┴──────────────────────────┘
```

要点：

- **数据加载**：
  - 项目元信息：`projectApi.get(projectId)`（返回任务计数）或从 `projectApi.list(true)` 缓存中取；
  - 项目任务：`taskApi.list({ project_id: projectId })`（见 §5.2 后端新增字段）；
  - 勾选完成：`taskApi.toggleStatus(task.id)` 后局部更新并刷新 `projectApi.get` 计数。
- **新建任务**：点击「新建」跳转 `/tasks?new=1&projectId=<id>`，待办页消费参数后打开 `CreateTaskModal` 并预选项目（需给 `CreateTaskModal` 增加 `presetProjectId` 入参）。
- **在待办中查看全部**：`navigate(/tasks?project=<id>)`；待办页读取 `?project=` 后传给 `taskApi.list({ project_id })` 并在列表头部显示「项目：名称」筛选条（可清除）。
- **编辑项目表单**：字段与 `ProjectManageModal` 完全一致（名称 / 描述 / 颜色 / `DatePicker.RangePicker` 起止日期），提交调用 `projectApi.update(id, ...)`，复用其 `clearDescription / clearStartDate / clearEndDate` 语义。建议把 `ProjectManageModal.tsx` 中的表单字段抽成共享的 `ProjectFormFields` / `useProjectForm`，主区编辑面板与弹窗共用，避免两套表单逻辑漂移。
- **归档/删除**：头部按钮走 `projectApi.update({archived})` / `projectApi.delete`；删除后 `navigate("/tags")` 并刷新项目列表。归档后项目从左侧活动分区移到已归档折叠区，主区可保留展示并显示「已归档」标记。
- **空态**：`/tags` 无选中时显示标签数 + 项目数；选中项目不存在（已删）时回到空态并刷新列表。

### 4.3 待办侧栏（TasksPanel）入口收口

- 删除「分类」小节里的 `FolderKanban` 项目管理按钮以及 `ProjectManageModal` 的挂载、`projectManageOpen` 状态和 `ProjectManageModal` import（`TasksPanel.tsx:28, 148-149, 518-525, 648-653`）。
- 分类列表的 `kind !== 'project'` 过滤保持不变；`reloadCategories` 同理。
- `CreateTaskModal` 里的项目「管理」按钮继续保留（任务创建场景的快捷入口，非主管理入口），标注其与标签页共享 `ProjectFormFields` 即可。
- `TaskDetailModal` / `GanttView` 仍通过 `projectApi` 展示项目名与过滤，无需改动。

### 4.4 移动端（Phase 3，最小范围）

- `MobileTags.tsx` 的 `tagApi.list()` 改为只展示 `kind !== 'project'` 的标签，避免项目混入标签云/标签列表。
- 项目列表/管理留待后续做独立移动端「项目」分区（可复用 `projectApi`），本期不新增界面。

## 5\. 后端与类型改动

### 5.1 `list_tags` 支持按 kind 过滤

现状 `TagService::list` → `Database::list_tags` 无过滤（`src-tauri/src/services/tag.rs:35-37`、`src-tauri/src/database/tags.rs:131-168`）。

- `Database::list_tags(&self, kind: Option<&str>)`：`WHERE t.is_deleted = 0` 基础上，当 `Some(kind)` 时追加 `AND t.kind = ?`。
- `TagService::list(db, kind: Option<&str>)` 透传。
- `commands/tags.rs::list_tags(state, kind: Option<String>)` 增加可选参数（Tauri 参数缺省为 `None`，**向后兼容**已有前端调用；`lib.rs:1517` 注册不变）。
- 前端 `tagApi.list(kind?: "tag" | "project")` → `invoke("list_tags", { kind: kind ?? null })`；可另加便捷方法 `tagApi.listTagsOnly()`。
- 所有“只关心普通标签”的消费方统一传 `"tag"`（或保留前端 `filter`）：
  - `src/components/layout/panels/TagsPanel.tsx`
  - `src/pages/tags/index.tsx`
  - `src/pages/notes/editor.tsx`（标签选择器，`allTags`）
  - `src/components/mobile/NoteTagsSheet.tsx`
  - `src/components/editor/DataviewBlockModal.tsx`（`notes-by-tag` 的标签下拉）
  - `src/pages/search/index.tsx`、`src/pages/search/MobileSearch.tsx`
  - `src/lib/noteCreator.tsx`
  - `src/pages/tags/MobileTags.tsx`
  - `TasksPanel`、`TaskCategoryManageModal`、`CreateTaskModal`、`TaskCreateSheet` 等已有过滤可改为传参，行为不变。

> 兼容性：`list_tags` 不传 `kind` 时仍返回全量，其它未排查到的调用不会立刻坏；项目列表则直接用 `projectApi.list(true)`，不依赖 `list_tags`。

### 5.2 任务按项目筛选（`TaskQuery.project_id`）

- `src-tauri/src/models/mod.rs::TaskQuery` 增加：

  ```rust
  /// 只看归属该项目（tags.id，kind='project'）的任务
  pub project_id: Option<i64>,
  ```

  该结构体 `#[derive(Default)]`，新字段不破坏现有构造。

- `src-tauri/src/database/tasks.rs::list_tasks` 在 `where_clauses` 中追加：

  ```rust
  if let Some(pid) = query.project_id {
      where_clauses.push("t.project_id = ?".into());
      binds.push(Box::new(pid));
  }
  ```

- 前端 `src/types/index.ts::TaskQuery` 增加 `project_id?: number | null`（Tauri 自动转换下也可用 `projectId`，需与 Rust 侧 serde 命名一致；当前 `TaskQuery` 字段均 snake_case，沿用 snake_case 并在 `taskApi.list` 透传）。

- `src/pages/tasks/index.tsx`：

  - 读取 `searchParams.get("project")`，转成数字后传入 `taskApi.list({ ...categoryQuery, project_id })`；
  - 对 `projectId` 预置新建：读取 `searchParams.get("projectId")` 与 `new=1`，传给 `CreateTaskModal` 作为默认项目并消费后清参（仿照现有 `new=1` 处理，`tasks/index.tsx:322-336`）；
  - 顶部显示可清除的「项目：xxx」条件标签（或复用现有筛选条展示）。

### 5.3 无需改动的部分

- 数据库 schema / 迁移：无需改动。
- `projectApi` 全部命令：复用现有 `list_projects / get_project / create_project / update_project / delete_project`（`src/lib/api/index.ts:2334-2348`）。
- 同步 V1：项目已按 `tags` 行同步；本次不触碰。
- `delete_tag` / `delete_project` 的软删行为保持现状；删除项目后 `tasks.project_id` 置 NULL。

### 5.4 刷新与状态

- 复用 `tagsRefreshTick` 作为「标签 + 项目」的统一刷新信号（项目本身就是统一标签的一种 kind）：
  - 项目 CRUD / 归档后调用 `useAppStore.getState().bumpTagsRefresh()`；
  - 涉及任务展示变化时同时 `bumpTasksListRefresh()` / `refreshTaskStats()`（如项目删除导致任务落到无项目）。
- 不需要新增 store 字段；`TagsPanel`、`src/pages/tags/index.tsx` 在 `tagsRefreshTick` 变化时并行重拉 `tagApi.list("tag")` 与 `projectApi.list(true)`。

## 6\. 组件与文件改动清单

| 文件 | 改动 |
| --- | --- |
| `src-tauri/src/models/mod.rs` | `TaskQuery` 增加 `project_id: Option<i64>` |
| `src-tauri/src/database/tasks.rs` | `list_tasks` 增加 `project_id` 过滤条件 + 单测 |
| `src-tauri/src/database/tags.rs` | `list_tags(kind: Option<&str>)` 支持 kind 过滤 + 单测 |
| `src-tauri/src/services/tag.rs` | `TagService::list` 透传 kind |
| `src-tauri/src/commands/tags.rs` | `list_tags` Command 增加 `kind: Option<String>` |
| `src/types/index.ts` | `TaskQuery.project_id?`；`Tag.kind` 已有；可选 `ProjectFormValues` |
| `src/lib/api/index.ts` | `tagApi.list(kind?)`；`taskApi.list` 已透传 TaskQuery |
| `src/components/layout/panels/TagsPanel.tsx` | 标签树过滤项目；下方新增「项目」分区（列表/新建/归档/右键菜单/搜索联动） |
| `src/components/tags/ProjectSection.tsx`（新增） | 项目列表分区组件（行渲染、右键菜单、归档折叠、新建 Modal） |
| `src/components/tags/ProjectDetailPanel.tsx`（新增） | 主区项目详情：任务列表 + 编辑表单 + 操作按钮 |
| `src/components/tasks/ProjectManageModal.tsx` | 抽取共享 `ProjectFormFields`（供主区编辑面板与弹窗复用），行为不变 |
| `src/pages/tags/index.tsx` | 支持 `?projectId=`；`allTags` 只取普通标签；项目详情分支；旧链接兼容重定向 |
| `src/pages/tags/MobileTags.tsx` | 过滤 `kind !== 'project'`（Phase 3 再加项目区） |
| `src/pages/tasks/index.tsx` | 支持 `?project=` 过滤与 `?new=1&projectId=` 预选 |
| `src/components/tasks/CreateTaskModal.tsx` | 支持 `presetProjectId` 入参；保留其 `ProjectManageModal` 快捷入口 |
| `src/components/layout/panels/TasksPanel.tsx` | 移除项目管理按钮、`ProjectManageModal` 挂载与相关状态/import |
| 标签选择器消费方 | `editor.tsx` / `NoteTagsSheet.tsx` / `DataviewBlockModal.tsx` / `search` / `noteCreator.tsx` 等改用 `tagApi.list("tag")` |

## 7\. 边界与风控

1. **名称全局唯一**：`tags.name` 有 UNIQUE 约束（普通标签与项目共享，`src-tauri/src/database/tags.rs:31-76`）。项目新建/重命名冲突时沿用后端可读错误（`名称「X」已被现有标签/项目占用`），前端新建前可对照两个列表做预检。
2. **升级遗留的文档关联**：v109 迁移时同名标签升级为项目会保留 `note_tags` 关联（`schema.rs:4132-4155`）。按本方案，文档标签展示/选择统一过滤 `kind='tag'`，这些遗留关联不再显示，但**不主动删除数据**（避免破坏潜在数据）；如需彻底清理可另开一次性维护脚本，不影响本方案。
3. **孤儿标签**：若项目在迁移前曾作为父标签拥有子标签，过滤项目后子标签在 `buildTreeData` 中自动视为顶层（已有兜底逻辑），不会消失。
4. **项目不参与标签嵌套**：项目行不渲染到 antd `Tree`、不响应拖拽/父标签操作；`parent_id` 对项目忽略。新建项目 `parent_id` 恒为 NULL。
5. **软删与计数**：`projectApi.list(true)` 已排除 `is_deleted = 1`；删除当前选中的项目后主区回到空态并刷新两个列表。
6. **性能**：标签树 + 项目列表并行两次 IPC；项目列表通常量级小，直接渲染即可；标签树继续沿用 antd Tree / 现有虚拟滚动策略。
7. **并发/刷新**：其它页面（如 `CreateTaskModal` 内项目管理）改了项目后需保证 `bumpTagsRefresh()`，否则标签面板项目列表可能滞后；在公共项目 CRUD 调用点统一补 bump。

## 8\. 实施阶段

### Phase 1（P0）：面板分区 + 入口收口

1. 后端 `list_tags(kind)` 与 `TaskQuery.project_id` + 对应单测（`cargo test`）。
2. `tagApi.list(kind?)` 封装；标签选择器等消费方切换到 `"tag"`。
3. `TagsPanel`：标签树按 `kind !== 'project'` 过滤 + 新增 `ProjectSection`（列表、新建、归档折叠、右键菜单、inline 重命名、计数）。
4. `TasksPanel` 移除项目管理入口；`ProjectManageModal` 抽共享表单字段。
5. 验收：左侧标签树下出现项目列表；标签树不再混入项目；待办侧栏无项目管理按钮；编辑器中看不到项目可选为标签。

### Phase 2（P1）：主区项目详情 + 待办按项目筛选

1. `src/pages/tags/index.tsx` 支持 `?projectId=`，实现 `ProjectDetailPanel`（元信息/任务列表/编辑表单/归档/删除/旧链接重定向）。
2. 待办页支持 `?project=` 后端筛选与 `?new=1&projectId=` 预选项目。
3. 验收：点击左侧项目 → 主区显示项目详情与任务；勾选任务可完成；编辑表单可保存；删除/归档行为正确；「在待办中查看全部」按项目过滤。

### Phase 3（P2）：移动端与收尾

1. `MobileTags.tsx` 过滤项目。
2. 视需要补移动端项目列表/详情入口。
3. 回归检查 `npm run build` / `npx tsc --noEmit` / `cd src-tauri && cargo test` / `cargo clippy`。

## 9\. 验收清单

- [ ] `list_tags(kind="tag")` 仅返回普通标签；不传 `kind` 行为与之前一致。

- [ ] `taskApi.list({ project_id })` 只返回该项目主任务；待办页 `?project=` 生效。

- [ ] 左侧「标签」树不含任何项目；「项目」分区位于标签列表下方，含 `+` 新建、归档折叠、任务进度计数。

- [ ] 点击项目进入 `/tags?projectId=`，主区展示项目详情与任务列表；原 `/tags?tagId=<项目id>` 自动重定向。

- [ ] 项目右键菜单：新建任务 / 重命名 / 归档恢复 / 删除（删除时提示任务落无项目）均可用并即时刷新。

- [ ] 项目名称与标签名冲突时给出可读错误，不出现原始 SQL 报错。

- [ ] 待办侧栏不再有项目管理按钮；`CreateTaskModal` 的项目创建/管理仍可用。

- [ ] 编辑器、移动端笔记标签、搜索、Dataview 标签配置中均不会把项目当普通标签展示。

- [ ] `cargo test`、`cargo clippy`、`npx tsc --noEmit` 通过。

## 10\. 待确认的默认决策

以下按推荐默认执行；若产品有不同偏好可在实现前调整：

| 问题 | 默认决策 |
| --- | --- |
| 点击项目后落点 | `/tags?projectId=` 主区项目详情；同时提供「在待办中查看全部」跳 `/tasks?project=` |
| 项目是否可嵌套/拖拽 | 否，项目始终扁平展示在「项目」分区 |
| 待办侧栏是否需要保留项目管理入口 | 移除主入口，仅保留任务创建弹窗内的快捷管理 |
| 项目搜索 | 与左侧标签共用同一搜索框，同时过滤两区 |
| 移动端项目功能 | 本期只过滤项目不混入标签，管理界面后续单独排期 |

<p></p>