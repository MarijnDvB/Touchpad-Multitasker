#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod activate;
mod anim;
mod app;
mod autostart;
mod capture;
mod config;
mod dump;
mod gesture;
mod input;
mod interaction;
mod layout;
mod model;
mod render;
mod shell;
mod system_gesture;
mod tray;
mod view;
mod windows_enum;

use anyhow::Result;
use std::path::PathBuf;

#[derive(Debug, Default)]
pub struct Cli {
    pub list_windows: bool,
    pub dump_layout: Option<PathBuf>,
    pub dump_overview: Option<PathBuf>,
    pub progress: f64,
    pub hover: Option<usize>,
    pub monitor: usize,
    pub search: Option<String>,
    pub log_touchpad: bool,
    /// `--windows-swipe on|off|status`: manage Windows' own 3-finger swipe.
    pub windows_swipe: Option<String>,
    /// `--autostart on|off`: store in the config and apply (used by the installer).
    pub autostart: Option<String>,
    /// `--quit`: close a running Sweep cleanly.
    pub quit: bool,
    /// `--uninstall`: quit, remove autostart, give the swipe back to Windows.
    pub uninstall: bool,
}

fn parse_cli() -> Result<Cli> {
    let mut cli = Cli {
        progress: 1.0,
        ..Default::default()
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = |name: &str| {
            args.next()
                .ok_or_else(|| anyhow::anyhow!("{name} needs a value"))
        };
        match a.as_str() {
            "--list-windows" => cli.list_windows = true,
            "--dump-layout" => cli.dump_layout = Some(value("--dump-layout")?.into()),
            "--dump-overview" => cli.dump_overview = Some(value("--dump-overview")?.into()),
            "--progress" => cli.progress = value("--progress")?.parse()?,
            "--hover" => cli.hover = Some(value("--hover")?.parse()?),
            "--monitor" => cli.monitor = value("--monitor")?.parse()?,
            "--search" => cli.search = Some(value("--search")?),
            "--log-touchpad" => cli.log_touchpad = true,
            "--windows-swipe" => cli.windows_swipe = args.next(),
            "--autostart" => cli.autostart = args.next(),
            "--quit" => cli.quit = true,
            "--uninstall" => cli.uninstall = true,
            "-h" | "--help" => {
                println!(
                    "sweep [--list-windows] [--dump-layout out.png] [--dump-overview out.png \
                     [--progress 0..1] [--hover N] [--monitor N] [--search TEXT]] [--log-touchpad]"
                );
                std::process::exit(0);
            }
            other => anyhow::bail!("unknown argument: {other}"),
        }
    }
    Ok(cli)
}

/// In a release build there is no console; attach to the parent's console so the
/// debug flags can print.
/// Asks a running Sweep to quit (it restores nothing it should keep) and waits
/// up to 3 s for it to be gone.
fn quit_running() {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_CLOSE};
    // SAFETY: plain window lookups and a posted message.
    unsafe {
        let Ok(hwnd) = FindWindowW(w!("SweepController"), PCWSTR::null()) else {
            return;
        };
        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            if FindWindowW(w!("SweepController"), PCWSTR::null()).is_err() {
                tracing::info!("running Sweep closed");
                return;
            }
        }
        tracing::warn!("running Sweep did not close in time");
    }
}

fn attach_console() {
    #[cfg(not(debug_assertions))]
    // SAFETY: plain Win32 call without pointers.
    unsafe {
        use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn init_logging() -> tracing_appender::non_blocking::WorkerGuard {
    use tracing_subscriber::prelude::*;
    let dir = config::log_dir();
    let _ = std::fs::create_dir_all(&dir);
    let appender = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("sweep")
        .filename_suffix("log")
        .max_log_files(7)
        .build(&dir)
        .unwrap_or_else(|_| tracing_appender::rolling::never(&dir, "sweep.log"));
    let (writer, guard) = tracing_appender::non_blocking(appender);
    let filter = tracing_subscriber::EnvFilter::try_from_env("SWEEP_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let file_layer = tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .with_ansi(false);
    let console_layer = cfg!(debug_assertions)
        .then(|| tracing_subscriber::fmt::layer().with_writer(std::io::stderr));
    tracing_subscriber::registry()
        .with(filter)
        .with(file_layer)
        .with(console_layer)
        .init();
    guard
}

fn main() {
    let _guard = init_logging();
    let cli = match parse_cli() {
        Ok(c) => c,
        Err(e) => {
            attach_console();
            eprintln!("{e:#}");
            std::process::exit(2);
        }
    };
    let cfg = config::Config::load_or_create();
    tracing::info!(
        "Sweep {} starting, config: {:?}",
        env!("CARGO_PKG_VERSION"),
        cfg
    );
    // SAFETY: COM init for this thread, balanced by process exit.
    unsafe {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    if let Some(out) = &cli.dump_layout {
        attach_console();
        if let Err(e) = dump::dump_layout(&cfg, cli.monitor, out) {
            eprintln!("dump-layout failed: {e:#}");
            std::process::exit(1);
        }
        return;
    }
    if let Some(out) = &cli.dump_overview {
        attach_console();
        capture::request_borderless_access();
        std::thread::sleep(std::time::Duration::from_millis(300));
        if let Err(e) = dump::dump_overview(&cfg, &cli, out) {
            eprintln!("dump-overview failed: {e:#}");
            std::process::exit(1);
        }
        return;
    }
    if cli.quit || cli.uninstall {
        quit_running();
    }
    if cli.uninstall {
        autostart::apply(false);
        system_gesture::set(1);
        tracing::info!("uninstall cleanup done");
        return;
    }
    if cli.quit {
        return;
    }
    if let Some(mode) = cli.autostart.as_deref() {
        let on = mode == "on";
        if let Err(e) = config::Config::set_value("autostart", if on { "true" } else { "false" }) {
            tracing::warn!("autostart: {e:#}");
        }
        autostart::apply(on);
        return;
    }
    if let Some(mode) = cli.windows_swipe.as_deref() {
        attach_console();
        match mode {
            "off" => {
                system_gesture::disable();
            }
            "on" => {
                system_gesture::set(1);
            }
            "restart-explorer" => system_gesture::restart_explorer(),
            _ => {}
        }
        println!(
            "ThreeFingerSlideEnabled = {:?} (0 = Niets)",
            system_gesture::read()
        );
        return;
    }
    if cli.list_windows {
        attach_console();
        windows_enum::print_windows();
        return;
    }
    if !single_instance() {
        tracing::info!("another instance is already running; exiting");
        return;
    }
    autostart::apply(cfg.autostart);
    match app::App::new(cfg, cli.log_touchpad) {
        Ok(mut app) => {
            if let Err(e) = app.run() {
                tracing::error!("message loop ended with error: {e:#}");
            }
        }
        Err(e) => tracing::error!("startup failed: {e:#}"),
    }
    tracing::info!("Sweep exiting");
}

/// Holds a named mutex for the lifetime of the process.
fn single_instance() -> bool {
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;
    // SAFETY: the handle is intentionally leaked so the mutex lives until exit.
    unsafe {
        let r = CreateMutexW(
            None,
            true,
            windows::core::w!("Local\\SweepOverviewSingleInstance"),
        );
        r.is_ok() && GetLastError() != ERROR_ALREADY_EXISTS
    }
}
