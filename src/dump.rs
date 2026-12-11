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

/// `--dump-overview`: renders the real overview (captures, wallpaper, corners,
/// shadows) offscreen at `progress` and writes it as PNG.
pub fn dump_overview(cfg: &Config, cli: &crate::Cli, out: &Path) -> Result<()> {
    use crate::capture::CaptureManager;
    use crate::render::scene::Scene;
    use crate::view::{IconCache, View};
    use std::time::{Duration, Instant};

    let monitors = enumerate_monitors();
    let mon = *monitors
        .get(cli.monitor)
        .with_context(|| format!("no monitor {}", cli.monitor))?;
    let gfx = Gfx::new()?;
    let mut scene = Scene::new(&gfx)?;
    let mut captures = CaptureManager::new(&gfx)?;
    let mut icons = IconCache::new();
    let mut view = View::new(mon, cfg, None);
    let windows = enumerate_windows();
    view.populate(&windows);

    let search = cli.search.clone().unwrap_or_default();
    if !search.is_empty() {
        let q = search.to_lowercase();
        for it in &mut view.items {
            it.filtered = !(it.info.title.to_lowercase().contains(&q)
                || it.info.process.to_lowercase().contains(&q));
            it.shown = if it.filtered { 0.0 } else { 1.0 };
        }
        view.relayout(false);
    }

    let t0 = Instant::now();
    view.ensure_background(&gfx, cfg);
    let t_bg = t0.elapsed();
    scene.prepare(&gfx, &view.mx)?;

    let hwnds: Vec<_> = view.items.iter().map(|i| i.info.hwnd).collect();
    captures.ensure(&hwnds);
    let want = view.items.iter().filter(|i| !i.info.minimized).count();
    let deadline = Instant::now() + Duration::from_millis(2000);
    loop {
        captures.poll(&gfx);
        let have = view
            .items
            .iter()
            .filter(|i| !i.info.minimized && captures.frame(i.info.hwnd).is_some())
            .count();
        if have >= want || Instant::now() > deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    view.ensure_icons(&gfx, &captures, &mut icons);
    if let Some(h) = cli.hover {
        if let Some(it) = view.items.get_mut(h) {
            it.hover = 1.0;
        }
    }

    let p = cli.progress.clamp(0.0, 1.0) as f32;
    let frame = view.frame(
        p,
        cfg,
        &captures,
        &icons,
        cfg.search.then_some((search.as_str(), p)),
    );
    let (w, h) = (view.rect().w as u32, view.rect().h as u32);
    gfx.render_to_png(w, h, out, |dc| view.draw(&gfx, &mut scene, dc, &frame))?;

    println!(
        "wrote {} (progress {p}, background built in {t_bg:?})",
        out.display()
    );
    for (i, it) in view.items.iter().enumerate() {
        let f = captures.frame(it.info.hwnd);
        println!(
            "  [{i}] \"{}\" min={} frame={:?} outer={:?} visible={:?}",
            it.info.title,
            it.info.minimized,
            f.map(|c| (c.width, c.height)),
            it.info.outer,
            it.info.rect
        );
    }
    Ok(())
}
