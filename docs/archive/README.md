# 归档文档索引

存放已完成、已废弃或被新方案取代的任务/方案文档。保留原文以便追溯决策过程，**不要再基于这里的文档继续开发**。

## Tiptap 插件化改造（已完成）

| 文档 | 说明 |
|------|------|
| [Tiptap插件任务.md](./tiptap/Tiptap插件任务.md) | 原任务规划（39 项待办） |
| [Tiptap插件化改造总结.md](./tiptap/Tiptap插件化改造总结.md) | 完成总结，含各阶段产出 |
| [迁移-Tiptap到插件架构.md](./tiptap/迁移-Tiptap到插件架构.md) | 迁移指南（已完成的工作） |

归档依据：改造总结记录各阶段完成，现行编辑器已运行在插件化架构上。

## 插件功能阶段性计划（已完成）

| 文档 | 说明 |
|------|------|
| [插件功能-T1-T11实施蓝图.md](./plugins/插件功能-T1-T11实施蓝图.md) | Sprint 1 蓝图；`插件功能.md` 变更记录标注 11/11 完成 |
| [插件功能-阶段2实施计划.md](./plugins/插件功能-阶段2实施计划.md) | UI 注入（T12-T22）；registry、命令面板、设置页、编辑器菜单均已落地 |
| [插件功能-阶段5实施计划.md](./plugins/插件功能-阶段5实施计划.md) | 安全增强（T23-T26）；键名前缀、CSP、审计日志、完整性校验均已在代码中实现 |

后续阶段（6/7：插件市场、开发者体验）仍以 [插件功能.md](../插件功能.md) 为准。

## 合并记录（已完成）

2026-10-23 完成的 Pomegranate × Knowledge Base 2.0 合并。

| 文档 | 说明 |
|------|------|
| [inventory.md](./merge/inventory.md) | 合并清单与基线快照 |
| [merge-record.md](./merge/merge-record.md) | 融合记录（目标版本 2.1.0） |
| [schema-mapping.md](./merge/schema-mapping.md) | 数据库迁移映射（35-67 → 43-75） |

## 已废弃方案

| 文档 | 说明 |
|------|------|
| [research-assistant.md](./research-assistant.md) | 内置助研工作台；现由 [助研插件.md](../助研插件.md) 取代，旧入口已下线 |

## SAG 双轨文档索引迁移（已完成）

2026-12-26 ~ 2026-12-28 完成的「文件即真相」双轨索引/检索/挂载去镜像迁移（分支 `sag`，已合并 `main` `c042e00`，数据库迁移 v113–v115）。

| 文档 | 说明 |
|------|------|
| [2026-12-26-sag-wiki-reimplementation.md](./sag/2026-12-26-sag-wiki-reimplementation.md) | 实施计划与进度（M1–M4 全部完成） |
| [参考SAG-Wiki设计方案.md](./sag/参考SAG-Wiki设计方案.md) | SAG-Wiki 类 Obsidian 同步/管理设计参考（原设计蓝本） |
| [外部文件同步与SQLite存储方案.md](./sag/外部文件同步与SQLite存储方案.md) | Pomegranate 双轨存储设计初稿 |

归档依据：§15 M1–M4 全部落地并通过全量测试（含 v113/v114/v115 迁移测试与只读连接池 benchmark）。

## 2026-12 批次开发方案（已完成）

| 文档 | 说明 |
|------|------|
| [2026-12-25-performance-optimization.md](./plans/2026-12-25-performance-optimization.md) / [2026-12-25-performance-report.md](./plans/2026-12-25-performance-report.md) | 首页 / 日记 / 文档列表 / 数据库性能优化及验证报告（v110 索引） |
| [2026-12-22-task-page-widget-plan.md](./plans/2026-12-22-task-page-widget-plan.md) | 待办整页贴到桌面（已完成首版） |
| [2026-12-22-task-widget-acrylic-glass-plan.md](./plans/2026-12-22-task-widget-acrylic-glass-plan.md) | 待办桌面窗毛玻璃主题（已完成） |
| [2026-12-21-tags-projects-management-plan.md](./plans/2026-12-21-tags-projects-management-plan.md) | 标签页统一管理标签 + 项目（已实现） |
| [2026-12-20-llm-graph-hybrid-extraction.md](./plans/2026-12-20-llm-graph-hybrid-extraction.md) | LLM 文档图谱混合抽取（已实施 v1） |

## 已完成功能方案（features/）

| 文档 | 说明 |
|------|------|
| [documents-page-search-plan.md](./features/documents-page-search-plan.md) | 文档页标题/正文/递归搜索增强（已实现） |
| [external-docs-office-integration.md](./features/external-docs-office-integration.md) | 外部文档索引与正文分离（已实施 P0，后由 SAG 双轨索引整合） |
| [feedback-dingtalk.md](./features/feedback-dingtalk.md) | 钉钉群问题反馈通道（已实现） |
| [pdf-import-image-development-plan.md](./features/pdf-import-image-development-plan.md) | PDF / Word 导入保留图片（已完成） |
| [office-pdf-export-upgrade-summary.md](./features/office-pdf-export-upgrade-summary.md) | Office / PDF / 导出能力升级总结 |
