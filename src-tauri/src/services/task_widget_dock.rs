//! 待办便签「贴边自动隐藏」（像 QQ 主面板那样）：对开启贴边隐藏且未固定在桌面的便签生效；
//! 开启时窗口层级会被强制置顶（见 task_widget::effective_layer），否则缩在边缘时会被前台应用盖住。
//!
//! 行为：
//! - 选中的边由配置固定（`edge_side`）：窗口始终吸附在选中的那条边（另一方向夹在工作区内）
//! - 鼠标离开便签超过 `HIDE_DELAY` → 缩进屏幕外，只露 `STRIP_LOGICAL` 宽的一条
//! - 鼠标碰到露在屏幕内的那条 → 立即滑出；窗口被外部逻辑（自动调整大小等）挪动时，
//!   每一拍按当前尺寸/位置纠回收起状态，不会停在外面也不误触发滑出
//! - 便签里正在输入 / 开着设置面板（前端报 busy）时不收起，免得打字打到一半窗口跑了
//!
//! ## 为什么在 Rust 侧轮询而不是前端
//! 便签缩进屏幕外后大半个窗口不可见，WebView2 / WKWebView 会按「被遮挡」节流定时器和鼠标事件，
//! 而且露出的几像素正好是无边框窗口的缩放热区，鼠标事件不一定进得了网页。
//! 这里一个后台线程每 100ms 读一次光标和窗口位置，跟网页状态无关，最稳。
//!
//! ## 线程与锁
//! 状态表 `DOCKS` 只在纯计算时短暂加锁；查询显示器、`set_position` 都在锁外做。
//! 托盘菜单（主线程）会调 `configure`，而 tauri 的部分窗口 API 要派发到主线程同步等待，
//! 拿着锁去调它们会和主线程互等死锁。
//!
//! 坐标一律物理像素（光标、窗口、显示器都是物理像素，免得多屏不同缩放时来回换算出错）。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager, PhysicalPosition};

use super::task_widget::LABEL_PREFIX;

/// 离边缘多近算「拖到边上」（逻辑像素）
const SNAP_LOGICAL: f64 = 20.0;
/// 收起后露出的宽度（逻辑像素）。屏幕边缘鼠标会被挡住，几像素就够碰到
const STRIP_LOGICAL: f64 = 5.0;
/// 判断鼠标是否还在便签上时，往外放宽的余量（逻辑像素）：贴着边框移动别误收
const HOVER_MARGIN_LOGICAL: f64 = 6.0;
/// 鼠标离开多久后收起
const HIDE_DELAY: Duration = Duration::from_millis(600);
/// 位置多久不变才算「拖完了」，再判断要不要贴边
const SETTLE: Duration = Duration::from_millis(450);
/// 自己挪窗口后，这段时间里的位置变化不算用户拖动
const IGNORE_AFTER_SET: Duration = Duration::from_millis(400);
const TICK: Duration = Duration::from_millis(100);
const IDLE_TICK: Duration = Duration::from_millis(400);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

/// 物理像素矩形：x, y, w, h
pub type IRect = (i32, i32, i32, i32);

// ─── 纯逻辑（可单测）─────────────────────────────

fn contains(r: IRect, px: i32, py: i32) -> bool {
    px >= r.0 && px < r.0 + r.2 && py >= r.1 && py < r.1 + r.3
}

fn center(r: IRect) -> (i32, i32) {
    (r.0 + r.2 / 2, r.1 + r.3 / 2)
}

/// 窗口所在的显示器：中心点落在哪块就是哪块；都不在（跨屏 / 半出屏）取重叠面积最大的
pub fn monitor_of(win: IRect, monitors: &[IRect]) -> Option<usize> {
    let (cx, cy) = center(win);
    if let Some(i) = monitors.iter().position(|&m| contains(m, cx, cy)) {
        return Some(i);
    }
    let overlap = |m: IRect| {
        let w = (win.0 + win.2).min(m.0 + m.2) - win.0.max(m.0);
        let h = (win.1 + win.3).min(m.1 + m.3) - win.1.max(m.1);
        if w > 0 && h > 0 {
            w as i64 * h as i64
        } else {
            0
        }
    };
    monitors
        .iter()
        .enumerate()
        .map(|(i, &m)| (i, overlap(m)))
        .filter(|&(_, a)| a > 0)
        .max_by_key(|&(_, a)| a)
        .map(|(i, _)| i)
}

/// 便签是否贴在某条屏幕边缘上。
///
/// - `work`：所在显示器的工作区（去掉任务栏）
/// - `others`：**其它**显示器的整块矩形；边缘外侧紧挨着别的屏幕时不算边缘
/// - `snap`：离边缘多近算贴上（物理像素），窗口超出边缘也算
///
/// 同时靠近两条边（角落）时取更近的那条。
pub fn detect_edge(win: IRect, work: IRect, others: &[IRect], snap: i32) -> Option<Edge> {
    let (wx, wy, ww, _) = win;
    let (ax, ay, aw, _) = work;
    let (cx, cy) = center(win);
    let mut best: Option<(Edge, i32)> = None;
    let mut consider = |edge: Edge, dist: i32, probe: (i32, i32)| {
        if dist > snap {
            return;
        }
        if others.iter().any(|&m| contains(m, probe.0, probe.1)) {
            return;
        }
        if best.map_or(true, |(_, d)| dist < d) {
            best = Some((edge, dist));
        }
    };
    // dist 可能为负（窗口已经越过边缘），越过的也算贴上
    consider(Edge::Left, wx - ax, (ax - 2, cy));
    consider(Edge::Right, (ax + aw) - (wx + ww), (ax + aw + 1, cy));
    consider(Edge::Top, wy - ay, (cx, ay - 2));
    best.map(|(e, _)| e)
}

fn clamp_axis(v: i32, lo: i32, len: i32, size: i32) -> i32 {
    // 窗口比工作区还大时贴住起点
    v.min(lo + len - size).max(lo)
}

/// 贴边展开时的位置：紧贴边缘，另一个方向夹在工作区内
pub fn shown_pos(edge: Edge, win: IRect, work: IRect) -> (i32, i32) {
    let (wx, wy, ww, wh) = win;
    let (ax, ay, aw, ah) = work;
    match edge {
        Edge::Left => (ax, clamp_axis(wy, ay, ah, wh)),
        Edge::Right => (ax + aw - ww, clamp_axis(wy, ay, ah, wh)),
        Edge::Top => (clamp_axis(wx, ax, aw, ww), ay),
        Edge::Bottom => (clamp_axis(wx, ax, aw, ww), ay + ah - wh),
    }
}

/// 收起时的位置：缩到边缘外，只露 `strip` 物理像素
pub fn hidden_pos(edge: Edge, win: IRect, work: IRect, strip: i32) -> (i32, i32) {
    let (sx, sy) = shown_pos(edge, win, work);
    let (_, _, ww, wh) = win;
    let (ax, ay, aw, ah) = work;
    match edge {
        Edge::Left => (ax - ww + strip, sy),
        Edge::Right => (ax + aw - strip, sy),
        Edge::Top => (sx, ay - wh + strip),
        Edge::Bottom => (sx, ay + ah - strip),
    }
}

fn grow(r: IRect, m: i32) -> IRect {
    (r.0 - m, r.1 - m, r.2 + 2 * m, r.3 + 2 * m)
}

fn strip_px(scale: f64) -> i32 {
    ((STRIP_LOGICAL * scale).round() as i32).max(2)
}

/// 收起后真正露在屏幕（工作区）内的那一条（物理像素）。
/// 只看这一条：窗口伸到任务栏 / 屏幕外 / 相邻显示器里的部分不算「碰到」，
/// 否则鼠标在任务栏或别的屏上也会把窗口呼出来。
pub fn strip_rect(edge: Edge, win: IRect, work: IRect, strip: i32) -> IRect {
    let (wx, wy, ww, wh) = win;
    let (ax, ay, aw, ah) = work;
    match edge {
        Edge::Left => (ax, wy, strip, wh),
        Edge::Right => (ax + aw - strip, wy, strip, wh),
        Edge::Top => (wx, ay, ww, strip),
        Edge::Bottom => (wx, ay + ah - strip, ww, strip),
    }
}

// ─── 状态 ───────────────────────────────────────

#[derive(Debug)]
struct Dock {
    /// 选中的贴边方向；Some = 启用并固定贴在该边，None = 关闭
    side: Option<Edge>,
    /// 前端报的「正在输入 / 开着设置」
    busy: bool,
    /// 当前所在显示器的工作区和缩放
    work: IRect,
    scale: f64,
    hidden: bool,
    /// 展开时的位置：收起后恢复用、保存位置时代替收起后的坐标
    shown_at: (i32, i32),
    outside_since: Option<Instant>,
    ignore_until: Instant,
}

impl Dock {
    fn new(side: Option<Edge>) -> Self {
        let now = Instant::now();
        Dock {
            side,
            busy: false,
            work: (0, 0, 0, 0),
            scale: 1.0,
            hidden: false,
            shown_at: (0, 0),
            outside_since: None,
            ignore_until: now,
        }
    }

    fn undock(&mut self) {
        self.hidden = false;
        self.outside_since = None;
    }
}

static DOCKS: Mutex<Option<HashMap<i64, Dock>>> = Mutex::new(None);
static WATCHER_STARTED: AtomicBool = AtomicBool::new(false);

fn with_docks<T>(f: impl FnOnce(&mut HashMap<i64, Dock>) -> T) -> T {
    let mut g = DOCKS.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(HashMap::new))
}

/// 建窗 / 改设置时调用：设置这张便签固定贴在哪一边（None = 关闭）。
/// 关闭时如果正缩着，下一拍会滑出来；切换方向时下一拍会贴到新边。
pub fn configure(app: &AppHandle, id: i64, side: Option<Edge>) {
    with_docks(|m| {
        let d = m.entry(id).or_insert_with(|| Dock::new(side));
        if d.side != side {
            d.side = side;
            d.outside_since = None;
            if side.is_some() {
                // 换到另一条边：放弃隐藏态，下一拍重新贴到新边
                d.hidden = false;
                d.ignore_until = Instant::now();
            }
        }
    });
    ensure_watcher(app);
}

/// 前端：开始 / 结束输入、打开 / 关上设置面板
pub fn set_busy(id: i64, busy: bool) {
    with_docks(|m| {
        if let Some(d) = m.get_mut(&id) {
            d.busy = busy;
            if busy {
                d.outside_since = None;
            }
        }
    });
}

/// 便签关掉了
pub fn forget(id: i64) {
    with_docks(|m| {
        m.remove(&id);
    });
}

/// 正缩在边缘外时返回展开位置（逻辑像素），保存位置时用它代替屏幕外的坐标
pub fn shown_pos_if_hidden(id: i64) -> Option<(f64, f64)> {
    with_docks(|m| {
        m.get(&id).filter(|d| d.hidden).map(|d| {
            (
                d.shown_at.0 as f64 / d.scale,
                d.shown_at.1 as f64 / d.scale,
            )
        })
    })
}

/// 窗口被外部逻辑（自动调整大小 / 满高）改了尺寸后调用：若当前正收起，
/// 按新矩形重算展开 / 收起位置并返回应保持的收起位置（物理像素）；
/// 返回 None 表示未启用贴边或处于展开状态，由调用方按普通窗口处理（夹回工作区）。
pub fn reflow_hidden(id: i64, win: IRect) -> Option<(i32, i32)> {
    with_docks(|m| {
        let d = m.get_mut(&id)?;
        let side = d.side?;
        if !d.hidden {
            return None;
        }
        d.shown_at = shown_pos(side, win, d.work);
        d.outside_since = None;
        d.ignore_until = Instant::now() + IGNORE_AFTER_SET;
        Some(hidden_pos(side, win, d.work, strip_px(d.scale)))
    })
}

// ─── 后台轮询 ───────────────────────────────────

fn ensure_watcher(app: &AppHandle) {
    if WATCHER_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::Builder::new()
        .name("task-widget-dock".into())
        .spawn(move || loop {
            let busy = tick(&app);
            std::thread::sleep(if busy { TICK } else { IDLE_TICK });
        })
        .map_err(|e| log::warn!("[task-widget] 贴边隐藏线程启动失败: {}", e))
        .ok();
}

/// 一次窗口采样（锁外取到的数据）
struct Sample {
    id: i64,
    win: tauri::WebviewWindow,
    rect: IRect,
}

/// 一拍要做的窗口动作（锁外执行）
enum Action {
    Move(tauri::WebviewWindow, (i32, i32)),
}

fn monitor_rects(app: &AppHandle) -> Vec<(IRect, IRect, f64)> {
    app.available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|m| {
            let p = m.position();
            let s = m.size();
            let wa = m.work_area();
            (
                (p.x, p.y, s.width as i32, s.height as i32),
                (
                    wa.position.x,
                    wa.position.y,
                    wa.size.width as i32,
                    wa.size.height as i32,
                ),
                m.scale_factor(),
            )
        })
        .collect()
}

/// 返回这一拍是否有启用贴边的便签（决定下一拍睡多久）
fn tick(app: &AppHandle) -> bool {
    let enabled_ids: Vec<i64> = with_docks(|m| {
        m.iter()
            .filter(|(_, d)| d.side.is_some() || d.hidden)
            .map(|(id, _)| *id)
            .collect()
    });
    if enabled_ids.is_empty() {
        return false;
    }

    // ── 锁外采样 ──
    let mut samples = Vec::new();
    for id in enabled_ids {
        let label = format!("{}{}", LABEL_PREFIX, id);
        let Some(win) = app.get_webview_window(&label) else {
            continue;
        };
        if !win.is_visible().unwrap_or(false) {
            continue;
        }
        let (Ok(p), Ok(s)) = (win.outer_position(), win.outer_size()) else {
            continue;
        };
        samples.push(Sample {
            id,
            win,
            rect: (p.x, p.y, s.width as i32, s.height as i32),
        });
    }
    if samples.is_empty() {
        return true;
    }
    let Ok(cursor) = app.cursor_position() else {
        return true;
    };
    let (cx, cy) = (cursor.x.round() as i32, cursor.y.round() as i32);
    // 固定贴边需要工作区来贴合/夹紧，只在本拍有启用项时查询
    let mons = monitor_rects(app);
    let fulls: Vec<IRect> = mons.iter().map(|m| m.0).collect();

    let now = Instant::now();
    let mut actions = Vec::new();
    for s in samples {
        let action = with_docks(|m| {
            let d = m.get_mut(&s.id)?;

            // 关闭贴边隐藏：缩着的先滑出来
            let Some(side) = d.side else {
                if d.hidden {
                    let to = d.shown_at;
                    d.undock();
                    d.ignore_until = now + IGNORE_AFTER_SET;
                    return Some(Action::Move(s.win.clone(), to));
                }
                d.undock();
                return None;
            };

            let i = monitor_of(s.rect, &fulls)?;
            let (_, work, scale) = mons[i];
            d.work = work;
            d.scale = scale;

            if now < d.ignore_until {
                return None;
            }
            let strip = strip_px(scale);
            if d.hidden {
                // 按当前矩形重算展开 / 收起位置：尺寸可能变了（自动调整大小等），
                // 或者窗口被外部逻辑挪回了屏幕内，统一在这里校正回收起状态
                let shown = shown_pos(side, s.rect, work);
                d.shown_at = shown;
                let want = hidden_pos(side, s.rect, work, strip);
                if want != (s.rect.0, s.rect.1) {
                    d.ignore_until = now + IGNORE_AFTER_SET;
                    return Some(Action::Move(s.win.clone(), want));
                }
                // 只认露在屏幕内的那一条 → 滑出
                if contains(strip_rect(side, s.rect, work, strip), cx, cy) {
                    d.hidden = false;
                    d.outside_since = None;
                    d.ignore_until = now + IGNORE_AFTER_SET;
                    return Some(Action::Move(s.win.clone(), shown));
                }
                return None;
            }

            // 无需拖动：窗口始终吸附在选中的那条边（另一方向夹在工作区内）
            let shown = shown_pos(side, s.rect, work);
            d.shown_at = shown;
            if shown != (s.rect.0, s.rect.1) {
                d.outside_since = None;
                d.ignore_until = now + IGNORE_AFTER_SET;
                return Some(Action::Move(s.win.clone(), shown));
            }

            let margin = (HOVER_MARGIN_LOGICAL * d.scale).round() as i32;
            if d.busy || contains(grow(s.rect, margin), cx, cy) {
                d.outside_since = None;
                return None;
            }
            let since = *d.outside_since.get_or_insert(now);
            if now - since < HIDE_DELAY {
                return None;
            }
            let to = hidden_pos(side, s.rect, work, strip);
            d.shown_at = (s.rect.0, s.rect.1);
            d.hidden = true;
            d.outside_since = None;
            d.ignore_until = now + IGNORE_AFTER_SET;
            Some(Action::Move(s.win.clone(), to))
        });
        if let Some(a) = action {
            actions.push(a);
        }
    }

    // ── 锁外执行 ──
    for a in actions {
        match a {
            Action::Move(win, (x, y)) => {
                let _ = win.set_position(PhysicalPosition::new(x, y));
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: IRect = (0, 0, 1920, 1040); // 下面 40 是任务栏

    #[test]
    fn detects_left_right_top_but_not_middle() {
        let w = |x, y| (x, y, 300, 380);
        assert_eq!(detect_edge(w(5, 300), WORK, &[], 20), Some(Edge::Left));
        assert_eq!(detect_edge(w(-50, 300), WORK, &[], 20), Some(Edge::Left), "越过边缘也算");
        assert_eq!(detect_edge(w(1920 - 300 - 10, 300), WORK, &[], 20), Some(Edge::Right));
        assert_eq!(detect_edge(w(800, 3), WORK, &[], 20), Some(Edge::Top));
        assert_eq!(detect_edge(w(800, 300), WORK, &[], 20), None);
        // 下边缘不做（任务栏）
        assert_eq!(detect_edge(w(800, 1040 - 380), WORK, &[], 20), None);
    }

    #[test]
    fn corner_picks_the_closer_edge() {
        assert_eq!(detect_edge((2, 15, 300, 380), WORK, &[], 20), Some(Edge::Left));
        assert_eq!(detect_edge((15, 2, 300, 380), WORK, &[], 20), Some(Edge::Top));
    }

    #[test]
    fn edge_shared_with_another_monitor_is_ignored() {
        // 右边紧挨着一块副屏：右边缘不算
        let right_screen = (1920, 0, 1280, 1024);
        let win = (1920 - 300 - 5, 300, 300, 380);
        assert_eq!(detect_edge(win, WORK, &[right_screen], 20), None);
        // 副屏在上方但没挡住左边：左边缘照常
        assert_eq!(
            detect_edge((3, 300, 300, 380), WORK, &[(0, -1080, 1920, 1080)], 20),
            Some(Edge::Left)
        );
        assert_eq!(
            detect_edge((800, 3, 300, 380), WORK, &[(0, -1080, 1920, 1080)], 20),
            None,
            "上方有副屏，上边缘不算"
        );
    }

    #[test]
    fn shown_and_hidden_positions() {
        let win = (7, 900, 300, 380);
        // 往上夹回工作区内
        assert_eq!(shown_pos(Edge::Left, win, WORK), (0, 1040 - 380));
        assert_eq!(hidden_pos(Edge::Left, win, WORK, 5), (-295, 1040 - 380));
        let win = (1610, 100, 300, 380);
        assert_eq!(shown_pos(Edge::Right, win, WORK), (1620, 100));
        assert_eq!(hidden_pos(Edge::Right, win, WORK, 5), (1915, 100));
        let win = (1800, 4, 300, 380);
        assert_eq!(shown_pos(Edge::Top, win, WORK), (1620, 0));
        assert_eq!(hidden_pos(Edge::Top, win, WORK, 5), (1620, -375));
        // 下边缘：贴工作区底部，收起时露出底部一条
        let win = (1700, 500, 300, 380);
        assert_eq!(shown_pos(Edge::Bottom, win, WORK), (1620, 660));
        assert_eq!(hidden_pos(Edge::Bottom, win, WORK, 5), (1620, 1035));
    }

    #[test]
    fn hidden_hover_only_matches_visible_strip() {
        // 左侧收起：窗口伸到屏幕外，只有贴边 5px 算碰到
        let hidden = (-295, 100, 300, 380);
        let strip = strip_rect(Edge::Left, hidden, WORK, 5);
        assert_eq!(strip, (0, 100, 5, 380));
        assert!(contains(strip, 2, 200));
        assert!(!contains(strip, 100, 200), "桌面中间不算");
        // 右侧收起
        let hidden = (1915, 100, 300, 380);
        let strip = strip_rect(Edge::Right, hidden, WORK, 5);
        assert_eq!(strip, (1915, 100, 5, 380));
        assert!(contains(strip, 1916, 200));
        assert!(!contains(strip, 1916 + 5, 200));
        // 下侧收起：伸到任务栏 / 屏幕外的部分不算
        let hidden = (700, 1035, 300, 380);
        let strip = strip_rect(Edge::Bottom, hidden, WORK, 5);
        assert_eq!(strip, (700, 1035, 300, 5));
        assert!(!contains(strip, 800, 1050), "任务栏上不算");
        assert!(!contains(strip, 800, 1100), "屏幕外不算");
        assert!(contains(strip, 800, 1037));
    }

    #[test]
    fn monitor_of_uses_center_then_overlap() {
        let mons = [(0, 0, 1920, 1080), (1920, 0, 1280, 1024)];
        assert_eq!(monitor_of((100, 100, 300, 380), &mons), Some(0));
        assert_eq!(monitor_of((2000, 100, 300, 380), &mons), Some(1));
        // 中心在屏幕外（收起状态）：按重叠
        assert_eq!(monitor_of((-295, 100, 300, 380), &mons), Some(0));
        assert_eq!(monitor_of((5000, 100, 300, 380), &mons), None);
    }
}
