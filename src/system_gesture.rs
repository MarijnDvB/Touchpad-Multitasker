//! Turns Windows' own three-finger swipe off, so Task View does not take over
//! the gesture.
//!
//! The setting lives in `HKCU\...\PrecisionTouchPad\ThreeFingerSlideEnabled`
//! (0 = nothing, 1 = switch apps / show desktop, 2 = desktops, 3 = audio). The
//! gesture action is dispatched by twinui.dll inside Explorer, which reads the
//! value only when Explorer starts; so after changing it Explorer is restarted
//! once (the Settings app has a private channel for this).

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::Registry::{
    RegCloseKey, RegGetValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_SET_VALUE, REG_DWORD, RRF_RT_REG_DWORD,
};
use windows::Win32::System::Threading::{
    OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowThreadProcessId, PostMessageW, SendMessageTimeoutW,
    SystemParametersInfoW, HWND_BROADCAST, SMTO_ABORTIFHUNG, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE,
    SW_SHOWNORMAL, SYSTEM_PARAMETERS_INFO_ACTION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    WM_SETTINGCHANGE, WM_USER,
};

const KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\PrecisionTouchPad");
const VALUE: PCWSTR = w!("ThreeFingerSlideEnabled");
const SPI_GETTOUCHPADPARAMETERS: u32 = 0x00AE;
const SPI_SETTOUCHPADPARAMETERS: u32 = 0x00AF;

/// `TOUCHPAD_PARAMETERS` (version 1) is 48 bytes; only the version field is
/// interpreted here, the rest is passed back unchanged.
#[repr(C)]
#[derive(Default)]
struct TouchpadParameters([u32; 12]);

pub fn read() -> Option<u32> {
    let mut data = 0u32;
    let mut size = 4u32;
    // SAFETY: data/size are valid locals of the right size.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            KEY,
            VALUE,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    r.is_ok().then_some(data)
}

fn write(value: u32) -> bool {
    let mut key = HKEY::default();
    // SAFETY: key is closed below; the data slice outlives the call.
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, KEY, Some(0), KEY_SET_VALUE, &mut key).is_err() {
            return false;
        }
        let ok = RegSetValueExW(key, VALUE, Some(0), REG_DWORD, Some(&value.to_le_bytes())).is_ok();
        let _ = RegCloseKey(key);
        ok
    }
}

/// Makes the input stack pick up the changed registry value.
fn apply() {
    let mut params = TouchpadParameters::default();
    params.0[0] = 1; // TOUCHPAD_PARAMETERS_LATEST_VERSION
    let size = std::mem::size_of::<TouchpadParameters>() as u32;
    // SAFETY: params is a properly sized, versioned buffer for both calls.
    unsafe {
        let got = SystemParametersInfoW(
            SYSTEM_PARAMETERS_INFO_ACTION(SPI_GETTOUCHPADPARAMETERS),
            size,
            Some(&mut params as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        if got.is_ok() {
            if let Err(e) = SystemParametersInfoW(
                SYSTEM_PARAMETERS_INFO_ACTION(SPI_SETTOUCHPADPARAMETERS),
                size,
                Some(&mut params as *mut _ as *mut _),
                SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
            ) {
                tracing::debug!("SPI_SETTOUCHPADPARAMETERS: {e}");
            }
        } else {
            tracing::debug!("SPI_GETTOUCHPADPARAMETERS failed");
        }
        let mut result = 0usize;
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(w!("PrecisionTouchPad").as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            200,
            Some(&mut result),
        );
    }
}

/// Sets Windows' three-finger swipe to "nothing" and restarts Explorer when the
/// value actually changed. Returns the previous value when it was changed.
pub fn disable() -> Option<u32> {
    set(0)
}

/// Sets the swipe to `value` (restarting Explorer if it changed).
pub fn set(value: u32) -> Option<u32> {
    let current = read().unwrap_or(1);
    if current == value {
        tracing::info!("Windows three-finger swipe already {value}");
        return None;
    }
    if !write(value) {
        tracing::warn!("could not change the Windows three-finger swipe");
        return None;
    }
    apply();
    tracing::info!(
        "Windows three-finger swipe set to {value} (was {current}); restarting Explorer"
    );
    restart_explorer();
    Some(current)
}

/// Gracefully restarts Explorer so twinui reads the gesture setting again.
pub fn restart_explorer() {
    // SAFETY: plain window/process calls; the process handle is closed.
    unsafe {
        let Ok(tray) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) else {
            tracing::warn!("Explorer taskbar not found; start Explorer manually");
            return;
        };
        let mut pid = 0u32;
        GetWindowThreadProcessId(tray, Some(&mut pid));
        let process = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, pid).ok();
        // WM_USER + 436: asks Explorer to exit cleanly (like "Exit Explorer").
        let _ = PostMessageW(Some(tray), WM_USER + 436, WPARAM(0), LPARAM(0));
        if let Some(h) = process {
            if WaitForSingleObject(h, 1500) != WAIT_OBJECT_0 {
                tracing::warn!("Explorer did not exit in time; terminating it");
                let _ = TerminateProcess(h, 1);
                let _ = WaitForSingleObject(h, 3000);
            }
            let _ = CloseHandle(h);
        }
        // Windows may bring the shell back by itself; only start it when needed.
        std::thread::sleep(std::time::Duration::from_millis(800));
        if FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).is_err() {
            // Start it in the Windows folder: otherwise Explorer inherits our working
            // directory (the install folder) and keeps it locked, so it cannot be
            // removed on uninstall.
            let windir = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
            let dir = windows::core::HSTRING::from(windir);
            let r = ShellExecuteW(
                None,
                w!("open"),
                w!("explorer.exe"),
                None,
                &dir,
                SW_SHOWNORMAL,
            );
            if r.0 as isize <= 32 {
                tracing::warn!("could not start Explorer again");
            }
        }
    }
}
