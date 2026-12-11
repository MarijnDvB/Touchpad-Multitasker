//! Message loop: input -> gesture/progress -> render, one overlay per monitor.

use crate::activate;
use crate::anim::{approach, lerp, lerp_rect, smoothstep, Spring, SpringParams};
use crate::config::Config;
use crate::input::hotkey;
use crate::layout::Rect;
use crate::model::{layout_for_monitor, Metrics};
use crate::render::gfx::{color, Gfx};
use crate::render::overlay::{self, Overlay};
use crate::render::scene::{build_background, Background, FrameVisual, ItemVisual, Scene};
use crate::windows_enum::{enumerate_monitors, enumerate_windows, MonitorInfo, WindowInfo};
use anyhow::{Context, Result};
use std::cell::RefCell;
use std::time::Instant;
use windows::core::w;
use windows::Win32::Foundation::{
    HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetForegroundWindow,
    MsgWaitForMultipleObjectsEx, PeekMessageW, PostQuitMessage, RegisterClassExW, TranslateMessage,
    MSG, MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT, WM_DISPLAYCHANGE, WM_HOTKEY, WM_KEYDOWN,
    WM_QUIT, WM_SETTINGCHANGE, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};

/// Messages that arrive through the window procedure (sent, not posted).
#[derive(Debug, Clone, Copy)]
enum Event {
    DisplayChanged,
    SettingChanged,
}

thread_local! {
    static EVENTS: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
}

fn push_event(e: Event) {
    EVENTS.with(|q| q.borrow_mut().push(e));
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_DISPLAYCHANGE => push_event(Event::DisplayChanged),
        WM_SETTINGCHANGE => push_event(Event::SettingChanged),
        _ => {}
    }
    // SAFETY: default processing for our own windows.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// Who drives `progress` right now.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Driver {
    /// Fingers on the touchpad: progress follows them 1:1.
    Gesture,
    /// Released: a spring animates toward 0 (closed) or 1 (open).
    Spring { target: f64 },
}

struct Item {
    info: WindowInfo,
    /// Layout slot the window moves to; animated between `slot_from` and `slot_to`
    /// when the layout changes while open.
    slot_from: Rect,
    slot_to: Rect,
    hover: f32,
    close_hover: f32,
}

struct View {
    mon: MonitorInfo,
    mx: Metrics,
    overlay: Overlay,
    bg: Option<Background>,
    items: Vec<Item>,
    relayout: Spring,
}

pub struct App {
    cfg: Config,
    gfx: Gfx,
    scene: Scene,
    ctl: HWND,
    views: Vec<View>,
    progress: Spring,
    driver: Driver,
    last_tick: Instant,
    /// The overview is shown (overlays visible).
    active: bool,
    prev_foreground: HWND,
    escape_registered: bool,
}

impl App {
    pub fn new(cfg: Config) -> Result<Self> {
        overlay::register_class(Some(wndproc))?;
        let ctl = create_controller_window()?;
        let gfx = Gfx::new()?;
        let scene = Scene::new(&gfx)?;
        let mut app = Self {
            cfg,
            gfx,
            scene,
            ctl,
            views: Vec::new(),
            progress: Spring::default(),
            driver: Driver::Spring { target: 0.0 },
            last_tick: Instant::now(),
            active: false,
            prev_foreground: HWND::default(),
            escape_registered: false,
        };
        hotkey::register_toggle(ctl, &app.cfg.hotkey);
        app.rebuild_views()?;
        Ok(app)
    }

    fn spring_params(&self) -> SpringParams {
        SpringParams {
            stiffness: self.cfg.spring_stiffness,
            damping: self.cfg.spring_damping,
        }
    }

    /// (Re)creates one overlay per monitor. Keeps existing overlays where possible.
    fn rebuild_views(&mut self) -> Result<()> {
        let monitors = enumerate_monitors();
        let mut old = std::mem::take(&mut self.views);
        for mon in monitors {
            let mx = Metrics::new(&self.cfg, mon.scale);
            let view = match old.iter().position(|v| v.mon.handle == mon.handle) {
                Some(i) => {
                    let mut v = old.swap_remove(i);
                    if v.mon.work != mon.work || v.mon.rect != mon.rect {
                        v.bg = None;
                    }
                    v.overlay.set_rect(mon.work)?;
                    v.mon = mon;
                    v.mx = mx;
                    v
                }
                None => View {
                    overlay: Overlay::new(&self.gfx, mon.work)?,
                    mon,
                    mx,
                    bg: None,
                    items: Vec::new(),
                    relayout: Spring::new(1.0, 0.0),
                },
            };
            self.views.push(view);
        }
        Ok(())
    }

    /// Collects windows and computes layouts; called when a gesture/hotkey starts.
    fn prepare(&mut self) {
        if let Err(e) = self.rebuild_views() {
            tracing::error!("rebuild views: {e:#}");
        }
        let windows = enumerate_windows();
        for v in &mut self.views {
            let entries = layout_for_monitor(&windows, &v.mon, &v.mx);
            v.items = entries
                .into_iter()
                .map(|(info, slot)| Item {
                    info,
                    slot_from: slot,
                    slot_to: slot,
                    hover: 0.0,
                    close_hover: 0.0,
                })
                .collect();
            v.relayout = Spring::new(1.0, 0.0);
        }
        self.ensure_backgrounds();
        for v in &self.views {
            if let Err(e) = self.scene.prepare(&self.gfx, &v.mx) {
                tracing::warn!("scene prepare: {e:#}");
            }
        }
        tracing::debug!(
            "prepared {} windows on {} monitors",
            self.views.iter().map(|v| v.items.len()).sum::<usize>(),
            self.views.len()
        );
    }

    fn ensure_backgrounds(&mut self) {
        for v in &mut self.views {
            if v.bg.is_some() {
                continue;
            }
            let bg = build_background(
                &self.gfx,
                None,
                color(0.12, 0.13, 0.16, 1.0),
                v.mon.rect,
                v.mon.work,
                self.cfg.blur * v.mx.scale,
                self.cfg.dim,
            );
            match bg {
                Ok(b) => v.bg = Some(b),
                Err(e) => tracing::warn!("background: {e:#}"),
            }
        }
    }

    pub fn toggle(&mut self) {
        let target = match self.driver {
            Driver::Spring { target } => target,
            Driver::Gesture => return,
        };
        if target > 0.5 {
            self.close();
        } else {
            self.open();
        }
    }

    pub fn open(&mut self) {
        if !self.active && self.progress.x <= 0.0 {
            self.prepare();
            // SAFETY: no arguments.
            self.prev_foreground = unsafe { GetForegroundWindow() };
        }
        self.driver = Driver::Spring { target: 1.0 };
        self.last_tick = Instant::now();
    }

    pub fn close(&mut self) {
        self.close_to(None);
    }

    /// Starts closing; `activate` is brought to the front, otherwise the window that
    /// had focus before the overview opened. Done at the start of the animation so
    /// the real z-order already matches when the overlay disappears.
    pub fn close_to(&mut self, activate: Option<HWND>) {
        let was_open = matches!(self.driver, Driver::Spring { target } if target > 0.5)
            || self.driver == Driver::Gesture;
        self.driver = Driver::Spring { target: 0.0 };
        self.last_tick = Instant::now();
        self.set_escape_hotkey(false);
        if was_open && self.active {
            let to =
                activate.or((!self.prev_foreground.is_invalid()).then_some(self.prev_foreground));
            if let Some(h) = to {
                activate::activate(h);
            }
        }
    }

    /// Whether frames must be rendered right now.
    fn needs_frame(&self) -> bool {
        match self.driver {
            Driver::Gesture => true,
            Driver::Spring { target } => {
                self.active || !self.progress.settled(target) || target > 0.0
            }
        }
    }

    /// Advances all animations to `now`.
    fn tick(&mut self, now: Instant) {
        let dt = now.saturating_duration_since(self.last_tick).as_secs_f64();
        self.last_tick = now;
        if dt <= 0.0 {
            return;
        }
        let params = self.spring_params();
        if let Driver::Spring { target } = self.driver {
            self.progress.step(target, params, dt);
            if self.progress.settled(target) {
                self.progress = Spring::new(target, 0.0);
            }
        }
        let relayout_params = SpringParams {
            stiffness: params.stiffness,
            damping: params.damping,
        };
        for v in &mut self.views {
            v.relayout.step(1.0, relayout_params, dt);
            if v.relayout.settled(1.0) {
                v.relayout = Spring::new(1.0, 0.0);
            }
            for it in &mut v.items {
                it.hover = approach(it.hover, 0.0, 18.0, dt as f32);
                it.close_hover = approach(it.close_hover, 0.0, 18.0, dt as f32);
            }
        }
    }

    /// Shows overlays when progress leaves 0, hides them when it returns to 0.
    fn update_visibility(&mut self) {
        let closed = matches!(self.driver, Driver::Spring { target } if target == 0.0)
            && self.progress.x <= 0.0;
        if closed && self.active {
            for v in &mut self.views {
                v.overlay.hide();
                v.items.clear();
            }
            self.active = false;
            self.set_escape_hotkey(false);
            tracing::debug!("overview closed");
        }
    }

    fn set_escape_hotkey(&mut self, on: bool) {
        if on && !self.escape_registered {
            self.escape_registered =
                hotkey::register(self.ctl, hotkey::HOTKEY_ESCAPE, 0, hotkey::VK_ESCAPE, "Esc");
        } else if !on && self.escape_registered {
            hotkey::unregister(self.ctl, hotkey::HOTKEY_ESCAPE);
            self.escape_registered = false;
        }
    }

    fn render_view(&mut self, i: usize) {
        if let Err(e) = self.try_render_view(i) {
            tracing::error!("render monitor {i}: {e:#}");
        }
    }

    fn try_render_view(&mut self, i: usize) -> Result<()> {
        let p = self.progress.x.clamp(0.0, 1.0) as f32;
        let v = &mut self.views[i];
        let origin = (v.overlay.rect.x, v.overlay.rect.y);
        let relayout_t = v.relayout.x as f32;
        let mx = v.mx;
        // Draw bottom-most first (items are in z-order, top first).
        let items: Vec<ItemVisual> = v
            .items
            .iter()
            .rev()
            .map(|it| {
                let slot = lerp_rect(it.slot_from, it.slot_to, relayout_t);
                let (rect, opacity) = if it.info.minimized {
                    // Not on screen when closed: grow and fade in at the slot.
                    (slot.scale_centered(lerp(0.85, 1.0, p)), p)
                } else {
                    (lerp_rect(it.info.rect, slot, p), 1.0)
                };
                ItemVisual {
                    rect: rect.offset(-origin.0, -origin.1),
                    radius: lerp(8.0 * mx.scale, mx.radius, p),
                    opacity,
                    content: None,
                    icon: None,
                    hover: it.hover,
                    close_hover: it.close_hover,
                    title: &it.info.title,
                    shadow: p * self.cfg.shadow_opacity,
                }
            })
            .collect();
        let frame = FrameVisual {
            progress: p,
            background_alpha: smoothstep(0.0, 0.12, p),
            items,
            search: None,
        };
        let target = v.overlay.target(&self.gfx)?;
        let size = (v.overlay.rect.w, v.overlay.rect.h);
        let dc = &self.gfx.dc;
        // SAFETY: the target belongs to this device context; all drawing happens
        // between BeginDraw and EndDraw on this thread.
        unsafe {
            dc.SetTarget(&target);
            dc.BeginDraw();
        }
        let r = self
            .scene
            .draw(&self.gfx, dc, size, v.bg.as_ref(), &mx, &frame);
        // SAFETY: matches the BeginDraw above.
        unsafe {
            let end = dc.EndDraw(None, None);
            dc.SetTarget(None);
            r?;
            end?;
        }
        drop(frame);
        let v = &mut self.views[i];
        v.overlay.present()?;
        if !v.overlay.visible && p > 0.0 {
            v.overlay.show();
            if !self.active {
                self.active = true;
                self.on_shown();
            }
        }
        Ok(())
    }

    fn on_shown(&mut self) {
        self.set_escape_hotkey(true);
        // Keyboard focus for Esc and typing: give it to the overlay under the cursor.
        if let Some(v) = self.views.first() {
            activate::activate(v.overlay.hwnd);
        }
    }

    fn handle_posted(&mut self, msg: &MSG) -> bool {
        match msg.message {
            WM_HOTKEY => {
                match msg.wParam.0 as i32 {
                    hotkey::HOTKEY_TOGGLE => self.toggle(),
                    hotkey::HOTKEY_ESCAPE => self.close(),
                    _ => {}
                }
                true
            }
            WM_KEYDOWN if msg.wParam.0 as u32 == hotkey::VK_ESCAPE && self.active => {
                self.close();
                true
            }
            _ => false,
        }
    }

    fn handle_events(&mut self) {
        let events: Vec<Event> = EVENTS.with(|q| std::mem::take(&mut *q.borrow_mut()));
        for e in events {
            match e {
                Event::DisplayChanged | Event::SettingChanged => {
                    tracing::info!("{e:?}: refreshing monitors and backgrounds");
                    for v in &mut self.views {
                        v.bg = None;
                    }
                    if !self.active {
                        if let Err(err) = self.rebuild_views() {
                            tracing::error!("rebuild views: {err:#}");
                        }
                    }
                }
            }
        }
    }

    /// Runs until WM_QUIT.
    pub fn run(&mut self) -> Result<()> {
        let mut msg = MSG::default();
        loop {
            let wants = self.needs_frame();
            let handles: Vec<HANDLE> = if wants {
                self.views.iter().map(|v| v.overlay.waitable).collect()
            } else {
                Vec::new()
            };
            let timeout = if wants { 25 } else { u32::MAX };
            // SAFETY: handles are valid waitable objects owned by the overlays.
            let r = unsafe {
                MsgWaitForMultipleObjectsEx(
                    (!handles.is_empty()).then_some(handles.as_slice()),
                    timeout,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                )
            };
            // SAFETY: standard message pump on this thread.
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_QUIT {
                        return Ok(());
                    }
                    if !self.handle_posted(&msg) {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
            self.handle_events();
            if !wants {
                continue;
            }
            let idx = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
            let now = Instant::now();
            if idx < handles.len() {
                self.tick(now);
                self.render_view(idx);
            } else if r == WAIT_TIMEOUT {
                self.tick(now);
                for i in 0..self.views.len() {
                    self.render_view(i);
                }
            }
            self.update_visibility();
        }
    }
}

fn create_controller_window() -> Result<HWND> {
    // SAFETY: class struct is fully initialised; strings are static.
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: w!("SweepController"),
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            anyhow::bail!("RegisterClassExW(SweepController) failed");
        }
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("SweepController"),
            w!("Sweep"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst),
            None,
        )
        .context("creating controller window")
    }
}

pub fn quit() {
    // SAFETY: posts WM_QUIT to this thread's queue.
    unsafe { PostQuitMessage(0) };
}
