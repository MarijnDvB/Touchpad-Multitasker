//! `config.toml` in `%APPDATA%\Sweep`. Created with defaults when missing.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Number of fingers for the swipe gesture.
    pub fingers: u32,
    /// Vertical finger travel (fraction of touchpad height) for a full open.
    pub swipe_distance: f64,
    /// Vertical travel (fraction of touchpad height) before the gesture starts.
    pub start_threshold: f64,
    /// Release speed (progress per second) that counts as a flick.
    pub flick_velocity: f64,
    /// Keyboard shortcut that toggles the overview, e.g. "Win+Alt+Space". Empty disables it.
    pub hotkey: String,
    /// Spring stiffness for open/close animations.
    pub spring_stiffness: f64,
    /// Spring damping for open/close animations (2*sqrt(stiffness) is critical).
    pub spring_damping: f64,
    /// Corner radius of windows in the overview (DIPs).
    pub corner_radius: f32,
    /// Space between windows (DIPs).
    pub spacing: f32,
    /// Margin around the window area (DIPs).
    pub margin: f32,
    /// Darkening of the background, 0..1.
    pub dim: f32,
    /// Gaussian blur of the background (standard deviation in DIPs).
    pub blur: f32,
    /// Shadow blur (standard deviation in DIPs).
    pub shadow_blur: f32,
    /// Shadow opacity, 0..1.
    pub shadow_opacity: f32,
    /// Seconds to keep capture sessions alive after closing.
    pub capture_keepalive_secs: f64,
    /// Start Sweep when you log in to Windows.
    pub autostart: bool,
    /// Show the search bar (type to filter windows).
    pub search: bool,
    /// Turn Windows' own three-finger swipe (Task View) off while Sweep runs,
    /// and restore it on quit. Only used when `fingers = 3`.
    pub windows_swipe_off: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            fingers: 3,
            swipe_distance: 0.35,
            start_threshold: 0.025,
            flick_velocity: 1.6,
            hotkey: "Win+Alt+Space".into(),
            spring_stiffness: 420.0,
            spring_damping: 41.0,
            corner_radius: 12.0,
            spacing: 32.0,
            margin: 56.0,
            dim: 0.35,
            blur: 28.0,
            shadow_blur: 14.0,
            shadow_opacity: 0.45,
            capture_keepalive_secs: 5.0,
            autostart: false,
            search: true,
            windows_swipe_off: true,
        }
    }
}

pub fn app_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("Sweep")
}

pub fn config_path() -> PathBuf {
    app_dir().join("config.toml")
}

pub fn log_dir() -> PathBuf {
    app_dir().join("logs")
}

impl Config {
    /// Loads the config, writing the defaults first if the file does not exist.
    /// A broken file is logged and replaced in memory by the defaults (not on disk).
    pub fn load_or_create() -> Config {
        match Self::try_load() {
            Ok(c) => c.sanitized(),
            Err(e) => {
                tracing::warn!("config: {e:#}; using defaults");
                Config::default()
            }
        }
    }

    /// Sets `key = value` in config.toml, keeping the rest of the file (and the
    /// user's comments) as is. Creates the file with defaults first if needed.
    pub fn set_value(key: &str, value: &str) -> Result<()> {
        let _ = Self::load_or_create();
        let path = config_path();
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        std::fs::write(&path, set_line(&text, key, value))
            .with_context(|| format!("writing {}", path.display()))
    }

    fn try_load() -> Result<Config> {
        let path = config_path();
        if !path.exists() {
            std::fs::create_dir_all(app_dir())?;
            let text = format!(
                "# Sweep configuration. Changes are picked up the next time the overview opens.\n{}",
                toml::to_string_pretty(&Config::default())?
            );
            std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
            return Ok(Config::default());
        }
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))
    }

    fn sanitized(mut self) -> Config {
        self.fingers = self.fingers.clamp(2, 5);
        self.swipe_distance = self.swipe_distance.clamp(0.05, 1.0);
        self.start_threshold = self.start_threshold.clamp(0.0, 0.3);
        self.flick_velocity = self.flick_velocity.max(0.1);
        self.spring_stiffness = self.spring_stiffness.clamp(10.0, 5000.0);
        self.spring_damping = self.spring_damping.clamp(1.0, 500.0);
        self.corner_radius = self.corner_radius.clamp(0.0, 64.0);
        self.spacing = self.spacing.clamp(0.0, 400.0);
        self.margin = self.margin.clamp(0.0, 600.0);
        self.dim = self.dim.clamp(0.0, 1.0);
        self.blur = self.blur.clamp(0.0, 250.0);
        self.shadow_blur = self.shadow_blur.clamp(0.0, 64.0);
        self.shadow_opacity = self.shadow_opacity.clamp(0.0, 1.0);
        self.capture_keepalive_secs = self.capture_keepalive_secs.clamp(0.0, 600.0);
        self
    }
}

/// Replaces the top-level `key = ...` line, or appends one. Pure, for tests.
fn set_line(text: &str, key: &str, value: &str) -> String {
    let mut found = false;
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        if line.starts_with('[') {
            // Only top-level keys are written; never touch tables.
            if !found {
                out.push(format!("{key} = {value}"));
                found = true;
            }
            out.push(line.to_owned());
            continue;
        }
        let name = line.split('=').next().unwrap_or("").trim();
        if !found && line.contains('=') && name == key {
            out.push(format!("{key} = {value}"));
            found = true;
        } else {
            out.push(line.to_owned());
        }
    }
    if !found {
        out.push(format!("{key} = {value}"));
    }
    out.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_line_replaces_or_appends() {
        let t = "# c\nfingers = 3\nautostart = false\n";
        assert_eq!(
            set_line(t, "autostart", "true"),
            "# c\nfingers = 3\nautostart = true\n"
        );
        assert_eq!(
            set_line("fingers = 3", "autostart", "true"),
            "fingers = 3\nautostart = true\n"
        );
        let parsed: Config = toml::from_str(&set_line(t, "autostart", "true")).unwrap();
        assert!(parsed.autostart);
    }

    #[test]
    fn partial_config_uses_defaults() {
        let c: Config = toml::from_str("fingers = 4\n").unwrap();
        assert_eq!(c.fingers, 4);
        assert_eq!(c.corner_radius, Config::default().corner_radius);
    }

    #[test]
    fn defaults_roundtrip() {
        let s = toml::to_string_pretty(&Config::default()).unwrap();
        let c: Config = toml::from_str(&s).unwrap();
        assert_eq!(c.hotkey, Config::default().hotkey);
    }
}
