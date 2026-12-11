//! Message loop: input -> gesture/progress -> render, one overlay per monitor.

use crate::activate;
use crate::anim::{approach, Spring, SpringParams};
use crate::capture::{self, CaptureManager};
use crate::config::Config;
use crate::gesture::{Gesture, GestureConfig, GestureEvent};
use crate::input::hotkey;
use crate::input::touchpad::{self, Touchpad};
use crate::interaction::{hit_test, Hit};
use crate::render::gfx::Gfx;
use crate::render::overlay::{self, Overlay};
use crate::render::scene::Scene;
use crate::shell::{window_icon, OwnedIcon};
use crate::system_gesture;
use crate::tray::{self, TrayCommand};
use crate::view::{IconCache, View};
use crate::windows_enum::is_cloaked;
use crate::windows_enum::{enumerate_monitors, enumerate_windows};
use anyhow::{Context, Result};
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime};
use windows::core::w;
use windows::Win32::Foundation::{
    HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetForegroundWindow,
    GetLastActivePopup, IsWindow, IsWindowVisible, MsgWaitForMultipleObjectsEx, PeekMessageW,
    PostMessageW, PostQuitMessage, RegisterClassExW, TranslateMessage, MSG, MWMO_INPUTAVAILABLE,
    PM_REMOVE, QS_ALLINPUT, WM_CHAR, WM_CLOSE, WM_CONTEXTMENU, WM_DISPLAYCHANGE, WM_HOTKEY,
    WM_INPUT, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE,
    WM_QUIT, WM_RBUTTONUP, WM_SETTINGCHANGE, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};

/// From WinUser.h (lives in the Controls feature of the windows crate).
const WM_MOUSELEAVE: u32 = 0x02A3;

/// Messages that arrive through the window procedure (sent, not posted).
#[derive(Debug, Clone, Copy)]
enum Event {
    DisplayChanged,
    SettingChanged,
    /// Tray icon callback; the mouse message from lParam.
    Tray(u32),
    TaskbarCreated,
}

static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static CONTROLLER: AtomicIsize = AtomicIsize::new(0);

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
        tray::WM_TRAY => {
            push_event(Event::Tray((lp.0 & 0xFFFF) as u32));
            return LRESULT(0);
        }
        m if m != 0 && m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            push_event(Event::TaskbarCreated)
        }
        // A close request (e.g. `taskkill` without /F) quits cleanly so settings
        // are restored. Alt+F4 on an overlay must not quit, so only the
        // controller window reacts.
        WM_CLOSE => {
            if hwnd.0 as isize == CONTROLLER.load(Ordering::Relaxed) {
                quit();
            }
            return LRESULT(0);
        }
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

pub struct App {
    cfg: Config,
    gfx: Gfx,
    scene: Scene,
    captures: CaptureManager,
    icons: IconCache,
    ctl: HWND,
    views: Vec<View>,
    progress: Spring,
    driver: Driver,
    last_tick: Instant,
    /// The overview is shown (overlays visible).
    active: bool,
    /// Windows/layout are prepared for the current open cycle.
    prepared: bool,
    prev_foreground: HWND,
    escape_registered: bool,
    closed_at: Option<Instant>,
    icon_tx: Sender<(isize, Option<OwnedIcon>)>,
    icon_rx: Receiver<(isize, Option<OwnedIcon>)>,
    icons_in_flight: HashSet<isize>,
    touchpad: Touchpad,
    gesture: Gesture,
    log_touchpad: bool,
    /// Fingers are down for a possible gesture: keep the prepared state.
    touch_pending: bool,
    epoch: Instant,
    cfg_mtime: Option<SystemTime>,
    /// Window under the mouse: (view index, HWND key) and whether over its close button.
    hovered: Option<(usize, isize)>,
    close_hovered: bool,
    pressed: Option<(usize, Hit, u32)>,
    tracking_leave: bool,
    /// Typed filter text (M7).
    search: String,
    /// Previous value of Windows' three-finger swipe, restored on quit.
    restore_swipe: Option<u32>,
}

fn gesture_config(cfg: &Config) -> GestureConfig {
    GestureConfig {
        fingers: cfg.fingers as usize,
        distance: cfg.swipe_distance,
        threshold: cfg.start_threshold,
        flick_velocity: cfg.flick_velocity,
    }
}

fn config_mtime() -> Option<SystemTime> {
    std::fs::metadata(crate::config::config_path())
        .and_then(|m| m.modified())
        .ok()
}

impl App {
    pub fn new(cfg: Config, log_touchpad: bool) -> Result<Self> {
        overlay::register_class(Some(wndproc))?;
        let ctl = create_controller_window()?;
        let gfx = Gfx::new()?;
        let scene = Scene::new(&gfx)?;
        let captures = CaptureManager::new(&gfx)?;
        capture::request_borderless_access();
        let (icon_tx, icon_rx) = channel();
        let mut app = Self {
            gfx,
            scene,
            captures,
            icons: IconCache::new(),
            ctl,
            views: Vec::new(),
            progress: Spring::default(),
            driver: Driver::Spring { target: 0.0 },
            last_tick: Instant::now(),
            active: false,
            prepared: false,
            prev_foreground: HWND::default(),
            escape_registered: false,
            closed_at: None,
            icon_tx,
            icon_rx,
            icons_in_flight: HashSet::new(),
            touchpad: Touchpad::default(),
            gesture: Gesture::new(gesture_config(&cfg)),
            log_touchpad,
            touch_pending: false,
            epoch: Instant::now(),
            cfg_mtime: config_mtime(),
            cfg,
            hovered: None,
            close_hovered: false,
            pressed: None,
            tracking_leave: false,
            search: String::new(),
            restore_swipe: None,
        };
        hotkey::register_toggle(ctl, &app.cfg.hotkey);
        CONTROLLER.store(ctl.0 as isize, Ordering::Relaxed);
        TASKBAR_CREATED.store(tray::taskbar_created_message(), Ordering::Relaxed);
        tray::add(ctl);
        app.sync_windows_swipe();
        if let Err(e) = touchpad::register(ctl) {
            tracing::warn!("touchpad raw input registration failed: {e:#}");
        }
        app.rebuild_views()?;
        app.warm_backgrounds();
        app.warm_capture();
        Ok(app)
    }

    fn spring_params(&self) -> SpringParams {
        SpringParams {
            stiffness: self.cfg.spring_stiffness,
            damping: self.cfg.spring_damping,
        }
    }

    /// (Re)creates one view + overlay per monitor, reusing existing overlays.
    fn rebuild_views(&mut self) -> Result<()> {
        let monitors = enumerate_monitors();
        let mut old = std::mem::take(&mut self.views);
        for mon in monitors {
            let view = match old.iter().position(|v| v.mon.handle == mon.handle) {
                Some(i) => {
                    let mut v = old.swap_remove(i);
                    if v.mon.work != mon.work || v.mon.rect != mon.rect || v.mon.scale != mon.scale
                    {
                        v.bg = None;
                    }
                    if let Some(o) = v.overlay.as_mut() {
                        o.set_rect(mon.work)?;
                    }
                    let overlay = v.overlay.take();
                    let mut nv = View::new(mon, &self.cfg, overlay);
                    nv.bg = v.bg.take();
                    nv
                }
                None => View::new(mon, &self.cfg, Some(Overlay::new(&self.gfx, mon.work)?)),
            };
            self.views.push(view);
        }
        Ok(())
    }

    /// Builds backgrounds and shadow sprites ahead of time, so opening is instant.
    fn warm_backgrounds(&mut self) {
        for v in &mut self.views {
            v.ensure_background(&self.gfx, &self.cfg);
            if let Err(e) = self.scene.prepare(&self.gfx, &v.mx) {
                tracing::warn!("scene prepare: {e:#}");
            }
        }
    }

    /// Loads the capture machinery once, so the first real open is not slow.
    fn warm_capture(&mut self) {
        let t0 = Instant::now();
        if let Some(w) = enumerate_windows().into_iter().find(|w| !w.minimized) {
            self.captures.ensure(&[w.hwnd]);
            self.captures.poll(&self.gfx);
            self.captures.stop_all();
        }
        tracing::debug!("capture warm-up took {:?}", t0.elapsed());
    }

    /// Collects windows, computes layouts and starts captures. Called when a
    /// gesture or the hotkey starts, before anything is visible.
    fn prepare(&mut self) {
        let t0 = Instant::now();
        self.reload_config_if_changed();
        if let Err(e) = self.rebuild_views() {
            tracing::error!("rebuild views: {e:#}");
        }
        let windows = enumerate_windows();
        for v in &mut self.views {
            v.populate(&windows);
        }
        self.warm_backgrounds();
        let t_layout = t0.elapsed();
        let hwnds: Vec<HWND> = windows.iter().map(|w| w.hwnd).collect();
        self.captures.retain(&hwnds);
        self.captures.ensure_async(&hwnds);
        let t_capture = t0.elapsed();
        // SAFETY: IsWindow accepts any handle value.
        self.captures
            .forget(|k| unsafe { IsWindow(Some(HWND(k as *mut _))).as_bool() });
        self.icons
            .retain(|k, _| hwnds.iter().any(|h| h.0 as isize == *k));
        self.captures.poll(&self.gfx);
        self.request_icons();
        self.prepared = true;
        self.closed_at = None;
        tracing::debug!(
            "prepared {} windows on {} monitors in {:?} (layout {:?}, captures {:?}; {} sessions)",
            windows.len(),
            self.views.len(),
            t0.elapsed(),
            t_layout,
            t_capture,
            self.captures.session_count()
        );
    }

    fn reload_config_if_changed(&mut self) {
        let m = config_mtime();
        if m == self.cfg_mtime {
            return;
        }
        self.cfg_mtime = m;
        let cfg = Config::load_or_create();
        tracing::info!("config changed, reloaded: {cfg:?}");
        if cfg.hotkey != self.cfg.hotkey {
            hotkey::unregister(self.ctl, hotkey::HOTKEY_TOGGLE);
            hotkey::register_toggle(self.ctl, &cfg.hotkey);
        }
        self.gesture.set_config(gesture_config(&cfg));
        let visuals_changed = cfg.blur != self.cfg.blur || cfg.dim != self.cfg.dim;
        self.cfg = cfg;
        if visuals_changed {
            for v in &mut self.views {
                v.bg = None;
            }
        }
        crate::autostart::apply(self.cfg.autostart);
        self.sync_windows_swipe();
    }

    /// Extracts icons for windows without a cached frame on a worker thread.
    fn request_icons(&mut self) {
        let mut todo = Vec::new();
        for v in &self.views {
            let size = ((64.0 * v.mx.scale).round() as u32).max(32);
            for it in &v.items {
                let key = it.info.hwnd.0 as isize;
                if self.icons.contains_key(&key)
                    || self.icons_in_flight.contains(&key)
                    || self.captures.frame(it.info.hwnd).is_some()
                {
                    continue;
                }
                self.icons_in_flight.insert(key);
                todo.push((key, it.info.pid, size));
            }
        }
        if todo.is_empty() {
            return;
        }
        let tx = self.icon_tx.clone();
        std::thread::spawn(move || {
            for (key, pid, size) in todo {
                let icon = window_icon(HWND(key as *mut _), pid, size);
                if tx.send((key, icon)).is_err() {
                    break;
                }
            }
        });
    }

    fn receive_icons(&mut self) {
        while let Ok((key, icon)) = self.icon_rx.try_recv() {
            self.icons_in_flight.remove(&key);
            let bmp = icon.and_then(|i| self.gfx.bitmap_from_hicon(i.icon).ok());
            self.icons.insert(key, bmp);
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
        if !self.active && !self.prepared {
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
        self.hovered = None;
        self.close_hovered = false;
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
        for v in &mut self.views {
            v.relayout.step(1.0, params, dt);
            if v.relayout.settled(1.0) {
                v.relayout = Spring::new(1.0, 0.0);
            }
            let mut gone = false;
            for it in &mut v.items {
                let key = it.info.hwnd.0 as isize;
                let hovered = self.hovered.is_some_and(|(_, k)| k == key) && it.closing.is_none();
                let h = if hovered { 1.0 } else { 0.0 };
                let ch = if hovered && self.close_hovered {
                    1.0
                } else {
                    0.0
                };
                it.hover = approach(it.hover, h, 16.0, dt as f32);
                let shown = if it.filtered { 0.0 } else { 1.0 };
                it.shown = approach(it.shown, shown, 14.0, dt as f32);
                it.close_hover = approach(it.close_hover, ch, 20.0, dt as f32);
                if it.closing.is_some() && it.presence > 0.0 {
                    it.presence = approach(it.presence, 0.0, 14.0, dt as f32);
                    gone |= it.presence == 0.0;
                }
            }
            if gone {
                v.relayout(true);
            }
        }
        self.check_closing();
    }

    /// Windows we asked to close: drop them when gone; if one is still there after
    /// a moment (e.g. a "save changes?" dialog), show its dialog or bring it back.
    fn check_closing(&mut self) {
        let mut surface: Option<HWND> = None;
        for v in &mut self.views {
            let mut changed = false;
            v.items.retain_mut(|it| {
                let Some(t) = it.closing else { return true };
                if it.presence > 0.0 {
                    return true;
                }
                // SAFETY: plain queries on a possibly stale handle.
                let (exists, visible) = unsafe {
                    (
                        IsWindow(Some(it.info.hwnd)).as_bool(),
                        IsWindowVisible(it.info.hwnd).as_bool(),
                    )
                };
                if !exists || !visible || is_cloaked(it.info.hwnd) {
                    changed = true;
                    return false;
                }
                if t.elapsed() < Duration::from_millis(700) {
                    return true;
                }
                // Still open. A modal popup means the app asks something.
                // SAFETY: plain query.
                let popup = unsafe { GetLastActivePopup(it.info.hwnd) };
                if popup != it.info.hwnd && !popup.is_invalid() {
                    tracing::info!("close of {:?} shows a dialog; surfacing it", it.info.title);
                    surface = Some(popup);
                } else {
                    tracing::info!("{:?} did not close; showing it again", it.info.title);
                }
                it.closing = None;
                it.presence = 1.0;
                changed = true;
                true
            });
            if changed {
                v.relayout(true);
            }
        }
        if let Some(popup) = surface {
            self.close_to(Some(popup));
        }
    }

    fn can_hover(&self) -> bool {
        self.active
            && !self.touch_pending
            && matches!(self.driver, Driver::Spring { target } if target > 0.5)
            && self.progress.x > 0.95
    }

    fn view_of(&self, hwnd: HWND) -> Option<usize> {
        self.views
            .iter()
            .position(|v| v.overlay.as_ref().is_some_and(|o| o.hwnd == hwnd))
    }

    fn hit_at(&self, vi: usize, lp: LPARAM) -> Hit {
        let v = &self.views[vi];
        let o = v.rect();
        let x = o.x + (lp.0 & 0xFFFF) as i16 as f32;
        let y = o.y + ((lp.0 >> 16) & 0xFFFF) as i16 as f32;
        let hovered = self.hovered.filter(|(hv, _)| *hv == vi).map(|(_, k)| k);
        hit_test(v, self.progress.x as f32, x, y, hovered)
    }

    fn on_mouse_move(&mut self, hwnd: HWND, lp: LPARAM) {
        let Some(vi) = self.view_of(hwnd) else { return };
        if !self.tracking_leave {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: tme is a properly initialised local.
            self.tracking_leave = unsafe { TrackMouseEvent(&mut tme).is_ok() };
        }
        if !self.can_hover() {
            self.hovered = None;
            self.close_hovered = false;
            return;
        }
        match self.hit_at(vi, lp) {
            Hit::Close(k) => {
                self.hovered = Some((vi, k));
                self.close_hovered = true;
            }
            Hit::Window(k) => {
                self.hovered = Some((vi, k));
                self.close_hovered = false;
            }
            _ => {
                self.hovered = None;
                self.close_hovered = false;
            }
        }
    }

    fn on_button(&mut self, hwnd: HWND, msg: u32, lp: LPARAM) {
        let Some(vi) = self.view_of(hwnd) else { return };
        let button = match msg {
            WM_LBUTTONDOWN | WM_LBUTTONUP => WM_LBUTTONDOWN,
            _ => WM_MBUTTONDOWN,
        };
        let hit = self.hit_at(vi, lp);
        if msg == WM_LBUTTONDOWN || msg == WM_MBUTTONDOWN {
            self.pressed = Some((vi, hit, button));
            return;
        }
        let Some((pv, phit, pb)) = self.pressed.take() else {
            return;
        };
        if pv != vi || phit != hit || pb != button {
            return;
        }
        // Clicks only act when the overview is (nearly) open.
        if !self.is_open() || self.progress.x < 0.5 {
            return;
        }
        match (button, hit) {
            (WM_LBUTTONDOWN, Hit::Close(k)) | (WM_MBUTTONDOWN, Hit::Window(k)) => {
                self.close_window(vi, k)
            }
            (WM_LBUTTONDOWN, Hit::Window(k)) => {
                self.views[vi].raised = Some(k);
                self.hovered = None;
                self.close_to(Some(HWND(k as *mut _)));
            }
            (WM_LBUTTONDOWN, Hit::Empty) => self.close(),
            _ => {}
        }
    }

    /// Keeps Windows' own three-finger swipe off (or restored) per the config.
    fn sync_windows_swipe(&mut self) {
        let want_off = self.cfg.windows_swipe_off && self.cfg.fingers == 3;
        if want_off {
            if let Some(prev) = system_gesture::disable() {
                self.restore_swipe.get_or_insert(prev);
            }
        } else if let Some(prev) = self.restore_swipe.take() {
            system_gesture::restore(prev);
        }
    }

    fn on_escape(&mut self) {
        if self.search.is_empty() {
            self.close();
        } else {
            self.search.clear();
            self.apply_search();
        }
    }

    fn on_char(&mut self, c: u32) {
        if !self.cfg.search || !self.is_open() {
            return;
        }
        match c {
            0x08 => {
                self.search.pop();
            }
            0x7F => self.search.clear(), // Ctrl+Backspace
            0x0D => {
                self.activate_first_match();
                return;
            }
            0x1B => return,
            c if c >= 0x20 => {
                if let Some(ch) = char::from_u32(c) {
                    if self.search.chars().count() < 64 {
                        self.search.push(ch);
                    }
                }
            }
            _ => return,
        }
        self.apply_search();
    }

    /// Filters windows on all monitors by title or process name.
    fn apply_search(&mut self) {
        let q = self.search.to_lowercase();
        for v in &mut self.views {
            let mut changed = false;
            for it in &mut v.items {
                let hit = q.is_empty()
                    || it.info.title.to_lowercase().contains(&q)
                    || it.info.process.to_lowercase().contains(&q);
                if it.filtered == hit {
                    it.filtered = !hit;
                    changed = true;
                }
            }
            if changed {
                v.relayout(true);
            }
        }
        self.hovered = None;
    }

    /// Enter: activates the first visible window (top-left first).
    fn activate_first_match(&mut self) {
        let mut best: Option<(usize, isize, (f32, f32))> = None;
        for (vi, v) in self.views.iter().enumerate() {
            for it in v
                .items
                .iter()
                .filter(|it| !it.filtered && it.closing.is_none())
            {
                let pos = (it.slot_to.y, it.slot_to.x);
                if best.is_none_or(|(_, _, b)| pos < b) {
                    best = Some((vi, it.info.hwnd.0 as isize, pos));
                }
            }
        }
        if let Some((vi, key, _)) = best {
            self.views[vi].raised = Some(key);
            self.close_to(Some(HWND(key as *mut _)));
        }
    }

    fn close_window(&mut self, vi: usize, key: isize) {
        let Some(it) = self.views[vi]
            .items
            .iter_mut()
            .find(|it| it.info.hwnd.0 as isize == key)
        else {
            return;
        };
        // SAFETY: posting to a window of another process; fails cleanly under UIPI.
        let r = unsafe { PostMessageW(Some(it.info.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        match r {
            Ok(()) => {
                tracing::info!("closing {:?}", it.info.title);
                it.closing = Some(Instant::now());
                self.hovered = None;
            }
            Err(e) => tracing::warn!(
                "cannot close {:?} ({}): {e} (window of an elevated app?)",
                it.info.title,
                it.info.process
            ),
        }
    }

    /// Hides overlays once progress is back at 0.
    fn update_visibility(&mut self) {
        let closed = matches!(self.driver, Driver::Spring { target } if target == 0.0)
            && self.progress.x <= 0.0
            && !self.touch_pending;
        if closed && (self.active || self.prepared) {
            for v in &mut self.views {
                if let Some(o) = v.overlay.as_mut() {
                    o.hide();
                }
                v.items.clear();
            }
            self.active = false;
            self.prepared = false;
            self.search.clear();
            self.scene.trim();
            self.closed_at = Some(Instant::now());
            self.set_escape_hotkey(false);
            tracing::debug!("overview closed");
        }
    }

    /// Stops capture sessions a while after closing.
    fn housekeeping(&mut self, now: Instant) {
        if let Some(t) = self.closed_at {
            let keep = Duration::from_secs_f64(self.cfg.capture_keepalive_secs);
            if now.saturating_duration_since(t) >= keep {
                if self.captures.session_count() > 0 {
                    tracing::debug!(
                        "stopping {} capture sessions",
                        self.captures.session_count()
                    );
                }
                self.captures.stop_all();
                self.closed_at = None;
            }
        }
    }

    /// Milliseconds until housekeeping needs to run, for the idle wait.
    fn idle_timeout_ms(&self) -> u32 {
        match self.closed_at {
            Some(t) => {
                let keep = Duration::from_secs_f64(self.cfg.capture_keepalive_secs);
                let left = keep.saturating_sub(t.elapsed());
                (left.as_millis() as u32).saturating_add(10)
            }
            None => u32::MAX,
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
        let Self {
            gfx,
            scene,
            captures,
            icons,
            views,
            cfg,
            ..
        } = self;
        let v = &mut views[i];
        let Some(target) = v.overlay.as_mut().map(|o| o.target(gfx)).transpose()? else {
            return Ok(());
        };
        let search = cfg.search.then_some((self.search.as_str(), p));
        let frame = v.frame(p, cfg, captures, icons, search);
        let dc = &gfx.dc;
        // SAFETY: the target belongs to this device context; all drawing happens
        // between BeginDraw and EndDraw on this thread.
        unsafe {
            dc.SetTarget(&target);
            dc.BeginDraw();
        }
        let r = v.draw(gfx, scene, dc, &frame);
        // SAFETY: matches the BeginDraw above.
        unsafe {
            let end = dc.EndDraw(None, None);
            dc.SetTarget(None);
            r?;
            end?;
        }
        drop(frame);
        let overlay = v.overlay.as_mut().context("overlay")?;
        overlay.present()?;
        let mut first_show = false;
        if !overlay.visible && p > 0.0 {
            overlay.show();
            first_show = !self.active;
        }
        if first_show {
            self.active = true;
            self.on_shown();
        }
        Ok(())
    }

    fn on_shown(&mut self) {
        self.set_escape_hotkey(true);
        // Keyboard focus for Esc and typing: the overlay on the monitor under the
        // cursor.
        let mut pt = POINT::default();
        // SAFETY: out pointer is a local.
        let _ = unsafe { GetCursorPos(&mut pt) };
        let view = self
            .views
            .iter()
            .find(|v| v.mon.rect.contains(pt.x as f32, pt.y as f32))
            .or(self.views.first());
        if let Some(o) = view.and_then(|v| v.overlay.as_ref()) {
            activate::activate(o.hwnd);
        }
    }

    fn is_open(&self) -> bool {
        self.active && matches!(self.driver, Driver::Spring { target } if target > 0.5)
    }

    fn on_raw_input(&mut self, lparam: LPARAM) {
        for contacts in self.touchpad.on_input(lparam) {
            let t = self.epoch.elapsed().as_secs_f64();
            let is_open = self.is_open();
            let ev = self.gesture.on_frame(&contacts, t, is_open);
            if self.log_touchpad {
                let n = contacts.len().max(1) as f64;
                let cy = contacts.iter().map(|c| c.y).sum::<f64>() / n;
                let cx = contacts.iter().map(|c| c.x).sum::<f64>() / n;
                tracing::info!(
                    "touchpad t={t:.3} fingers={} centroid=({cx:.3},{cy:.3}) ids={:?} state={} event={ev:?}",
                    contacts.len(),
                    contacts.iter().map(|c| c.id).collect::<Vec<_>>(),
                    self.gesture.state_name()
                );
            }
            if let Some(ev) = ev {
                self.on_gesture(ev);
            }
        }
    }

    fn on_gesture(&mut self, ev: GestureEvent) {
        match ev {
            GestureEvent::FingersDown => {
                self.touch_pending = true;
                if !self.active && !self.prepared {
                    self.prepare();
                    // SAFETY: no arguments.
                    self.prev_foreground = unsafe { GetForegroundWindow() };
                }
            }
            GestureEvent::Begin { base } => {
                if !self.prepared {
                    self.prepare();
                    // SAFETY: no arguments.
                    self.prev_foreground = unsafe { GetForegroundWindow() };
                }
                self.driver = Driver::Gesture;
                self.progress = Spring::new(base, 0.0);
                self.last_tick = Instant::now();
            }
            GestureEvent::Update { progress } => {
                if self.driver == Driver::Gesture {
                    self.progress = Spring::new(progress, 0.0);
                }
            }
            GestureEvent::End {
                progress,
                velocity,
                open,
            } => {
                self.touch_pending = false;
                self.progress = Spring::new(progress, velocity);
                if open {
                    self.driver = Driver::Spring { target: 1.0 };
                    self.last_tick = Instant::now();
                } else {
                    self.close_to(None);
                }
            }
            GestureEvent::Cancel => {
                self.touch_pending = false;
            }
        }
    }

    fn handle_posted(&mut self, msg: &MSG) -> bool {
        match msg.message {
            WM_INPUT => {
                self.on_raw_input(msg.lParam);
                false // DefWindowProc must still see WM_INPUT
            }
            WM_MOUSEMOVE => {
                self.on_mouse_move(msg.hwnd, msg.lParam);
                true
            }
            WM_MOUSELEAVE => {
                self.tracking_leave = false;
                self.hovered = None;
                self.close_hovered = false;
                true
            }
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP
                if self.view_of(msg.hwnd).is_some() =>
            {
                self.on_button(msg.hwnd, msg.message, msg.lParam);
                true
            }
            WM_HOTKEY => {
                match msg.wParam.0 as i32 {
                    hotkey::HOTKEY_TOGGLE => self.toggle(),
                    hotkey::HOTKEY_ESCAPE => self.on_escape(),
                    _ => {}
                }
                true
            }
            WM_KEYDOWN if msg.wParam.0 as u32 == hotkey::VK_ESCAPE && self.active => {
                self.on_escape();
                true
            }
            WM_CHAR if self.active && self.view_of(msg.hwnd).is_some() => {
                self.on_char(msg.wParam.0 as u32);
                true
            }
            _ => false,
        }
    }

    fn handle_events(&mut self) {
        let events: Vec<Event> = EVENTS.with(|q| std::mem::take(&mut *q.borrow_mut()));
        let mut refresh = false;
        for e in events {
            match e {
                Event::DisplayChanged | Event::SettingChanged => refresh = true,
                Event::TaskbarCreated => tray::add(self.ctl),
                Event::Tray(m) if m == WM_LBUTTONUP => self.toggle(),
                Event::Tray(m) if m == WM_RBUTTONUP || m == WM_CONTEXTMENU => {
                    match tray::show_menu(self.ctl) {
                        Some(TrayCommand::Toggle) => self.toggle(),
                        Some(TrayCommand::OpenConfig) => {
                            let _ = Config::load_or_create();
                            tray::open_in_notepad(&crate::config::config_path());
                        }
                        Some(TrayCommand::OpenLogs) => tray::open_folder(&crate::config::log_dir()),
                        Some(TrayCommand::Quit) => quit(),
                        None => {}
                    }
                }
                Event::Tray(_) => {}
            }
        }
        if !refresh {
            return;
        }
        tracing::info!("display/settings changed: refreshing monitors and backgrounds");
        for v in &mut self.views {
            v.bg = None;
        }
        if !self.active && !self.prepared {
            if let Err(err) = self.rebuild_views() {
                tracing::error!("rebuild views: {err:#}");
            }
            self.warm_backgrounds();
        }
    }

    /// Runs until WM_QUIT.
    pub fn run(&mut self) -> Result<()> {
        let mut msg = MSG::default();
        loop {
            let wants = self.needs_frame();
            let handles: Vec<HANDLE> = if wants {
                self.views
                    .iter()
                    .filter_map(|v| v.overlay.as_ref().map(|o| o.waitable))
                    .collect()
            } else {
                Vec::new()
            };
            let timeout = if wants { 25 } else { self.idle_timeout_ms() };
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
            let now = Instant::now();
            if !wants {
                self.update_visibility();
                self.housekeeping(now);
                continue;
            }
            let idx = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
            if idx < handles.len() || r == WAIT_TIMEOUT {
                self.tick(now);
                if self.prepared {
                    self.captures.poll(&self.gfx);
                    self.receive_icons();
                }
                if idx < handles.len() {
                    self.render_view(idx);
                } else {
                    for i in 0..self.views.len() {
                        self.render_view(i);
                    }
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

impl Drop for App {
    fn drop(&mut self) {
        if let Some(prev) = self.restore_swipe.take() {
            system_gesture::restore(prev);
        }
        tray::remove(self.ctl);
        hotkey::unregister(self.ctl, hotkey::HOTKEY_TOGGLE);
        self.set_escape_hotkey(false);
    }
}

pub fn quit() {
    // SAFETY: posts WM_QUIT to this thread's queue.
    unsafe { PostQuitMessage(0) };
}
