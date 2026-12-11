//! Windows.Graphics.Capture sessions per window, with the last frame cached per
//! HWND as a D2D bitmap (our own copy, so the frame pool buffers are released
//! immediately and opening never starts empty).
//!
//! Frames are polled from the UI thread with `TryGetNextFrame` on free-threaded
//! pools: no callbacks, so no cross-thread access to the D2D context.

use crate::layout::Rect;
use crate::render::gfx::Gfx;
use anyhow::{Context, Result};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Instant;
use windows::core::Interface;
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureAccess, GraphicsCaptureAccessKind,
    GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1,
};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Texture2D, D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGISurface;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;

struct Session {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    pool_size: SizeInt32,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

/// Last frame of a window.
pub struct Cached {
    texture: ID3D11Texture2D,
    pub bitmap: ID2D1Bitmap1,
    pub width: u32,
    pub height: u32,
    pub when: Instant,
}

pub struct CaptureManager {
    device: IDirect3DDevice,
    sessions: HashMap<isize, Session>,
    cache: HashMap<isize, Cached>,
    /// Sessions that could not be created (e.g. protected windows); not retried
    /// until the next `retain`.
    failed: HashMap<isize, ()>,
    /// Sessions being created on a worker thread.
    in_flight: HashMap<isize, ()>,
    tx: Sender<(isize, Result<Session, String>)>,
    rx: Receiver<(isize, Result<Session, String>)>,
}

/// Asks once for borderless capture (no yellow border). Runs on a background MTA
/// thread because the async call blocks.
pub fn request_borderless_access() {
    std::thread::spawn(|| {
        let r = GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless)
            .and_then(|op| op.join());
        match r {
            Ok(status) => tracing::info!("borderless capture access: {status:?}"),
            Err(e) => tracing::warn!("borderless capture access request failed: {e}"),
        }
    });
}

impl CaptureManager {
    pub fn new(gfx: &Gfx) -> Result<Self> {
        // SAFETY: the DXGI device is valid; the result is a WinRT wrapper of it.
        let device: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&gfx.dxgi)? }.cast()?;
        let (tx, rx) = channel();
        Ok(Self {
            device,
            sessions: HashMap::new(),
            cache: HashMap::new(),
            failed: HashMap::new(),
            in_flight: HashMap::new(),
            tx,
            rx,
        })
    }

    fn missing(&self, hwnds: &[HWND]) -> Vec<isize> {
        hwnds
            .iter()
            .map(|h| h.0 as isize)
            .filter(|k| {
                !self.sessions.contains_key(k)
                    && !self.failed.contains_key(k)
                    && !self.in_flight.contains_key(k)
            })
            .collect()
    }

    /// Starts capture sessions for `hwnds` on a worker thread (creating a session
    /// takes tens of milliseconds); `poll` picks them up when ready.
    pub fn ensure_async(&mut self, hwnds: &[HWND]) {
        let todo = self.missing(hwnds);
        if todo.is_empty() {
            return;
        }
        for k in &todo {
            self.in_flight.insert(*k, ());
        }
        let device = AgileDevice(self.device.clone());
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let device = device;
            for key in todo {
                let r = start(&device.0, HWND(key as *mut _)).map_err(|e| format!("{e:#}"));
                if tx.send((key, r)).is_err() {
                    break;
                }
            }
        });
    }

    /// Starts capture sessions for `hwnds` on this thread (used by the dumps).
    pub fn ensure(&mut self, hwnds: &[HWND]) {
        for key in self.missing(hwnds) {
            let r = start(&self.device, HWND(key as *mut _)).map_err(|e| format!("{e:#}"));
            self.accept(key, r);
        }
    }

    fn accept(&mut self, key: isize, r: Result<Session, String>) {
        self.in_flight.remove(&key);
        match r {
            Ok(s) => {
                self.sessions.insert(key, s);
            }
            Err(e) => {
                tracing::debug!("capture of {key:#x} not possible: {e}");
                self.failed.insert(key, ());
            }
        }
    }

    fn drain_started(&mut self) {
        while let Ok((key, r)) = self.rx.try_recv() {
            self.accept(key, r);
        }
    }
}

/// Session objects are agile WinRT objects (free-threaded frame pool), safe to
/// create on a worker thread and use on the UI thread.
// SAFETY: see above; the session is only ever used by one thread at a time.
unsafe impl Send for Session {}

/// The WinRT Direct3D device wrapper is agile as well.
struct AgileDevice(IDirect3DDevice);
// SAFETY: IDirect3DDevice from CreateDirect3D11DeviceFromDXGIDevice is agile and
// the underlying D3D11 device is multithread-protected (see Gfx::new).
unsafe impl Send for AgileDevice {}

fn start(device: &IDirect3DDevice, hwnd: HWND) -> Result<Session> {
    {
        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        // SAFETY: hwnd is a top-level window handle (may be stale: then it errors).
        let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(hwnd)? };
        let size = item.Size()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            size,
        )?;
        let session = pool.CreateCaptureSession(&item)?;
        if let Err(e) = session.SetIsBorderRequired(false) {
            tracing::debug!("IsBorderRequired=false not available: {e}");
        }
        let _ = session.SetIsCursorCaptureEnabled(false);
        session.StartCapture().context("StartCapture")?;
        Ok(Session {
            pool,
            session,
            pool_size: size,
        })
    }
}

impl CaptureManager {
    /// Stops sessions for windows not in `keep`. The frame cache of windows that
    /// still exist is kept.
    pub fn retain(&mut self, keep: &[HWND]) {
        let keep: Vec<isize> = keep.iter().map(|h| h.0 as isize).collect();
        self.sessions.retain(|k, _| keep.contains(k));
        self.failed.retain(|k, _| keep.contains(k));
    }

    /// Stops all sessions (keeps the cached frames).
    pub fn stop_all(&mut self) {
        self.sessions.clear();
        self.failed.clear();
    }

    pub fn session_count(&self) -> usize {
        self.sessions.len()
    }

    /// Drops cached frames of windows that are gone.
    pub fn forget(&mut self, alive: impl Fn(isize) -> bool) {
        self.cache.retain(|k, _| alive(*k));
    }

    /// Pulls the newest frame of every session into the cache. Returns how many
    /// windows got a new frame.
    pub fn poll(&mut self, gfx: &Gfx) -> usize {
        self.drain_started();
        let mut updated = 0;
        let keys: Vec<isize> = self.sessions.keys().copied().collect();
        for key in keys {
            match self.poll_one(gfx, key) {
                Ok(true) => updated += 1,
                Ok(false) => {}
                Err(e) => tracing::debug!("capture poll {key:#x}: {e:#}"),
            }
        }
        updated
    }

    fn poll_one(&mut self, gfx: &Gfx, key: isize) -> Result<bool> {
        let s = self.sessions.get_mut(&key).context("no session")?;
        // Drain to the newest frame.
        let mut latest = None;
        while let Ok(f) = s.pool.TryGetNextFrame() {
            if let Some(old) = latest.replace(f) {
                let _ = old.Close();
            }
        }
        let Some(frame) = latest else {
            return Ok(false);
        };
        let size = frame.ContentSize()?;
        let surface = frame.Surface()?;
        // SAFETY: COM interface query on a valid WinRT surface.
        let src: ID3D11Texture2D = unsafe {
            surface
                .cast::<IDirect3DDxgiInterfaceAccess>()?
                .GetInterface()?
        };
        let (w, h) = (size.Width.max(1) as u32, size.Height.max(1) as u32);
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: desc is a local out struct.
        unsafe { src.GetDesc(&mut desc) };
        let (w, h) = (w.min(desc.Width), h.min(desc.Height));

        let reuse = self
            .cache
            .get(&key)
            .is_some_and(|c| c.width == w && c.height == h);
        if !reuse {
            let cached = create_cached(gfx, w, h)?;
            self.cache.insert(key, cached);
        }
        let c = self.cache.get_mut(&key).context("cache entry")?;
        let bx = D3D11_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: w,
            bottom: h,
            back: 1,
        };
        // SAFETY: both textures live on the same device; the box lies within both.
        unsafe {
            gfx.d3d_ctx
                .CopySubresourceRegion(&c.texture, 0, 0, 0, 0, &src, 0, Some(&bx));
        }
        c.when = Instant::now();
        let _ = frame.Close();

        // Window resized: recreate the pool at the new size.
        if size.Width != s.pool_size.Width || size.Height != s.pool_size.Height {
            s.pool.Recreate(
                &self.device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                size,
            )?;
            s.pool_size = size;
        }
        Ok(true)
    }

    pub fn frame(&self, hwnd: HWND) -> Option<&Cached> {
        self.cache.get(&(hwnd.0 as isize))
    }

    pub fn has_session(&self, hwnd: HWND) -> bool {
        self.sessions.contains_key(&(hwnd.0 as isize))
    }
}

fn create_cached(gfx: &Gfx, w: u32, h: u32) -> Result<Cached> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
        ..Default::default()
    };
    // SAFETY: texture creation with a fully initialised desc; the bitmap wraps
    // that texture's surface on the same device.
    unsafe {
        let mut tex = None;
        gfx.d3d.CreateTexture2D(&desc, None, Some(&mut tex))?;
        let texture = tex.context("CreateTexture2D returned nothing")?;
        let surface: IDXGISurface = texture.cast()?;
        let bitmap = gfx.dc.CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
        Ok(Cached {
            texture,
            bitmap,
            width: w,
            height: h,
            when: Instant::now(),
        })
    }
}

/// Source rect of the visible window inside a captured frame. WGC frames can
/// include the invisible resize borders (GetWindowRect size); crop those so the
/// content maps exactly onto the DWM frame bounds.
pub fn source_rect(frame_w: u32, frame_h: u32, window_rect: Rect, frame_bounds: Rect) -> Rect {
    let (fw, fh) = (frame_w as f32, frame_h as f32);
    let matches_window = (fw - window_rect.w).abs() <= 1.0 && (fh - window_rect.h).abs() <= 1.0;
    let differs = (window_rect.w - frame_bounds.w).abs() > 1.0
        || (window_rect.h - frame_bounds.h).abs() > 1.0;
    if matches_window && differs {
        Rect::new(
            frame_bounds.x - window_rect.x,
            frame_bounds.y - window_rect.y,
            frame_bounds.w,
            frame_bounds.h,
        )
    } else {
        Rect::new(0.0, 0.0, fw, fh)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crops_invisible_borders() {
        let win = Rect::new(93.0, 50.0, 1014.0, 707.0);
        let vis = Rect::new(100.0, 50.0, 1000.0, 700.0);
        assert_eq!(
            source_rect(1014, 707, win, vis),
            Rect::new(7.0, 0.0, 1000.0, 700.0)
        );
        // Frame already matches the visible bounds.
        assert_eq!(
            source_rect(1000, 700, win, vis),
            Rect::new(0.0, 0.0, 1000.0, 700.0)
        );
    }
}
