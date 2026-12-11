//! Collects the windows that belong in the overview, and the monitors.

use crate::layout::Rect;
use windows::core::BOOL;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromRect, MonitorFromWindow, HDC, HMONITOR,
    MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindow, GetWindowLongW, GetWindowPlacement, GetWindowRect,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, GWL_EXSTYLE, GW_OWNER,
    MONITORINFOF_PRIMARY, WINDOWPLACEMENT, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

#[derive(Debug, Clone)]
pub struct WindowInfo {
    pub hwnd: HWND,
    pub title: String,
    pub process: String,
    pub class: String,
    /// Visible bounds on screen (physical pixels). For minimized windows: the
    /// restored rect.
    pub rect: Rect,
    /// GetWindowRect (includes invisible resize borders); used to crop captures.
    pub outer: Rect,
    pub minimized: bool,
    pub monitor: HMONITOR,
    pub pid: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct MonitorInfo {
    pub handle: HMONITOR,
    pub rect: Rect,
    pub work: Rect,
    /// DPI / 96.
    pub scale: f32,
    pub primary: bool,
}

pub fn rect_from(r: RECT) -> Rect {
    Rect::new(
        r.left as f32,
        r.top as f32,
        (r.right - r.left) as f32,
        (r.bottom - r.top) as f32,
    )
}

pub fn to_rect(r: Rect) -> RECT {
    RECT {
        left: r.x.round() as i32,
        top: r.y.round() as i32,
        right: r.right().round() as i32,
        bottom: r.bottom().round() as i32,
    }
}

/// Classes of shell windows that are never shown.
const IGNORED_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
    "SweepOverlay",
    "SweepController",
];

/// Visible top-level windows, in z-order (topmost first).
pub fn enumerate_windows() -> Vec<WindowInfo> {
    let mut hwnds: Vec<HWND> = Vec::new();
    // SAFETY: the callback only pushes into the Vec passed via lparam, which
    // outlives the EnumWindows call.
    unsafe {
        let _ = EnumWindows(
            Some(enum_proc),
            LPARAM(&mut hwnds as *mut Vec<HWND> as isize),
        );
    }
    // SAFETY: no arguments.
    let own_pid = unsafe { GetCurrentProcessId() };
    hwnds
        .into_iter()
        .filter_map(|h| window_info(h).filter(|w| w.pid != own_pid))
        .collect()
}

unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: lparam is the &mut Vec<HWND> from enumerate_windows.
    let list = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
    list.push(hwnd);
    BOOL(1)
}

/// Returns `Some` if `hwnd` passes the overview filter.
pub fn window_info(hwnd: HWND) -> Option<WindowInfo> {
    // SAFETY: all calls take a window handle that may be stale; they fail
    // gracefully in that case.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || is_cloaked(hwnd) {
            return None;
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW.0 != 0 {
            return None;
        }
        let owner = GetWindow(hwnd, GW_OWNER).unwrap_or_default();
        let app_window = ex & WS_EX_APPWINDOW.0 != 0;
        if !owner.is_invalid() && !app_window {
            return None;
        }
        if ex & WS_EX_NOACTIVATE.0 != 0 && !app_window {
            return None;
        }
        let class = class_name(hwnd);
        if IGNORED_CLASSES.contains(&class.as_str()) {
            return None;
        }
        let minimized = IsIconic(hwnd).as_bool();
        let rect = if minimized {
            restored_rect(hwnd)?
        } else {
            frame_bounds(hwnd)?
        };
        if rect.w < 1.0 || rect.h < 1.0 {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let monitor = if minimized {
            MonitorFromRect(&to_rect(rect), MONITOR_DEFAULTTONEAREST)
        } else {
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
        };
        let mut outer = RECT::default();
        let outer = if GetWindowRect(hwnd, &mut outer).is_ok() && !minimized {
            rect_from(outer)
        } else {
            rect
        };
        Some(WindowInfo {
            hwnd,
            outer,
            title: window_title(hwnd),
            process: process_name(pid),
            class,
            rect,
            minimized,
            monitor,
            pid,
        })
    }
}

pub fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: the out pointer refers to a local u32 of the right size.
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut _,
            std::mem::size_of::<u32>() as u32,
        )
    };
    ok.is_ok() && cloaked != 0
}

/// Visible window bounds without the invisible resize borders.
pub fn frame_bounds(hwnd: HWND) -> Option<Rect> {
    let mut r = RECT::default();
    // SAFETY: the out pointer refers to a local RECT of the right size.
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
        .ok()?;
    }
    Some(rect_from(r))
}

/// Restored position of a minimized window, in screen coordinates.
fn restored_rect(hwnd: HWND) -> Option<Rect> {
    let mut wp = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: wp is a properly initialised local.
    unsafe { GetWindowPlacement(hwnd, &mut wp).ok()? };
    let r = rect_from(wp.rcNormalPosition);
    // rcNormalPosition is in workspace coordinates: shift by the offset of the work
    // area on that monitor.
    // SAFETY: plain query on a rect value.
    let mon = unsafe { MonitorFromRect(&wp.rcNormalPosition, MONITOR_DEFAULTTONEAREST) };
    let info = monitor_info(mon)?;
    Some(r.offset(info.work.x - info.rect.x, info.work.y - info.rect.y))
}

pub fn window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    // SAFETY: buffer is a local array.
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: buffer is a local array.
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn process_path(pid: u32) -> Option<String> {
    // SAFETY: the handle is closed before returning; the buffer is local.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let r = QueryFullProcessImageNameW(
            h,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(h);
        r.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

fn process_name(pid: u32) -> String {
    process_path(pid)
        .and_then(|p| {
            std::path::Path::new(&p)
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "?".into())
}

pub fn monitor_info(h: HMONITOR) -> Option<MonitorInfo> {
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: mi is a properly initialised local.
    unsafe { GetMonitorInfoW(h, &mut mi).ok().ok()? };
    let (mut dx, mut dy) = (96u32, 96u32);
    // SAFETY: out pointers are locals.
    let _ = unsafe { GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) };
    Some(MonitorInfo {
        handle: h,
        rect: rect_from(mi.rcMonitor),
        work: rect_from(mi.rcWork),
        scale: dx as f32 / 96.0,
        primary: mi.dwFlags & MONITORINFOF_PRIMARY != 0,
    })
}

/// All monitors, primary first.
pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    let mut handles: Vec<HMONITOR> = Vec::new();
    unsafe extern "system" fn cb(h: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
        // SAFETY: lp is the &mut Vec from the caller below.
        let v = unsafe { &mut *(lp.0 as *mut Vec<HMONITOR>) };
        v.push(h);
        BOOL(1)
    }
    // SAFETY: the callback only touches the Vec, which outlives the call.
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(cb),
            LPARAM(&mut handles as *mut Vec<HMONITOR> as isize),
        );
    }
    let mut out: Vec<MonitorInfo> = handles.into_iter().filter_map(monitor_info).collect();
    out.sort_by_key(|m| (!m.primary, m.rect.x as i32, m.rect.y as i32));
    out
}

/// `--list-windows`
pub fn print_windows() {
    let monitors = enumerate_monitors();
    for (i, m) in monitors.iter().enumerate() {
        println!(
            "monitor {i}: rect={:?} work={:?} scale={} primary={}",
            m.rect, m.work, m.scale, m.primary
        );
    }
    let list = enumerate_windows();
    println!("{} windows (z-order, top first):", list.len());
    for w in &list {
        let mon = monitors
            .iter()
            .position(|m| m.handle == w.monitor)
            .map_or("?".into(), |i| i.to_string());
        println!(
            "  {:?} [{}] \"{}\" class={} rect=({}, {}, {}x{}) minimized={} cloaked={} monitor={}",
            w.hwnd.0,
            w.process,
            w.title,
            w.class,
            w.rect.x,
            w.rect.y,
            w.rect.w,
            w.rect.h,
            w.minimized,
            is_cloaked(w.hwnd),
            mon
        );
    }
}
