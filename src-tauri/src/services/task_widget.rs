//! 待办桌面便签：把一个待办列表「贴」在桌面上的无边框小窗（仅桌面端）。
//!
//! 一张便签 = 一个筛选条件（今天 / 重要 / 全部未完成 / 某分类），可同时开多张。
//! 窗口 label = `task-widget-{id}`，加载 `#/task-widget/{id}`；权限见 capabilities/task-widget.json。
//!
//! ## 配置存哪
//! 存 `{data_dir}/task-widgets.json`（开发版 `task-widgets-dev.json`），**不进数据库**：
//! - 便签摆在哪、多大是这台电脑的事（屏幕各不相同），不该参与多端同步
//! - 不进数据库就不用升 schema，旧版应用 / MCP 打开新库不受影响
//! - 放 data_dir 而不是 app_config_dir：多开实例各有各的数据目录，配置天然分开
//!   （否则实例 2 会恢复出实例 1 的便签，拿着对方的分类 id 去查自己的库）
//!
//! ## 窗口
//! 先 `visible(false)` 建窗，前端首帧画完再自己 show（同 quick-add，避免白屏闪一下）。
//! 层级三选一：top = always_on_top / normal / bottom = always_on_bottom（贴桌面，默认）。

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

use crate::error::AppError;

pub const LABEL_PREFIX: &str = "task-widget-";
/// 每张便签一个 WebView（几十 MB），数量设个上限
pub const MAX_WIDGETS: usize = 8;

const DEFAULT_W: f64 = 300.0;
const DEFAULT_H: f64 = 380.0;
const PAGE_DEFAULT_W: f64 = 560.0;
const PAGE_DEFAULT_H: f64 = 680.0;
const MIN_W: f64 = 220.0;
const MIN_H: f64 = 120.0;
const PAGE_MIN_W: f64 = 360.0;
const PAGE_MIN_H: f64 = 420.0;

const VIEWS: &[&str] = &["today", "important", "todo", "category", "page"];
const PAGE_FILTERS: &[&str] = &["all", "todo", "overdue", "today", "week", "no-date"];
const PAGE_ARCHIVES: &[&str] = &["todo", "done", "abandoned"];
const PAGE_VIEW_MODES: &[&str] = &["list", "kanban", "quadrant", "calendar", "gantt"];
const COLORS: &[&str] = &["yellow", "blue", "green", "pink", "purple", "dark"];
const LAYERS: &[&str] = &["top", "normal", "bottom"];
const EDGE_SIDES: &[&str] = &["left", "right", "top", "bottom"];
const STYLES: &[&str] = &["glass", "classic"];
const THEMES: &[&str] = &["blue", "midnight", "teal", "violet"];
/// 窗口透明度范围 0.0 ~ 1.0（glass 模式：0 = 完全不透明 / 1 = 完全透出桌面）
const OPACITY_MIN: f64 = 0.0;
const OPACITY_MAX: f64 = 1.0;

#[cfg(debug_assertions)]
const STORE_FILENAME: &str = "task-widgets-dev.json";
#[cfg(not(debug_assertions))]
const STORE_FILENAME: &str = "task-widgets.json";

/// 读-改-写整份文件的互斥锁：几个 Command 可能在不同线程同时改（拖动存位置 + 改颜色）
static STORE_LOCK: Mutex<()> = Mutex::new(());

fn default_true() -> bool {
    true
}

fn default_page_view_mode() -> String {
    "list".into()
}

fn default_opacity() -> f64 {
    OPACITY_MAX
}

fn default_style() -> String {
    "glass".into()
}

fn default_theme() -> String {
    "blue".into()
}

fn normalize_opacity(v: f64) -> f64 {
    if !v.is_finite() {
        return OPACITY_MAX;
    }
    v.clamp(OPACITY_MIN, OPACITY_MAX)
}

/// 整页待办便签的页面状态快照（筛选条件 + 搜索词 + 视图模式）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TaskWidgetPage {
    #[serde(default)]
    pub filters: Vec<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub archive: Option<String>,
    #[serde(default)]
    pub keyword: String,
    #[serde(default = "default_page_view_mode")]
    pub view_mode: String,
}

/// 一张便签的配置
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TaskWidget {
    pub id: i64,
    /// today / important / todo / category
    pub view: String,
    /// view = category 时必填
    #[serde(default)]
    pub category_id: Option<i64>,
    /// yellow / blue / green / pink / purple / dark
    pub color: String,
    /// top / normal / bottom
    pub layer: String,
    /// 逻辑像素坐标；None = 还没摆过，按默认位置放
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
    pub width: f64,
    pub height: f64,
    /// false = 用户点了 ✕；配置保留，下次贴同一个列表时复用
    pub visible: bool,
    /// 是否显示今天已完成的
    #[serde(default = "default_true")]
    pub show_done: bool,
    /// 是否开启贴边自动隐藏（配合 edge_side 使用；需先选择停靠在哪一条边）
    #[serde(default = "default_true")]
    pub edge_hide: bool,
    /// 固定贴靠的边：left / right / top / bottom；未选择时 edge_hide 不生效
    #[serde(default)]
    pub edge_side: Option<String>,
    /// 窗口风格：glass（半透明毛玻璃）/ classic（经典浅色）
    #[serde(default = "default_style")]
    pub style: String,
    /// 玻璃主题：blue / midnight / teal / violet
    #[serde(default = "default_theme")]
    pub theme: String,
    /// 窗口内容不透明度（0.4 ~ 1.0，默认 1.0；前端用 CSS opacity 实现）
    #[serde(default = "default_opacity")]
    pub opacity: f64,
    /// 是否根据内容自动调整窗口大小（满足内容所需高度 / 宽度）
    #[serde(default)]
    pub auto_size: bool,
    /// 是否铺满屏幕工作区高度（满高）
    #[serde(default)]
    pub full_height: bool,
    /// view = page 时的页面状态快照
    #[serde(default)]
    pub page: Option<TaskWidgetPage>,
}

/// 前端改设置时传的增量；不传的字段不动
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskWidgetPatch {
    pub view: Option<String>,
    pub category_id: Option<i64>,
    pub color: Option<String>,
    pub layer: Option<String>,
    pub show_done: Option<bool>,
    pub edge_hide: Option<bool>,
    pub edge_side: Option<String>,
    pub style: Option<String>,
    pub theme: Option<String>,
    pub opacity: Option<f64>,
    pub auto_size: Option<bool>,
    pub full_height: Option<bool>,
    pub page: Option<TaskWidgetPage>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StoreFile {
    #[serde(default)]
    widgets: Vec<TaskWidget>,
}

// ─── 纯逻辑（可单测）─────────────────────────────

fn check_one_of(kind: &str, value: &str, allowed: &[&str]) -> Result<(), AppError> {
    if allowed.contains(&value) {
        Ok(())
    } else {
        Err(AppError::InvalidInput(format!(
            "未知的便签{}：{}",
            kind, value
        )))
    }
}

fn check_view(view: &str, category_id: Option<i64>) -> Result<(), AppError> {
    check_one_of("视图", view, VIEWS)?;
    if view == "category" && category_id.is_none() {
        return Err(AppError::InvalidInput("按分类显示时必须选一个分类".into()));
    }
    Ok(())
}

/// 规范化逗号分隔 id 列表（允许 none 时接受 "none"）；去空、排序去重
fn normalize_id_list(
    kind: &str,
    raw: Option<String>,
    allow_none: bool,
) -> Result<Option<String>, AppError> {
    let Some(v) = raw else { return Ok(None) };
    let trimmed = v.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let mut parts: Vec<String> = Vec::new();
    for p in trimmed.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if p == "none" {
            if !allow_none {
                return Err(AppError::InvalidInput(format!("{}参数无效：none", kind)));
            }
        } else if !p.chars().all(|c| c.is_ascii_digit()) {
            return Err(AppError::InvalidInput(format!("{}参数无效：{}", kind, p)));
        }
        parts.push(p.to_string());
    }
    parts.sort();
    parts.dedup();
    Ok(if parts.is_empty() { None } else { Some(parts.join(",")) })
}

fn normalize_enum_list(
    kind: &str,
    raw: Option<String>,
    allowed: &[&str],
) -> Result<Vec<String>, AppError> {
    let Some(v) = raw else { return Ok(Vec::new()) };
    let mut out: Vec<String> = Vec::new();
    for p in v.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if !allowed.contains(&p) {
            return Err(AppError::InvalidInput(format!("未知的{}：{}", kind, p)));
        }
        out.push(p.to_string());
    }
    out.sort();
    out.dedup();
    Ok(out)
}

fn normalize_page(page: TaskWidgetPage) -> Result<TaskWidgetPage, AppError> {
    let mut filters: Vec<String> = Vec::new();
    for f in page.filters.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if !PAGE_FILTERS.contains(&f) {
            return Err(AppError::InvalidInput(format!("未知的日期筛选：{}", f)));
        }
        filters.push(f.to_string());
    }
    filters.sort();
    filters.dedup();

    let archive_vec = normalize_enum_list("归档状态", page.archive.clone(), PAGE_ARCHIVES)?;
    let archive = if archive_vec.is_empty() {
        None
    } else {
        Some(archive_vec.join(","))
    };
    let category = normalize_id_list("标签", page.category, true)?;
    let project = normalize_id_list("项目", page.project, false)?;
    let keyword: String = page.keyword.trim().chars().take(200).collect();
    let view_mode = if PAGE_VIEW_MODES.contains(&page.view_mode.as_str()) {
        page.view_mode
    } else {
        default_page_view_mode()
    };
    Ok(TaskWidgetPage {
        filters,
        category,
        project,
        archive,
        keyword,
        view_mode,
    })
}

/// 同一个列表只贴一张：已有就复用（包括之前被 ✕ 掉的）
fn find_same(
    list: &[TaskWidget],
    view: &str,
    category_id: Option<i64>,
    page: Option<&TaskWidgetPage>,
) -> Option<usize> {
    list.iter()
        .position(|w| match view {
            "category" => w.view == "category" && w.category_id == category_id,
            "page" => w.view == "page" && w.page.as_ref() == page,
            _ => w.view == view,
        })
}

fn next_id(list: &[TaskWidget]) -> i64 {
    list.iter().map(|w| w.id).max().unwrap_or(0) + 1
}

fn apply_patch(w: &mut TaskWidget, patch: TaskWidgetPatch) -> Result<(), AppError> {
    if let Some(page) = patch.page {
        let page = normalize_page(page)?;
        w.view = "page".into();
        w.category_id = None;
        w.page = Some(page);
        return Ok(());
    }
    if let Some(view) = patch.view {
        let cat = if view == "category" {
            patch.category_id.or(w.category_id)
        } else {
            None
        };
        check_view(&view, cat)?;
        if view == "page" && w.page.is_none() {
            return Err(AppError::InvalidInput("整页便签需要页面状态".into()));
        }
        w.view = view;
        w.category_id = cat;
    } else if let Some(cat) = patch.category_id {
        if w.view == "category" {
            w.category_id = Some(cat);
        }
    }
    if let Some(color) = patch.color {
        check_one_of("颜色", &color, COLORS)?;
        w.color = color;
    }
    if let Some(layer) = patch.layer {
        check_one_of("层级", &layer, LAYERS)?;
        w.layer = layer;
    }
    if let Some(v) = patch.show_done {
        w.show_done = v;
    }
    if let Some(v) = patch.edge_hide {
        w.edge_hide = v;
    }
    if let Some(side) = patch.edge_side {
        if side.is_empty() {
            w.edge_side = None;
            w.edge_hide = false;
        } else {
            check_one_of("贴边方向", &side, EDGE_SIDES)?;
            w.edge_side = Some(side);
            w.edge_hide = true;
        }
    }
    if let Some(style) = patch.style {
        check_one_of("风格", &style, STYLES)?;
        w.style = style;
    }
    if let Some(theme) = patch.theme {
        check_one_of("主题", &theme, THEMES)?;
        w.theme = theme;
    }
    if let Some(v) = patch.opacity {
        w.opacity = normalize_opacity(v);
    }
    if let Some(v) = patch.auto_size {
        w.auto_size = v;
    }
    if let Some(v) = patch.full_height {
        w.full_height = v;
    }
    Ok(())
}

/// 显示器矩形（逻辑像素）：x, y, w, h
type Rect = (f64, f64, f64, f64);

/// 便签标题栏是否还落在某块屏幕上：换显示器 / 拔掉副屏后，旧坐标可能跑到屏幕外，
/// 那样用户既看不到也拖不回来。只要求标题栏左段有 60×20 的区域可见。
fn title_bar_visible(x: f64, y: f64, rects: &[Rect]) -> bool {
    rects.iter().any(|&(rx, ry, rw, rh)| {
        x + 60.0 > rx && x < rx + rw - 20.0 && y >= ry - 4.0 && y + 20.0 < ry + rh
    })
}

/// 没摆过（或摆在屏幕外）的便签：放主屏右上角，按序号错开，免得多张叠成一张
fn default_position(screen: Rect, width: f64, ordinal: usize) -> (f64, f64) {
    let (rx, ry, rw, _) = screen;
    let step = 28.0 * (ordinal % 6) as f64;
    ((rx + rw - width - 40.0 - step).max(rx), ry + 60.0 + step)
}

// ─── 配置文件 ───────────────────────────────────

fn store_path(data_dir: &Path) -> PathBuf {
    data_dir.join(STORE_FILENAME)
}

fn load_unlocked(data_dir: &Path) -> Vec<TaskWidget> {
    let path = store_path(data_dir);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(_) => return Vec::new(),
    };
    match serde_json::from_str::<StoreFile>(&text) {
        Ok(f) => {
            let mut widgets = f.widgets;
            // 旧默认迁移：整页桌面日历早期创建为 layer=bottom（固定桌面），
            // 导致默认的靠右贴边自动隐藏不生效。未手动摆过位置（x/y 为空）的
            // 旧默认整页窗统一改为 top 层级以启用靠右自动贴边。
            let mut changed = false;
            for w in &mut widgets {
                if w.view == "page"
                    && w.layer == "bottom"
                    && w.edge_hide
                    && w.edge_side.as_deref() == Some("right")
                    && w.x.is_none()
                    && w.y.is_none()
                {
                    w.layer = "top".into();
                    changed = true;
                }
            }
            if changed {
                let _ = save_unlocked(data_dir, &widgets);
            }
            widgets
        }
        Err(e) => {
            // 文件坏了不阻塞启动：当作没有便签，下次保存会覆盖
            log::warn!(
                "[task-widget] 配置解析失败，按空处理: {} ({})",
                path.display(),
                e
            );
            Vec::new()
        }
    }
}

fn save_unlocked(data_dir: &Path, widgets: &[TaskWidget]) -> Result<(), AppError> {
    let text = serde_json::to_string_pretty(&StoreFile {
        widgets: widgets.to_vec(),
    })
    .map_err(|e| AppError::Custom(format!("便签配置序列化失败: {}", e)))?;
    // 先写临时文件再 rename：写到一半断电不会留下半个 JSON
    let path = store_path(data_dir);
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// 加锁读-改-写；闭包返回 Err 时不落盘
fn modify<T>(
    data_dir: &Path,
    f: impl FnOnce(&mut Vec<TaskWidget>) -> Result<T, AppError>,
) -> Result<T, AppError> {
    let _guard = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut list = load_unlocked(data_dir);
    let out = f(&mut list)?;
    save_unlocked(data_dir, &list)?;
    Ok(out)
}

pub fn list(data_dir: &Path) -> Vec<TaskWidget> {
    let _guard = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    load_unlocked(data_dir)
}

pub fn get(data_dir: &Path, id: i64) -> Result<TaskWidget, AppError> {
    list(data_dir)
        .into_iter()
        .find(|w| w.id == id)
        .ok_or_else(|| AppError::NotFound(format!("便签 {} 不存在", id)))
}

// ─── 窗口 ───────────────────────────────────────

/// 这张便签固定贴靠的边：未开启贴边、未选择方向、或已固定在桌面（layer=bottom）时返回 None
pub fn edge_side_of(w: &TaskWidget) -> Option<super::task_widget_dock::Edge> {
    use super::task_widget_dock::Edge;
    if !w.edge_hide || w.layer == "bottom" {
        return None;
    }
    match w.edge_side.as_deref()? {
        "left" => Some(Edge::Left),
        "right" => Some(Edge::Right),
        "top" => Some(Edge::Top),
        "bottom" => Some(Edge::Bottom),
        _ => None,
    }
}

pub fn edge_hide_active(w: &TaskWidget) -> bool {
    edge_side_of(w).is_some()
}

/// 窗口实际生效的层级：开启贴边自动隐藏时强制置顶。
/// 否则便签缩在屏幕边缘时会被前台应用窗口盖住，鼠标靠到边缘也呼不出来；
/// 固定在桌面（layer=bottom）时贴边隐藏不生效，仍保持贴底。
pub fn effective_layer(w: &TaskWidget) -> &str {
    if edge_hide_active(w) {
        "top"
    } else {
        w.layer.as_str()
    }
}

pub fn label_of(id: i64) -> String {
    format!("{}{}", LABEL_PREFIX, id)
}

fn screen_rects(app: &AppHandle) -> Vec<Rect> {
    app.available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|m| {
            let sf = m.scale_factor();
            let p = m.position().to_logical::<f64>(sf);
            let s = m.size().to_logical::<f64>(sf);
            (p.x, p.y, s.width, s.height)
        })
        .collect()
}

fn primary_rect(app: &AppHandle) -> Option<Rect> {
    let m = app.primary_monitor().ok().flatten()?;
    let sf = m.scale_factor();
    let p = m.position().to_logical::<f64>(sf);
    let s = m.size().to_logical::<f64>(sf);
    Some((p.x, p.y, s.width, s.height))
}

fn resolve_position(app: &AppHandle, w: &TaskWidget, ordinal: usize) -> Option<(f64, f64)> {
    if let (Some(x), Some(y)) = (w.x, w.y) {
        if title_bar_visible(x, y, &screen_rects(app)) {
            return Some((x, y));
        }
        log::info!("[task-widget] 便签 {} 的位置不在任何屏幕内，挪回主屏", w.id);
    }
    primary_rect(app).map(|r| default_position(r, w.width, ordinal))
}

/// 切换层级。分两步、中间隔一小段时间：
///
/// 实测（tao 0.37 / Windows）：同一批里先清「贴桌面」、紧接着设「置顶」，有时置顶不生效，
/// 窗口还压在最底层。tao 的这两个开关都是 `SetWindowPos(SWP_ASYNCWINDOWPOS)` 异步投递，
/// 再加上贴桌面靠 `WM_WINDOWPOSCHANGING` 把 Z 序强行改成 HWND_BOTTOM，挨着发时处理顺序不稳定。
/// 先把两个标志都清掉、等它们落定，再设目标层级，验收里反复切换都稳定。
fn apply_layer(win: &tauri::WebviewWindow, layer: &str) {
    let _ = win.set_always_on_bottom(false);
    let _ = win.set_always_on_top(false);
    let win = win.clone();
    let layer = layer.to_string();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(250));
        match layer.as_str() {
            "top" => {
                let _ = win.set_always_on_top(true);
            }
            "bottom" => {
                let _ = win.set_always_on_bottom(true);
            }
            // 从「贴桌面」切回普通时，窗口还压在所有窗口最下面（HWND_NOTOPMOST 对本来就不是
            // 置顶的窗口不起作用），用户会以为便签没了 —— 提到普通窗口的最上面。
            // 不用 set_focus：Windows 不让后台进程抢前台（托盘 / 主窗口里改层级时便签不在前台），
            // 实测会提不上来。先置顶再取消置顶：取消置顶的窗口会排到所有普通窗口最前面，且不抢焦点。
            _ => {
                let _ = win.set_always_on_top(true);
                std::thread::sleep(std::time::Duration::from_millis(150));
                let _ = win.set_always_on_top(false);
            }
        }
    });
}

/// 打开（或前置）某张便签的窗口。`ordinal` 只用于没摆过位置时错开默认位置。
fn open_window(
    app: &AppHandle,
    w: &TaskWidget,
    ordinal: usize,
    focus: bool,
) -> Result<(), AppError> {
    let label = label_of(w.id);
    super::task_widget_dock::configure(app, w.id, edge_side_of(w));
    if let Some(win) = app.get_webview_window(&label) {
        let _ = win.unminimize();
        let _ = win.show();
        if focus {
            let _ = win.set_focus();
        }
        return Ok(());
    }

    let is_page = w.view == "page";
    let url = if is_page {
        format!("index.html#/task-page-widget/{}", w.id)
    } else {
        format!("index.html#/task-widget/{}", w.id)
    };
    let (min_w, min_h) = if is_page {
        (PAGE_MIN_W, PAGE_MIN_H)
    } else {
        (MIN_W, MIN_H)
    };
    let mut builder = WebviewWindowBuilder::new(app, &label, WebviewUrl::App(url.into()))
        .title(if is_page { "待办" } else { "待办便签" })
        .inner_size(w.width.max(min_w), w.height.max(min_h))
        .min_inner_size(min_w, min_h)
        .resizable(true)
        // 不给最大化 / 最小化：便签就是一张小纸，最小化后又不进任务栏，等于找不回来
        .maximizable(false)
        .minimizable(false)
        .decorations(false)
        .shadow(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        // 透明度由前端 CSS opacity 控制，窗口需透明底才能透出桌面
        .transparent(true)
        // 整页便签内是完整待办页（日历拖拽等用 HTML5 DnD），不能被系统文件拖入拦截
        .disable_drag_drop_handler();
    if let Some((x, y)) = resolve_position(app, w, ordinal) {
        builder = builder.position(x, y);
    }
    builder = match effective_layer(w) {
        "top" => builder.always_on_top(true),
        "bottom" => builder.always_on_bottom(true),
        _ => builder,
    };

    #[cfg(debug_assertions)]
    let builder = builder.devtools(true);

    builder
        .build()
        .map_err(|e| AppError::Custom(format!("便签窗口创建失败: {}", e)))?;
    Ok(())
}

/// 贴一个列表到桌面。同一个列表已经贴过就复用那张（重新显示并前置），不重复创建。
pub fn create(
    app: &AppHandle,
    data_dir: &Path,
    view: &str,
    category_id: Option<i64>,
    color: Option<String>,
    page: Option<TaskWidgetPage>,
) -> Result<TaskWidget, AppError> {
    let category_id = if view == "category" {
        category_id
    } else {
        None
    };
    check_view(view, category_id)?;
    let page = if view == "page" {
        let p = page.ok_or_else(|| AppError::InvalidInput("整页便签需要页面状态".into()))?;
        Some(normalize_page(p)?)
    } else {
        None
    };
    if let Some(c) = &color {
        check_one_of("颜色", c, COLORS)?;
    }

    let (widget, ordinal) = modify(data_dir, |list| {
        if let Some(i) = find_same(list, view, category_id, page.as_ref()) {
            list[i].visible = true;
            if let Some(c) = &color {
                list[i].color = c.clone();
            }
            return Ok((list[i].clone(), i));
        }
        let shown = list.iter().filter(|w| w.visible).count();
        if shown >= MAX_WIDGETS {
            return Err(AppError::InvalidInput(format!(
                "最多同时贴 {} 张便签，先关掉一张再贴",
                MAX_WIDGETS
            )));
        }
        let is_page = view == "page";
        let (width, height) = if is_page {
            (PAGE_DEFAULT_W, PAGE_DEFAULT_H)
        } else {
            (DEFAULT_W, DEFAULT_H)
        };
        let w = TaskWidget {
            id: next_id(list),
            view: view.to_string(),
            category_id,
            color: color.clone().unwrap_or_else(|| "yellow".into()),
            // 整页待办窗默认层级用 top（配合贴边自动隐藏；底层 bottom 会让贴边失效）；
            // 轻量便签默认贴桌面
            layer: if is_page { "top".into() } else { "bottom".into() },
            x: None,
            y: None,
            width,
            height,
            visible: true,
            show_done: true,
            // 整页待办窗默认靠右贴边（自动隐藏）；轻量便签不贴边
            edge_hide: is_page,
            edge_side: if is_page { Some("right".into()) } else { None },
            style: if is_page { "glass".into() } else { "classic".into() },
            theme: default_theme(),
            // 整页待办窗默认 50% 透明；轻量便签保持不透明
            opacity: if is_page { 0.5 } else { OPACITY_MAX },
            // 整页待办窗默认按内容自动调整大小
            auto_size: is_page,
            full_height: false,
            page,
        };
        list.push(w.clone());
        Ok((w, list.len() - 1))
    })?;

    open_window(app, &widget, ordinal, true)?;
    Ok(widget)
}

/// 改设置；层级立即作用到窗口
pub fn update(
    app: &AppHandle,
    data_dir: &Path,
    id: i64,
    patch: TaskWidgetPatch,
) -> Result<TaskWidget, AppError> {
    let widget = modify(data_dir, |list| {
        let w = list
            .iter_mut()
            .find(|w| w.id == id)
            .ok_or_else(|| AppError::NotFound(format!("便签 {} 不存在", id)))?;
        apply_patch(w, patch)?;
        Ok(w.clone())
    })?;
    if let Some(win) = app.get_webview_window(&label_of(id)) {
        apply_layer(&win, effective_layer(&widget));
    }
    super::task_widget_dock::configure(app, id, edge_side_of(&widget));
    Ok(widget)
}

/// 前端拖动 / 改大小后防抖回写
pub fn save_bounds(
    data_dir: &Path,
    id: i64,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Result<(), AppError> {
    if !(x.is_finite() && y.is_finite() && width.is_finite() && height.is_finite()) {
        return Err(AppError::InvalidInput("便签位置参数无效".into()));
    }
    modify(data_dir, |list| {
        if let Some(w) = list.iter_mut().find(|w| w.id == id) {
            w.x = Some(x);
            w.y = Some(y);
            w.width = width.max(MIN_W);
            w.height = height.max(MIN_H);
        }
        Ok(())
    })
}

/// 调整尺寸后重新摆放窗口并回写位置（物理像素口径的 work + scale）：
/// - 贴边收起中：保持收起位置（按新尺寸重算，展开位置同步更新），不能把窗口拉回屏幕内；
/// - 否则把超出工作区的部分夹回工作区内。
fn settle_after_resize(
    win: &tauri::WebviewWindow,
    id: i64,
    work: (i32, i32, i32, i32),
    scale: f64,
    data_dir: &Path,
) -> Result<(), AppError> {
    let (Ok(pos), Ok(size)) = (win.outer_position(), win.outer_size()) else {
        return Ok(());
    };
    let rect = (pos.x, pos.y, size.width as i32, size.height as i32);
    let target = match super::task_widget_dock::reflow_hidden(id, rect) {
        Some(hidden) => hidden,
        None => {
            let (wx, wy, ww, wh) = work;
            (
                pos.x.min(wx + ww - rect.2).max(wx),
                pos.y.min(wy + wh - rect.3).max(wy),
            )
        }
    };
    if target != (pos.x, pos.y) {
        let _ = win.set_position(tauri::PhysicalPosition::new(target.0, target.1));
    }
    // 收起中存展开位置（reflow_hidden 已刷新），否则存实际位置
    let (x, y) = super::task_widget_dock::shown_pos_if_hidden(id)
        .unwrap_or((target.0 as f64 / scale, target.1 as f64 / scale));
    save_bounds(
        data_dir,
        id,
        x,
        y,
        size.width as f64 / scale,
        size.height as f64 / scale,
    )
}

/// 按内容所需逻辑尺寸自动调整窗口大小：限制在当前显示器工作区内，并尽量保持窗口可见。
/// 返回实际应用的逻辑宽高。
pub fn auto_size_window(
    app: &AppHandle,
    data_dir: &Path,
    id: i64,
    width: f64,
    height: f64,
) -> Result<(f64, f64), AppError> {
    if !(width.is_finite() && height.is_finite()) {
        return Err(AppError::InvalidInput("窗口尺寸参数无效".into()));
    }
    let win = app
        .get_webview_window(&label_of(id))
        .ok_or_else(|| AppError::NotFound(format!("便签窗口 {} 不存在", id)))?;
    let monitor = win.current_monitor().ok().flatten();
    let (work, scale) = match &monitor {
        Some(m) => (m.work_area(), m.scale_factor().max(0.5)),
        None => {
            return Err(AppError::Custom("无法获取当前显示器信息".into()));
        }
    };
    // 屏幕工作区上限内留 16px 边距
    let max_w = (work.size.width as f64 / scale - 16.0).max(320.0);
    let max_h = (work.size.height as f64 / scale - 16.0).max(200.0);
    let w = width.clamp(320.0, max_w);
    let h = height.clamp(220.0, max_h);
    win.set_size(tauri::Size::Logical(tauri::LogicalSize::new(w, h)))
        .map_err(|e| AppError::Custom(format!("设置窗口大小失败: {}", e)))?;
    settle_after_resize(
        &win,
        id,
        (
            work.position.x,
            work.position.y,
            work.size.width as i32,
            work.size.height as i32,
        ),
        scale,
        data_dir,
    )?;
    Ok((w, h))
}

/// 满高：窗口高度铺满当前显示器工作区，宽度保持当前值（限制在工作区内），顶边对齐工作区顶部。
pub fn full_height_window(app: &AppHandle, data_dir: &Path, id: i64) -> Result<(), AppError> {
    let win = app
        .get_webview_window(&label_of(id))
        .ok_or_else(|| AppError::NotFound(format!("便签窗口 {} 不存在", id)))?;
    let monitor = win
        .current_monitor()
        .ok()
        .flatten()
        .ok_or_else(|| AppError::Custom("无法获取当前显示器信息".into()))?;
    let work = monitor.work_area();
    let scale = monitor.scale_factor().max(0.5);
    let max_w = (work.size.width as f64 / scale).max(320.0);
    let cur_w = win
        .outer_size()
        .map(|s| s.width as f64 / scale)
        .unwrap_or(PAGE_DEFAULT_W);
    let w = cur_w.clamp(320.0, max_w);
    let h = (work.size.height as f64 / scale).max(220.0);
    win.set_size(tauri::Size::Logical(tauri::LogicalSize::new(w, h)))
        .map_err(|e| AppError::Custom(format!("设置窗口大小失败: {}", e)))?;
    settle_after_resize(
        &win,
        id,
        (
            work.position.x,
            work.position.y,
            work.size.width as i32,
            work.size.height as i32,
        ),
        scale,
        data_dir,
    )
}

/// ✕：关窗口、记下不再显示；配置保留，下次贴同一个列表时复用位置和颜色
pub fn close(app: &AppHandle, data_dir: &Path, id: i64) -> Result<(), AppError> {
    modify(data_dir, |list| {
        if let Some(w) = list.iter_mut().find(|w| w.id == id) {
            w.visible = false;
        }
        Ok(())
    })?;
    super::task_widget_dock::forget(id);
    if let Some(win) = app.get_webview_window(&label_of(id)) {
        let _ = win.destroy();
    }
    Ok(())
}

/// 当前有没有便签窗口正显示着
fn any_shown(app: &AppHandle) -> bool {
    app.webview_windows()
        .iter()
        .any(|(label, win)| label.starts_with(LABEL_PREFIX) && win.is_visible().unwrap_or(false))
}

/// 打开所有「没被 ✕ 掉」的便签。`focus` = 是否前置（启动恢复时不抢焦点）。
pub fn open_all(app: &AppHandle, data_dir: &Path, focus: bool) {
    for (i, w) in list(data_dir).iter().enumerate().filter(|(_, w)| w.visible) {
        if let Err(e) = open_window(app, w, i, focus) {
            log::warn!("[task-widget] 恢复便签 {} 失败: {}", w.id, e);
        }
    }
}

/// 托盘 / 快捷键：有便签显示着 → 全部收起（只藏窗口，不改配置）；
/// 否则全部打开；一张都没有 → 新建一张「今天」。返回操作后是否处于显示状态。
pub fn toggle_all(app: &AppHandle, data_dir: &Path) -> Result<bool, AppError> {
    if any_shown(app) {
        for (label, win) in app.webview_windows() {
            if label.starts_with(LABEL_PREFIX) {
                let _ = win.hide();
            }
        }
        return Ok(false);
    }
    if list(data_dir).iter().any(|w| w.visible) {
        open_all(app, data_dir, true);
    } else {
        create(app, data_dir, "today", None, None, None)?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widget(id: i64, view: &str, cat: Option<i64>) -> TaskWidget {
        TaskWidget {
            id,
            view: view.into(),
            category_id: cat,
            color: "yellow".into(),
            layer: "bottom".into(),
            x: None,
            y: None,
            width: DEFAULT_W,
            height: DEFAULT_H,
            visible: true,
            show_done: true,
            edge_hide: true,
            edge_side: None,
            style: "glass".into(),
            theme: "blue".into(),
            opacity: OPACITY_MAX,
            auto_size: false,
            full_height: false,
            page: None,
        }
    }

    #[test]
    fn same_list_is_reused() {
        let list = vec![widget(1, "today", None), widget(2, "category", Some(5))];
        assert_eq!(find_same(&list, "today", None, None), Some(0));
        assert_eq!(find_same(&list, "category", Some(5), None), Some(1));
        assert_eq!(
            find_same(&list, "category", Some(6), None),
            None,
            "不同分类是不同的便签"
        );
        assert_eq!(find_same(&list, "important", None, None), None);
        assert_eq!(next_id(&list), 3);
        assert_eq!(next_id(&[]), 1);
    }

    #[test]
    fn page_state_is_normalized_and_deduplicated() {
        let page = normalize_page(TaskWidgetPage {
            filters: vec!["week".into(), "today".into(), "today".into()],
            category: Some(" 3, 1,3 ".into()),
            project: Some("none".into()),
            archive: None,
            keyword: "  日志  ".into(),
            view_mode: "calendar".into(),
        });
        assert!(page.is_err(), "项目不接受 none");
        let page = normalize_page(TaskWidgetPage {
            filters: vec!["week".into(), "today".into(), "today".into()],
            category: Some(" 3, 1,3 ".into()),
            project: Some("2, 1".into()),
            archive: Some("done, todo".into()),
            keyword: "  日志  ".into(),
            view_mode: "unknown".into(),
        })
        .unwrap();
        assert_eq!(page.filters, vec!["today", "week"]);
        assert_eq!(page.category.as_deref(), Some("1,3"));
        assert_eq!(page.project.as_deref(), Some("1,2"));
        assert_eq!(page.archive.as_deref(), Some("done,todo"));
        assert_eq!(page.keyword, "日志");
        assert_eq!(page.view_mode, "list");

        let mut w = widget(1, "page", None);
        w.page = Some(page.clone());
        let list = vec![w];
        assert_eq!(find_same(&list, "page", None, Some(&page)), Some(0));
        let other = TaskWidgetPage {
            keyword: "别的内容".into(),
            ..page
        };
        assert_eq!(find_same(&list, "page", None, Some(&other)), None);
    }

    #[test]
    fn patch_validates_and_keeps_category_consistent() {
        let mut w = widget(1, "today", None);
        assert!(
            apply_patch(
                &mut w,
                TaskWidgetPatch {
                    view: Some("category".into()),
                    ..Default::default()
                }
            )
            .is_err(),
            "切到分类视图必须带分类"
        );
        apply_patch(
            &mut w,
            TaskWidgetPatch {
                view: Some("category".into()),
                category_id: Some(3),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!((w.view.as_str(), w.category_id), ("category", Some(3)));
        // 切回别的视图时清掉分类，免得 find_same 误判
        apply_patch(
            &mut w,
            TaskWidgetPatch {
                view: Some("important".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(w.category_id, None);
        assert!(apply_patch(
            &mut w,
            TaskWidgetPatch {
                color: Some("red".into()),
                ..Default::default()
            }
        )
        .is_err());
        assert!(apply_patch(
            &mut w,
            TaskWidgetPatch {
                layer: Some("float".into()),
                ..Default::default()
            }
        )
        .is_err());
        apply_patch(
            &mut w,
            TaskWidgetPatch {
                layer: Some("top".into()),
                show_done: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!((w.layer.as_str(), w.show_done), ("top", false));
        apply_patch(
            &mut w,
            TaskWidgetPatch {
                opacity: Some(-1.0),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(w.opacity, OPACITY_MIN);
        apply_patch(
            &mut w,
            TaskWidgetPatch {
                opacity: Some(f64::NAN),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(w.opacity, OPACITY_MAX);
    }

    #[test]
    fn edge_hide_is_disabled_when_pinned_to_desktop() {
        let mut w = widget(1, "today", None);
        assert!(!edge_hide_active(&w), "只开 edge_hide 未选方向不生效");
        w.edge_side = Some("right".into());
        w.layer = "bottom".into();
        assert!(!edge_hide_active(&w), "固定在桌面时不贴边隐藏");
        w.layer = "normal".into();
        assert!(edge_hide_active(&w));
        w.layer = "top".into();
        assert!(edge_hide_active(&w));
        w.edge_hide = false;
        assert!(!edge_hide_active(&w));
    }

    #[test]
    fn edge_hide_forces_top_layer() {
        let mut w = widget(1, "today", None);
        w.layer = "normal".into();
        assert_eq!(effective_layer(&w), "normal", "未开启贴边时遵循用户层级");
        w.edge_side = Some("right".into());
        assert_eq!(effective_layer(&w), "top", "开启贴边隐藏后应强制置顶");
        w.layer = "bottom".into();
        assert_eq!(
            effective_layer(&w),
            "bottom",
            "固定在桌面时贴边隐藏不生效，仍贴底"
        );
    }

    #[test]
    fn off_screen_position_is_detected() {
        let screens = [(0.0, 0.0, 1920.0, 1080.0), (1920.0, 0.0, 1280.0, 1024.0)];
        assert!(title_bar_visible(100.0, 100.0, &screens));
        assert!(title_bar_visible(2000.0, 500.0, &screens), "副屏上");
        assert!(
            !title_bar_visible(3500.0, 100.0, &screens),
            "副屏拔掉后的旧坐标"
        );
        assert!(
            !title_bar_visible(100.0, -300.0, &screens),
            "标题栏在屏幕上方外面"
        );
        assert!(
            !title_bar_visible(100.0, 1075.0, &screens),
            "标题栏在屏幕下沿外面"
        );
    }

    #[test]
    fn default_positions_are_staggered() {
        let screen = (0.0, 0.0, 1920.0, 1080.0);
        let a = default_position(screen, 300.0, 0);
        let b = default_position(screen, 300.0, 1);
        assert_eq!(a, (1580.0, 60.0));
        assert_ne!(a, b);
    }

    #[test]
    fn store_round_trip_and_bad_file() {
        let dir = std::env::temp_dir().join(format!("kb-task-widget-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(list(&dir).is_empty(), "没有文件 = 没有便签");

        modify(&dir, |l| {
            l.push(widget(1, "today", None));
            Ok(())
        })
        .unwrap();
        save_bounds(&dir, 1, 10.0, 20.0, 100.0, 50.0).unwrap();
        let w = get(&dir, 1).unwrap();
        assert_eq!((w.x, w.y), (Some(10.0), Some(20.0)));
        assert_eq!(
            (w.width, w.height),
            (MIN_W, MIN_H),
            "小于最小尺寸时抬到最小"
        );

        std::fs::write(store_path(&dir), "{ not json").unwrap();
        assert!(list(&dir).is_empty(), "坏文件不报错，按空处理");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
