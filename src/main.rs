#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod capture;
mod config;
mod editor;
mod event;
mod gpu;
mod io;
mod pin;
mod settings;
mod sys;

use std::backtrace::Backtrace;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;

use windows::Win32::System::SystemInformation::GetLocalTime;
use winit::event_loop::EventLoop;

use crate::app::SniptakApp;
use crate::capture::detect::UiaDetectorWorker;
use crate::config::AppConfig;
use crate::event::AppEvent;
use crate::sys::tray_hotkey::{acquire_single_instance, spawn_tray_hotkey_thread};

static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

#[inline(never)]
pub fn format_win_err(context: &str, err: windows::core::Error) -> String {
    format!("{context}: {err}")
}

pub fn log_error_line(context: &str, detail: &str) {
    let Some(path) = LOG_PATH.get() else {
        return;
    };
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        let _ = fs::create_dir_all(parent);
    }
    let st = unsafe { GetLocalTime() };
    let ts = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond, st.wMilliseconds
    );
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "[{ts}] [v{}] [{context}] {detail}", env!("CARGO_PKG_VERSION"));
    }
}

fn install_panic_hook(log_path: PathBuf) {
    let _ = LOG_PATH.set(log_path);
    std::panic::set_hook(Box::new(|info| {
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".into());
        let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".into()
        };
        let bt = Backtrace::force_capture();
        log_error_line("PANIC", &format!("{msg} at {loc}\n{bt}"));
    }));
}

fn main() {
    let Some(_instance_guard) = acquire_single_instance() else {
        return;
    };

    let (config, config_path) = AppConfig::load_from_disk();
    let log_path = config_path
        .parent()
        .map(|p| p.join("sniptak.log"))
        .unwrap_or_else(|| PathBuf::from("sniptak.log"));
    install_panic_hook(log_path);

    let event_loop = EventLoop::<AppEvent>::with_user_event()
        .build()
        .expect("create winit event loop");
    let proxy = event_loop.create_proxy();

    let tray = spawn_tray_hotkey_thread(proxy.clone(), config.clone());
    let uia_worker = UiaDetectorWorker::spawn(proxy.clone());

    let mut app = SniptakApp::new(proxy, tray, uia_worker, config, config_path);
    let _ = event_loop.run_app(&mut app);
}
