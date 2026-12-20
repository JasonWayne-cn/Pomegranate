# 设计草案：图 → 文档位置（图谱 / 框图 / 思维导图 节点定位回源）

> 状态：后续规划（未实施）

## 1. 目标

在 `/graph?note=`（LLM 图谱）、`/archify?note=`（Archify 框图）、`/mindmap?note=`（思维导图）三个独立视图中，
点击单个节点即可在编辑器里定位并高亮对应的文档位置（标题 / 段落 / 原文引用）。

## 2. 三类图的数据来源与定位可行性

| 视图 | 节点语义 | 已有可回溯信息 | 缺失部分 |
|---|---|---|---|
| LLM 图谱 | 实体 / 关系 | `llm_graph_entities.note_id`、`note_ids`；抽取按 6000 字分块 | 抽取 Prompt 未要求输出原文引用 / 分块偏移；`llm_graph_entities` 无 quote/offset 列 |
| Archify 框图（内嵌 ```` ```archify ````） | 手写 / AI 生成的 architecture IR 组件 | 组件 `id` / `label` / `sublabel`（AI 生成时的 `label` 通常来自文档术语） | IR 无 source 锚点字段（vendored 渲染器只消费固定字段，不建议往 IR 塞非标准字段） |
| Archify 框图（LLM 图谱回退） | 与 LLM 图谱实体相同 | 同 LLM 图谱 | 同 LLM 图谱 |
| 思维导图 | 标题 / 列表节点 | markdown 行文本，可直接映射到源 Markdown 行 | 编辑器（Tiptap）侧需要「按 markdown 行/文本定位」能力 |

## 3. 方案对比

| 方案 | 思路 | 优点 | 缺点 | 结论 |
|---|---|---|---|---|
| **A. 引用文本匹配（quote-based）** | 节点点击时拿 `label`/`quote`/`description` 在正文中模糊搜索，映射到编辑器位置 | 不改抽取/生成结构即可上线；适用于三类图 | 文档编辑后 quote 可能漂移；实体名过短可能多处命中 | ✅ 一期首选 |
| **B. 持久化锚点（sidecar）** | 生成/抽取时把 `node_id → {heading_path, quote, char_start/end}` 存入独立表；点击时读锚点，失效再回退方案 A | 定位精确、稳定；支持跨文档回溯 | 需要扩 Prompt/生成结构 + 新表 + 版本失效策略 | 二期增强 |
| **C. 编辑器内嵌图（ProseMirror node）** | 图作为文档节点直接持有位置 | 引用天然绑定 | 改动大，与独立页面入口方向冲突 | 不采用 |

## 4. 推荐架构

### 4.1 后端（Rust）

- 新增 Command `locate_note_quote(note_id, query, hint_heading?) -> Result<NoteLocateResult, String>`：
  - 输入：`note_id` + 节点标签/引用文本；可选 `prefer_heading`。
  - 逻辑：读取 note 正文（Markdown/HTML 编辑器存储格式需统一；加密文档拒绝）→ 依次尝试
    1. 精确匹配 quote；
    2. 按标题路径（`## … > ### …`）优先的归一化模糊匹配（去空白/标点，最长公共子串 ≥ 阈值）；
    3. 只命中标题时返回该标题行首位置。
  - 输出：`{ found, match_kind: "exact"|"fuzzy"|"heading"|"none", heading_path: string[], line: number, char_offset: number, snippet: string }`。
- 二期表 `note_diagram_anchors`（schema 版本 +1）：
  `note_id, diagram_kind (llm_entity|archify_block|mindmap), block_index, node_id, quote, heading_path, char_offset, content_hash, created_at`；
  `content_hash` 用于判断锚点是否失效 → 失效回退方案 A。

### 4.2 数据生产侧改造（二期）

- LLM 图谱抽取 Prompt：实体追加 `quote` 字段（原文短句 ≤40 字）；落库到新列或 sidecar。
- Archify AI 生成 Prompt：在返回 JSON 之外要求 `anchors: { "<component id>": "原文短句" }`，**保存时由前端拆分**：IR 写入 ```` ```archify ```` 代码块，anchors 写入旁路注释块（如 `<!-- archify-anchors: {...} -->`）或 sidecar 表，不改 IR 字段。
- 思维导图：节点文本天然可搜索，无需额外数据。

### 4.3 前端交互

- `ArchifySvg` 已有 `onNodeClick(nodeId)`；图谱页/框图页/思维导图页在点击节点后：
  - 调 `locateNoteQuote` 获取位置；
  - 通过路由 `navigate(`/notes/${noteId}?locate=${encodeURIComponent(quote)}&kind=...`)` 或 Tauri 事件 `editor:locate` 把定位请求交给 `NoteEditorPage`；
  - 编辑器：`searchAndSelectText(quote)`（ProseMirror 文本节点遍历 → 找到范围 → `focus` + `setTextSelection` + `scrollIntoView`），若文档已打开则直接在当前窗口定位。
- 未命中时 Toast：`未在当前文档中找到“xxx”的原文（可能已修改）`，并提示可重新抽取/重新生成。
- 思维导图：`MindMapView` 节点点击 → 返回节点文本，同样走 `locateNoteQuote`（或在 markdown 行内直接比对）。

### 4.4 分期

1. **P1**：离线 quote 匹配命令 + 编辑器的搜索定位能力；三类图节点点击接入（按 label/heading 搜）。
2. **P2**：抽取/生成 Prompt 增加 quote + 持久化 anchors（schemas + 表 + 失效回退）；LLM 图谱与 AI 框图点击节点直接命中原文。
3. **P3**：悬停预览原文片段、多来源文档时列出候选、思维导图大纲节点的行号映射。

## 5. 风险与对策

| 风险 | 对策 |
|---|---|
| 文档编辑后锚点漂移 | content_hash 判定失效 → 回退模糊匹配；UI 标明“定位可能不准确” |
| 节点文本过短导致多处命中 | 优先标题路径 + 临近上下文；返回 top-1 并提示可再次点击切换 |
| 编辑器存储格式（Markdown/HTML）差异 | 后端归一化（去标签/空白）后匹配；返回原文字符偏移供前端映射 |
| 加密文档 | 拒绝定位（与生成/抽取策略一致） |
| 性能（大文档） | 限制正文扫描长度、线性扫描 + 预建小写索引缓存；点击时按需查询、不常驻内存 |
