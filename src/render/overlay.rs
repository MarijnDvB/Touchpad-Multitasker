//! Fullscreen (work area), topmost overlay window per monitor, presented through
//! DirectComposition with a waitable flip-model swap chain (vsync, latency 1).

use super::gfx::Gfx;
use crate::layout::Rect;
use anyhow::Result;
use windows::core::{w, Interface};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HINSTANCE, HWND};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIAdapter, IDXGIFactory2, IDXGISurface, IDXGISwapChain2, DXGI_PRESENT, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
    DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetWindowLongW, LoadCursorW, RegisterClassExW, SetWindowLongW,
    SetWindowPos, ShowWindow, CS_HREDRAW, CS_VREDRAW, GWL_EXSTYLE, HWND_TOPMOST, IDC_ARROW,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, WINDOW_EX_STYLE, WNDCLASSEXW, WNDPROC,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

pub const OVERLAY_CLASS: windows::core::PCWSTR = w!("SweepOverlay");

pub fn register_class(proc: WNDPROC) -> Result<()> {
    // SAFETY: class struct is fully initialised; strings are static.
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: proc,
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: OVERLAY_CLASS,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            anyhow::bail!("RegisterClassExW(SweepOverlay) failed");
        }
    }
    Ok(())
}

pub struct Overlay {
    pub hwnd: HWND,
    pub rect: Rect,
    swapchain: IDXGISwapChain2,
    target: Option<ID2D1Bitmap1>,
    _dcomp: IDCompositionDevice,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    pub waitable: HANDLE,
    pub visible: bool,
}

fn swapchain_desc(w: u32, h: u32) -> DXGI_SWAP_CHAIN_DESC1 {
    DXGI_SWAP_CHAIN_DESC1 {
        Width: w.max(1),
        Height: h.max(1),
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        Scaling: DXGI_SCALING_STRETCH,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
        AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
        Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
        ..Default::default()
    }
}

impl Overlay {
    pub fn new(gfx: &Gfx, rect: Rect) -> Result<Self> {
        // SAFETY: Win32/DXGI/DComp creation calls with valid arguments; every
        // created object is owned by the returned struct.
        unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT,
                OVERLAY_CLASS,
                w!("Sweep"),
                WS_POPUP,
                rect.x as i32,
                rect.y as i32,
                rect.w as i32,
                rect.h as i32,
                None,
                None,
                Some(hinst),
                None,
            )?;
            let adapter: IDXGIAdapter = gfx.dxgi.GetAdapter()?;
            let factory: IDXGIFactory2 = adapter.GetParent()?;
            let desc = swapchain_desc(rect.w as u32, rect.h as u32);
            let swapchain: IDXGISwapChain2 = factory
                .CreateSwapChainForComposition(&gfx.d3d, &desc, None)?
                .cast()?;
            swapchain.SetMaximumFrameLatency(1)?;
            let waitable = swapchain.GetFrameLatencyWaitableObject();
            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&gfx.dxgi)?;
            let target = dcomp.CreateTargetForHwnd(hwnd, true)?;
            let visual = dcomp.CreateVisual()?;
            visual.SetContent(&swapchain)?;
            target.SetRoot(&visual)?;
            dcomp.Commit()?;
            Ok(Self {
                hwnd,
                rect,
                swapchain,
                target: None,
                _dcomp: dcomp,
                _target: target,
                _visual: visual,
                waitable,
                visible: false,
            })
        }
    }

    /// Moves/resizes the overlay (monitor or work area changed).
    pub fn set_rect(&mut self, rect: Rect) -> Result<()> {
        if rect == self.rect {
            return Ok(());
        }
        self.target = None;
        // SAFETY: the D2D target that referenced the buffers was dropped above.
        unsafe {
            self.swapchain.ResizeBuffers(
                0,
                rect.w as u32,
                rect.h as u32,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_SWAP_CHAIN_FLAG(DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0),
            )?;
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                rect.x as i32,
                rect.y as i32,
                rect.w as i32,
                rect.h as i32,
                SWP_NOACTIVATE,
            );
        }
        self.rect = rect;
        Ok(())
    }

    /// The back buffer as a D2D target.
    pub fn target(&mut self, gfx: &Gfx) -> Result<ID2D1Bitmap1> {
        if let Some(t) = &self.target {
            return Ok(t.clone());
        }
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        // SAFETY: buffer 0 is the current back buffer of a flip-model swap chain;
        // D3D11 rotates it for us, so the bitmap stays valid across presents.
        let bmp = unsafe {
            let surface: IDXGISurface = self.swapchain.GetBuffer(0)?;
            gfx.dc.CreateBitmapFromDxgiSurface(&surface, Some(&props))?
        };
        self.target = Some(bmp.clone());
        Ok(bmp)
    }

    pub fn present(&self) -> Result<()> {
        // SAFETY: plain present on a valid swap chain.
        unsafe { self.swapchain.Present(1, DXGI_PRESENT(0)).ok()? };
        Ok(())
    }

    pub fn show(&mut self) {
        if self.visible {
            return;
        }
        // SAFETY: valid window handle owned by this struct.
        unsafe {
            let ex = GetWindowLongW(self.hwnd, GWL_EXSTYLE) as u32 & !WS_EX_TRANSPARENT.0;
            SetWindowLongW(self.hwnd, GWL_EXSTYLE, WINDOW_EX_STYLE(ex).0 as i32);
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                self.rect.x as i32,
                self.rect.y as i32,
                self.rect.w as i32,
                self.rect.h as i32,
                SWP_SHOWWINDOW | SWP_NOACTIVATE,
            );
        }
        self.visible = true;
    }

    pub fn hide(&mut self) {
        if !self.visible {
            return;
        }
        // SAFETY: valid window handle owned by this struct.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            let ex = GetWindowLongW(self.hwnd, GWL_EXSTYLE) as u32 | WS_EX_TRANSPARENT.0;
            SetWindowLongW(self.hwnd, GWL_EXSTYLE, ex as i32);
        }
        self.visible = false;
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        // SAFETY: handles are owned by this struct and closed exactly once.
        unsafe {
            let _ = CloseHandle(self.waitable);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
