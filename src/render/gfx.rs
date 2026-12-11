//! Shared graphics device: D3D11 + D2D device context + DirectWrite + WIC, plus small
//! helpers (brushes, text formats, image loading, offscreen PNG export).

use crate::layout::Rect;
use anyhow::{Context, Result};
use std::path::Path;
use windows::core::{Interface, HSTRING};
use windows::Win32::Foundation::{GENERIC_READ, HMODULE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1,
    ID2D1SolidColorBrush, D2D1_BITMAP_OPTIONS, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_CPU_READ, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_MAP_OPTIONS_READ, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeMedianCut,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::WindowsAndMessaging::HICON;

pub struct Gfx {
    pub d3d: ID3D11Device,
    pub d3d_ctx: ID3D11DeviceContext,
    pub dxgi: IDXGIDevice,
    pub d2d_factory: ID2D1Factory1,
    pub d2d_device: ID2D1Device,
    pub dc: ID2D1DeviceContext,
    pub dwrite: IDWriteFactory,
    pub wic: IWICImagingFactory,
}

pub fn rf(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.right(),
        bottom: r.bottom(),
    }
}

pub fn rounded(r: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    let radius = radius.min(r.w * 0.5).min(r.h * 0.5).max(0.0);
    D2D1_ROUNDED_RECT {
        rect: rf(r),
        radiusX: radius,
        radiusY: radius,
    }
}

pub const fn color(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn bitmap_props(options: D2D1_BITMAP_OPTIONS) -> D2D1_BITMAP_PROPERTIES1 {
    D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: options,
        ..Default::default()
    }
}

fn create_d3d_device(driver: D3D_DRIVER_TYPE) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let mut device = None;
    let mut ctx = None;
    // SAFETY: out pointers are locals; no adapter is passed.
    unsafe {
        D3D11CreateDevice(
            None,
            driver,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut ctx),
        )?;
    }
    Ok((
        device.context("no D3D11 device")?,
        ctx.context("no D3D11 context")?,
    ))
}

impl Gfx {
    pub fn new() -> Result<Self> {
        let (d3d, d3d_ctx) = create_d3d_device(D3D_DRIVER_TYPE_HARDWARE)
            .or_else(|e| {
                tracing::warn!("hardware D3D11 device failed ({e:#}), falling back to WARP");
                create_d3d_device(D3D_DRIVER_TYPE_WARP)
            })
            .context("creating D3D11 device")?;
        // Capture frame pools touch the device from their own threads.
        if let Ok(mt) = d3d.cast::<ID3D11Multithread>() {
            // SAFETY: simple setter on a valid interface.
            unsafe {
                let _ = mt.SetMultithreadProtected(true);
            }
        }
        let dxgi: IDXGIDevice = d3d.cast()?;
        // SAFETY: factory/device creation with valid arguments.
        let (d2d_factory, d2d_device, dc, dwrite, wic) = unsafe {
            let d2d_factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d_device = d2d_factory.CreateDevice(&dxgi)?;
            let dc = d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            (d2d_factory, d2d_device, dc, dwrite, wic)
        };
        Ok(Self {
            d3d,
            d3d_ctx,
            dxgi,
            d2d_factory,
            d2d_device,
            dc,
            dwrite,
            wic,
        })
    }

    pub fn solid(&self, c: D2D1_COLOR_F) -> Result<ID2D1SolidColorBrush> {
        // SAFETY: c is a valid color struct.
        Ok(unsafe { self.dc.CreateSolidColorBrush(&c, None)? })
    }

    /// Single-line, centered text format with ellipsis trimming.
    pub fn text_format(&self, size_px: f32, weight: i32) -> Result<IDWriteTextFormat> {
        // SAFETY: string arguments are valid HSTRINGs for the duration of the call.
        unsafe {
            let fmt = self.dwrite.CreateTextFormat(
                &HSTRING::from("Segoe UI Variable Text"),
                None,
                DWRITE_FONT_WEIGHT(weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size_px,
                &HSTRING::from("nl-nl"),
            )?;
            fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let sign = self.dwrite.CreateEllipsisTrimmingSign(&fmt)?;
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            fmt.SetTrimming(&trimming, &sign)?;
            Ok(fmt)
        }
    }

    /// A bitmap that can be drawn to and drawn with.
    pub fn target_bitmap(&self, w: u32, h: u32) -> Result<ID2D1Bitmap1> {
        let props = bitmap_props(D2D1_BITMAP_OPTIONS_TARGET);
        // SAFETY: no source data; props is a valid local.
        Ok(unsafe {
            self.dc.CreateBitmap(
                D2D_SIZE_U {
                    width: w.max(1),
                    height: h.max(1),
                },
                None,
                0,
                &props,
            )?
        })
    }

    fn bitmap_from_wic(&self, src: &IWICBitmapSource) -> Result<ID2D1Bitmap1> {
        // SAFETY: COM calls on valid interfaces.
        unsafe {
            let conv = self.wic.CreateFormatConverter()?;
            conv.Initialize(
                src,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeMedianCut,
            )?;
            let props = bitmap_props(D2D1_BITMAP_OPTIONS_NONE);
            Ok(self.dc.CreateBitmapFromWicBitmap(&conv, Some(&props))?)
        }
    }

    /// Decodes an image file, downscaled (keeping aspect) to fit `max_w`x`max_h`.
    pub fn load_image(&self, path: &Path, max_w: u32, max_h: u32) -> Result<ID2D1Bitmap1> {
        // SAFETY: COM calls on valid interfaces; the path HSTRING outlives the call.
        unsafe {
            let decoder = self.wic.CreateDecoderFromFilename(
                &HSTRING::from(path.as_os_str()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )?;
            let frame = decoder.GetFrame(0)?;
            let (mut w, mut h) = (0u32, 0u32);
            frame.GetSize(&mut w, &mut h)?;
            let s = (max_w as f64 / w as f64)
                .max(max_h as f64 / h as f64)
                .min(1.0);
            let src: IWICBitmapSource = if s < 1.0 {
                let scaler = self.wic.CreateBitmapScaler()?;
                scaler.Initialize(
                    &frame,
                    ((w as f64 * s).round() as u32).max(1),
                    ((h as f64 * s).round() as u32).max(1),
                    WICBitmapInterpolationModeFant,
                )?;
                scaler.cast()?
            } else {
                frame.cast()?
            };
            self.bitmap_from_wic(&src)
        }
    }

    pub fn bitmap_from_hicon(&self, icon: HICON) -> Result<ID2D1Bitmap1> {
        // SAFETY: icon is a valid icon handle owned by the caller.
        unsafe {
            let bmp = self.wic.CreateBitmapFromHICON(icon)?;
            self.bitmap_from_wic(&bmp.cast()?)
        }
    }

    pub fn bitmap_from_bgra(&self, w: u32, h: u32, pixels: &[u8]) -> Result<ID2D1Bitmap1> {
        let props = bitmap_props(D2D1_BITMAP_OPTIONS_NONE);
        // SAFETY: pixels holds w*h*4 bytes, checked below.
        anyhow::ensure!(pixels.len() >= (w * h * 4) as usize);
        Ok(unsafe {
            self.dc.CreateBitmap(
                D2D_SIZE_U {
                    width: w,
                    height: h,
                },
                Some(pixels.as_ptr() as *const _),
                w * 4,
                &props,
            )?
        })
    }

    /// Renders `draw` into an offscreen `w`x`h` bitmap and writes it as PNG.
    pub fn render_to_png(
        &self,
        w: u32,
        h: u32,
        path: &Path,
        draw: impl FnOnce(&ID2D1DeviceContext) -> Result<()>,
    ) -> Result<()> {
        let target = self.target_bitmap(w, h)?;
        // SAFETY: target belongs to this device context; draw calls happen between
        // BeginDraw/EndDraw on this thread.
        unsafe {
            self.dc.SetTarget(&target);
            self.dc.BeginDraw();
            let r = draw(&self.dc);
            self.dc.EndDraw(None, None)?;
            self.dc.SetTarget(None);
            r?;
        }
        let pixels = self.read_pixels(&target, w, h)?;
        let mut img = image::RgbaImage::new(w, h);
        for (dst, src) in img.pixels_mut().zip(pixels.chunks_exact(4)) {
            let a = src[3];
            let un = |c: u8| -> u8 {
                if a == 0 {
                    0
                } else {
                    ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8
                }
            };
            *dst = image::Rgba([un(src[2]), un(src[1]), un(src[0]), a]);
        }
        img.save(path)
            .with_context(|| format!("writing {}", path.display()))?;
        Ok(())
    }

    /// Copies a GPU bitmap to tightly packed premultiplied BGRA bytes.
    pub fn read_pixels(&self, src: &ID2D1Bitmap1, w: u32, h: u32) -> Result<Vec<u8>> {
        let props = bitmap_props(D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW);
        // SAFETY: the mapped memory is read within its row pitch and unmapped after.
        unsafe {
            let cpu = self.dc.CreateBitmap(
                D2D_SIZE_U {
                    width: w,
                    height: h,
                },
                None,
                0,
                &props,
            )?;
            cpu.CopyFromBitmap(None, src, None)?;
            let map = cpu.Map(D2D1_MAP_OPTIONS_READ)?;
            let mut out = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h as usize {
                let row = std::slice::from_raw_parts(
                    map.bits.add(y * map.pitch as usize),
                    (w * 4) as usize,
                );
                out.extend_from_slice(row);
            }
            cpu.Unmap()?;
            Ok(out)
        }
    }
}
