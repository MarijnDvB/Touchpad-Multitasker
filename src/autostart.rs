//! Start with Windows via the per-user Run key (config `autostart`).

use windows::core::w;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ,
};

const RUN_KEY: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE: windows::core::PCWSTR = w!("Sweep");

fn current_value(key: HKEY) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: buffer and size describe a local array.
    let r = unsafe {
        RegQueryValueExW(
            key,
            VALUE,
            None,
            None,
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut size),
        )
    };
    if r.is_err() {
        return None;
    }
    let n = (size as usize / 2).min(buf.len());
    let s = String::from_utf16_lossy(&buf[..n]);
    Some(s.trim_end_matches('\0').to_owned())
}

/// Adds or removes the Run entry so it matches `enabled`.
pub fn apply(enabled: bool) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let want = format!("\"{}\"", exe.display());
    // SAFETY: the key handle is opened and closed here; strings outlive the calls.
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            None,
            KEY_READ | KEY_WRITE,
            &mut key,
        )
        .is_err()
        {
            tracing::warn!("autostart: cannot open Run key");
            return;
        }
        let current = current_value(key);
        if enabled && current.as_deref() != Some(want.as_str()) {
            let wide: Vec<u16> = want.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
            match RegSetValueExW(key, VALUE, None, REG_SZ, Some(bytes)).ok() {
                Ok(()) => tracing::info!("autostart enabled: {want}"),
                Err(e) => tracing::warn!("autostart: {e}"),
            }
        } else if !enabled && current.is_some() {
            let _ = RegDeleteValueW(key, VALUE);
            tracing::info!("autostart disabled");
        }
        let _ = RegCloseKey(key);
    }
}
