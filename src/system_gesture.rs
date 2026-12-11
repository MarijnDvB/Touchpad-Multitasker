//! Turns Windows' own three-finger swipe off while Sweep runs (and back on when
//! Sweep quits), so Task View does not take over the gesture.
//!
//! The setting lives in `HKCU\...\PrecisionTouchPad\ThreeFingerSlideEnabled`
//! (0 = nothing, 1 = switch apps / show desktop, 2 = desktops, 3 = audio). After
//! writing it, the touchpad parameters are re-applied and a settings change is
//! broadcast so the input stack reloads them without signing out.

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Registry::{
    RegCloseKey, RegGetValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_SET_VALUE, REG_DWORD, RRF_RT_REG_DWORD,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageTimeoutW, SystemParametersInfoW, HWND_BROADCAST, SMTO_ABORTIFHUNG, SPIF_SENDCHANGE,
    SPIF_UPDATEINIFILE, SYSTEM_PARAMETERS_INFO_ACTION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    WM_SETTINGCHANGE,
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

/// Sets Windows' three-finger swipe to "nothing". Returns the previous value
/// when it was changed, so it can be restored on quit.
pub fn disable() -> Option<u32> {
    let current = read()?;
    if current == 0 {
        tracing::info!("Windows three-finger swipe already off");
        return None;
    }
    if write(0) {
        apply();
        tracing::info!("Windows three-finger swipe turned off (was {current})");
        Some(current)
    } else {
        tracing::warn!("could not turn off the Windows three-finger swipe");
        None
    }
}

pub fn restore(previous: u32) {
    if write(previous) {
        apply();
        tracing::info!("Windows three-finger swipe restored to {previous}");
    }
}
