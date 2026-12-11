//! Debug flags that render to PNG so the result can be inspected without a screen.

use crate::config::Config;
use crate::model::{layout_area, layout_for_monitor, Metrics};
use crate::render::gfx::{color, rf, rounded, wide, Gfx};
use crate::windows_enum::{enumerate_monitors, enumerate_windows};
use anyhow::{Context, Result};
use std::path::Path;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, D2D1_DRAW_TEXT_OPTIONS_CLIP};
use windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL;

/// `--dump-layout`: original rects as outlines, layout targets as filled boxes with
/// titles, on one monitor's work area.
pub fn dump_layout(cfg: &Config, monitor_index: usize, out: &Path) -> Result<()> {
    let monitors = enumerate_monitors();
    let mon = monitors
        .get(monitor_index)
        .with_context(|| format!("no monitor {monitor_index}"))?;
    let mx = Metrics::new(cfg, mon.scale);
    let entries = layout_for_monitor(&enumerate_windows(), mon, &mx);
    let gfx = Gfx::new()?;
    let (w, h) = (mon.work.w as u32, mon.work.h as u32);
    let font = gfx.text_format(mx.title_font, 400)?;
    let bg = gfx.solid(color(0.11, 0.12, 0.15, 1.0))?;
    let area_brush = gfx.solid(color(0.4, 0.4, 0.45, 1.0))?;
    let orig = gfx.solid(color(1.0, 0.45, 0.3, 0.8))?;
    let fill = gfx.solid(color(0.35, 0.55, 0.95, 0.85))?;
    let text = gfx.solid(color(1.0, 1.0, 1.0, 1.0))?;
    let area = layout_area(mon, &mx).offset(-mon.work.x, -mon.work.y);
    gfx.render_to_png(w, h, out, |dc: &ID2D1DeviceContext| {
        // SAFETY: drawing calls inside BeginDraw/EndDraw on the owning thread.
        unsafe {
            dc.Clear(Some(&color(0.0, 0.0, 0.0, 1.0)));
            dc.FillRectangle(
                &rf(crate::layout::Rect::new(0.0, 0.0, w as f32, h as f32)),
                &bg,
            );
            dc.DrawRectangle(&rf(area), &area_brush, 2.0, None);
            for (info, _) in &entries {
                let r = info.rect.offset(-mon.work.x, -mon.work.y);
                dc.DrawRectangle(&rf(r), &orig, 3.0, None);
            }
            for (info, target) in &entries {
                let t = target.offset(-mon.work.x, -mon.work.y);
                dc.FillRoundedRectangle(&rounded(t, mx.radius), &fill);
                let label = format!(
                    "{} ({}){}",
                    info.title,
                    info.process,
                    if info.minimized { " [min]" } else { "" }
                );
                let lr = crate::layout::Rect::new(t.x, t.bottom() + mx.title_gap, t.w, mx.title_h);
                dc.DrawText(
                    &wide(&label),
                    &font,
                    &rf(lr),
                    &text,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
        Ok(())
    })?;
    println!("wrote {} ({} windows)", out.display(), entries.len());
    for (info, t) in &entries {
        println!("  \"{}\" {:?} -> {:?}", info.title, info.rect, t);
    }
    Ok(())
}
