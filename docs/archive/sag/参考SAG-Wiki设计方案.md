# 参考SAG-Wiki设计方案

> 状态：设计参考方案（独立于本项目现有实现，作为技术蓝本）
> 参照：SAG-Wiki（Rust + Tauri + SQLite 本地知识库，`D:\AI\ALL-Agent_Skills\SAG-Wiki`）
> 目标：设计一个「磁盘文件是唯一真相、SQLite 只存元数据与可重建索引」的类 Obsidian 本地文档同步与管理功能

---

## 1. 目标与定位

构建一个**本地优先的 Markdown 知识库**，核心能力对齐 Obsidian：

- 磁盘目录（Vault）是**唯一数据真相**，用户可用任意编辑器改文件；
- 应用内**不镜像正文**，只维护一份**可随时重建的索引**（元数据 + 全文倒排 + 可选向量）；
- 文件增删改在磁盘发生 → 应用**事件驱动**感知并增量更新索引；
- 应用内编辑 → 写回磁盘原文件，保持「文件即文档」的一致体验。

**与 Obsidian 的本质区别**：Obsidian 把索引放在内存/私有缓存，Pomegranate 参考方案把索引落进 SQLite，可持久化、可查询、可被检索/引用/图谱等下游复用。

---

## 2. 核心设计原则

| 原则 | 说明 |
|------|------|
| 文件即真相 | 正文永远在磁盘文件；SQLite 不存正文镜像 |
| 路径 + 内容 hash 双身份 | 路径做主身份（快速定位/移动），内容 SHA-256 做指纹（判断重索引/识别归档移动） |
| 索引可重建 | 删掉索引表可完全从磁盘重建，无数据丢失风险 |
| 事件驱动 | `notify` 监听磁盘变化，替代轮询 |
| 分块只存定位 | chunk 表存 `heading/ranges/spans`，正文按需现切，不重复落盘 |
| 检索分层 | 关键词走 contentless FTS5；向量为可选派生层 |

---

## 3. 总体架构

```
┌─────────────────────────────────────────────────────────────┐
│  React 前端（Svelte 可互换，本文按 React 叙述）                │
│  文件树 / 编辑器 / 搜索 / 反向链接 / 图谱                      │
└──────────────┬──────────────────────────────────────────────┘
               │ invoke / listen（Tauri IPC）
┌──────────────▼──────────────────────────────────────────────┐
│  Rust 后端（三层架构）                                        │
│  commands  →  services  →  database                          │
│                                                              │
│  ┌──────────────────┐   ┌──────────────────┐                │
│  │ FileWatchService │   │  IndexService    │                │
│  │  notify 监听      │──▶│  增量索引/分块    │                │
│  │  debounce+合并    │   │  FTS/向量重建     │                │
│  └──────────────────┘   └──────────────────┘                │
│  ┌──────────────────┐   ┌──────────────────┐                │
│  │ DocumentService  │   │  ConversionService│                │
│  │  读/写/移动/删除  │   │  PDF/Office → md  │                │
│  └──────────────────┘   └──────────────────┘                │
└──────────────┬──────────────────────────────────────────────┘
               │ rusqlite（单写 Mutex + 只读连接池）
┌──────────────▼──────────────────────────────────────────────┐
│  SQLite（WAL）                                               │
│  roots / documents / chunks / chunk_fts / conversions        │
│  note_links / tags / (可选) chunk_embeddings                 │
└──────────────────────────────────────────────────────────────┘
               │
┌──────────────▼──────────────────────────────────────────────┐
│  磁盘 Vault（用户目录，唯一真相）                             │
│  *.md / *.txt / *.pdf / *.docx …  +  .converted/ 转换产物    │
└──────────────────────────────────────────────────────────────┘
```

---

## 4. 数据模型设计

### 4.1 核心表

```sql
-- 知识库根目录（可挂多个 Vault）
CREATE TABLE roots (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  path        TEXT UNIQUE NOT NULL,      -- 绝对路径
  name        TEXT NOT NULL,             -- 显示名
  status      TEXT NOT NULL DEFAULT 'active',  -- active / partial / error
  created_at  TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);

-- 文档元数据：路径唯一，正文不在此表
CREATE TABLE documents (
  id      INTEGER PRIMARY KEY AUTOINCREMENT,
  root    TEXT NOT NULL,                 -- 所属根（冗余 root id 便于按根清理）
  path    TEXT UNIQUE NOT NULL,          -- 相对根的 POSIX 路径（唯一身份）
  name    TEXT NOT NULL,                 -- 文件名（不含扩展名）
  hash    TEXT NOT NULL,                 -- 磁盘原文 SHA-256（内容指纹）
  mtime   INTEGER NOT NULL,              -- 纳秒级 mtime
  size    INTEGER NOT NULL DEFAULT 0,
  indexed_at TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);

-- 分块：只存定位，不存文本
CREATE TABLE chunks (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
  heading     TEXT NOT NULL,             -- 所属标题（用于大纲/引用定位）
  ranges      TEXT NOT NULL,             -- JSON：行区间（渲染/引用锚点）
  start_line  INTEGER NOT NULL,
  end_line    INTEGER NOT NULL,
  spans       TEXT NOT NULL DEFAULT '[]' -- JSON：字节区间（按需现切正文）
);

-- contentless FTS5：只存倒排，不存原文
CREATE VIRTUAL TABLE chunk_fts USING fts5(
  title, heading, body,
  content='', contentless_delete=1
);

-- 派生词表（供查询扩展/统计）
CREATE VIRTUAL TABLE chunk_vocab USING fts5vocab(chunk_fts, 'col');

-- 二进制文档转换产物路径映射（正文不镜像进 SQLite）
CREATE TABLE conversions (
  source       TEXT NOT NULL,            -- 原文件绝对路径
  source_hash  TEXT NOT NULL,
  output       TEXT NOT NULL,            -- 转换产物绝对路径（.converted/ 下）
  output_hash  TEXT NOT NULL,
  valid        INTEGER NOT NULL DEFAULT 1,
  mtime        INTEGER NOT NULL,
  size         INTEGER NOT NULL,
  PRIMARY KEY (source, source_hash)
);

-- 双链（[[...]]），Obsidian 核心能力
CREATE TABLE note_links (
  source_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
  target    TEXT NOT NULL,               -- 链接目标标题（解析时按标题匹配 documents.name）
  PRIMARY KEY (source_id, target)
);

-- 标签（frontmatter tags + 正文 #tag）
CREATE TABLE tags (
  id   INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT UNIQUE NOT NULL
);
CREATE TABLE document_tags (
  document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
  tag_id      INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  PRIMARY KEY (document_id, tag_id)
);

-- 可选：chunk 向量（纯向量，不存文本，可清空重建）
CREATE TABLE chunk_embeddings (
  chunk_id  INTEGER NOT NULL REFERENCES chunks(id) ON DELETE CASCADE,
  model     TEXT NOT NULL,
  dim       INTEGER NOT NULL,
  vector    BLOB NOT NULL,
  created_at TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  PRIMARY KEY (chunk_id, model)
);
```

### 4.2 正文落在哪里

| 文档类型 | 正文唯一真相 | SQLite 存什么 |
|----------|-------------|--------------|
| Markdown / txt | 磁盘原文件 | 元数据 + chunks 定位 + FTS 倒排 |
| PDF / Word / Excel / PPT | 磁盘原文件 + `.converted/*.md` 转换产物 | 元数据 + 转换产物路径映射 |
| 图片 / 附件 | 磁盘原文件 | 仅元数据（不入 FTS） |

---

## 5. 文件同步设计

### 5.1 事件驱动监听

- 用 `notify` crate 对每个根目录 `RecursiveMode::Recursive` 监听；
- 事件（Create / Modify / Remove / Rename）→ 转 `IndexRequest`；
- **debounce**（默认 300ms，可配 `max_delay_ms`）+ 按路径**合并去重**；
- 启动时全量 `Scan` 对账（磁盘 ↔ DB），作为事件遗漏的兜底；
- 监听失败降级为 `partial` 状态并保留旧索引，不破坏已有数据。

### 5.2 变更处置

| 事件 | 处理 |
|------|------|
| Create | 读文件 → 分块 → 建 FTS → 建 documents/chunks 行 |
| Modify | 先比对 hash：hash 未变仅更新 mtime/size；hash 变了才重读重索引 |
| Remove | 软删除或级联删索引（可配置保留元数据） |
| Rename From/To | 改写 path；若目标字节一致则复用旧 chunk（避免重解析） |

### 5.3 增量索引判定

```
mtime、size 未变 且 hash 已存在  → 跳过（最快）
hash 未变，仅 mtime/size 变      → 只更新元数据
hash 变了                        → 重读正文、重抽块、重建 FTS/向量
```

### 5.4 忽略规则

三层过滤，参考 SAG-Wiki：

1. `ignore` crate 读 `.gitignore` + 自定义 `.vaultignore`；
2. 隐藏目录（以 `.` 开头，如 `.obsidian/`、`.git/`）；
3. 用户配置的排除名称列表（如 `node_modules`）。

---

## 6. 文档管理功能

### 6.1 读

- 打开文档：按 `path` 读磁盘原文（编码嗅探 UTF-8 / GBK）；
- 渲染：按 `chunks.spans` 从原文切片，支持按标题折叠；
- 引用定位：笔记引用的段落用 `ranges` 重定位，文件改动后自动 `relocate`，失效标记 Missing。

### 6.2 写（应用内编辑）

- 保存前校验：文件未被外部改动（比对 hash / mtime），避免覆盖他人修改；
- 写回磁盘 → 更新 hash/mtime/size → 重建该文档的 chunk 与 FTS；
- 采用临时文件 + `persist` 原子替换，发布前重算 hash，失败不破坏旧索引。

### 6.3 移动 / 重命名

- 应用内移动：单事务内批量 `rewrite_references`（改写 DB path 与双链），磁盘用 `move_exclusive`（不覆盖）移动，失败回滚；
- 重命名**自动**同步文件名与 H1 / frontmatter `title` 的策略可配（默认 frontmatter `title` → 文件名）。

### 6.4 删除

- 回收站语义（软删除）或直接删除，均可配置；
- 删除文档级联清理 chunks / FTS / 双链 / 标签 / 向量。

---

## 7. 检索设计

### 7.1 关键词检索（默认）

- `chunk_fts`（contentless FTS5）命中 `chunk_id` → 取 `chunks.ranges/spans` → 读磁盘切片；
- BM25 排序（可加自定义排名函数，参考 SAG-Wiki 的 `sag_bm25` C 扩展）；
- 词项扩展（从 `chunk_vocab` 派生近义/同义词）。

### 7.2 向量检索（可选）

- 仅启用 Embedding 时对 chunk 生成向量存 `chunk_embeddings`；
- `vec_distance_cosine` 命中 chunk → 同上按定位取原文；
- 关键词与向量可融合重排（RRF / 加权），未启用向量时纯关键词。

### 7.3 检索读取路径（统一）

```
命中 chunk_id → chunks 取定位 → 读磁盘原文按区间切片 → 返回带引用锚点的片段
```

---

## 8. 二进制文档处理

- PDF / Office 通过转换管线（docling / pdfium / 自研解析）抽取为 Markdown；
- 转换产物写到 Vault 内的 `.converted/` 目录（或独立缓存目录，可配置）；
- SQLite 的 `conversions` 表只存「原文件 → 产物」路径映射与 hash；
- **不把抽取全文镜像进 SQLite**，检索命中后读转换产物切片。

---

## 9. 并发与事务

| 项 | 方案 |
|----|------|
| 写连接 | 单 `Arc<Mutex<Connection>>`，写操作串行 |
| 读连接 | 懒加载只读连接池（如 65 槽），读多写少时缓解阻塞 |
| 模式 | `journal_mode=WAL`、`foreign_keys=ON`、`busy_timeout=5000` |
| 事务 | 索引/移动等批量操作包裹事务，`Immediate` 迁移 |

---

## 10. 事件通知（前端）

| 事件 | payload | 触发 |
|------|---------|------|
| `fs:indexed` | `{root, added, updated, removed}` | 索引完成 |
| `fs:changed` | `{path, kind}` | 单文件增删改 |
| `fs:progress` | `{current, total, file}` | 全量扫描进度 |
| `fs:error` | `{root, error}` | 监听/索引失败 |

前端 `listen` 后局部刷新文件树 / 搜索 / 反向链接，不整页重载。

---

## 11. 技术选型清单

| 用途 | 选择 | 说明 |
|------|------|------|
| 文件监听 | `notify` 8 | 事件驱动，替代轮询 |
| 数据库 | `rusqlite`（bundled） | Rust 直连 SQLite |
| 全文检索 | FTS5（contentless） | 只存倒排不存原文 |
| 忽略规则 | `ignore` crate | 复用 .gitignore 语义 |
| 遍历 | `walkdir` | 全量扫描 |
| 编码嗅探 | `chardetng` + `encoding_rs` | 兼容 GBK 等老文件 |
| Markdown 解析 | `pulldown-cmark` | 分块/标题/链接解析 |
| 二进制抽取 | pdfium-render / docling（可选） | PDF/Office 转 md |
| 向量 | `sqlite-vec`（可选） | 余弦距离 |

---

## 12. 实施路径

| 阶段 | 内容 | 交付 |
|------|------|------|
| P0 | roots/documents 元数据 + notify 监听 + 忽略规则 + 增量判定 | 文件树实时同步 |
| P1 | chunks + chunk_fts（contentless）+ 读写/移动/删除 | 全文检索 + 应用内编辑写回 |
| P2 | 双链/标签解析 + 引用锚点 relocate | 类 Obsidian 链接与反向链接 |
| P3 | 二进制转换产物落盘 + conversions 表 | PDF/Office 可检索 |
| P4 | chunk_embeddings + 混合检索（可选） | 语义检索 |

**[09:57]** 分析SAG的优势，总结技术框架
