//! Agent entry point. On Windows this is a GUI-subsystem executable, so starting it from the
//! `Run` registry key or the Start menu never flashes a console window. It runs:
//! - the resident watcher (default),
//! - the settings window (`--settings`),
//! - the tray icon (`--tray`, Windows),
//! - the short-lived encoder process (`worker ...`),
//! - 「PNG でコピー」「JPEG でコピー」 from the Explorer right-click menu (`copy ...`).
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::PathBuf;

fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "worker" || a == "copy") {
        std::process::exit(optiman::cli::main());
    }
    let mut config = None;
    let mut settings = false;
    let mut tray = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--config" {
            config = it.next().map(PathBuf::from);
        } else if a == "--settings" {
            settings = true;
        } else if a == "--tray" {
            tray = true;
        }
    }
    let config = config.unwrap_or_else(optiman::app::default_config_path);
    let window = if settings {
        Some(optiman::platform::ui::run_settings(&config))
    } else if tray {
        Some(optiman::platform::tray::run(&config))
    } else {
        None
    };
    if let Some(result) = window {
        if let Err(e) = result {
            eprintln!("{e:#}");
            std::process::exit(1);
        }
        return;
    }
    std::process::exit(optiman::cli::run_agent(&config, false, false));
}
