# Office / PDF 预览 P0、P1 开发计划（2026-12-30）

## 背景

此前已完成第一轮预览增强：文件字节缓存、PDF 文本层与已加载页搜索、写回前自动备份、
ZIP 炸弹防护、PPTX 附件预览。本轮继续实施评估出的 P0、P1 项。

## P0

### P0-1 PDF 页图二进制传输
- [x] Rust 新增 `office_pdf_pages_meta`（页元数据 + 字符外框，不含位图）
- [x] Rust 新增 `office_pdf_render_page`（`tauri::ipc::Response` 返回原始 PNG 字节）
- [x] 前端改为 Blob URL 渲染，替代 base64 data URL
- [x] 关闭/卸载会话时回收 Blob URL
- 实现：`services/office_preview.rs`（`pdf_pages_meta` / `pdf_render_page_png`）、
  `commands/pptx_spike.rs`、`lib/api/pptxSpike.ts`、`pages/office/index.tsx`。
- 验收：打开多页 PDF 不再通过 JSON 传输 base64；页面渲染与文本层正常。

### P0-2 PDF 连续/多页模式虚拟化
- [x] `PdfPageCard` 通过 IntersectionObserver 判断可视区域
- [x] 远离视口的页面只渲染等高占位，不挂载图片、文本层与字符 span
- [x] 搜索命中页强制渲染，保证跳转定位可用
- 实现：`components/office/PdfPageCard.tsx`。
- 验收：加载大量页面后滚动流畅，DOM 节点数随视口而不是总页数增长。

## P1

### P1-1 PDF 全文搜索
- [x] Rust 新增 `office_pdf_search`，使用 pdfium 原生文本搜索遍历所有页
- [x] 前端输入防抖调用后端搜索，显示总命中数，支持上一个/下一个跨页跳转
- [x] 跳转到未加载页时按批加载，再定位并高亮（沿用文本层字符范围）
- 实现：`services/office_preview.rs::pdf_search`、`page/office/index.tsx` 搜索状态与
  `jumpToPdfOccurrence`、`lib/office/pdfSearch.ts`。
- 验收：未加载的页也能被搜索到并自动跳页定位。

### P1-2 加密文档口令交互
- [x] PDF 相关命令增加可选 `password` 参数并传给 pdfium
- [x] 前端识别密码错误，弹出密码输入框（支持重试、取消）
- [x] Office 加密/OLE 格式在 zip 校验阶段给出明确提示
- 实现：`lib/office/pdfPassword.ts`、`pages/office/index.tsx` 密码弹窗、
  `lib/office/zipGuard.ts` OLE 魔数检测。
- 验收：加密 PDF 输入正确口令后可正常预览；取消后给出明确错误。

### P1-3 备份恢复入口
- [x] Rust 新增 `office_backup_list` / `office_backup_restore`
- [x] 顶栏新增“备份”入口，列出时间、大小，支持恢复（恢复前自动备份当前版本）
- [x] 恢复后失效缓存并原地重载当前会话
- 实现：`services/office_backup.rs`、`commands/pptx_spike.rs`、
  `components/office/OfficeTopBar.tsx`、`pages/office/index.tsx` 备份弹窗。
- 验收：编辑保存后可在界面恢复上一版本，恢复操作可撤销（自动留底）。

### P1-4 编辑副本模式
- [x] 文件默认进入预览锁定态（`editEnabled=false`），显式点击“开始编辑”
- [x] 选择“直接编辑原文件”或“另存为副本并编辑”
- [x] 所有编辑入口（docx/xlsx/pptx 画布、快捷键、保存）统一受锁定态保护
- 实现：`store/office.ts` `editEnabled`、`components/office/OfficeTopBar.tsx`
  “开始编辑”入口、`pages/office/index.tsx` 选择弹窗与 `isLockedSession` 统一判定。
- 验收：未点击开始编辑时无法修改；另存副本后自动打开副本继续编辑。

## 验证计划

- [x] `npx tsc --noEmit`
- [x] `npx vitest run`（86 文件 / 825 用例）
- [x] `cargo check`
- [x] Rust 相关单测（zip_guard 6、office_backup 2、office_preview 2）
- [ ] 手动验证：普通 PDF、加密 PDF、多页 PDF 搜索跳页、备份恢复、编辑副本

## 状态

代码实施与自动化验证完成，待实机手动验收。
