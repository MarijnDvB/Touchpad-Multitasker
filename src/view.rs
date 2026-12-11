//! The overview of one monitor: its windows, their slots, animation state, and
//! how a frame is built from `progress`. Used by the live overlay and by
//! `--dump-overview` (offscreen), so both render exactly the same thing.

use crate::anim::{lerp, lerp_rect, smoothstep, Spring};
use crate::capture::{source_rect, CaptureManager};
use crate::config::Config;
use crate::layout::{layout_with_gaps, Rect};
use crate::model::{layout_area, Metrics};
use crate::render::gfx::{color, Gfx};
use crate::render::overlay::Overlay;
use crate::render::scene::{build_background, Background, FrameVisual, ItemVisual, Scene};
use crate::shell::{wallpaper_for, window_icon};
use crate::windows_enum::{MonitorInfo, WindowInfo};
use anyhow::Result;
use std::collections::HashMap;
use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap1, ID2D1DeviceContext};

pub struct Item {
    pub info: WindowInfo,
    /// Layout slot; animated from `slot_from` to `slot_to` when the layout changes.
    pub slot_from: Rect,
    pub slot_to: Rect,
    pub hover: f32,
    pub close_hover: f32,
    /// 1 = visible, animates to 0 when the window is being closed.
    pub presence: f32,
    /// Hidden by the search filter.
    pub filtered: bool,
    /// Animated visibility for the filter: 1 shown, 0 filtered out.
    pub shown: f32,
    /// WM_CLOSE was sent at this time; the item fades out meanwhile.
    pub closing: Option<std::time::Instant>,
}

impl Item {
    pub fn slot(&self, relayout_t: f32) -> Rect {
        lerp_rect(self.slot_from, self.slot_to, relayout_t)
    }
}

pub struct View {
    pub mon: MonitorInfo,
    pub mx: Metrics,
    pub overlay: Option<Overlay>,
    pub bg: Option<Background>,
    /// Z-order, topmost first.
    pub items: Vec<Item>,
    pub relayout: Spring,
    /// Window drawn on top while closing (the one that was clicked).
    pub raised: Option<isize>,
}

/// Icon bitmaps per HWND (None = no icon available).
pub type IconCache = HashMap<isize, Option<ID2D1Bitmap1>>;

impl View {
    pub fn new(mon: MonitorInfo, cfg: &Config, overlay: Option<Overlay>) -> Self {
        Self {
            mx: Metrics::new(cfg, mon.scale),
            mon,
            overlay,
            bg: None,
            items: Vec::new(),
            relayout: Spring::new(1.0, 0.0),
            raised: None,
        }
    }

    /// Overlay rect on screen (the monitor's work area).
    pub fn rect(&self) -> Rect {
        self.overlay.as_ref().map_or(self.mon.work, |o| o.rect)
    }

    /// Replaces the window list (windows of this monitor only) and lays them out.
    pub fn populate(&mut self, windows: &[WindowInfo]) {
        self.items = windows
            .iter()
            .filter(|w| w.monitor == self.mon.handle)
            .map(|info| Item {
                info: info.clone(),
                slot_from: info.rect,
                slot_to: info.rect,
                hover: 0.0,
                close_hover: 0.0,
                presence: 1.0,
                filtered: false,
                shown: 1.0,
                closing: None,
            })
            .collect();
        self.raised = None;
        self.relayout(false);
    }

    /// Recomputes slots for the visible items. With `animate`, items glide from
    /// their current slot to the new one.
    pub fn relayout(&mut self, animate: bool) {
        let t = self.relayout.x as f32;
        let visible: Vec<usize> = (0..self.items.len())
            .filter(|&i| self.items[i].presence > 0.0 && !self.items[i].filtered)
            .collect();
        let rects: Vec<Rect> = visible.iter().map(|&i| self.items[i].info.rect).collect();
        let out = layout_with_gaps(
            &rects,
            layout_area(&self.mon, &self.mx),
            self.mx.gap_x,
            self.mx.gap_y,
        );
        for (k, &i) in visible.iter().enumerate() {
            let it = &mut self.items[i];
            it.slot_from = if animate { it.slot(t) } else { out.rects[k] };
            it.slot_to = out.rects[k];
        }
        self.relayout = if animate {
            Spring::new(0.0, 0.0)
        } else {
            Spring::new(1.0, 0.0)
        };
    }

    /// Where item `i` is drawn at progress `p` (screen coordinates), with opacity.
    pub fn item_rect(&self, i: usize, p: f32) -> (Rect, f32) {
        let it = &self.items[i];
        let slot = it.slot(self.relayout.x as f32);
        let (mut rect, mut opacity) = if it.info.minimized {
            // Not on screen when closed: grow and fade in at the slot.
            (slot.scale_centered(lerp(0.85, 1.0, p)), p)
        } else {
            (lerp_rect(it.info.rect, slot, p), 1.0)
        };
        // Filtered out: fades (only in the overview; when closed all are shown).
        opacity *= lerp(1.0, it.shown, p);
        if it.shown < 1.0 {
            rect = rect.scale_centered(lerp(0.92, 1.0, it.shown));
        }
        // Closing a window: shrink a little and fade out.
        if it.presence < 1.0 {
            rect = rect.scale_centered(lerp(0.9, 1.0, it.presence));
            opacity *= it.presence;
        }
        // Hover: subtle lift.
        if it.hover > 0.0 {
            rect = rect.scale_centered(1.0 + 0.015 * it.hover);
        }
        (rect, opacity)
    }

    /// Builds the frame for progress `p`.
    pub fn frame<'a>(
        &'a self,
        p: f32,
        cfg: &Config,
        captures: &'a CaptureManager,
        icons: &'a IconCache,
        search: Option<(&'a str, f32)>,
    ) -> FrameVisual<'a> {
        let origin = self.rect();
        let mx = &self.mx;
        let mut order: Vec<usize> = (0..self.items.len()).rev().collect();
        if let Some(raised) = self.raised {
            if let Some(pos) = order
                .iter()
                .position(|&i| self.items[i].info.hwnd.0 as isize == raised)
            {
                let i = order.remove(pos);
                order.push(i);
            }
        }
        let items = order
            .into_iter()
            .map(|i| {
                let it = &self.items[i];
                let (rect, opacity) = self.item_rect(i, p);
                let content = captures.frame(it.info.hwnd).map(|c| {
                    (
                        &c.bitmap,
                        source_rect(c.width, c.height, it.info.outer, it.info.rect),
                    )
                });
                ItemVisual {
                    rect: rect.offset(-origin.x, -origin.y),
                    radius: lerp(8.0 * mx.scale, mx.radius, p),
                    opacity,
                    content,
                    icon: icons
                        .get(&(it.info.hwnd.0 as isize))
                        .and_then(|o| o.as_ref()),
                    hover: it.hover,
                    close_hover: it.close_hover,
                    title: &it.info.title,
                    shadow: p * cfg.shadow_opacity,
                }
            })
            .collect();
        FrameVisual {
            progress: p,
            background_alpha: smoothstep(0.0, 0.12, p),
            items,
            search,
        }
    }

    /// Loads the wallpaper and builds the blurred/dimmed background (once).
    pub fn ensure_background(&mut self, gfx: &Gfx, cfg: &Config) {
        if self.bg.is_some() {
            return;
        }
        let wp = wallpaper_for(self.mon.rect);
        let bmp = wp.path.as_ref().and_then(|p| {
            gfx.load_image(p, self.mon.rect.w as u32, self.mon.rect.h as u32)
                .map_err(|e| tracing::warn!("wallpaper {}: {e:#}", p.display()))
                .ok()
        });
        let (r, g, b) = wp.color;
        let rect = self.rect();
        match build_background(
            gfx,
            bmp.as_ref().map(|b| (b, wp.fit)),
            color(r, g, b, 1.0),
            self.mon.rect,
            rect,
            cfg.blur * self.mx.scale,
            cfg.dim,
        ) {
            Ok(bg) => self.bg = Some(bg),
            Err(e) => tracing::warn!("background: {e:#}"),
        }
    }

    /// Loads icons for items that have no captured frame yet.
    pub fn ensure_icons(&self, gfx: &Gfx, captures: &CaptureManager, icons: &mut IconCache) {
        for it in &self.items {
            let key = it.info.hwnd.0 as isize;
            if icons.contains_key(&key) || captures.frame(it.info.hwnd).is_some() {
                continue;
            }
            let size = (64.0 * self.mx.scale).round() as u32;
            let bmp = window_icon(it.info.hwnd, it.info.pid, size.max(32))
                .and_then(|icon| gfx.bitmap_from_hicon(icon.icon).ok());
            icons.insert(key, bmp);
        }
    }

    /// Draws a frame (the caller has called BeginDraw on `dc`).
    pub fn draw(
        &self,
        gfx: &Gfx,
        scene: &mut Scene,
        dc: &ID2D1DeviceContext,
        frame: &FrameVisual,
    ) -> Result<()> {
        let r = self.rect();
        scene.draw(gfx, dc, (r.w, r.h), self.bg.as_ref(), &self.mx, frame)
    }
}
