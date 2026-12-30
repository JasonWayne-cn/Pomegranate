# 2026-12-26 参考 SAG-Wiki 的文档同步与存储「完全重新实现」方案分析

> 状态：已完成（M1–M4 已实施并合并 main，见 §15；合并提交 `c042e00`）
> 参考：[参考SAG-Wiki设计方案.md](./参考SAG-Wiki设计方案.md)（原 `docs/`，`main` `03be4bc`）、[外部文件同步与SQLite存储方案.md](./外部文件同步与SQLite存储方案.md)
> 参考实现：SAG-Wiki（`D:\AI\ALL-Agent_Skills\SAG-Wiki`，Rust + Tauri + SQLite）
> 适用：Pomegranate 外部挂载 / 导入 / 文档存储 / 索引 / 检索

---

## 0. 结论摘要

「完全重新实现」的本质不是换几张表，而是**替换知识库的事实来源模型**：

- 现状：`notes.content` 是主真相（数据库镜像），磁盘原文件是副本；外部挂载以「影子 note + 自增 id」为身份，轮询同步，FTS 与向量都依赖正文在表内。
- 目标：**磁盘文件是唯一真相**；SQLite 只存元数据、定位（locator）与可重建索引；事件驱动同步；chunk 只存位置、正文按需现切。

由于 Pomegranate 有 SAG-Wiki 没有的**纯内部笔记**（无磁盘文件），且 tags / links / tasks / AI / 导出 / 快照 / 同步等大量业务表依赖 `note.id`，实际落地采用**双轨模型**：

- 内部笔记：正文仍存 SQLite（唯一真相就是 DB）；
- 外部文档：正文留磁盘，SQLite 只存元数据 + chunk 定位 + contentless FTS/向量。

---

## 1. 目标与核心原则

| 原则 | 说明 |
|------|------|
| 文件即真相 | 外部文档正文永远在磁盘；SQLite 不存正文镜像 |
| 双轨存储 | 内部笔记正文在 SQLite；外部文档正文在磁盘 |
| 路径 + 内容 hash 双身份 | `root + rel_path` 做主身份，SHA-256 做指纹（判断重索引 / 识别移动） |
| 索引可重建 | 删除索引表可从磁盘完全重建 |
| 事件驱动 | `notify` 监听替换轮询；轮询作为网络盘/监听失败的降级 |
| 分块只存定位 | `chunks` 存 heading / 区间 / locator，正文按需切片 |
| 检索分层 | 关键词走 contentless FTS5；向量为可选派生层，不存文本副本 |
| 二进制产物落盘 | PDF/Office 转换产物落 `.converted/`，只存路径映射 |

---

## 2. 现状基线

### 2.1 代码现状

| 维度 | 现状 | 位置 |
|------|------|------|
| 正文存储 | `notes.content` 镜像全文 | `database/schema.rs` |
| 外部文档身份 | 影子 note 自增 id + `mount_id/ext_rel_path` | `schema.rs` v76–v78 |
| 外部文档状态 | `ext_hash/ext_indexed_hash/ext_stale/ext_missing/ext_index_only` 等补丁字段 | `schema.rs` |
| 同步 | 轮询 + `(size, mtime)` 指纹，`scan_interval` 可配 | `services/mount.rs`、`services/folder_watch.rs` |
| 全文索引 | external-content `notes_fts`（触发器同步），`snippet()` 取摘要 | `schema.rs` v3 |
| 中文检索 | 加权 n-gram（整体/3-gram/2-gram）+ LIKE 兜底 | `database/cjk.rs`、`database/search.rs` |
| 分块 | 6000 字符硬切，正文文本副本 + 向量一起存 | `services/index_queue.rs`、`database/embedding.rs`（`note_embeddings.content`） |
| 二进制 | 抽取全文写进 `notes.content`（单条 note，结构丢失） | `services/mount.rs`、`doc_extract.rs`、`excel_import.rs`、`pdf.rs` |
| 写回 | `source_writeback.rs` 按 mtime 冲突检测，fs::write | `services/source_writeback.rs` |
| 双链/标签 | `note_links`（id 对 id）、`tags`/`note_tags` 从 `notes.content` 解析 | `database/links.rs`、`database/tags.rs` |
| 依赖 | 已有 `walkdir`、`pulldown-cmark`、`chardetng`、`encoding_rs`、`sha2`、`sqlite-vec`；**缺 `notify`、`ignore`**（注释明确刻意不引入） | `src-tauri/Cargo.toml` |
| SQLite 并发 | 单 `Mutex<Connection>`，rusqlite 0.31 bundled | `database/mod.rs` |

### 2.2 生产库基线

- `app.db` 约 1.4GB，35,000+ 有效文档，正文合计约 1GB（见 `2026-12-25-performance-optimization.md`）。
- 正文镜像、FTS、向量文本副本三份冗余，导致库体量、备份与扫描成本放大。

### 2.3 现状核心问题

1. 正文三重冗余：磁盘原文件 + `notes.content` + `note_embeddings.content`。
2. 影子文档是「第二真相」：磁盘改动与镜像可能不一致；二进制抽取丢结构。
3. 轮询同步有延迟，全量扫描昂贵；`ext_stale` 之类补丁字段持续累积。
4. FTS 与正文耦合：重建索引必须重读全表正文；删索引无法脱库重建。
5. 分块硬切 6000 字符，与标题/结构无关，检索片段定位能力弱。

---

## 3. 方案对比与选型

| 方案 | 内容 | 评价 |
|------|------|------|
| A 局部适配 | 保留影子 note，仅轮询改 notify | 不做结构性去镜像，只治标；不推荐 |
| **B 双轨内核重写（推荐）** | 内部笔记正文留 SQLite，外部文档按 SAG 模型；统一 chunk 定位；检索读盘现切 | 改动大但边界清晰，按阶段可发布、可回滚 |
| C 全量照搬 SAG | 所有笔记强制落盘 md，彻底去掉 `notes.content` | 破坏日历笔记、加密、快照、同步等大量现有能力；不推荐 |

**不直接搬运 SAG-Wiki 代码**：其 `core/` 强依赖内部 crate（`sag-protocol`/`sag-client`）、Svelte 前端与 docling 管线；`rusqlite 0.37` 与项目 `0.31` 冲突；MIT 许可保留署名即可借鉴设计。

---

## 4. 重写边界

### 4.1 必须重写

1. 数据模型：`notes` 瘦身 + 新增 `document_roots`（沿用 `external_mounts`）、`documents` 元数据、`chunks`、`chunk_fts`（contentless）、`conversions`、`chunk_embeddings`；`note_links` 目标解析重定义。
2. 同步层：`FileWatchService`（`notify` + debounce + 合并去重 + 失败降级轮询）+ 启动全量对账 + `ignore` 规则（`.gitignore` / `.vaultignore` / 隐藏目录 / `node_modules`）。
3. 索引层：三级增量判定 + `pulldown-cmark` 按标题切块 + 字节/行区间计算（`chardetng + encoding_rs` 复用）。
4. 检索读取路径：统一「命中 `chunk_id` → `chunks` 取 locator → 现切正文 → 返回带锚点片段」。
5. 写回与文件操作：hash 冲突检测、临时文件 + 原子替换、移动/重命名单事务 + 链接改写。
6. 外围业务切换：所有读 `notes.content` 的消费方改走统一片段接口。

### 4.2 保留不动

- 前端页面 / 组件 / 路由 / Ant Design 体系。
- `notes` 业务字段与能力（folder、daily、pinned、tasks、tags、trash、snapshots…）。
- 现有抽取器（pdf-extract/pdfium、docx、xlsx、epub）——只改产出落点（落盘 + 写 `conversions`，不再写 `notes.content`）。
- 内部笔记现有行为。
- **已拍板**：导入的 PDF / Word / Excel / EPUB / CSV 等资料文档一律成为 **external 文档**（原文件是唯一真相），不再是「内部笔记 + 源附件」；抽取正文只读，不再存入 `notes.content`。详见 6.2。

---

## 5. 目标架构

```
React 前端（文件树 / 编辑器 / 搜索 / 反向链接 / 图谱）
        │ invoke / listen
        ▼
Commands（薄 IPC 入口）
        ▼
Services
  ├── FileWatchService   notify 监听 + debounce + 合并 + 降级轮询
  ├── IndexService       增量判定 / 切块 / FTS / rebuild
  ├── DocumentService    读 / 写 / 移动 / 删除（双轨统一入口）
  ├── ConversionService  二进制 → .converted/ 产物 + conversions 映射
  └── EmbeddingService   chunk 级向量（派生层）
        ▼
Database（rusqlite：单写 Mutex + 只读连接池，WAL / FK / busy_timeout）
        ▼
SQLite：external_mounts / notes / note_chunks / chunk_fts / conversions
        / chunk_embeddings / note_links / tags
        ▼
磁盘 Vault（唯一真相）：*.md / *.txt / *.pdf / *.docx … + .converted/
```

### 5.1 模块落点（三层架构）

| 层 | 新增 / 改造 | 说明 |
|----|------------|------|
| Commands | `commands/watch.rs`、`commands/document.rs` | 监听控制、索引状态、统一文档读写 |
| Services | `services/file_watch.rs`、`services/indexer.rs`、`services/chunker.rs`、`services/doc_text.rs`、`services/converter.rs`（整合现有抽取） | 替换 `mount.rs` 轮询与 `index_queue.rs` 硬切 |
| Database | `database/documents.rs`、`database/chunks.rs`、`database/chunk_fts.rs`、`database/conversions.rs` | 新增 DAO |
| Models | 文档元数据 / chunk locator / 索引请求 / 事件 payload | serde 结构 |

### 5.2 事件（前端）

| 事件 | payload | 触发 |
|------|---------|------|
| `fs:indexed` | `{root, added, updated, removed}` | 索引批次完成 |
| `fs:changed` | `{path, kind}` | 单文件增删改 |
| `fs:progress` | `{current, total, file}` | 全量扫描进度 |
| `fs:error` | `{root, error}` | 监听 / 索引失败 |

---

## 6. 数据模型（草案）

> 与 SAG 原表的差异：保留 Pomegranate 的 `notes` 业务主表与 `note.id`，外部文档在 `notes` 中保留一条「业务行」（不含正文），chunk 通过 `note_id` 关联，保证 tags/links/tasks 等现有外键体系不变。

```sql
-- 外部挂载根：沿用 external_mounts（可补 status 字段）
-- external_mounts(id, name, root_path UNIQUE, read_only, index_enabled, sync_types, ...)

-- notes 双轨：新增 / 复用字段
--   kind = 'internal' | 'external'
--   content            仅 kind='internal' 存正文；external 为 NULL/空
--   mount_id, ext_rel_path     外部文档路径身份（root + rel_path）
--   ext_hash           磁盘原文 SHA-256
--   ext_mtime, ext_size
--   source_file_path/source_file_type  → 迁入 documents.source_path/source_type 后删除

-- documents（文档元数据表，1:1 关联 notes.id；替代 notes 上的 ext_* 列）
CREATE TABLE IF NOT EXISTS documents (
  note_id       INTEGER PRIMARY KEY REFERENCES notes(id) ON DELETE CASCADE,
  root_id       INTEGER REFERENCES external_mounts(id) ON DELETE CASCADE, -- 内置资料根或挂载根
  rel_path      TEXT NOT NULL,             -- 相对根的 POSIX 路径（身份）
  source_path   TEXT,                      -- 绝对路径（内置根解析后落库，便于直接打开）
  source_type   TEXT NOT NULL,             -- md / txt / pdf / docx / xlsx / pptx / epub / csv ...
  source_hash   TEXT NOT NULL,             -- 磁盘原文 SHA-256
  mtime         INTEGER NOT NULL,
  size          INTEGER NOT NULL DEFAULT 0,
  status        TEXT NOT NULL DEFAULT 'ok',-- ok / missing / user_edited / error
  index_status  TEXT,                      -- ok / failed / unsupported / encrypted
  index_error   TEXT,
  indexed_at    TEXT,
  UNIQUE(root_id, rel_path)
);
CREATE INDEX IF NOT EXISTS idx_documents_root ON documents(root_id);

-- 统一 chunk 表：只存定位与指纹，不存正文
CREATE TABLE IF NOT EXISTS note_chunks (
  id           INTEGER PRIMARY KEY AUTOINCREMENT,
  note_id      INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
  chunk_index  INTEGER NOT NULL,
  source_type  TEXT NOT NULL,          -- markdown / txt / pdf / word / excel / slide / epub
  heading      TEXT NOT NULL DEFAULT '', -- 所属标题（大纲/引用定位）
  locator      TEXT NOT NULL,          -- JSON：md/txt 用 {line_start,line_end,byte_start,byte_end}；
                                       -- pdf 用 {page,bbox}；excel 用 {sheet,row_start,row_end}；slide 用 {slide}
  start_line   INTEGER,
  end_line     INTEGER,
  content_hash TEXT NOT NULL,
  UNIQUE(note_id, chunk_index)
);
CREATE INDEX IF NOT EXISTS idx_note_chunks_note ON note_chunks(note_id);

-- chunk 级全文索引（contentless：只存倒排）
CREATE VIRTUAL TABLE IF NOT EXISTS chunk_fts USING fts5(
  title, heading, body,
  content='', contentless_delete=1
);

-- 二进制转换产物映射（正文不镜像进 SQLite）
CREATE TABLE IF NOT EXISTS conversions (
  source       TEXT NOT NULL,
  source_hash  TEXT NOT NULL,
  output       TEXT NOT NULL,          -- 转换产物绝对路径（.converted/ 下）
  output_hash  TEXT NOT NULL,
  valid        INTEGER NOT NULL DEFAULT 1,
  mtime        INTEGER NOT NULL,
  size         INTEGER NOT NULL,
  PRIMARY KEY (source, source_hash)
);

-- chunk 向量（纯向量，不存文本，可清空重建）
CREATE TABLE IF NOT EXISTS chunk_embeddings (
  chunk_id   INTEGER NOT NULL REFERENCES note_chunks(id) ON DELETE CASCADE,
  model      TEXT NOT NULL,
  dim        INTEGER NOT NULL,
  vector     BLOB NOT NULL,
  created_at TEXT NOT NULL DEFAULT (datetime('now','localtime')),
  PRIMARY KEY (chunk_id, model)
);

-- 链接：解析后保留 id + 原始目标文本，增加未解析态（改名/缺失不丢链接）
-- 新增 note_links_unresolved(id, source_note_id, target_text, context, resolved_note_id)
```

### 6.1 正文存放矩阵

| 文档类型 | 唯一真相 | `notes.content` | `note_chunks` | 说明 |
|----------|---------|-----------------|---------------|------|
| 内部笔记 | SQLite | 存全文 | 只存定位 + hash | 无磁盘源 |
| 外部 md / txt | 磁盘原文件 | 不存 | 只存定位 + hash | 按区间现切 |
| PDF / Office / EPUB | 磁盘原文件 + `.converted/` 产物 | 不存 | 存转换产物定位 | 不镜像进 SQLite |
| 图片 / 附件 | 磁盘 | — | — | 仅元数据，不入 FTS |

### 6.2 导入资料文档归属 external（已拍板）

导入的 PDF / Word / Excel / EPUB / CSV 等不再作为「内部笔记 + 源附件」，而是 external 文档：

```
导入流程（新）：
选择文件 → 拷贝到 app 托管目录（内置根，沿用 sources/，旧 pdfs/ 并入）
        → 写 notes 业务行（title/folder_id/tags…）+ documents 行（source_path/source_type/hash/mtime/size）
        → ConversionService 抽取到 .converted/ + 写 conversions
        → 切块写 note_chunks + chunk_fts（+ 可选 chunk_embeddings）
        → 不写 notes.content
```

| 维度 | 结论 |
|------|------|
| 唯一真相 | 托管目录里的原文件（`documents.source_path`） |
| 抽取正文 | 只读，落 `.converted/`，按 chunk locator 现切；**不再写入 `notes.content`** |
| 点击打开 | 沿用 Office 工作台 / PDF 查看器（现状 `isReadonlySourceType` 已只读） |
| 搜索命中 | `chunk_fts` → locator（页码 / Sheet / 行区间）→ 读转换产物切片 |
| 向量 | `chunk_embeddings`（按 chunk，不存文本副本） |
| 内置根 | 作为 `external_mounts` 的内置根（`builtin=1`，不参与外部监听/轮询，仅托管文件） |
| 旧数据迁移 | `notes.source_file_path/source_file_type/pdf_path` 存在且源文件可读 → 建 `documents` 行、回建 chunks、清空 `notes.content`；源文件缺失 → 降级保留为内部笔记（不丢正文）并标记待处理 |
| 字段清理 | `source_file_path` / `source_file_type` / `pdf_path` / `last_writeback_mtime` 迁入 `documents` 后从 `notes` 删除 |

### 6.3 notes 上外部同步字段处置（总表）

| 字段 | 现状作用 | 双轨下归宿 |
|------|----------|-----------|
| `ext_indexed_hash` | 影子文档是否被用户编辑 | **删除**（无影子编辑概念） |
| `ext_indexed_at` | 上次抽取写正文时间 | **删除**，由 `documents.indexed_at` 取代 |
| `ext_stale` | 原文件更新但影子有本地编辑 | **删除** |
| `last_writeback_mtime` | 写回冲突基线 | **删除**，用 `documents.mtime/hash` |
| `ext_index_only` | 二进制仅索引、点开进工作台 | **删除**，由 `documents.source_type` 判断 |
| `storage_kind` | `db` / `external` | **删除**，并入 `notes.kind` |
| `pdf_path` | 早期 PDF 附件路径 | **删除**，迁移进 `documents.source_path` |
| `source_file_path` / `source_file_type` | 导入源文件定位 | **迁移**到 `documents.source_path/source_type` 后删除 |
| `mount_id` + `ext_rel_path` | 外部文档身份 | **迁移**到 `documents.root_id/rel_path`（两者保留索引语义） |
| `ext_mtime` / `ext_size` / `ext_hash` | 三级增量判定 | **迁移**到 `documents.mtime/size/source_hash` |
| `ext_missing` | 文件缺失状态 | **迁移**到 `documents.status` |
| `ext_index_status` / `ext_index_error` | 抽取/索引状态 | **迁移**到 `documents.index_status/index_error` |
| `content_hash` | 内容指纹（内部笔记也需） | **保留**（311 处引用，非外部同步专属） |

---

## 7. 核心流程

### 7.1 事件驱动同步

- `notify` 对每个挂载根 `RecursiveMode::Recursive` 监听；
- Create / Modify / Remove / Rename → `IndexRequest`；
- debounce（默认 300ms，可配 `max_delay_ms`）+ 按路径合并去重；
- 启动时全量 Scan 对账；监听失败降级轮询并标 `partial`，保留旧索引；
- 忽略规则三层：`.gitignore`/`.vaultignore`（`ignore` crate）→ 隐藏目录 → 用户排除列表。

### 7.2 增量判定

```
mtime、size 未变 且 hash 已存在  → 跳过
hash 未变，仅 mtime/size 变      → 只更新元数据
hash 变了                        → 重读正文、重抽 chunk、重建 FTS / 向量
Rename From/To                   → 改 path；目标字节一致则复用旧 chunk
```

### 7.3 读取路径

- 打开文档：按 `path` 读磁盘原文（`chardetng` 嗅探 UTF-8 / GBK）；
- 渲染：按 `chunks` 区间从原文切片，按标题折叠；
- 检索命中：`chunk_id` → locator → 内部 `substr(notes.content, ...)` / 外部读磁盘 → 切片返回；
- 引用定位：`ranges` 在文件改动后 relocate，失效标记 Missing。

### 7.4 写入（应用内编辑）

- 保存前校验外部未被改（hash / mtime 比对），冲突交用户选择；
- 临时文件 + 原子替换写入磁盘 → 更新 hash/mtime/size → 重建该文档 chunk 与 FTS；
- 失败不破坏旧索引。

### 7.5 移动 / 重命名 / 删除

- 移动/重命名：单事务批量改写 path 与双链；磁盘 move 不覆盖；失败回滚；
- 重命名自动同步 H1 / frontmatter `title` 的策略可配；
- 删除：软删除或直接删除均可配；级联清理 chunks / FTS / links / tags / 向量。

### 7.6 二进制处理（导入资料 → external 文档）

- 复用现有 PDF/Word/Excel/EPUB/CSV 抽取器 → 产物写 `.converted/`（或独立缓存目录）；
- 导入时原文件拷入 app 托管内置根，写 `notes` 业务行 + `documents` 行；抽取产物与 `conversions` 映射；
- `conversions` 存路径映射与 hash；检索命中后按 locator 读产物切片；
- 不再将抽取全文写入 `notes.content`；`notes.source_file_path/source_file_type/pdf_path` 迁入 `documents` 后删除。

### 7.7 并发与事务

| 项 | 方案 |
|----|------|
| 写连接 | 单 `Arc<Mutex<Connection>>` 串行 |
| 读连接 | 懒加载只读连接池（缓解扫描/重建时阻塞 IPC） |
| 模式 | `journal_mode=WAL`、`foreign_keys=ON`、`busy_timeout=5000` |
| 事务 | 索引 / 移动等批量操作包事务，迁移用 Immediate |

---

## 8. 影响面（代码实测）

`notes.content` / `n.content` / `get_note_content` 共 **125 处引用，35 个 Rust 文件**。

| 分组 | 代表文件 | 改造点 |
|------|----------|--------|
| 搜索 | `database/search.rs`、`database/cjk.rs` | 改查 `chunk_fts`；**contentless FTS 不支持 `snippet()`/`highlight()`**，摘要需按 chunks 区间切片自行加 `<mark>` |
| 链接 / 标签 | `database/links.rs`、`database/tags.rs`、`services/links.rs` | 解析源从 `notes.content` 改为统一读取接口；重命名 relocate |
| 向量 | `database/embedding.rs`、`services/index_queue.rs` | 改为 chunk 级；去 6000 字符硬切与文本副本 |
| AI 上下文 | `services/ai.rs`、`note_excerpt.rs`、`session_plan.rs` | 统一 `get_chunk_text` / 片段接口 |
| 衍生业务 | `llm_graph`、`archify_analysis`、`ppt_extension`、`skills`、`research` | 同上 |
| 导出 / 快照 / 同步 | `export_word/epub`、`snapshot`、`sync_v1/*` | 导出走统一接口；确认外部文档是否参与快照/云同步 |
| 挂载 / 写回 / 导入 | `mount.rs`、`source_writeback.rs`、`import.rs`、`folder_watch.rs` | 替换为新 watch + index 内核 |

---

## 9. 分阶段实施

### P0 基础设施与表结构

- 新增 `note_chunks`、`chunk_fts`（`contentless_delete=1`）、`conversions`、`chunk_embeddings`；`notes` 增加双轨字段。
- 验证 bundled SQLite 支持 `contentless_delete`（需 3.43+；rusqlite 0.31 bundled 通常 3.45，先写迁移冒烟测试）。
- 只建表不切流量，旧链路照常。
- 交付：schema 迁移 + DAO 骨架 + 测试。

### P1 外部文档索引内核（替代轮询）

- `notify` 监听 + debounce + 合并；网络盘/失败降级轮询并标 `partial`。
- `ignore` 过滤；启动全量对账；三级增量判定。
- 外部文档切块 + `chunk_fts` 写入；转换产物落 `.converted/`。
- 验收：外部修改 < 1s 反映到索引；删除/重命名正确；监听失败后旧索引不丢。

### P2 检索与读取路径切换

- 搜索改查 `chunk_fts`，自实现 snippet/highlight；中文分词策略定案。
- 统一 `doc_text` 读取接口。
- 向量层改 `note_chunks` + `chunk_embeddings`。
- 验收：搜索召回不弱于现状（含中文 n-gram 场景）；摘要正确；向量可清空重建。

### P3 外部文档去镜像 + 导入资料转 external + 写回 / 链接 / 标签

- 二进制抽取不再写 `notes.content`（导入流程写 `documents` + 转换产物）；外部 md/txt 正文不落库。
- 旧数据迁移：有 `source_file_path` 且源文件可读的 PDF/Word/Excel 等 → 建 `documents` 行、回建 chunks、清空 `notes.content`；源文件缺失 → 保留为内部笔记并标待处理。
- `pdfs/` 并入 `sources/`（内置根），`documents` 行使用内置根身份。
- 保存走原子写 + hash 冲突检测；移动/重命名事务化 + 链接改写；未解析链接表。
- 验收：磁盘与编辑器双向一致，无「第二真相」残留；导入 PDF/Word 后磁盘只有一份原文、`notes.content` 为空。

### P4 外围业务切换与旧模型清理

- AI / 助研 / PPT / 图谱 / 导出 / 插件运行时全部改读统一片段接口。
- 删除旧 `notes_fts` 触发器、`note_embeddings.content`、旧轮询任务，以及 `notes` 上的 `ext_indexed_hash` / `ext_indexed_at` / `ext_stale` / `ext_index_only` / `last_writeback_mtime` / `storage_kind` / `pdf_path` / `source_file_path` / `source_file_type` 等迁移后废弃列（重建表删除）。
- 验收：全量 rebuild 可从磁盘恢复；删索引表后可重建。

---

## 10. 待拍板决策

1. **内部笔记是否保持双轨**：推荐是；若否（强制全部落盘），需另立方案处理日历/加密/快照/同步。
2. **中文 FTS 策略**：保留加权 n-gram 思路改到 chunk 级 / FTS5 `trigram` tokenizer / jieba。
3. **notify 取舍**：Windows 缓冲区溢出、网络盘/映射盘丢事件；必须保留轮询降级并定义触发条件。
4. **链接身份**：SAG 按标题匹配；现有按 id。建议「解析后存 id + 保留原始目标文本」+ 悬空链接表。
5. **旧数据迁移**：后台重建（首次启动进度事件、完成前保留旧索引） vs 双写过渡；建议前者。
6. **数据库并发**：单写 Mutex + 只读连接池是否随 P1 一起落地。
7. **许可**：若参考 SAG 代码片段，保留 MIT 版权声明。
8. ~~导入 PDF/Word 的归属~~：**已拍板 → external 文档**（见 6.2）。剩余子项：导入时是否仍拷贝进 app 托管目录（建议保留拷贝、作为内置根，避免原路径被移动/删除导致缺失）还是直接引用用户原路径。

**已拍板**

- 导入的 PDF / Word / Excel / EPUB / CSV 等资料文档 → external 文档（6.2）。
- `notes` 上外部同步字段：可迁移后删除（6.3）；`content_hash` 保留。

---

## 11. 风险与对策

| 风险 | 对策 |
|------|------|
| contentless FTS 不支持 snippet/highlight | 摘要按 `note_chunks` locator 读原文自行生成 |
| 迁移期双真相冲突 | 功能开关分批切流量，P3 前保持旧路径可用 |
| `sync_v1` / 快照 / 加密 / 隐藏笔记假设正文在 SQLite | 逐项确认外部文档是否参与；不参与则显式跳过 |
| 大库首次扫描（35,000+ 文档） | `fs:progress` 事件 + 可中断恢复 + 后台低优先级 |
| Windows 文件监听丢事件 | 保留轮询对账兜底，失败标 `partial` |
| 外部程序改文件与编辑器未保存冲突 | hash + mtime 双校验，冲突弹框选择策略 |
| 单连接阻塞 IPC | 只读连接池 |
| 旧导入资料源文件缺失（迁移后无法 external 化） | 保留为内部笔记并标记待处理，不丢正文 |
| 导入资料变 external 后 `notes.content` 为空影响编辑/导出 | 只读资料本来不可编辑；导出改读转换产物

---

## 12. 参考来源

- [参考SAG-Wiki设计方案.md](./参考SAG-Wiki设计方案.md)（`main` `03be4bc`）：SAG-Wiki 类 Obsidian 文档同步与管理设计
- [外部文件同步与SQLite存储方案.md](./外部文件同步与SQLite存储方案.md)（`main` `03be4bc`）：Pomegranate 双轨设计初稿
- [../plans/2026-12-25-performance-optimization.md](../plans/2026-12-25-performance-optimization.md)：生产库体量与现有查询基线

---

## 13. 实施进度（2026-12-26）

已拍板：**旧数据不考虑迁移，可完全重建**；导入资料一律 external 文档。

### 已完成

| 阶段 | 内容 | 主要文件 |
|------|------|----------|
| P0 | Schema v112：`documents` / `note_chunks` / `chunk_fts`(contentless) / `conversions` / `chunk_embeddings`；`notes.kind`、`external_mounts.builtin/status`；`note_chunks` 删除触发器级联清理 FTS | `database/schema.rs`、`models/document.rs`、`database/documents.rs`、`database/chunks.rs` |
| P1-a | Markdown 按标题切块，locator 记录字节/行区间与标题路径；超长段按行/按字符切分 | `services/chunker.rs` |
| P1-b | 二进制转换：复用 PDF/Word/PPT/Excel/EPUB 抽取器；产物落 `.converted/<stem>-<key>.md`；conversions 缓存复用与失效 | `services/doc_conversion.rs` |
| P1-c | 索引内核：三级增量判定（skipped / touched / indexed / updated）、prefix 标题解析、缺失标记、移除 | `services/doc_indexer.rs` |
| P1-d | `notify` 递归监听 + 300ms/2s debounce 合并 + 路径级 reconcile + 失败降级轮询；`.gitignore`/`.vaultignore`/隐藏/构建目录过滤；全量扫描对账；`fs:*` 事件 | `services/file_watch.rs`、`commands/fs.rs`、`lib.rs` |
| P2 | 统一 `doc_text` 读取（内部 notes.content / 外部磁盘或转换产物，按 locator 现切）；`chunk_fts` 检索 + 自行生成 HTML 转义 `<mark>` 摘要；命令 `fs_search_chunks` | `services/doc_text.rs`、`services/chunk_search.rs` |
| P3-a | 导入资料为 external 文档：`DocImportService::import_external`（拷入内置托管根 `sources/`，`external_mounts.builtin=1`，建 notes + documents + 立即切块；同内容去重复用）；索引时同步 frontmatter/inline 标签与 `[[wiki]]` 双链；命令 `fs_import_external` | `services/doc_import.rs`、`database/documents.rs`、`services/doc_indexer.rs`、`commands/fs.rs` |
| P3-b | 写回冲突检测升级：documents 外部文档优先用内容 hash 判定冲突；空正文不覆盖非空磁盘文件；写回成功后更新 documents hash/mtime/size 并重建 chunks | `services/source_writeback.rs` |
| P4-a | 内部笔记 chunk 化：`DocIndexService::index_internal_note`（正文取 `notes.content`，加密笔记不索引并清 chunk）；`rebuild_all_internal` 全量重建；`NoteService::create/update/update_with_vault` 保存时同步 chunk；命令 `fs_rebuild_internal_chunks`；前端 `fsApi` 封装与 TS 类型 | `services/doc_indexer.rs`、`services/note.rs`、`commands/fs.rs`、`database/chunks.rs`、`src/types/index.ts`、`src/lib/api/index.ts` |
| P4-b | 统一检索切换：`SearchService::search_filtered_unified` 优先 `chunk_fts`（内外部文档，筛选下推到 SQL `Database::search_chunks_with_meta`），无命中回退旧 `notes_fts`/LIKE；`search_notes` 命令与插件代理检索切到统一路径 | `services/search.rs`、`database/search.rs`、`commands/search.rs`、`commands/plugin_proxy.rs` |
| P4-c | 启动后台补齐：`Database::has_internal_notes_without_chunks` 检测缺失；`lib.rs` setup 中 `spawn_blocking` 后台执行（不阻塞启动）；本轮升级为 `rebuild_internal_missing`（只补未建的、跳过空/加密笔记）+ 每 100 篇 yield + 耗时日志 + 每 50 篇发 `fs:progress` | `database/chunks.rs`、`lib.rs`、`services/doc_indexer.rs` |
| P4-d | AI / 上下文统一读取：`DocTextService::init_data_dir`（`lib.rs` 注入 `data_dir`）+ `full_text_anywhere`；`note_excerpt::for_notes`、`ai.rs` 附加文档上下文与 RAG 正文改走统一读取；RAG 关键词候选优先统一 chunk 检索（失败/无命中回退旧检索） | `services/doc_text.rs`、`services/note_excerpt.rs`、`services/ai.rs`、`lib.rs` |
| P4-e | Word 导入切 external（前端 `wordImport.ts` 改调 `fsApi.importExternal`，原 mammoth 流程退场）；外围业务统一读取：`llm_graph`、`archify_analysis` 生成框图、`export_epub` 单篇导出、`ppt_extension` 文档源改走 `DocTextService::full_text_anywhere` | `src/lib/wordImport.ts`、`services/llm_graph.rs`、`services/archify_analysis.rs`、`services/export_epub.rs`、`services/ppt_extension.rs` |
| P4-f | 导出与 AI 工具统一读取：`commands/export.rs` 的 Word / HTML / 打印 PDF 导出正文；`skills.rs` 的 `get_note` / `get_notes` / `search_notes` 工具（检索优先统一 chunk 检索，回退旧检索）改走 `DocTextService::full_text_anywhere` | `commands/export.rs`、`services/skills.rs` |
| P4-g | 统一检索召回修复：新增 `Database::has_notes_without_chunks`；存在未建 chunk 的旧数据（旧挂载影子文档等）时，统一检索把旧检索结果按文档 id 去重合并，避免「有 chunk 命中时漏掉旧数据」 | `database/chunks.rs`、`services/search.rs` |
| P4-h | 图谱对 external 文档适配：`extract_note` 对外部文档改用 `documents.source_hash` 作为增量指纹；`list_llm_graph_scope_notes` 用 chunk 存在性代理 `content_len`、用 `documents.source_hash` 作 `note_hash`，使 external 文档计入建图总数且不误判 stale | `services/llm_graph.rs`、`database/llm_graph.rs` |

### 关键实现决策

- **中文检索**：索引侧对 CJK 追加 2/3-gram 倒排（`cjk::expand_for_fts`），查询侧展开（`cjk::build_fts_match_query`），命中后用 `cjk::expand_query` 的加权阈值做二次过滤；contentless FTS 不支持 `snippet()`，摘要按 locator 现切并自己高亮。
- **Cascade 清理**：`note_chunks` 上 `AFTER DELETE` 触发器清理 `chunk_fts`，覆盖所有现有硬删除路径。
- **依赖**：新增 `notify = "7"`、`ignore = "0.4"`。
- **IPC 命令**：`fs_watch_start` / `fs_watch_stop` / `fs_scan_root` / `fs_get_document` / `fs_list_documents` / `fs_search_chunks` / `fs_import_external` / `fs_rebuild_internal_chunks`。
- **导入去重**：同内容再次导入复用内置根中已有文件与 documents 行（`deduplicated = true`）。
- **写回保护**：external 文档正文未镜像时，写回空正文会被跳过，避免清空磁盘文件。
- **内部笔记 chunk**：`kind='internal'` 的保存路径同步重建 chunk；`kind='external'` / 加密笔记跳过；`chunk_fts` 现在同时覆盖内外部文档。
- **检索回退**：统一检索优先 `chunk_fts`，无命中回退旧链路，保证未建 chunk 的历史数据仍可搜到；两条路径共享筛选下推与 `SearchResult` 结构。
- **进程级 data_dir**：外围业务（AI/白板摘要）通过 `DocTextService::init_data_dir` 的 `OnceLock` 读取外部文档，无需层层透传 `AppState`。

### 待完成（需与前端/UI 同步改造，不能仅在后端安全落地）

- **导入器切换**：✅ PDF / Excel / EPUB / Word 均已切 external 流程（Word 前端 `wordImport.ts` 改调 `fsApi.importExternal`）。
- **旧挂载影子文档去镜像**：`mount.rs` 轮询 + `notes.content` 镜像链路与现有挂载 UI 深度耦合，需单独迁移。
- **外围业务切换**：✅ AI 上下文（P4-d）、白板摘要、`llm_graph`、`archify_analysis` 框图、`export_epub` 单篇、`ppt_extension`（P4-e）、导出 Word/HTML/打印 PDF 与 AI `skills` 工具（P4-f）已改走 `DocTextService`；剩余主要是旧挂载链路（`mount.rs`）自身。
- **旧模型清理**：删除旧 `notes_fts`、`note_embeddings.content`、旧轮询及废弃列——当前统一检索保留旧链路回退，至少等历史数据完成 chunk 回填且外围切换后再移除。
- **只读连接池**：单 `Mutex<Connection>` 改为单写 + 只读连接池，属独立性能改造项。

---

## 14. 下一步路线（优先级排序，2026-12-27）

| 优先级 | 事项 | 说明 |
|--------|------|------|
| P0 | 真实库副本验证 + 拆分提交 | dev 库副本验证 v112 迁移、后台重建耗时/内存、`chunk_fts` 体积；`cargo clippy` + 全量测试；当前改动按阶段拆 commit |
| P1 | 导入/打开路径一起切到 external | 先兼容层（查看器路径回退 `documents.source_path`、external note 回填 legacy `source_file_type`），再逐个切 `import_pdfs` → `import_excel_files` → `import_epubs`，Word 最后改前端 |
| P2 | AI / 上下文读取统一走 `DocTextService` | 新增 `NoteTextService::full_text`，替换 `note_excerpt.rs` / `session_plan.rs` / `ai.rs` 正文读取入口；`data_dir` 用 `OnceLock` 注入 |
| P3 | 后台重建性能与可观测性 | `rebuild_all_internal` 跳过已有 chunk、分批 yield、启动路径发 `fs:progress`、记录耗时 |
| P4 | 旧挂载链路退场 | 先加开关让新挂载走 `file_watch` + `doc_indexer`，迁移 OCR/图片/Office 逻辑后再移除 `mount.rs` 镜像 |
| P5 | 旧模型清理 + 只读连接池 | 等 chunk 回填与外围切换完成后删旧 `notes_fts`、`note_embeddings.content`、废弃列；只读连接池先 benchmark 再决定 |

### P1 兼容层落地步骤（已完成）

1. ✅ 新增 DAO `set_note_source_file_legacy`（回填 legacy `source_file_path` + `source_file_type`，仅内置托管根；外部监听根只回填 `source_file_type`，避免误删用户原文件）；`is_builtin_root` 判定归属。
2. ✅ `get_pdf_absolute_path` / `get_source_file_absolute_path` 在 `notes.source_file_path` 为空或文件不存在时回退 `documents.source_path`。
3. ✅ 导入入口切到 `DocImportService::import_external`：`import_pdfs`、`import_excel_files`（保留 `excel:import-progress` 事件）、`import_epubs`，返回结构不变（`image_count` / `chapter_count` / `truncated_sheets` 置空）；原 PDF/Excel/EPUB 的正文抽取由 `ConversionService` 落 `.converted/` 参与检索。
4. ✅ Word 导入切 external：前端 `wordImport.ts` 改调 `fsApi.importExternal`；旧 `PdfService::import_many` 等旧实现保留未删。

---

## 15. 旧挂载去镜像迁移设计（进行中）

> 前置事实：`mount.rs`（约 1966 行）轮询 + 影子 note（`notes.content` 镜像 + `ext_*` 字段）与挂载 UI 命令（`mount_open_file` / `mount_save_file` / `mount_list_entries` / `mount_note_status` 等）强耦合，不能一步删除；按 M1→M4 分阶段，每阶段可独立发布。

### M1 双写接入新内核（已完成）
- ✅ `DocIndexService::index_file` 支持**接管旧影子 note**：`find_document_by_root_rel` 未命中时查 `db.find_external_note(root_id, rel_path)`，命中则复用该 note_id 建 `documents` 行，不新建 note。
- ✅ 启动后台对账：`lib.rs` setup 后台补齐 `documents` / `note_chunks` / `chunk_fts`（M3 起改为 `file_watch::start_mount_watches` 启动对账）。
- ✅ 旧 `mount_scan` 扫完后调用 `MountService::sync_mount_documents_index`，保持 chunk 与影子同步（此时仍保留镜像，双写过渡）；磁盘消失文档标记 `documents.status = missing`。

### M2 读路径切换（已完成）
- ✅ `MountService::open_note` 正文改走 `DocTextService::full_text_anywhere`（文本类读源文件；二进制读 `.converted/` 产物），不再依赖 `notes.content`；`user_edited` 判定改为比较缓存 hash（`notes.content_hash` / 正文镜像 hash）与 `documents.source_hash`；`stale` 对比磁盘 mtime/size + `documents.status/index_status`。磁盘变化时 `open_note` 触发增量重建。
- ✅ `mount_save_file`（documents 模式）：写前 hash 冲突检测 + 原子写（临时文件 + rename）→ 更新 `documents` 指纹 + 重建 chunks，`sync_external_note_hash` 清空 `notes.content` 镜像并同步 cached hash；标签/双链仍按 frontmatter 刷新。`write_tags_to_markdown` 同样不再写镜像。
- ✅ `NoteService::get` 对 documents 外部文档正文统一经 `DocTextService` 读取；`reextract` / `refresh_path` 支持 documents 记录；`DocIndexService::index_file` 新建 external 文档时回填 legacy 挂载身份列（`mount_id` + `ext_rel_path`），`mount_open_file` / `mount_list_entries` 标题/路径读取保持兼容。

### M3 退场镜像与轮询（已完成）
- ✅ 启动时 `file_watch::start_mount_watches` 为每个非内置挂载根启动 `notify` 监听（失败降级轮询）+ 一次全量对账，替代 `run_mount_watch_loop` 轮询启动；`mount_add` / `mount_update` / `mount_remove` 同步启动/重启/停止监听。
- ✅ `file_watch` 扫描/事件复用旧挂载 `sync_scope` + `sync_types`（`MountPathFilter`）；挂载根变化兼容广播 `external:changed` / `db:external-changed`，旧 UI 仍实时刷新。
- ✅ 新内核索引回填 legacy 挂载身份与 `ext_*` 指纹/状态（`sync_note_external_index_meta`）、镜像文件夹归属、`ext_missing` 缺失标记；二进制挂载文档标记 `ext_index_only = 1`。
- ✅ `mount_scan` 不再写 `notes.content`（统一传空正文 + 源指纹作 cached hash），扫完调用 `clear_external_mirror_content`；启动对账后按根一次性清理历史影子正文镜像（cached hash 对齐 `ext_hash`）。编辑器写回成功后同样清空镜像。
- 说明：本阶段保留旧 `ext_*` 列作为旧 UI 兼容的双写镜像，物理删列与旧代码退场留到 M4。

### M4 旧模型清理 + 并发（已完成）
- ✅ 删除旧轮询代码：`mount::run_mount_watch_loop`、`services/folder_watch.rs`（模块与 lib.rs 注释调度）。
- ✅ v113：删除旧 `note_embeddings` 向量表；有旧向量时写 `sag_vectors_need_reindex` 标记，启动自动全量重建 `chunk_embeddings`。
- ✅ v114：删除旧 `notes_fts` 表与触发器；生产检索 / RAG / skills / agent 全部切统一 `chunk_fts`（白板按 `search_text` 建 chunk），各直接写入路径补 chunk 索引与向量排队；移除 legacy 检索合并（`has_notes_without_chunks` 退场）。
- ✅ v115：为 legacy 挂载影子回填 `documents` 行；清空未编辑正文镜像（用户未写回编辑保留）；删除旧同步模型列 `ext_hash` / `ext_mtime` / `ext_size` / `ext_indexed_hash` / `ext_indexed_at` / `ext_stale` / `ext_index_status` / `ext_index_error` / `ext_missing` / `ext_index_only` / `storage_kind` 并重建性能索引；挂载条目/元数据/列表过滤/统计/搜索改由 `documents` 派生，旧 `scan_mount` 改写为新索引内核。
- 说明（保留的兼容列，后续随前端完全切 `documents` 再删）：`mount_id` / `ext_rel_path`（旧挂载 UI 身份）、`source_file_path` / `source_file_type`（前端查看器/只读路由/写回兼容）、`last_writeback_mtime`（打开外部 md 写回的冲突基线）；`pdf_path` 已在 v9 重命名为 `source_file_path`。
- ✅ 只读连接池（benchmark 后落地）：`Database` 增加 4 个只读连接（`query_only=ON`，仅磁盘库；内存库回退主连接），`with_read_conn` 供读查询使用；已迁移热点读路径：`list_notes` / `list_note_ids_for_reorder` / `get_note` / `list_folders_tree` / `search_chunks_with_meta` / `get_config(s)`；`release` / `reopen` 同步清理/重建读池。
  - benchmark（`database::read_pool_bench`，`cargo test --lib read_pool_bench -- --ignored --nocapture`，文件库 300 篇 × 4 读线程 × 并发写）：
    - 单连接（改造前）：contended p50=675µs / p95=115.5ms / max=570.6ms，吞吐 168 reads/800ms
    - 只读连接池（改造后）：contended p50=1.47ms / p95=3.14ms / max=9.72ms，吞吐 2005 reads/800ms（并发读吞吐 ~12×，p95 降 ~37×）

### 最终审查修复（M1–M4）
- ✅ 写回路径：`WriteBackService` 在 legacy `source_file_path` 缺失时回退 `documents.source_path`；前端编辑器写回门槛放宽为 `source_file_type === "md"`（修复 watcher 新建挂载文档编辑后无法写回）。
- ✅ 镜像清理保护：`clear_external_mirror_content` 跳过 `content_hash <> ext_indexed_hash` 的用户未写回编辑，不覆盖也不擦除分歧证据。
- ✅ 目录事件：`path_event_action` 只对文件应用 `MountPathFilter`，目录事件照常进入扫描/缺失处理；删除事件触发 `purge_vanished_external_dirs` 清理镜像目录。
- ✅ 内置托管根不回填 legacy 挂载身份/镜像目录；`scan_root` 对账跳过被类型/范围过滤的文档（保留 paused 语义，不误标 missing）。
- ✅ 保存/写回同步 legacy `ext_*` 元数据与 `ext_indexed_hash`；`NoteService::get` 复用 `open_note` 结果避免二次读盘；`mount_update` 重启监听后补一次对账；监听 start/stop 串行化并在事件处理中校验挂载仍存在。
- ✅ 索引快速路径：`mtime`/`size` 未变且索引有效时跳过文件哈希（大库启动对账降 I/O）。
- ⏸ 冲突检测仍以 `documents.source_hash`（最近索引版本）为基线，未引入客户端打开版本 hash；需后续携带 base hash 的 API 改造。

### P2 收尾：向量层切 `chunk_embeddings`（已完成）
- ✅ 向量索引改为 chunk 级：`index_queue` / `reindex_notes` 统一走 `embedding::index_note_chunks`（`prepare_chunk_texts` 按 chunk locator 经 `DocTextService` 现切文本，不落库副本；先全部 embed 成功再事务替换 `chunk_embeddings`）。
- ✅ 向量检索改为 `Database::search_chunks_vector`（`chunk_embeddings` join `note_chunks`，按文档聚合最相似 chunk）；RAG（`ai.rs`）与 `skills` 的 `search_notes` 向量分支按 chunk 现切片段作为上下文/摘要。
- ✅ 全量重建目标 `list_note_ids_for_embedding` 覆盖有正文的内部笔记与已有 chunk 的外部文档；`clear_all_chunk_embeddings` 同时清理 legacy `note_embeddings` 遗留数据。
- ✅ 升级衔接：启动时若 embedding 已启用、新表为空而旧 `note_embeddings` 有数据，自动 `enqueue_all` 后台重建（旧数据可完全重建，不做迁移）。
- ✅ 向量维护：外部文档 `index_file` / `save_note` / `write_tags_to_markdown` / 写回成功后重新 `enqueue_note`；内部笔记仅在现有 chunk 与正文切块不一致时重建 chunk（避免无谓替换级联删除旧向量，保持「失败保留旧向量」）；回收站/隐藏文档不做 chunk 重建，加密笔记清理旧 chunk。
- ⏸ 旧 `note_embeddings` 表本身（及 trash 清理调用）暂留：待新向量层稳定后随 M4 一起删表/删列。

### 验收标准
- 挂载目录文件增删改 < 1s 反映到索引与 UI；`notes.content` 不再承载挂载文档正文。
- 挂载 md 编辑保存写盘成功且 chunks/FTS 同步；二进制打开走源文件/转换产物。
- 删除旧 `notes_fts` 后搜索、AI、导出、图谱、skills 全部正常。
