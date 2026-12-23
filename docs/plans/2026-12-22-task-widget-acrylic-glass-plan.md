# 待办桌面窗口半透明毛玻璃（Acrylic Glass）实现方案

日期：2026-12-22
状态：已完成

## 目标

让整页待办桌面窗口呈现示例图那种「透出桌面壁纸的磨砂半透明风格」：
- 壁纸经系统级模糊后透出（Windows Acrylic），而不是整体 CSS opacity 变淡；
- 页面上叠加半透明蓝调渐变、细亮边框、微弱星点，内容可读；
- 原有的透明度滑杆保留：改为控制玻璃底色强度（0.4～1.0 映射到玻璃 alpha），
  文字不再随滑杆变淡。

## 技术选型

### 1. Rust：Windows Acrylic 原生模糊
- 使用已存在锁文件的 `window-vibrancy`（0.8，`apply_acrylic`）：
  - Windows 10 v1809+ 走 `SetWindowCompositionAttribute(ACCENT_ENABLE_ACRYLICBLURBEHIND)`；
  - Windows 11 build ≥ 22523 走 `DWMWA_SYSTEMBACKDROP_TYPE = DWMSBT_TRANSIENTWINDOW`；
  - 不支持时返回错误，仅记录 warn 并降级为普通透明窗口。
- 建窗完成后**不叠加任何系统模糊/亚克力**：`transparent(true)` 透明窗口 + 前端 CSS
  `--kb-widget-alpha` 控制玻璃底色透明度（100% 完全透出清晰桌面，低档位平滑过渡）。
  > 后续修正：Windows 11 的 DWM 系统亚克力（`apply_acrylic` → `DWMSBT_TRANSIENTWINDOW`）
  > 会按系统深浅色铺近乎不透明的深色底且不接受自定义色调；SWCA 模糊（`AccentFlags=0/2`）
  > 在不同环境下同样会留下深色磨砂或造成 100%→95% 档位突变。因此全部移除，
  > 并移除 `window-vibrancy` 依赖，透明度完全由前端 CSS alpha 线性控制。
- 窗口继续使用 `transparent(true)`；`drag_drop_enabled(false)` 不变。
- 轻量便签同样获得 Acrylic 底层，但自身纸质色背景保持不透明（视觉不变）。

### 2. 前端：玻璃层样式
- `useTaskWidgetWindowOpacity(opacity, glass?)` 增加 `glass` 模式：
  - `fade`（默认，轻量便签）：保持 body opacity；
  - `glass`（整页待办窗，经典风格也走此模式）：html/body 透明、body opacity 固定 1，
    透明度范围 0~100%（0 = 完全不透明，100 = 完全透出桌面），
    把 `alpha = 1 - opacity` 写入 `--kb-widget-alpha`；卸载时还原。
- `TaskPageWidget`：
  - 外层包嵌套 `ConfigProvider`，使用 `darkAlgorithm` + 半透明容器 token：
    `colorBgContainer: rgba(18,38,68,0.42)`、`colorBgElevated: rgba(18,38,68,0.78)`、
    `colorFill*`/`colorBorder*`/`colorText*` 使用白色透明度阶梯，主色 `#7ea8ff`。
  - `token` 通过 `antdTheme.getDesignToken(glassTheme)` 计算，标题栏/设置面板统一玻璃配色。
  - 根容器 class `kb-task-page-widget` 背景改用 CSS 变量渐变：
    径向高光 + 深蓝线性渐变，alpha 跟随 `--kb-widget-alpha`。
- `global.css` 追加 scoped 规则：
  - `.kb-task-page-widget` 背景、文字阴影、`position: relative`；
  - `::before` 淡星点粒子层（pointer-events:none）；
  - `.kb-surface` 半透明底色 + `backdrop-filter: blur(10px) saturate(140%)` + 细亮边；
  - 输入框 / Select / 默认按钮的半透明底色与亮边覆盖。

## 涉及文件

| 文件 | 改动 |
|---|---|
| `docs/plans/2026-12-22-task-widget-acrylic-glass-plan.md` | 本方案 |
| `src-tauri/Cargo.toml` | 桌面依赖加 `window-vibrancy = "0.8"` |
| `src-tauri/src/services/task_widget.rs` | `open_window` 建窗后应用 Acrylic（cfg windows），失败 warn 降级 |
| `src/hooks/useTaskWidgetWindowOpacity.ts` | 增加 `glass` 模式，写 `--kb-widget-alpha` |
| `src/pages/task-page-widget/index.tsx` | 接入 glass 模式；嵌套 ConfigProvider 玻璃主题；根/标题栏样式 |
| `src/styles/global.css` | `.kb-task-page-widget` 玻璃样式、星点、kb-surface 与控件覆盖 |

## 验证

1. `npx tsc --noEmit`
2. `cargo check`（确认 window-vibrancy 0.8 API 与 desktop target 编译）
3. 运行验证：整页待办窗背景透出桌面并模糊；日历/列表文字清晰可读；
   透明度滑杆改变玻璃底色深浅而不影响文字；贴边/固定/拖动/设置弹层正常；
   轻量便签外观不变。
4. Acrylic 不可用环境（旧系统/省电模式）仍显示半透明渐变兜底。
