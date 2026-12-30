# 外部文件同步与 SQLite 存储方案重设计

> 状态：设计稿（未实施）
> 参照：Obsidian、SAG-Wiki（`D:\AI\ALL-Agent_Skills\SAG-Wiki`，Rust + Tauri + SQLite）、SAG2（其 Python 算法前身）
> 适用：Pomegranate 外部挂载 / 文件导入 / 文档存储与检索

---

## 1. 结论先行

Pomegranate 当前把**外部文档正文镜像进 `notes.content`**、用**影子 note + 自增 id** 做身份、用**轮询 + (size, mtime) 指纹**做同步，导致三个问题：

1. **正文三重冗余**：磁盘原文件 + `notes.content` + `note_embeddings.content` 各存一份；
2. **影子文档是「第二真相」**：外部文件改动能与镜像不同步，二进制文件（PDF/Office）更是把抽取全文硬塞进一条 note，丢失结构（页码/工作表/Slide）；
3. **同步是被动的**：轮询有延迟，且全量扫描昂贵。

参照 SAG-Wiki 与 Obsidian 的共同结论，重设计遵循一条核心原则：

> **磁盘文件是唯一真相；SQLite 只存元数据、定位与可重建索引，不存正文镜像。**

同时保留 Pomegranate 与 Obsidian/SAG-Wiki 的关键差异：Pomegranate 有**纯内部笔记**（用户应用内创建，磁盘没有对应文件），这类笔记的正文仍需存 SQLite。因此设计是**双轨**而非一刀切。

---

## 2. 三方方案对比

| 维度 | Obsidian | SAG-Wiki | Pomegranate 现状 |
|------|----------|----------|------------------|
| 正文存储 | 磁盘文件（唯一真相） | 磁盘文件（唯一真相） | `notes.content` 镜像全文 |
| 唯一身份 | 文件路径 | `documents.path UNIQUE`（内容 hash 辅助） | 影子 note 自增 id + `mount_id/ext_rel_path` |
| 全文索引 | 可重建索引 | contentless FTS5（`chunk_fts`） | FTS5 external-content（正文在 notes） |
| 分块 | 无（整文件） | `chunks` 只存定位（heading/ranges/spans） | `note_embeddings` 按 6000 字符硬切 |
| 向量 | 插件提供，非内置 | 无（BM25 + 可选 TF 余弦） | `note_embeddings`（分块向量 + 文本副本） |
| 变化检测 | fs watcher | `notify` crate 事件驱动 | 轮询 + (size, mtime) 指纹 |
| 二进制文件 | 附件/专用视图 | 转换产物落 `.sag-converted/` 磁盘 | 影子 note 抽取全文镜像进 `notes.content` |
| 并发 | — | 单写 `Mutex` + 只读连接池 | 单 `Mutex<Connection>` |
| 忽略规则 | `.gitignore` 等 | `.gitignore` + `.sagignore` + 隐藏目录 | 无 |

---

## 3. 核心设计原则

1. **双轨存储**：内部笔记（无磁盘源）正文存 SQLite；外部文档（有磁盘源）正文留磁盘、SQLite 只存元数据与索引。
2. **路径 + 内容 hash 双身份**：路径做主身份（快速定位/移动），内容 hash 做指纹（判断是否需要重索引、识别归档移动）。
3. **chunk 表只存定位，不存文本**：正文按需从 `notes.content` 或磁盘文件现切（用字节/字符区间）。
4. **embedding 是可选派生层**：独立 `chunk_embeddings` 表，`chunk_id + model + dim` 唯一，不存文本，可清空重建。
5. **事件驱动同步**：用 `notify` 替代轮询，debounce + 合并去重，全量扫描只作启动兜底。
6. **二进制文件转换产物落磁盘**：PDF/Office 抽取/转换结果写到 `.converted/`，不镜像进 SQLite。

---

## 4. 存储模型设计

### 4.1 表结构（新增/改造）

```sql
-- 文档主表：内部笔记与外部文档统一入口（原 notes 表瘦身）
notes (
  id          INTEGER PRIMARY KEY,
  kind        TEXT NOT NULL DEFAULT 'internal',  -- internal / external
  title       TEXT NOT NULL,
  -- 内部笔记：正文仍存这里（唯一真相）
  content     TEXT,                              -- 仅 kind=internal 使用
  -- 外部文档：正文在磁盘，这里只存定位
  root        TEXT,                              -- 挂载根（kind=external）
  rel_path    TEXT,                              -- 相对路径（kind=external）
  source_hash TEXT,                              -- 磁盘原文 SHA-256
  mtime       INTEGER,
  size        INTEGER,
  source_file_path TEXT,                         -- 二进制原文件绝对路径
  source_file_type TEXT,                         -- pdf/docx/xlsx/...
  is_deleted  INTEGER NOT NULL DEFAULT 0,
  is_hidden   INTEGER NOT NULL DEFAULT 0,
  is_encrypted INTEGER NOT NULL DEFAULT 0,
  -- …其余既有字段（folder_id/tags/links 等）保留
  UNIQUE(root, rel_path)                         -- 外部文档路径唯一
);

-- 统一 chunk 表：只存定位，不存文本
note_chunks (
  id           INTEGER PRIMARY KEY,
  note_id      INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
  chunk_index  INTEGER NOT NULL,
  source_type  TEXT NOT NULL,                    -- markdown / pdf / word / excel / slide
  heading      TEXT,                             -- 所属标题
  locator      TEXT,                             -- 定位：md 用 {char_start,char_end}；pdf 用 {page,bbox}；excel 用 {sheet,row_range}；slide 用 {slide}
  char_start   INTEGER,                          -- 字符区间（md/txt 用）
  char_end     INTEGER,
  content_hash TEXT NOT NULL,                    -- 该块文本 hash，用于增量
  UNIQUE(note_id, chunk_index)
);

-- chunk 级全文索引（contentless：只存倒排，不存原文）
CREATE VIRTUAL TABLE chunk_fts USING fts5(
  title, heading, body,
  content='', contentless_delete=1
);

-- chunk 向量（派生，独立，可清空重建）
chunk_embeddings (
  chunk_id  INTEGER NOT NULL REFERENCES note_chunks(id) ON DELETE CASCADE,
  model     TEXT NOT NULL,
  dim       INTEGER NOT NULL,
  vector    BLOB NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (chunk_id, model)
);

-- 二进制文档转换产物（磁盘文件路径映射）
conversions (
  source       TEXT NOT NULL,     -- 原文件绝对路径
  source_hash  TEXT NOT NULL,
  output       TEXT NOT NULL,     -- 转换产物绝对路径（.converted/ 下）
  output_hash  TEXT NOT NULL,
  valid        INTEGER NOT NULL DEFAULT 1,
  PRIMARY KEY (source, source_hash)
);
```

### 4.2 正文落在哪里（按 kind 区分）

| 文档类型 | 正文唯一真相 | `notes.content` | `note_chunks` | 说明 |
|----------|-------------|----------------|---------------|------|
| 内部笔记 | SQLite | ✅ 存全文 | 只存定位 + hash | 无磁盘源文件 |
| 挂载/导入 md/txt | 磁盘原文件 | ❌ 不存 | 只存定位 + hash | 按区间现切 |
| PDF / Office / EPUB | 磁盘原文件 + 转换产物 | ❌ 不存 | 存抽取文本的定位（页/Sheet/Slide） | 转换产物落 `.converted/` |
| 嵌入图片等资产 | 磁盘 `kb_assets/` | — | — | 现有资产体系不变 |

### 4.3 检索读取路径

```
关键词检索：chunk_fts（contentless）按 chunk_id 命中
          → note_chunks 取 locator
          → 内部笔记：substr(notes.content, char_start, char_end)
          → 外部文档：读磁盘文件按区间切片
向量检索：chunk_embeddings 用 vec_distance_cosine 命中 chunk_id → 同上取原文
```

---

## 5. 同步模型设计

### 5.1 事件驱动（替代轮询）

- 引入 `notify` crate，递归监听每个挂载根（`RecursiveMode::Recursive`）；
- `Create / Modify / Remove / Rename(From/To)` 事件 → 转成 `IndexRequest`；
- debounce（可配置，默认 300ms）+ 按路径合并去重；
- 启动时做一次全量 `Scan` 兜底（对账磁盘与 DB）；
- 保留 `(size, mtime)` 指纹作为**增量跳过的快速判定**，`verify` 模式强制全量重读。

### 5.2 变更处理

| 事件 | 处理 |
|------|------|
| 新增 | 读取 → 抽块 → 建 FTS/向量 → 建 notes 行 |
| 修改 | hash 变了才重索引；仅 mtime/size 变则更新元数据 |
| 删除 | 标记缺失或删索引（可配置软删除） |
| 重命名/移动 | 路径改写；若目标字节一致则复用旧 chunk（避免重解析） |

### 5.3 增量索引判定

```
mtime、size 未变 且 hash 已存在  → 跳过
hash 未变，仅 mtime/size 变      → 只更新元数据
hash 变了                        → 重读正文、重抽块、重建 FTS/向量
```

---

## 6. 迁移路径（建议分四步，每步可独立发布）

1. **P0 — 事件驱动 + 增量判定**：引入 `notify` 替代轮询，保留影子 note 与 `notes.content` 现状，先解决同步延迟与全量扫描成本。
2. **P1 — chunk 表落地 + 去重**：新增 `note_chunks`（只存定位）与 `chunk_embeddings`（从 `note_embeddings` 迁移，去掉 `content` 列）；md/txt 与内部笔记的 chunk 只存区间，正文仍以 `notes.content` 为准。
3. **P2 — 外部文档正文下沉**：二进制影子 note 的抽取全文从 `notes.content` 移出，转换产物落 `.converted/`；`notes.content` 仅保留内部笔记。
4. **P3 — 统一检索层**：AI 助手 / Agent / PPT 理解 / 助研全部改走「chunk 命中 → 按 locator 取原文」的统一路径，替换各处硬截断（见既有调研 `docs/` 中「文档处理总量」结论）。

---

## 7. 与既有结论的衔接

- **md/txt 标题规则**：外部文本文件标题 = frontmatter `title` → 文件名（不再读 H1），与「路径是身份」一致。
- **chunk 是否重复存正文**：不重复——md/txt 与内部笔记 chunk 只存定位；二进制抽取文本才存 chunk，但不再镜像 `notes.content`。
- **是否需要 embedding 表**：保留独立 `chunk_embeddings`（`chunk_id + model + dim` 唯一），不把向量塞回 chunk 主表、不存文本副本。

---

## 8. SAG-Wiki 代码能否直接采用

**结论：不能直接采用（整体搬迁），只应借鉴设计模式，个别模块可参考实现。**

| 维度 | 结论 | 说明 |
|------|------|------|
| 架构形态 | ❌ 不是可复用库 | `core/` 是 SAG-Wiki 的完整后端，强依赖内部 crate `sag-protocol` / `sag-client`，并与自己的 Svelte 前端、docling 文档转换管线深度耦合 |
| 数据模型 | ❌ 完全不同 | SAG-Wiki 是纯「文件索引」模型（`documents/chunks/chunk_fts`，正文留磁盘）；Pomegranate 是「内部笔记 + 外部文档」混合模型（`notes` 存正文 + tags/links/sync/AI/PPT/tasks 全套业务表） |
| 依赖版本 | ❌ 冲突 | `rusqlite 0.37` vs Pomegranate `0.31`；`rmcp 3.5.1` vs `1.5`；`notify 8`（Pomegranate 刻意用轮询）；另有 `pdfium-render`、`jieba-rs`、`docling`、`anydoc` 等大量重型依赖 |
| 前端 | ❌ 不可复用 | SAG-Wiki 用 Svelte，Pomegranate 用 React 19 + Ant Design |
| 许可 | ⚠️ 需保留署名 | SAG-Wiki 为 MIT，可并入 AGPL 项目，但必须保留其版权声明（MIT 要求 `copyright notice ... shall be included`） |

**可借鉴（重新实现，而非搬运）：**

1. **contentless FTS5**：`chunk_fts` 只存倒排、不存原文（`store.rs` 建表 + rebuild 模式）——改造 Pomegranate 现有 `notes_fts`。
2. **chunks 只存定位**：`heading/ranges/spans` 字节区间，正文按需现切——即本方案 `note_chunks`。
3. **notify 事件驱动**：`RecursiveMode::Recursive` + debounce + 合并去重（`indexer.rs`）——新写 `services/file_watch.rs` 替代 `mount.rs` 轮询。
4. **路径 + 内容 hash 双身份**：`documents.path UNIQUE` + `hash/mtime/size` 判定增量。
5. **忽略规则**：`ignore` crate 读 `.gitignore` + 自定义 `.sagignore` + 隐藏目录（`ignore_rules.rs`）。
6. **单写 Mutex + 只读连接池**：`store.rs` 的 `Arc<Mutex<Connection>>` + 懒加载只读槽位，缓解单连接阻塞。

**不可直接照搬（会引入冲突或与既有功能打架）：**

- `store.rs` 整套 documents/chunks 表（与 notes 表体系冲突）
- `agent/`、`docling/`、`mineru/`、`server/`、`http_api/`、`mcp/` 等 SAG-Wiki 专属功能（Pomegranate 已有对应实现或不同技术选型）
- Svelte 前端全部代码
