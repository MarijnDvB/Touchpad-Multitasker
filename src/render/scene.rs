//! Draws one monitor's overview frame: background, windows, hover UI, search bar.
//! Everything is a function of the [`FrameVisual`] the app builds from `progress`.

use super::gfx::{color, rf, rounded, wide, Gfx};
use crate::layout::Rect;
use crate::model::Metrics;
use crate::shell::WallpaperFit;
use anyhow::Result;
use std::collections::HashMap;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_BORDER_MODE_HARD, D2D1_COLOR_F, D2D1_COMPOSITE_MODE_SOURCE_OVER, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1GaussianBlur, CLSID_D2D1Shadow, ID2D1Bitmap1, ID2D1DeviceContext, ID2D1Effect,
    ID2D1SolidColorBrush, D2D1_BITMAP_BRUSH_PROPERTIES1, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_GAUSSIANBLUR_PROP_BORDER_MODE,
    D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION, D2D1_INTERPOLATION_MODE,
    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_INTERPOLATION_MODE_LINEAR,
    D2D1_PROPERTY_TYPE_ENUM, D2D1_PROPERTY_TYPE_FLOAT, D2D1_PROPERTY_TYPE_VECTOR4,
    D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION, D2D1_SHADOW_PROP_COLOR,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, IDWriteTextLayout, DWRITE_MEASURING_MODE_NATURAL, DWRITE_TEXT_METRICS,
};
use windows_numerics::{Matrix3x2, Vector2};

/// One window as it should appear this frame (overlay-local coordinates).
pub struct ItemVisual<'a> {
    pub rect: Rect,
    pub radius: f32,
    pub opacity: f32,
    /// Captured content and the source rect inside that bitmap (pixels).
    pub content: Option<(&'a ID2D1Bitmap1, Rect)>,
    pub icon: Option<&'a ID2D1Bitmap1>,
    /// Hover UI visibility 0..1 (highlight, title, close button).
    pub hover: f32,
    /// Close button hover 0..1.
    pub close_hover: f32,
    pub title: &'a str,
    pub shadow: f32,
}

pub struct FrameVisual<'a> {
    pub progress: f32,
    /// Opacity of the whole background (fades in at the very start).
    pub background_alpha: f32,
    pub items: Vec<ItemVisual<'a>>,
    /// Search bar text and visibility.
    pub search: Option<(&'a str, f32)>,
}

/// Cached background for one monitor: the wallpaper and its blurred, dimmed copy,
/// both at overlay size.
pub struct Background {
    pub sharp: ID2D1Bitmap1,
    pub blurred: ID2D1Bitmap1,
}

/// Pre-blurred rounded-rect shadow, drawn as a 9-slice at any size.
struct ShadowSprite {
    bitmap: ID2D1Bitmap1,
    size: f32,
    /// Distance from the sprite edge to the uniform middle part.
    inset: f32,
    /// How far the shadow extends outside the window rect.
    pad: f32,
}

/// Center of the close button for a window drawn at `r`.
pub fn close_button_center(r: Rect, mx: &Metrics) -> (f32, f32) {
    (r.right() - mx.close_r * 0.35, r.y + mx.close_r * 0.35)
}

/// Rect of the title pill below a window drawn at `r` with text width `text_w`.
pub fn title_rect(r: Rect, mx: &Metrics, text_w: f32) -> Rect {
    let pad = 12.0 * mx.scale;
    let max_w = r.w.max(160.0 * mx.scale);
    let w = (text_w + 2.0 * pad).min(max_w);
    let (cx, _) = r.center();
    Rect::new(cx - w * 0.5, r.bottom() + mx.title_gap, w, mx.title_h)
}

pub fn search_rect(overlay_w: f32, mx: &Metrics) -> Rect {
    Rect::new(
        (overlay_w - mx.search_w) * 0.5,
        mx.margin * 0.75,
        mx.search_w,
        mx.search_h,
    )
}

pub struct Scene {
    white: ID2D1SolidColorBrush,
    brush: ID2D1SolidColorBrush,
    shadows: HashMap<(u32, u32), ShadowSprite>,
    fonts: HashMap<u32, IDWriteTextFormat>,
    layouts: HashMap<(String, u32), (IDWriteTextLayout, f32)>,
}

fn set_float(e: &ID2D1Effect, idx: u32, v: f32) -> Result<()> {
    // SAFETY: the property index/type pair matches the effect's documented schema.
    unsafe { e.SetValue(idx, D2D1_PROPERTY_TYPE_FLOAT, &v.to_le_bytes())? };
    Ok(())
}

fn set_enum(e: &ID2D1Effect, idx: u32, v: u32) -> Result<()> {
    // SAFETY: the property index/type pair matches the effect's documented schema.
    unsafe { e.SetValue(idx, D2D1_PROPERTY_TYPE_ENUM, &v.to_le_bytes())? };
    Ok(())
}

impl Scene {
    pub fn new(gfx: &Gfx) -> Result<Self> {
        Ok(Self {
            white: gfx.solid(color(1.0, 1.0, 1.0, 1.0))?,
            brush: gfx.solid(color(1.0, 1.0, 1.0, 1.0))?,
            shadows: HashMap::new(),
            fonts: HashMap::new(),
            layouts: HashMap::new(),
        })
    }

    /// Drops per-content caches (text layouts) that are no longer needed.
    pub fn trim(&mut self) {
        if self.layouts.len() > 256 {
            self.layouts.clear();
        }
    }

    fn font(&mut self, gfx: &Gfx, px: f32) -> Result<IDWriteTextFormat> {
        let key = (px * 10.0) as u32;
        if let Some(f) = self.fonts.get(&key) {
            return Ok(f.clone());
        }
        let f = gfx.text_format(px, 500)?;
        self.fonts.insert(key, f.clone());
        Ok(f)
    }

    fn text_layout(
        &mut self,
        gfx: &Gfx,
        text: &str,
        px: f32,
        max_w: f32,
    ) -> Result<(IDWriteTextLayout, f32)> {
        let key = (text.to_owned(), (px * 10.0) as u32);
        if let Some(l) = self.layouts.get(&key) {
            return Ok(l.clone());
        }
        let font = self.font(gfx, px)?;
        // SAFETY: text and format are valid for the call; metrics is a local.
        let entry = unsafe {
            let layout =
                gfx.dwrite
                    .CreateTextLayout(&wide(text), &font, max_w.max(1.0), px * 2.0)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m)?;
            (layout, m.widthIncludingTrailingWhitespace)
        };
        self.layouts.insert(key, entry.clone());
        Ok(entry)
    }

    fn shadow_key(radius: f32, blur: f32) -> (u32, u32) {
        ((radius * 4.0) as u32, (blur * 4.0) as u32)
    }

    /// Builds cached resources for `mx`. Must be called outside BeginDraw/EndDraw,
    /// because it renders offscreen with the shared device context.
    pub fn prepare(&mut self, gfx: &Gfx, mx: &Metrics) -> Result<()> {
        let key = Self::shadow_key(mx.radius.max(1.0), mx.shadow_blur);
        if mx.shadow_blur > 0.0 && !self.shadows.contains_key(&key) {
            let sprite = build_shadow(gfx, mx.radius.max(1.0), mx.shadow_blur)?;
            self.shadows.insert(key, sprite);
        }
        Ok(())
    }

    fn set_color(&self, c: D2D1_COLOR_F) -> &ID2D1SolidColorBrush {
        // SAFETY: simple setter on a valid brush.
        unsafe { self.brush.SetColor(&c) };
        &self.brush
    }

    /// Draws a frame into `dc` (already in BeginDraw, target = overlay).
    pub fn draw(
        &mut self,
        gfx: &Gfx,
        dc: &ID2D1DeviceContext,
        size: (f32, f32),
        bg: Option<&Background>,
        mx: &Metrics,
        frame: &FrameVisual,
    ) -> Result<()> {
        let p = frame.progress.clamp(0.0, 1.0);
        // SAFETY: drawing calls between BeginDraw/EndDraw on the owning thread.
        unsafe {
            dc.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));
            let full = Rect::new(0.0, 0.0, size.0, size.1);
            match bg {
                Some(bg) => {
                    dc.DrawBitmap(
                        &bg.sharp,
                        Some(&rf(full)),
                        frame.background_alpha,
                        D2D1_INTERPOLATION_MODE_LINEAR,
                        None,
                        None,
                    );
                    dc.DrawBitmap(
                        &bg.blurred,
                        Some(&rf(full)),
                        frame.background_alpha * p,
                        D2D1_INTERPOLATION_MODE_LINEAR,
                        None,
                        None,
                    );
                }
                None => {
                    let b = self.set_color(color(0.08, 0.09, 0.11, frame.background_alpha));
                    dc.FillRectangle(&rf(full), b);
                }
            }
        }

        if let Some((text, alpha)) = frame.search {
            if alpha > 0.001 && mx.search_h > 0.0 {
                self.draw_search(gfx, dc, size.0, mx, text, alpha)?;
            }
        }

        for item in &frame.items {
            if item.opacity <= 0.001 || item.rect.w < 1.0 || item.rect.h < 1.0 {
                continue;
            }
            self.draw_item(gfx, dc, mx, item)?;
        }
        Ok(())
    }

    fn draw_item(
        &mut self,
        gfx: &Gfx,
        dc: &ID2D1DeviceContext,
        mx: &Metrics,
        it: &ItemVisual,
    ) -> Result<()> {
        let r = it.rect;
        // Shadow.
        if it.shadow > 0.001 {
            if let Some(sprite) = self
                .shadows
                .get(&Self::shadow_key(mx.radius.max(1.0), mx.shadow_blur))
            {
                draw_nine_slice(
                    dc,
                    sprite,
                    r.offset(0.0, mx.shadow_dy),
                    it.shadow * it.opacity,
                );
            }
        }
        let rr = rounded(r, it.radius);
        // SAFETY: drawing calls between BeginDraw/EndDraw on the owning thread.
        unsafe {
            match (it.content, it.icon) {
                (Some((bmp, src)), _) => {
                    let props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
                        extendModeX: D2D1_EXTEND_MODE_CLAMP,
                        extendModeY: D2D1_EXTEND_MODE_CLAMP,
                        interpolationMode: pick_interpolation(src, r),
                    };
                    let brush = dc.CreateBitmapBrush(bmp, Some(&props), None)?;
                    let sx = r.w / src.w.max(1.0);
                    let sy = r.h / src.h.max(1.0);
                    let m = Matrix3x2::translation(-src.x, -src.y)
                        * Matrix3x2::scale(sx, sy)
                        * Matrix3x2::translation(r.x, r.y);
                    brush.SetTransform(&m);
                    brush.SetOpacity(it.opacity);
                    dc.FillRoundedRectangle(&rr, &brush);
                }
                (None, icon) => {
                    let b = self.set_color(color(0.17, 0.18, 0.21, 0.96 * it.opacity));
                    dc.FillRoundedRectangle(&rr, b);
                    if let Some(icon) = icon {
                        let s = (64.0 * mx.scale).min(r.w * 0.5).min(r.h * 0.5);
                        let (cx, cy) = r.center();
                        let dst = Rect::new(cx - s * 0.5, cy - s * 0.5, s, s);
                        dc.DrawBitmap(
                            icon,
                            Some(&rf(dst)),
                            it.opacity,
                            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                            None,
                            None,
                        );
                    }
                }
            }
            // Hover highlight: soft light 2px edge.
            if it.hover > 0.001 {
                let b = self.set_color(color(1.0, 1.0, 1.0, 0.55 * it.hover * it.opacity));
                let w = 2.0 * mx.scale;
                dc.DrawRoundedRectangle(
                    &rounded(r.inset(-w * 0.5), it.radius + w * 0.5),
                    b,
                    w,
                    None,
                );
            }
        }
        if it.hover > 0.001 {
            self.draw_title(gfx, dc, mx, it)?;
            self.draw_close(dc, mx, it);
        }
        Ok(())
    }

    fn draw_title(
        &mut self,
        gfx: &Gfx,
        dc: &ID2D1DeviceContext,
        mx: &Metrics,
        it: &ItemVisual,
    ) -> Result<()> {
        if it.title.is_empty() {
            return Ok(());
        }
        let max_w = it.rect.w.max(160.0 * mx.scale) - 24.0 * mx.scale;
        let (layout, text_w) = self.text_layout(gfx, it.title, mx.title_font, max_w)?;
        let pill = title_rect(it.rect, mx, text_w);
        let a = it.hover * it.opacity;
        // SAFETY: drawing calls between BeginDraw/EndDraw on the owning thread.
        unsafe {
            let b = self.set_color(color(0.10, 0.10, 0.12, 0.82 * a));
            dc.FillRoundedRectangle(&rounded(pill, pill.h * 0.5), b);
            let _ = layout.SetMaxWidth(pill.w - 24.0 * mx.scale);
            self.white.SetOpacity(a);
            let origin = Vector2::new(
                pill.x + 12.0 * mx.scale,
                pill.y + (pill.h - mx.title_font * 2.0) * 0.5,
            );
            dc.DrawTextLayout(origin, &layout, &self.white, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            self.white.SetOpacity(1.0);
        }
        Ok(())
    }

    fn draw_close(&self, dc: &ID2D1DeviceContext, mx: &Metrics, it: &ItemVisual) {
        let (cx, cy) = close_button_center(it.rect, mx);
        let a = it.hover * it.opacity;
        let rad = mx.close_r;
        let shade = 0.22 + 0.18 * it.close_hover;
        // SAFETY: drawing calls between BeginDraw/EndDraw on the owning thread.
        unsafe {
            let e = D2D1_ELLIPSE {
                point: Vector2::new(cx, cy),
                radiusX: rad,
                radiusY: rad,
            };
            let b = self.set_color(color(shade, shade, shade + 0.02, 0.95 * a));
            dc.FillEllipse(&e, b);
            let k = rad * 0.32;
            let b = self.set_color(color(1.0, 1.0, 1.0, a));
            let w = 1.6 * mx.scale;
            dc.DrawLine(
                Vector2::new(cx - k, cy - k),
                Vector2::new(cx + k, cy + k),
                b,
                w,
                None,
            );
            dc.DrawLine(
                Vector2::new(cx - k, cy + k),
                Vector2::new(cx + k, cy - k),
                b,
                w,
                None,
            );
        }
    }

    fn draw_search(
        &mut self,
        gfx: &Gfx,
        dc: &ID2D1DeviceContext,
        overlay_w: f32,
        mx: &Metrics,
        text: &str,
        alpha: f32,
    ) -> Result<()> {
        let r = search_rect(overlay_w, mx);
        let font = self.font(gfx, 14.0 * mx.scale)?;
        let (label, text_alpha) = if text.is_empty() {
            ("Typ om te zoeken…", 0.55)
        } else {
            (text, 1.0)
        };
        // SAFETY: drawing calls between BeginDraw/EndDraw on the owning thread.
        unsafe {
            let b = self.set_color(color(1.0, 1.0, 1.0, 0.14 * alpha));
            dc.FillRoundedRectangle(&rounded(r, r.h * 0.5), b);
            let b = self.set_color(color(1.0, 1.0, 1.0, 0.18 * alpha));
            dc.DrawRoundedRectangle(&rounded(r.inset(0.5), r.h * 0.5), b, 1.0, None);
            let b = self.set_color(color(1.0, 1.0, 1.0, text_alpha * alpha));
            dc.DrawText(
                &wide(label),
                &font,
                &rf(Rect::new(r.x + r.h * 0.5, r.y, r.w - r.h, r.h)),
                b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        Ok(())
    }
}

/// High-quality cubic for strong downscales (no shimmering), linear otherwise.
fn pick_interpolation(src: Rect, dst: Rect) -> D2D1_INTERPOLATION_MODE {
    if dst.w < src.w * 0.9 {
        D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC
    } else {
        D2D1_INTERPOLATION_MODE_LINEAR
    }
}

fn build_shadow(gfx: &Gfx, radius: f32, blur: f32) -> Result<ShadowSprite> {
    let pad = (blur * 3.0).ceil();
    let shape = 2.0 * (radius + pad) + 8.0;
    let size = shape + 2.0 * pad;
    let inset = pad + radius + pad;
    let src = gfx.target_bitmap(size as u32, size as u32)?;
    let out = gfx.target_bitmap(size as u32, size as u32)?;
    // SAFETY: offscreen drawing between BeginDraw/EndDraw; previous target restored.
    unsafe {
        let dc = &gfx.dc;
        let white = gfx.solid(color(1.0, 1.0, 1.0, 1.0))?;
        dc.SetTarget(&src);
        dc.BeginDraw();
        dc.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));
        dc.FillRoundedRectangle(&rounded(Rect::new(pad, pad, shape, shape), radius), &white);
        dc.EndDraw(None, None)?;

        let fx = dc.CreateEffect(&CLSID_D2D1Shadow)?;
        fx.SetInput(0, &src, true);
        set_float(&fx, D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32, blur)?;
        let black: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
        let bytes: Vec<u8> = black.iter().flat_map(|f| f.to_le_bytes()).collect();
        fx.SetValue(
            D2D1_SHADOW_PROP_COLOR.0 as u32,
            D2D1_PROPERTY_TYPE_VECTOR4,
            &bytes,
        )?;
        dc.SetTarget(&out);
        dc.BeginDraw();
        dc.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));
        dc.DrawImage(
            &fx.GetOutput()?,
            None,
            None,
            D2D1_INTERPOLATION_MODE_LINEAR,
            D2D1_COMPOSITE_MODE_SOURCE_OVER,
        );
        dc.EndDraw(None, None)?;
        dc.SetTarget(None);
    }
    Ok(ShadowSprite {
        bitmap: out,
        size,
        inset,
        pad,
    })
}

fn draw_nine_slice(dc: &ID2D1DeviceContext, s: &ShadowSprite, window: Rect, opacity: f32) {
    let d = window.inset(-s.pad);
    let (l, sz) = (s.inset, s.size);
    let lx = l.min(d.w * 0.5);
    let ly = l.min(d.h * 0.5);
    let sxs = [0.0, l, sz - l, sz];
    let dxs = [d.x, d.x + lx, d.right() - lx, d.right()];
    let sys = [0.0, l, sz - l, sz];
    let dys = [d.y, d.y + ly, d.bottom() - ly, d.bottom()];
    for j in 0..3 {
        for i in 0..3 {
            if dxs[i + 1] - dxs[i] < 0.01 || dys[j + 1] - dys[j] < 0.01 {
                continue;
            }
            let src = D2D_RECT_F {
                left: sxs[i],
                top: sys[j],
                right: sxs[i + 1],
                bottom: sys[j + 1],
            };
            let dst = D2D_RECT_F {
                left: dxs[i],
                top: dys[j],
                right: dxs[i + 1],
                bottom: dys[j + 1],
            };
            // SAFETY: drawing call between BeginDraw/EndDraw on the owning thread.
            unsafe {
                dc.DrawBitmap(
                    &s.bitmap,
                    Some(&dst),
                    opacity,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    Some(&src),
                    None,
                );
            }
        }
    }
}

/// Builds the cached background: `wallpaper` drawn to fill `monitor` (shifted to the
/// overlay at `overlay`), plus a blurred and dimmed copy.
pub fn build_background(
    gfx: &Gfx,
    wallpaper: Option<(&ID2D1Bitmap1, WallpaperFit)>,
    fill: D2D1_COLOR_F,
    monitor: Rect,
    overlay: Rect,
    blur: f32,
    dim: f32,
) -> Result<Background> {
    let (w, h) = (overlay.w as u32, overlay.h as u32);
    let sharp = gfx.target_bitmap(w, h)?;
    let blurred = gfx.target_bitmap(w, h)?;
    // SAFETY: offscreen drawing between BeginDraw/EndDraw; target reset afterwards.
    unsafe {
        let dc = &gfx.dc;
        dc.SetTarget(&sharp);
        dc.BeginDraw();
        dc.Clear(Some(&fill));
        if let Some((wp, fit)) = wallpaper {
            let sz = wp.GetSize();
            let (iw, ih) = match fit {
                WallpaperFit::Fill => {
                    let s = (monitor.w / sz.width).max(monitor.h / sz.height);
                    (sz.width * s, sz.height * s)
                }
                WallpaperFit::Fit => {
                    let s = (monitor.w / sz.width).min(monitor.h / sz.height);
                    (sz.width * s, sz.height * s)
                }
                WallpaperFit::Stretch => (monitor.w, monitor.h),
                WallpaperFit::Center => (sz.width, sz.height),
            };
            // Centered on the monitor, shifted into overlay coordinates.
            let img = Rect::new(
                (monitor.w - iw) * 0.5 + monitor.x - overlay.x,
                (monitor.h - ih) * 0.5 + monitor.y - overlay.y,
                iw,
                ih,
            );
            dc.DrawBitmap(
                wp,
                Some(&rf(img)),
                1.0,
                D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                None,
                None,
            );
        }
        dc.EndDraw(None, None)?;

        let fx = dc.CreateEffect(&CLSID_D2D1GaussianBlur)?;
        fx.SetInput(0, &sharp, true);
        set_float(
            &fx,
            D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32,
            blur.max(0.0),
        )?;
        set_enum(
            &fx,
            D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32,
            D2D1_BORDER_MODE_HARD.0 as u32,
        )?;
        dc.SetTarget(&blurred);
        dc.BeginDraw();
        dc.Clear(Some(&fill));
        dc.DrawImage(
            &fx.GetOutput()?,
            None,
            None,
            D2D1_INTERPOLATION_MODE_LINEAR,
            D2D1_COMPOSITE_MODE_SOURCE_OVER,
        );
        let black = gfx.solid(color(0.0, 0.0, 0.0, dim))?;
        dc.FillRectangle(&rf(Rect::new(0.0, 0.0, overlay.w, overlay.h)), &black);
        dc.EndDraw(None, None)?;
        dc.SetTarget(None);
    }
    Ok(Background { sharp, blurred })
}
