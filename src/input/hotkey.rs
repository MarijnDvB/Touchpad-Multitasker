//! Configurable global shortcut (alternative to the gesture).

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_NOREPEAT,
};

pub const HOTKEY_TOGGLE: i32 = 1;
pub const HOTKEY_ESCAPE: i32 = 2;

// Values of MOD_* and VK_* (kept here so parsing stays pure and testable).
const MOD_ALT: u32 = 0x1;
const MOD_CONTROL: u32 = 0x2;
const MOD_SHIFT: u32 = 0x4;
const MOD_WIN: u32 = 0x8;
pub const VK_ESCAPE: u32 = 0x1B;

/// Parses "Ctrl+Alt+Space" style strings into (modifiers, virtual key).
pub fn parse(spec: &str) -> Option<(u32, u32)> {
    let mut mods = 0;
    let mut key = None;
    for part in spec.split('+').map(|p| p.trim().to_ascii_lowercase()) {
        match part.as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "alt" => mods |= MOD_ALT,
            "shift" => mods |= MOD_SHIFT,
            "win" | "super" | "meta" => mods |= MOD_WIN,
            "" => return None,
            k => {
                if key.is_some() {
                    return None;
                }
                key = Some(vk_from_name(k)?);
            }
        }
    }
    key.map(|k| (mods, k))
}

fn vk_from_name(k: &str) -> Option<u32> {
    let b = k.as_bytes();
    if b.len() == 1 && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit()) {
        return Some(b[0].to_ascii_uppercase() as u32);
    }
    if let Some(n) = k.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()) {
        if (1..=24).contains(&n) {
            return Some(0x70 + n - 1);
        }
    }
    Some(match k {
        "space" => 0x20,
        "tab" => 0x09,
        "enter" | "return" => 0x0D,
        "esc" | "escape" => VK_ESCAPE,
        "up" => 0x26,
        "down" => 0x28,
        "left" => 0x25,
        "right" => 0x27,
        "`" | "backtick" | "grave" => 0xC0,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" => 0x21,
        "pagedown" => 0x22,
        "insert" => 0x2D,
        _ => return None,
    })
}

/// Registers the toggle shortcut on `hwnd`; logs and returns false on failure.
pub fn register_toggle(hwnd: HWND, spec: &str) -> bool {
    if spec.trim().is_empty() {
        return false;
    }
    let Some((mods, vk)) = parse(spec) else {
        tracing::warn!("hotkey: cannot parse {spec:?}");
        return false;
    };
    register(hwnd, HOTKEY_TOGGLE, mods, vk, spec)
}

pub fn register(hwnd: HWND, id: i32, mods: u32, vk: u32, what: &str) -> bool {
    // SAFETY: plain Win32 call with a valid window handle.
    let r = unsafe { RegisterHotKey(Some(hwnd), id, HOT_KEY_MODIFIERS(mods) | MOD_NOREPEAT, vk) };
    match r {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!("hotkey {what:?} could not be registered: {e}");
            false
        }
    }
}

pub fn unregister(hwnd: HWND, id: i32) {
    // SAFETY: plain Win32 call; failure (not registered) is harmless.
    let _ = unsafe { UnregisterHotKey(Some(hwnd), id) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_shortcuts() {
        assert_eq!(parse("Ctrl+Alt+Space"), Some((MOD_CONTROL | MOD_ALT, 0x20)));
        assert_eq!(
            parse("win + shift + a"),
            Some((MOD_WIN | MOD_SHIFT, b'A' as u32))
        );
        assert_eq!(parse("F12"), Some((0, 0x7B)));
        assert_eq!(parse("Alt+`"), Some((MOD_ALT, 0xC0)));
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("Ctrl+"), None);
        assert_eq!(parse("Ctrl+Alt"), None);
        assert_eq!(parse("Ctrl+A+B"), None);
        assert_eq!(parse("Hyper+Q"), None);
    }
}
