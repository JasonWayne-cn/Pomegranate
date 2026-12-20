# LLM 文档图谱抽取：本地轻量快路径 + LLM 兜底（中期方案）

> 状态：已实施（v1）· 日期：2026-12-20
> 关联代码：`src-tauri/src/services/extraction/`、`services/llm_graph.rs`、`database/llm_graph.rs`、`commands/llm_graph.rs`

## 背景
当前 `extract_note` 对每个 6000 字符分块串行调用 `AiService::complete_once`（默认聊天模型，长 JSON 输出），
批量抽取再逐篇串行，单篇最多 8 块 → 耗时 = 文档数 × 块数 × 单次延迟。

## 方案
1. **调度优化**：块级并发（`buffer_unordered` + 配置并发数）、篇级并发（有界）、LLM 调用走 JSON mode / `max_tokens` 上限 / 低温。
2. **分块缓存**：`llm_graph_chunk_cache` 按 `(note_id, chunk_hash, extractor, model_id, prompt_version)` 缓存块结果，支持失败续抽与避免重复计费。
3. **分层抽取**：
   - `Llm`：纯 LLM（原有路径，增强请求参数）。
   - `Hybrid`（默认当本地可用时）：本地规则快路径（`services/extraction/local.rs`）先抽，置信度不足/预算内升级 LLM；每篇有 `max_escalations_per_note` 升级预算。
   - 本地快路径当前实现为零依赖确定性规则抽取（标题/加粗/代码标识符/英文专名候选 + 句内共现关系），ONNX GLiNER/GLiREL 后端作为后续可插拔实现挂在同一 `ChunkExtractor` 抽象后面。
4. **元数据**：`llm_graph_runs` 增加 `extractor`、`local_model_id`、`escalated_chunks`、`total_chunks`，并把 `extractor` 纳入增量缓存判定。
5. **配置**：`app_config` 键 `llm_graph.*`（mode / local_min_confidence / max_escalations_per_note / chunk_concurrency / note_concurrency / llm_max_tokens），通过 Command 读写。

## 配置项（`app_config`）
| key | 默认 | 说明 |
|---|---|---|
| `llm_graph.extract_mode` | `hybrid` | `llm` / `hybrid` / `local` |
| `llm_graph.local_min_confidence` | `0.55` | 本地结果采纳阈值（0–1） |
| `llm_graph.max_escalations_per_note` | `8` | 单篇最多升级 LLM 的块数 |
| `llm_graph.chunk_concurrency` | `3` | 单篇块级并发 |
| `llm_graph.note_concurrency` | `2` | 批量篇级并发 |
| `llm_graph.llm_max_tokens` | `2048` | LLM 抽取输出上限 |

## 验收
- 本地不可用/失败自动回退 LLM，不丢功能。
- 单测：置信度策略、本地规则抽取、分块缓存 DAO、配置解析。
- `cargo check` 与目标单测通过。

## 后续演进（未在本期）
- 用 `ort`/`anno` + GLiNER/GLiREL 量化 ONNX 替换规则型本地后端（遵循本方案 `ChunkExtractor` 抽象），
  模型按 `asr/local_model.rs` 模式首次启用时下载 + sha256 校验。
