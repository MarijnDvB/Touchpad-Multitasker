//! Notification-area icon with a small menu.

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, POINT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, LoadIconW, RegisterWindowMessageW,
    SetForegroundWindow, TrackPopupMenu, MF_SEPARATOR, MF_STRING, SW_SHOWNORMAL, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WM_APP,
};

pub const WM_TRAY: u32 = WM_APP + 1;
const TRAY_ID: u32 = 1;

pub enum TrayCommand {
    Toggle,
    OpenConfig,
    OpenLogs,
    Quit,
}

/// Message Explorer broadcasts after it restarts (the icon must be added again).
pub fn taskbar_created_message() -> u32 {
    // SAFETY: static string.
    unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ID,
        ..Default::default()
    }
}

pub fn add(hwnd: HWND) {
    let mut nid = data(hwnd);
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    // SAFETY: the icon resource id 1 is embedded by build.rs; strings are copied.
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        nid.hIcon = LoadIconW(Some(hinst), PCWSTR(1 as _)).unwrap_or_default();
        let tip: Vec<u16> = "Sweep".encode_utf16().collect();
        nid.szTip[..tip.len()].copy_from_slice(&tip);
        if !Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
            tracing::warn!("tray icon could not be added");
        }
    }
}

pub fn remove(hwnd: HWND) {
    let nid = data(hwnd);
    // SAFETY: removes the icon we added; harmless if it is not there.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

/// Shows the context menu at the cursor and returns the chosen command.
pub fn show_menu(hwnd: HWND) -> Option<TrayCommand> {
    // SAFETY: the menu is created and destroyed here; the owner window is ours.
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let _ = AppendMenuW(menu, MF_STRING, 1, w!("Overview openen"));
        let _ = AppendMenuW(menu, MF_STRING, 2, w!("Config openen"));
        let _ = AppendMenuW(menu, MF_STRING, 3, w!("Logmap openen"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, 4, w!("Afsluiten"));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // Required so the menu closes when clicking elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
        match cmd.0 {
            1 => Some(TrayCommand::Toggle),
            2 => Some(TrayCommand::OpenConfig),
            3 => Some(TrayCommand::OpenLogs),
            4 => Some(TrayCommand::Quit),
            _ => None,
        }
    }
}

/// Opens `path` with Notepad (a .toml file often has no default app).
pub fn open_in_notepad(path: &std::path::Path) {
    let arg = windows::core::HSTRING::from(format!("\"{}\"", path.display()));
    // SAFETY: strings outlive the call.
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("notepad.exe"),
            &arg,
            None,
            SW_SHOWNORMAL,
        );
    }
}

pub fn open_folder(path: &std::path::Path) {
    let p = windows::core::HSTRING::from(path.as_os_str());
    // SAFETY: strings outlive the call.
    unsafe {
        ShellExecuteW(None, w!("open"), &p, None, None, SW_SHOWNORMAL);
    }
}
