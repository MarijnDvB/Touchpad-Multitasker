//! Reliably bring a window to the foreground.
//!
//! Windows only lets the process that received the last input event change the
//! foreground window. Sending an empty mouse input makes us that process (the
//! trick PowerToys uses); without the Alt-key side effects of the Alt trick.
//! `AttachThreadInput` is the fallback.

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{SendInput, SetFocus, INPUT, INPUT_MOUSE};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindow,
    SetForegroundWindow, ShowWindow, SW_RESTORE,
};

/// Brings `hwnd` to the front (restoring it if minimized). Returns whether it is
/// the foreground window afterwards.
pub fn activate(hwnd: HWND) -> bool {
    // SAFETY: all calls take a possibly stale window handle and fail gracefully.
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            tracing::warn!("activate: window {:?} no longer exists", hwnd.0);
            return false;
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        if GetForegroundWindow() == hwnd {
            return true;
        }
        let input = INPUT {
            r#type: INPUT_MOUSE,
            ..Default::default()
        };
        SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
        if SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd {
            return true;
        }
        // Fallback: share the input state with the current foreground thread.
        let fg = GetForegroundWindow();
        let fg_thread = GetWindowThreadProcessId(fg, None);
        let me = GetCurrentThreadId();
        let attached = fg_thread != 0
            && fg_thread != me
            && windows::Win32::System::Threading::AttachThreadInput(me, fg_thread, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
        if attached {
            let _ = windows::Win32::System::Threading::AttachThreadInput(me, fg_thread, false);
        }
        let ok = GetForegroundWindow() == hwnd;
        if !ok {
            tracing::warn!(
                "activate: could not bring {:?} to the front (elevated window?)",
                hwnd.0
            );
        }
        ok
    }
}
