# 文档列表 Archify 适用性分析 + 框图标记（开发方案）

> 状态：实施中　范围：`/notes` 文档列表（列表 / 卡片 / 时间线三视图） + Rust 规则引擎

## 1. 需求

在文档列表页提供一键分析能力，并为每篇文档展示两个标记：

1. **是否有 archify 图**：正文是否包含 ```` ```archify ```` 代码块（含块数）。
2. **是否适用做 archify 图**：`recommended / maybe / not_suitable / not_applicable` + 建议图型 + 命中理由。

结果持久化保存；正文变更后标记为过期（stale）。

## 2. 方案选型

| 方案 | 复用度(15%) | 可行性(20%) | 开发量(20%) | 跨平台(15%) | 安全性(15%) | UI一致性(15%) | 总分 |
|---|---|---|---|---|---|---|---|
| **A. Rust 规则引擎 + SQLite 持久化** | 4 | 5 | 3 | 5 | 5 | 4 | **26/30** ✅ |
| B. 纯前端 TS 分析 | 4 | 5 | 4 | 5 | 3 | 4 | 25/30 |
| C. LLM 深度分析（二期可选） | 3 | 3 | 2 | 4 | 3 | 4 | 19/30 |

选择方案 A：规则唯一来源在 Rust、可单测、与现有 `llm_graph_runs`（content_hash + 状态）模式同构、零 token 成本、离线可用、加密文档不触碰。方案 C 仅作为后续显式触发的可选增强，不默认启

## 3. 判定规则（规则引擎 `rules-v1`）

### 3.1 前置门禁

| 情况 | 结果 |
|---|---|
| `note_type = whiteboard` | `not_applicable` |
| `is_encrypted = true` | `not_applicable`（不尝试解密） |
| 正文为空 / 过短（< 120 字） | `not_suitable`（除非已有 archify 图 → `maybe`） |
| 外部二进制无正文 | `not_applicable` / `not_suitable` |

### 3.2 「是否有 archify 图」

扫描 Markdown 围栏代码块（允许 ≤3 个前导空格；``` 或 ~~~ 均可；info string 首词为 `archify`），统计 `archify_block_count`，`has_archify = count > 0`。

### 3.3 适用性与建议图型（对齐 docs 落点建议）

| 建议图型 | 命中信号 |
|---|---|
| architecture | 架构/分层/模块/组件/依赖/边界关键词；ASCII 框线；commands/services/database 调用结构；`flowchart/graph` |
| sequence | 时序/调用/请求/响应/链路 + `invoke`/`Command`/`Service` 箭头链；`sequenceDiagram` |
| lifecycle | 状态/终态/重试/取消/超时/stage/status；`stateDiagram`；`stage: a → b` |
| erd | 表结构/主键/外键/字段/索引；`CREATE TABLE` / SQL 代码块；`erDiagram` |
| workflow | 流程/步骤/阶段；编号步骤列表；箭头链；`flowchart TD` |
| dataflow | 数据流/管道/转换/输入/输出/写回/导出/同步 |
| tree | 目录结构/层级/包含/分解；树形框线 |
| class | 接口/契约/实现/继承；`interface` / `trait` / `impl` 代码块；`classDiagram` |
| timeline / waterfall | 仅在出现真实时间戳 / 耗时数值时给分（不用示意数据编造） |

聚合方式：

- 每个图型由多类独立信号加权求和（同一类信号封顶），一个图型需命中 ≥2 类信号才可判 `recommended`；
- 阈值：`recommended ≥ 70`、`maybe ≥ 40`、其余 `not_suitable`（分数 0–100，由原始分 ×10 封顶）；
- 输出 top 3 建议图型与可读 `reasons`；
- 已有 archify 图但规则分低时至少给 `maybe`（理由：已包含 archify 框图）。

## 4. 数据模型

`SCHEMA_VERSION` 104 → 105，新增表（严格增量，级联删除）：

```sql
CREATE TABLE IF NOT EXISTS note_archify_analysis (
    note_id             INTEGER PRIMARY KEY REFERENCES notes(id) ON DELETE CASCADE,
    content_hash        TEXT NOT NULL,
    engine_version      TEXT NOT NULL DEFAULT 'rules-v1',
    has_archify         INTEGER NOT NULL DEFAULT 0,
    archify_block_count INTEGER NOT NULL DEFAULT 0,
    suitability         TEXT NOT NULL DEFAULT 'not_suitable',
    score               INTEGER NOT NULL DEFAULT 0,
    suggested_types     TEXT NOT NULL DEFAULT '[]',
    reasons             TEXT NOT NULL DEFAULT '[]',
    analyzed_at         TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);
```

Rust 模型（`models/mod.rs`）：

- `ArchifyTypeSuggestion { diagram_type, score }`
- `ArchifyAnalysisStatus { note_id, has_archify, archify_block_count, suitability, score, suggested_types, reasons, is_stale, engine_version, analyzed_at }`

## 5. 三层实现

| 层 | 文件 | 职责 |
|---|---|---|
| Database | `database/archify_analysis.rs` | 批量读取分析行、单事务 upsert、批量读取 note 源数据；按 500 分块 |
| Service | `services/archify_analysis.rs` | `analyze_content` 纯规则函数；`analyze_notes`（hash + engine_version 缓存命中跳过，否则计算并 upsert，>20 篇推送进度事件）；`get_statuses`（读持久化行并计算 `is_stale`） |
| Command | `commands/archify_analysis.rs` | `analyze_notes_archify(note_ids)`（上限 500）、`get_archify_analysis_statuses(note_ids)`；在 `lib.rs` 注册 |

不新增 Capabilities；全部为本地 Command + SQLite。

## 6. 前端接入

- `src/types/index.ts`：`ArchifyAnalysisStatus` 等类型；
- `src/lib/api/index.ts`：`archifyAnalysisApi.getStatuses / analyze`；
- `src/lib/archifyAnalysis.ts`：图型中文名、已支持渲染图型集合（当前仅 `architecture`）、`detectArchifyBlocks(content)` 前端即时检测、`summarizeArchifyStatuses` 汇总；
- `src/components/notes/ArchifyAnalysisBadge.tsx`：徽标 + Tooltip（建议图型、已支持/待接入、理由、时间、过期）；
- `src/pages/notes/index.tsx`：
  - 列表加载时按当前页 id 拉取状态（失败不阻塞列表）；
  - 顶部工具栏「分析框图」（有选中分析选中，无选中分析当前页）与批量工具条「分析框图」；
  - 列表 / 卡片 / 时间线三视图的 `NoteDecorators` 展示徽标；
  - 「有 archify 图」用列表已返回的 `content` 即时检测，不依赖先分析；
  - 结果 toast 汇总推荐/可选/不适合数量与建议图型分布。

## 7. 优化与审核结论

- **增量缓存**：`content_hash + engine_version` 未变直接复用；正文修改后 `is_stale` 提示；
- **不修改 `list_notes` SQL**：独立状态接口按页 id 拉取；批量分块 + 单事务；
- **双信号 + 阈值**防单关键词误报；`maybe` 缓冲；
- **隐私**：加密文档不解密、不分析；白板/无正文归类 `not_applicable`；
- **成本**：默认零 LLM 调用；LLM 精析列入后续可选增强；
- **可解释性**：`reasons` 展示命中依据；引擎版本变更自动触发重算/过期；
- **审核结论：通过**。实施范围 = 后端规则引擎 + v105 迁移 + 两个 Command + 单测；前端三视图徽标/按钮/即时检测/汇总；UI 图型筛选与 LLM 精析列为后续迭代。
