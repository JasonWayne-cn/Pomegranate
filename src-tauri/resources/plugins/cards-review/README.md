# 卡片复习插件（cards-review）

从主程序内置页面迁移而来的可选插件。默认随安装包分发但**首次安装为禁用**，在「扩展与插件」中启用后，侧边栏出现「卡片复习」入口。

## 功能

- 顶部统计：今日待复习 / 新卡 / 学习中 / 总卡数
- 复习队列：显示答案（空格）→ 1–4 评分（重来 / 困难 / 良好 / 简单），FSRS 调度并显示下次间隔
- 右侧快速新建卡片（可关联文档）与「全部卡片」管理弹窗（编辑 / 删除 / 跳转原文档）
- 快捷键：空格翻面、1–4 评分；输入框内不拦截

## 实现要点

- 复用宿主已有的 `card_*` / `get_card_stats` / `list_due_cards` 等 Rust 命令（`app.invoke` 透传），不新增宿主表与命令
- FSRS 调度内联 `ts-fsrs` 的 UMD 构建（MIT），插件运行时不依赖 npm
- UI 使用原生 DOM + 宿主 `--kb-*` 主题变量

## 开发

```bash
# 语法检查
node --check dev-plugins/cards-review/main.js

# 单测
node --test dev-plugins/cards-review/test/core.test.mjs

# 同步内置资源（修改后必须执行并提交 src-tauri/resources/plugins/cards-review）
node scripts/sync-bundled-plugins.mjs
```

## 权限

| 权限 | 用途 |
|---|---|
| `notes:read` | 快速新建卡片时选择关联文档 |
