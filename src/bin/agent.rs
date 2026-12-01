//! Agent entry point. On Windows this is a GUI-subsystem executable, so starting it from the
//! `Run` registry key or the Start menu never flashes a console window. It runs:
//! - the resident watcher (default),
//! - the settings window (`--settings`; with `--start`, from the Start menu, it also starts
//!   conversion and the tray icon if they are registered but not running),
//! - the short-lived encoder process (`worker ...`), the tray icon (`tray ...`) and
//!   「PNG でコピー」「JPEG でコピー」 from the Explorer right-click menu (`copy ...`).
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::PathBuf;

fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "worker" || a == "tray" || a == "copy") {
        std::process::exit(optiman::cli::main());
    }
    let mut config = None;
    let mut settings = false;
    let mut start = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--config" {
            config = it.next().map(PathBuf::from);
        } else if a == "--settings" {
            settings = true;
        } else if a == "--start" {
            start = true;
        }
    }
    let config = config.unwrap_or_else(optiman::app::default_config_path);
    if settings {
        if start && let Err(e) = optiman::platform::autostart::resume(&config) {
            eprintln!("{e:#}");
        }
        if let Err(e) = optiman::platform::ui::run_settings(&config) {
            eprintln!("{e:#}");
            std::process::exit(1);
        }
        return;
    }
    std::process::exit(optiman::cli::run_agent(&config, false, false));
}
