# ADR-0001: 百度学术 / 中国知网接入的技术方案

## 状态
已采纳（2026-11-30）

## 背景

助研模块（`research`）已支持课题 / 文献 / 产出的管理，但文献记录只能手工录入。
用户希望从百度学术、中国知网（CNKI）等平台快速收集文献题录。

两家平台均**没有面向第三方开发者的公开检索 API**，应用内直接抓取网页违反其用户协议，
且存在反爬对抗与法律风险。同时，国际开放学术 API（OpenAlex / Crossref / arXiv /
Semantic Scholar）完全免费且合法，可作为应用内实时检索的主力。

## 技术约束

- 后端：Rust 2021 + Tauri 2.x（reqwest + rustls，已有单例 HTTP Client）
- 前端：React 19 + TypeScript 5.8 + Ant Design 5
- 数据库：rusqlite（`PRAGMA user_version` 迁移）
- 平台：Windows / macOS / Linux / Android，不引入平台专属依赖

## 方案对比

| 方案 | 优点 | 缺点 | 合规风险 | 结论 |
|---|---|---|---|---|
| A. 开放 API 聚合 + 深链 + 题录导入 | 完全合规、稳定、零反爬维护；题录导入是平台官方功能 | 应用内无法直接检索知网/百度学术 | 无 | ✅ 采纳 |
| B. 应用内嵌 WebView 会话浏览 | 体验连贯，用户自己的登录态 | 边界模糊，仍不能自动抓取，收益有限 | 中 | ⭕ 暂不采用 |
| C. 网页抓取知网/百度学术 | 数据完整 | 违反用户协议；加密参数、验证码、登录与机构 IP 门槛；CNKI 维权活跃 | 高 | 🚫 禁止 |
| D. 官方数据合作（CNKI 开放平台） | 唯一可在应用内检索知网的合规路径 | 需机构资质与商务流程，周期长 | 无 | ⭕ 长期备选 |

## 决策

采用 **方案 A**：

1. **应用内检索**：只在 Rust 侧请求固定域名的开放 API（OpenAlex、Crossref、arXiv、
   Semantic Scholar），结果可一键写入 `research_literature`。
2. **中文平台**：只生成检索深链（CNKI / 百度学术），交给系统浏览器打开；
   用户在自己账号下使用平台「导出参考文献」功能，把题录文件（或粘贴文本）带回应用导入。
3. **零抓取**：应用不对两家平台发起任何 HTTP 请求，也不内置任何绕过反爬的能力。

## 影响

- Rust 侧：
  - 新增 `models/research_search.rs`、`services/research_search/`（providers / citations / deep_link）、
    `commands/research_search.rs`、`database/reference_cache.rs`
  - Schema v97 新增 `reference_cache` 表（按 query hash 缓存 24h）
  - `http_client::shared_scholar()`：带 UA 与超时的独立连接池
- React 侧：
  - 新增 `types/researchSearch.ts`、`lib/api/researchSearch.ts`、`pages/research/ReferenceSearchPanel.tsx`
  - 助研工作台新增「文献检索」Tab；导入后自动刷新文献库
- Capabilities：无需新增。出站请求全部走 Rust reqwest；深链复用已声明的 `opener`，
  文件选择复用 `dialog:default`。
- 合规说明：设置页 / 文档注明「文献版权归原平台，请遵守各平台使用条款」。

## 题录格式支持

| 格式 | 来源 | 解析方式 |
|---|---|---|
| RIS（`TY  -`） | 通用 | 标签行解析 |
| EndNote tagged（`%0`） | CNKI「EndNote」导出 | 标签行解析 |
| RefWorks tagged（`RT`） | CNKI / 百度学术 | 标签行解析 |
| BibTeX（`@article`） | 百度学术 | 容错字段解析 |
| EndNote XML | 百度学术「EndNote XML」 | quick-xml |

CNKI E-Study `.net` 二进制格式暂不支持，界面引导用户改选 EndNote / RefWorks。
中文导出文件通常为 GBK/GB18030，导入时用 `chardetng` + `encoding_rs` 嗅探并转 UTF-8。

## 后续演进

- 在设置中增加 `scholar.contact_email`，作为 Crossref / OpenAlex 的 `mailto`（polite pool）。
- 若获得机构授权，可将 `deep_link` 层替换为官方 API provider，接口形态保持不变。
