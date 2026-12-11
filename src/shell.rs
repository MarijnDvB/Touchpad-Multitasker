//! Shell lookups: wallpaper per monitor and app icons.

use crate::layout::Rect;
use crate::windows_enum::{process_path, rect_from};
use std::path::PathBuf;
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};
use windows::Win32::UI::Shell::{
    DesktopWallpaper, IDesktopWallpaper, SHDefExtractIconW, DESKTOP_WALLPAPER_POSITION,
    DWPOS_CENTER, DWPOS_FIT, DWPOS_STRETCH, DWPOS_TILE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetClassLongPtrW, SendMessageTimeoutW, SystemParametersInfoW, GCLP_HICON, HICON,
    ICON_BIG, SMTO_ABORTIFHUNG, SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    WM_GETICON,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WallpaperFit {
    Fill,
    Fit,
    Stretch,
    Center,
}

#[derive(Debug, Clone)]
pub struct Wallpaper {
    pub path: Option<PathBuf>,
    pub fit: WallpaperFit,
    /// Solid background color (0xRRGGBB as r,g,b 0..1).
    pub color: (f32, f32, f32),
}

fn take_pwstr(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: p is a CoTaskMem-allocated, NUL-terminated string we own.
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// Wallpaper for the monitor at `monitor_rect`.
pub fn wallpaper_for(monitor_rect: Rect) -> Wallpaper {
    let mut out = Wallpaper {
        path: None,
        fit: WallpaperFit::Fill,
        color: (0.0, 0.0, 0.0),
    };
    // SAFETY: COM calls on a valid IDesktopWallpaper; returned strings are freed.
    unsafe {
        if let Ok(dw) =
            CoCreateInstance::<_, IDesktopWallpaper>(&DesktopWallpaper, None, CLSCTX_ALL)
        {
            if let Ok(c) = dw.GetBackgroundColor() {
                let v = c.0;
                out.color = (
                    (v & 0xFF) as f32 / 255.0,
                    ((v >> 8) & 0xFF) as f32 / 255.0,
                    ((v >> 16) & 0xFF) as f32 / 255.0,
                );
            }
            if let Ok(pos) = dw.GetPosition() {
                out.fit = fit_from(pos);
            }
            let count = dw.GetMonitorDevicePathCount().unwrap_or(0);
            for i in 0..count {
                let Ok(id) = dw.GetMonitorDevicePathAt(i) else {
                    continue;
                };
                let id_str = take_pwstr(id);
                let id_h = HSTRING::from(id_str.as_str());
                let Ok(r) = dw.GetMonitorRECT(&id_h) else {
                    continue;
                };
                if rect_from(r) != monitor_rect {
                    continue;
                }
                if let Ok(p) = dw.GetWallpaper(&id_h) {
                    let s = take_pwstr(p);
                    if !s.is_empty() {
                        out.path = Some(PathBuf::from(s));
                    }
                }
            }
        }
    }
    if out.path.as_ref().is_none_or(|p| !p.exists()) {
        out.path = system_wallpaper().filter(|p| p.exists());
    }
    out
}

fn fit_from(pos: DESKTOP_WALLPAPER_POSITION) -> WallpaperFit {
    match pos {
        DWPOS_FIT => WallpaperFit::Fit,
        DWPOS_STRETCH => WallpaperFit::Stretch,
        DWPOS_CENTER => WallpaperFit::Center,
        // Tile and span are approximated with fill.
        DWPOS_TILE => WallpaperFit::Fill,
        _ => WallpaperFit::Fill,
    }
}

fn system_wallpaper() -> Option<PathBuf> {
    let mut buf = [0u16; 1024];
    // SAFETY: buffer is a local array of the size we pass.
    unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            Some(buf.as_mut_ptr() as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .ok()?;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let s = String::from_utf16_lossy(&buf[..n]);
    (!s.is_empty()).then(|| PathBuf::from(s))
}

/// A large icon for the window: the executable's jumbo icon if possible, else
/// the window's own icon. The caller owns the returned icon (`DestroyIcon`).
pub fn window_icon(hwnd: HWND, pid: u32, size: u32) -> Option<OwnedIcon> {
    if let Some(path) = process_path(pid) {
        let mut large = HICON::default();
        let wide = HSTRING::from(path.as_str());
        // SAFETY: out pointer is a local; the path string outlives the call.
        let hr = unsafe {
            SHDefExtractIconW(
                PCWSTR(wide.as_ptr()),
                0,
                0,
                Some(&mut large),
                None,
                size & 0xFFFF,
            )
        };
        if hr.is_ok() && !large.is_invalid() {
            return Some(OwnedIcon {
                icon: large,
                owned: true,
            });
        }
    }
    // SAFETY: WM_GETICON with a timeout so a hung window cannot block us.
    unsafe {
        let mut result = 0usize;
        let _ = SendMessageTimeoutW(
            hwnd,
            WM_GETICON,
            WPARAM(ICON_BIG as usize),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            50,
            Some(&mut result),
        );
        if result == 0 {
            result = GetClassLongPtrW(hwnd, GCLP_HICON);
        }
        (result != 0).then(|| OwnedIcon {
            icon: HICON(result as *mut _),
            owned: false,
        })
    }
}

/// An icon handle that is destroyed on drop if we created it.
pub struct OwnedIcon {
    pub icon: HICON,
    owned: bool,
}

// SAFETY: icon handles are process-wide USER objects, usable from any thread.
unsafe impl Send for OwnedIcon {}

impl Drop for OwnedIcon {
    fn drop(&mut self) {
        if self.owned {
            // SAFETY: we created this icon with SHDefExtractIconW.
            unsafe {
                let _ = DestroyIcon(self.icon);
            }
        }
    }
}
