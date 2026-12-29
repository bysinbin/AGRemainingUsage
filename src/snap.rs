use eframe::egui::{self, CornerRadius, Pos2, Rect, Vec2};
use serde::{Deserialize, Serialize};

pub const SNAP_THRESHOLD_PT: f32 = 36.0;
pub const UNDOCK_THRESHOLD_PT: f32 = 56.0;
pub const MAX_SNAP_MARGIN_PT: f32 = 24.0;
pub const RAIL_WIDTH_PT: f32 = 58.0;
pub const RAIL_MIN_HEIGHT_PT: f32 = 116.0;
pub const RAIL_ITEM_HEIGHT_PT: f32 = 56.0;
pub const RAIL_CHROME_HEIGHT_PT: f32 = 52.0;
pub const EXPANDED_MIN_SIZE: Vec2 = Vec2::new(280.0, 180.0);
pub const RAIL_MIN_SIZE: Vec2 = Vec2::new(52.0, 110.0);
const DEFAULT_CORNER_RADIUS: u8 = 14;
const RAIL_CORNER_RADIUS: u8 = 22;

/// Compute the slim vertical edge-rail dimensions for `bucket_count` stacked rings.
pub fn compute_rail_size(bucket_count: usize, max_height: Option<f32>) -> Vec2 {
    let items = bucket_count.max(1) as f32;
    let raw_h = (RAIL_CHROME_HEIGHT_PT + items * RAIL_ITEM_HEIGHT_PT).max(RAIL_MIN_HEIGHT_PT);
    let height = max_height
        .map(|mh| (mh - 24.0).max(RAIL_MIN_HEIGHT_PT))
        .map(|cap| raw_h.min(cap))
        .unwrap_or(raw_h);
    Vec2::new(RAIL_WIDTH_PT, height)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DockEdge {
    #[default]
    None,
    Left,
    Right,
}

/// Returns the taskbar-aware usable work area (in logical points) for the monitor containing
/// `outer_rect`. Falls back to `monitor_size` at origin `(0, 0)` if Win32 query fails or on
/// non-Windows platforms.
pub fn work_area_for_window(
    outer_rect: Option<Rect>,
    monitor_size: Option<Vec2>,
    pixels_per_point: f32,
) -> Option<Rect> {
    let ppp = pixels_per_point.max(0.5);

    #[cfg(windows)]
    {
        if let Some(work_area) = windows_monitor_work_area(outer_rect, ppp) {
            return Some(work_area);
        }
    }

    let _ = ppp;
    monitor_size.map(|ms| Rect::from_min_size(Pos2::ZERO, ms))
}

#[cfg(windows)]
fn windows_monitor_work_area(outer_rect: Option<Rect>, pixels_per_point: f32) -> Option<Rect> {
    const MONITOR_DEFAULTTONEAREST: u32 = 2;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct WinRect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    struct MonitorInfo {
        cb_size: u32,
        rc_monitor: WinRect,
        rc_work: WinRect,
        dw_flags: u32,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn MonitorFromPoint(pt: Point, dw_flags: u32) -> isize;
        fn GetMonitorInfoW(hmonitor: isize, lpmi: *mut MonitorInfo) -> i32;
    }

    let center_pt = outer_rect.map(|r| r.center()).unwrap_or(Pos2::ZERO);
    let phys_pt = Point {
        x: (center_pt.x * pixels_per_point).round() as i32,
        y: (center_pt.y * pixels_per_point).round() as i32,
    };

    unsafe {
        let hmon = MonitorFromPoint(phys_pt, MONITOR_DEFAULTTONEAREST);
        if hmon == 0 {
            return None;
        }
        let mut info = MonitorInfo {
            cb_size: core::mem::size_of::<MonitorInfo>() as u32,
            rc_monitor: WinRect::default(),
            rc_work: WinRect::default(),
            dw_flags: 0,
        };
        if GetMonitorInfoW(hmon, &mut info) == 0 {
            return None;
        }
        let r = info.rc_work;
        if r.right <= r.left || r.bottom <= r.top {
            return None;
        }
        Some(Rect::from_min_max(
            Pos2::new(r.left as f32 / pixels_per_point, r.top as f32 / pixels_per_point),
            Pos2::new(r.right as f32 / pixels_per_point, r.bottom as f32 / pixels_per_point),
        ))
    }
}

/// Compute the docked top-left outer position for `edge` using `target_size` (rather than the
/// pre-resize width/height), keeping `y` vertically centered around `current_rect` and clamped
/// inside `work_area` so the widget never slips behind the taskbar or outside the monitor.
pub fn compute_docked_position_for_size(
    edge: DockEdge,
    target_size: Vec2,
    current_rect: Rect,
    work_area: Rect,
    margin: f32,
) -> Option<Pos2> {
    let m = margin.clamp(0.0, MAX_SNAP_MARGIN_PT);
    let x = match edge {
        DockEdge::None => return None,
        DockEdge::Left => work_area.left() + m,
        DockEdge::Right => (work_area.right() - target_size.x - m).max(work_area.left()),
    };

    let min_y = work_area.top() + m;
    let max_y = (work_area.bottom() - target_size.y - m).max(min_y);
    let desired_y = if (target_size.y - current_rect.height()).abs() > 1.0 {
        current_rect.center().y - target_size.y * 0.5
    } else {
        current_rect.top()
    };
    let y = desired_y.clamp(min_y, max_y);

    Some(Pos2::new(x, y))
}

/// Compute the docked top-left outer position for `edge`, keeping `y` clamped within `work_area`
/// so the widget never slips behind the taskbar or outside the monitor.
#[cfg(test)]
pub fn compute_docked_position(
    edge: DockEdge,
    current_rect: Rect,
    work_area: Rect,
    margin: f32,
) -> Option<Pos2> {
    compute_docked_position_for_size(edge, current_rect.size(), current_rect, work_area, margin)
}

/// Detect whether `current_rect` is within `threshold` logical points of the left or right edge
/// of `work_area`.
pub fn detect_magnetic_edge(current_rect: Rect, work_area: Rect, threshold: f32) -> DockEdge {
    let dist_left = (current_rect.left() - work_area.left()).abs();
    let dist_right = (work_area.right() - current_rect.right()).abs();

    let near_left = current_rect.left() <= work_area.left() + threshold;
    let near_right = current_rect.right() >= work_area.right() - threshold;

    match (near_left, near_right) {
        (true, true) => {
            if dist_left <= dist_right {
                DockEdge::Left
            } else {
                DockEdge::Right
            }
        }
        (true, false) => DockEdge::Left,
        (false, true) => DockEdge::Right,
        (false, false) => DockEdge::None,
    }
}

/// Flatten the corners along the docked screen border when flush (`margin <= 1.0`).
/// Uses a generous half-pill radius when collapsed into the slim vertical edge rail.
pub fn hud_corner_radius(edge: DockEdge, margin: f32, is_rail: bool) -> CornerRadius {
    let r = if is_rail {
        RAIL_CORNER_RADIUS
    } else {
        DEFAULT_CORNER_RADIUS
    };
    if margin <= 1.0 {
        match edge {
            DockEdge::Left => CornerRadius {
                nw: 0,
                sw: 0,
                ne: r,
                se: r,
            },
            DockEdge::Right => CornerRadius {
                nw: r,
                sw: r,
                ne: 0,
                se: 0,
            },
            DockEdge::None => CornerRadius::same(DEFAULT_CORNER_RADIUS),
        }
    } else {
        CornerRadius::same(r)
    }
}

/// Small vector-painted helper returning the active dock edge indicator accent line rect, if flush.
pub fn edge_accent_line(outer_rect: Rect, edge: DockEdge, margin: f32) -> Option<[Pos2; 2]> {
    if margin > 1.0 {
        return None;
    }
    match edge {
        DockEdge::Left => Some([
            Pos2::new(outer_rect.left() + 1.0, outer_rect.top() + 1.0),
            Pos2::new(outer_rect.left() + 1.0, outer_rect.bottom() - 1.0),
        ]),
        DockEdge::Right => Some([
            Pos2::new(outer_rect.right() - 1.0, outer_rect.top() + 1.0),
            Pos2::new(outer_rect.right() - 1.0, outer_rect.bottom() - 1.0),
        ]),
        DockEdge::None => None,
    }
}

/// Disable Windows 10/11 DWM rectangular non-client shadow, corner rounding, border line, and
/// system backdrop on a transparent frameless HWND so only our anti-aliased rounded pill is visible.
pub fn configure_transparent_dwm_frame(cc: &eframe::CreationContext<'_>) {
    #[cfg(windows)]
    {
        use core::ffi::c_void;
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        const DWMWA_NCRENDERING_POLICY: u32 = 2;
        const DWMNCRP_DISABLED: u32 = 1;
        const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
        const DWMWCP_DONOTROUND: u32 = 1;
        const DWMWA_BORDER_COLOR: u32 = 34;
        const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
        const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
        const DWMSBT_NONE: u32 = 1;

        #[link(name = "dwmapi")]
        unsafe extern "system" {
            fn DwmSetWindowAttribute(
                hwnd: isize,
                dw_attribute: u32,
                pv_attribute: *const c_void,
                cb_attribute: u32,
            ) -> i32;
        }

        let Ok(handle) = cc.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return;
        };
        let hwnd = win32.hwnd.get();

        let attrs: [(u32, u32); 4] = [
            (DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED),
            (DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND),
            (DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE),
            (DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_NONE),
        ];

        unsafe {
            for (attr, value) in attrs {
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    attr,
                    (&value as *const u32).cast::<c_void>(),
                    core::mem::size_of::<u32>() as u32,
                );
            }
            install_frameless_nccalcsize_subclass(hwnd);
        }
    }

    #[cfg(not(windows))]
    let _ = cc;
}

#[cfg(windows)]
unsafe fn install_frameless_nccalcsize_subclass(hwnd: isize) {
    use core::sync::atomic::{AtomicIsize, Ordering};

    const GWLP_WNDPROC: i32 = -4;
    const GWL_EXSTYLE: i32 = -20;
    const WM_STYLECHANGING: u32 = 0x007C;
    const WM_NCCALCSIZE: u32 = 0x0083;
    const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
    const WS_EX_APPWINDOW: u32 = 0x0004_0000;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_FRAMECHANGED: u32 = 0x0020;

    #[repr(C)]
    struct StyleStruct {
        style_old: u32,
        style_new: u32,
    }

    static PREV_WNDPROC: AtomicIsize = AtomicIsize::new(0);

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
        fn SetWindowLongPtrW(hwnd: isize, index: i32, new_long: isize) -> isize;
        fn CallWindowProcW(
            prev_wnd_func: isize,
            hwnd: isize,
            msg: u32,
            wparam: usize,
            lparam: isize,
        ) -> isize;
        fn IsZoomed(hwnd: isize) -> i32;
        fn SetWindowPos(
            hwnd: isize,
            hwnd_insert_after: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
    }

    // Override winit's default `MARKER_UNDECORATED_SHADOW` `WM_NCCALCSIZE` quirk
    // (`top += 1; bottom += 1;`) and keep `WS_EX_TOOLWINDOW` sticky whenever winit
    // rewrites `GWL_EXSTYLE` (e.g. toggling `Visible`, `Resizable`, or `AlwaysOnTop`).
    unsafe extern "system" fn frameless_wndproc(
        hwnd: isize,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        if msg == WM_NCCALCSIZE && wparam != 0 && unsafe { IsZoomed(hwnd) } == 0 {
            return 0;
        }
        if msg == WM_STYLECHANGING && (wparam as i32) == GWL_EXSTYLE && lparam != 0 {
            unsafe {
                let s = &mut *(lparam as *mut StyleStruct);
                s.style_new = (s.style_new & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW;
            }
        }
        let prev = PREV_WNDPROC.load(Ordering::Acquire);
        if prev != 0 {
            unsafe { CallWindowProcW(prev, hwnd, msg, wparam, lparam) }
        } else {
            0
        }
    }

    if PREV_WNDPROC.load(Ordering::Acquire) != 0 {
        return;
    }

    let new_proc = frameless_wndproc as *const () as isize;
    unsafe {
        let prev = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, new_proc);
        if prev != 0 {
            PREV_WNDPROC.store(prev, Ordering::Release);
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let desired_ex_style = (ex_style & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW;
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, desired_ex_style as isize);
            let _ = SetWindowPos(
                hwnd,
                0,
                0,
                0,
                0,
                0,
                SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

// Keep `egui` import clean if future helpers expand.
#[allow(dead_code)]
fn _use_egui(_: &egui::Context) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h))
    }

    #[test]
    fn detect_magnetic_edge_primary_and_secondary_monitors() {
        let primary = rect(0.0, 0.0, 1920.0, 1032.0);
        assert_eq!(
            detect_magnetic_edge(rect(18.0, 100.0, 340.0, 390.0), primary, SNAP_THRESHOLD_PT),
            DockEdge::Left
        );
        assert_eq!(
            detect_magnetic_edge(rect(1555.0, 100.0, 340.0, 390.0), primary, SNAP_THRESHOLD_PT),
            DockEdge::Right
        );
        assert_eq!(
            detect_magnetic_edge(rect(600.0, 100.0, 340.0, 390.0), primary, SNAP_THRESHOLD_PT),
            DockEdge::None
        );

        // Secondary monitor to the right (x = 1920..3840).
        let right_mon = rect(1920.0, 0.0, 1920.0, 1080.0);
        assert_eq!(
            detect_magnetic_edge(rect(1930.0, 200.0, 340.0, 390.0), right_mon, SNAP_THRESHOLD_PT),
            DockEdge::Left
        );
        assert_eq!(
            detect_magnetic_edge(rect(3485.0, 200.0, 340.0, 390.0), right_mon, SNAP_THRESHOLD_PT),
            DockEdge::Right
        );

        // Secondary monitor to the left (negative coordinates x = -1920..0).
        let left_mon = rect(-1920.0, 0.0, 1920.0, 1080.0);
        assert_eq!(
            detect_magnetic_edge(rect(-1905.0, 50.0, 340.0, 390.0), left_mon, SNAP_THRESHOLD_PT),
            DockEdge::Left
        );
        assert_eq!(
            detect_magnetic_edge(rect(-355.0, 50.0, 340.0, 390.0), left_mon, SNAP_THRESHOLD_PT),
            DockEdge::Right
        );
    }

    #[test]
    fn compute_docked_position_aligns_and_clamps_vertical_bounds() {
        let work = rect(0.0, 0.0, 1920.0, 1032.0);
        let cur = rect(700.0, 900.0, 340.0, 390.0);

        // Flush right clamps y above taskbar (1032 - 390 = 642).
        let right_flush = compute_docked_position(DockEdge::Right, cur, work, 0.0).unwrap();
        assert!((right_flush.x - 1580.0).abs() < 1e-3);
        assert!((right_flush.y - 642.0).abs() < 1e-3);

        // Margin left clamps y below top edge.
        let top_cur = rect(200.0, -40.0, 340.0, 390.0);
        let left_gap = compute_docked_position(DockEdge::Left, top_cur, work, 8.0).unwrap();
        assert!((left_gap.x - 8.0).abs() < 1e-3);
        assert!((left_gap.y - 8.0).abs() < 1e-3);

        assert!(compute_docked_position(DockEdge::None, cur, work, 0.0).is_none());
    }

    #[test]
    fn hud_corner_radius_flattens_only_flush_docked_edge() {
        let left = hud_corner_radius(DockEdge::Left, 0.0, false);
        assert_eq!((left.nw, left.sw, left.ne, left.se), (0, 0, 14, 14));

        let right = hud_corner_radius(DockEdge::Right, 0.0, false);
        assert_eq!((right.nw, right.sw, right.ne, right.se), (14, 14, 0, 0));

        let right_rail = hud_corner_radius(DockEdge::Right, 0.0, true);
        assert_eq!((right_rail.nw, right_rail.sw, right_rail.ne, right_rail.se), (22, 22, 0, 0));

        let left_rail = hud_corner_radius(DockEdge::Left, 0.0, true);
        assert_eq!((left_rail.nw, left_rail.sw, left_rail.ne, left_rail.se), (0, 0, 22, 22));

        let right_with_gap = hud_corner_radius(DockEdge::Right, 8.0, false);
        assert_eq!(right_with_gap, CornerRadius::same(14));

        let free = hud_corner_radius(DockEdge::None, 0.0, false);
        assert_eq!(free, CornerRadius::same(14));
    }

    #[test]
    fn compute_rail_size_and_position_for_shrunk_width() {
        let rail_sz = compute_rail_size(4, Some(1032.0));
        assert!((rail_sz.x - RAIL_WIDTH_PT).abs() < 1e-3);
        assert!((rail_sz.y - 276.0).abs() < 1e-3);

        // Shrinking from 340px card to 58px rail on right edge must align x = 1920 - 58 = 1862.
        let work = rect(0.0, 0.0, 1920.0, 1032.0);
        let old_card = rect(1580.0, 300.0, 340.0, 390.0);
        let pos = compute_docked_position_for_size(DockEdge::Right, rail_sz, old_card, work, 0.0)
            .unwrap();
        assert!((pos.x - 1862.0).abs() < 1e-3);
        // Vertically centered around 300 + 195 = 495 => 495 - 138 = 357.
        assert!((pos.y - 357.0).abs() < 1e-3);
    }
}
