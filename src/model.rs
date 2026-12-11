//! What the overview shows on one monitor: which windows and where they go.

use crate::config::Config;
use crate::layout::{layout_with_gaps, Rect};
use crate::windows_enum::{MonitorInfo, WindowInfo};

/// UI sizes in physical pixels for one monitor (config values are in DIPs).
#[derive(Debug, Clone, Copy)]
pub struct Metrics {
    pub scale: f32,
    pub radius: f32,
    pub gap_x: f32,
    pub gap_y: f32,
    pub margin: f32,
    pub title_h: f32,
    pub title_gap: f32,
    pub title_font: f32,
    pub close_r: f32,
    pub search_h: f32,
    pub search_w: f32,
    pub shadow_blur: f32,
    pub shadow_dy: f32,
}

impl Metrics {
    pub fn new(cfg: &Config, scale: f32) -> Self {
        let title_h = 28.0 * scale;
        let title_gap = 10.0 * scale;
        Self {
            scale,
            radius: cfg.corner_radius * scale,
            gap_x: cfg.spacing * scale,
            // Room for the title below each window.
            gap_y: (cfg.spacing * scale).max(title_h + title_gap + 12.0 * scale),
            margin: cfg.margin * scale,
            title_h,
            title_gap,
            title_font: 13.0 * scale,
            close_r: 13.0 * scale,
            search_h: if cfg.search { 40.0 * scale } else { 0.0 },
            search_w: 360.0 * scale,
            shadow_blur: cfg.shadow_blur * scale,
            shadow_dy: 4.0 * scale,
        }
    }
}

/// The area windows are laid out in: work area minus margins, minus room for the
/// search bar at the top and the titles of the last row at the bottom.
pub fn layout_area(m: &MonitorInfo, mx: &Metrics) -> Rect {
    let top = mx.margin
        + if mx.search_h > 0.0 {
            mx.search_h + mx.margin * 0.5
        } else {
            0.0
        };
    let bottom = mx.margin + mx.title_h + mx.title_gap;
    Rect::new(
        m.work.x + mx.margin,
        m.work.y + top,
        (m.work.w - 2.0 * mx.margin).max(1.0),
        (m.work.h - top - bottom).max(1.0),
    )
}

/// Windows on `monitor` (keeping z-order) with their layout targets.
pub fn layout_for_monitor(
    windows: &[WindowInfo],
    monitor: &MonitorInfo,
    mx: &Metrics,
) -> Vec<(WindowInfo, Rect)> {
    let list: Vec<WindowInfo> = windows
        .iter()
        .filter(|w| w.monitor == monitor.handle)
        .cloned()
        .collect();
    let rects: Vec<Rect> = list.iter().map(|w| w.rect).collect();
    let out = layout_with_gaps(&rects, layout_area(monitor, mx), mx.gap_x, mx.gap_y);
    list.into_iter().zip(out.rects).collect()
}
