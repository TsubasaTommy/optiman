//! The notification area (tray) icon: a small process of its own (`optiman-agent.exe --tray`,
//! started at login from the Run key), so it stays while conversion is stopped. It waits in
//! `GetMessageW`. Left click opens the settings; right click shows a menu that also stops or
//! resumes conversion.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Result, bail};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{LIM_SMALL, LoadIconMetric};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW, IsIconic, MB_ICONERROR, MB_OK, MF_STRING,
    MSG, MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SW_RESTORE,
    SetForegroundWindow, SetMenuDefaultItem, ShowWindow, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
    TranslateMessage, WINDOW_EX_STYLE, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_ENDSESSION, WM_LBUTTONUP,
    WM_NULL, WM_RBUTTONUP, WNDCLASSEXW, WS_OVERLAPPED,
};
use windows::core::{PCWSTR, w};

use super::{autostart, spawn_detached, wide};
use crate::app::{self, ui_text as text};

const CLASS: PCWSTR = w!("OptimanTray");
const WM_TRAY: u32 = WM_APP + 1;
const ID_SETTINGS: u32 = 1;
const ID_TOGGLE: u32 = 2;

/// Broadcast by Explorer after it restarts: the icon has to be added again.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static CONFIG: OnceLock<PathBuf> = OnceLock::new();

/// Shows the icon until the tray is closed. Returns at once when a tray already runs.
pub fn run(config: &Path) -> Result<()> {
    if unsafe { FindWindowW(CLASS, PCWSTR::null()) }.is_ok() {
        return Ok(());
    }
    let _ = CONFIG.set(config.to_path_buf());
    let instance = unsafe { GetModuleHandleW(None) }?;
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(window_proc),
        hInstance: instance.into(),
        lpszClassName: CLASS,
        ..Default::default()
    };
    if unsafe { RegisterClassExW(&wc) } == 0 {
        bail!("ウィンドウクラスを登録できません");
    }
    // A top-level window that is never shown: a message-only one would miss TaskbarCreated.
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CLASS,
            w!("Optiman"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )
    }?;
    TASKBAR_CREATED.store(unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }, Ordering::Relaxed);
    add_icon(hwnd);
    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

/// Asks a running tray to quit and waits (up to 3 s) until it is gone, so its executable can be
/// removed right after (the icon was switched off, or the app is being uninstalled).
pub fn close() {
    let Ok(window) = (unsafe { FindWindowW(CLASS, PCWSTR::null()) }) else { return };
    unsafe {
        let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    for _ in 0..30 {
        if unsafe { FindWindowW(CLASS, PCWSTR::null()) }.is_err() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Starts the tray for this agent unless one is already running.
pub fn start(exe: &Path, config: &Path) {
    if unsafe { FindWindowW(CLASS, PCWSTR::null()) }.is_err() {
        let _ = spawn_detached(Command::new(exe).arg("--tray").arg("--config").arg(config));
    }
}

fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() }
}

fn add_icon(hwnd: HWND) {
    let mut nid = icon_data(hwnd);
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    // The app icon embedded by build.rs (MAKEINTRESOURCE(1)), at the small icon size for the DPI.
    let instance = unsafe { GetModuleHandleW(None) }.ok().map(Into::into);
    nid.hIcon =
        unsafe { LoadIconMetric(instance, PCWSTR(std::ptr::without_provenance(1)), LIM_SMALL) }.unwrap_or_default();
    let tip: Vec<u16> = crate::DISPLAY_NAME.encode_utf16().collect();
    nid.szTip[..tip.len()].copy_from_slice(&tip);
    if !unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool() {
        crate::warn!("タスクトレイにアイコンを置けません");
    }
}

extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY => match lparam.0 as u32 {
            WM_LBUTTONUP => open_settings(),
            WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(hwnd),
            _ => {}
        },
        // WM_ENDSESSION: logging off, or the installer (Restart Manager) replacing the files.
        WM_CLOSE | WM_ENDSESSION if msg == WM_CLOSE || wparam.0 != 0 => unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &icon_data(hwnd));
            let _ = DestroyWindow(hwnd);
        },
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ if msg != 0 && msg == TASKBAR_CREATED.load(Ordering::Relaxed) => add_icon(hwnd),
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    LRESULT(0)
}

fn show_menu(hwnd: HWND) {
    let Some(config) = CONFIG.get() else { return };
    let toggle = if app::watching(config) { text::STOP } else { text::RESUME };
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let settings = wide(text::OPEN_SETTINGS);
        let toggle = wide(toggle);
        let _ = AppendMenuW(menu, MF_STRING, ID_SETTINGS as usize, PCWSTR(settings.as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING, ID_TOGGLE as usize, PCWSTR(toggle.as_ptr()));
        let _ = SetMenuDefaultItem(menu, ID_SETTINGS, 0);
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // The menu closes on a click elsewhere only while our window is in the foreground.
        let _ = SetForegroundWindow(hwnd);
        let chosen =
            TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY, at.x, at.y, None, hwnd, None).0 as u32;
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        match chosen {
            ID_SETTINGS => open_settings(),
            ID_TOGGLE => toggle_watching(config.clone()),
            _ => {}
        }
    }
}

/// Stops or resumes conversion off the UI thread (stopping waits for the agent to exit).
fn toggle_watching(config: PathBuf) {
    std::thread::spawn(move || {
        let result = if app::watching(&config) { app::stop_agent(&config) } else { autostart::start() };
        if let Err(e) = result {
            let message = wide(format!("{e:#}"));
            let caption = wide(crate::DISPLAY_NAME);
            unsafe {
                MessageBoxW(None, PCWSTR(message.as_ptr()), PCWSTR(caption.as_ptr()), MB_ICONERROR | MB_OK);
            }
        }
    });
}

/// Brings an open settings window to the front, or starts one.
fn open_settings() {
    if let Ok(window) = unsafe { FindWindowW(w!("OptimanSettings"), PCWSTR::null()) } {
        unsafe {
            if IsIconic(window).as_bool() {
                let _ = ShowWindow(window, SW_RESTORE);
            }
            let _ = SetForegroundWindow(window);
        }
        return;
    }
    let (Some(config), Ok(exe)) = (CONFIG.get(), std::env::current_exe()) else { return };
    // The click lets this process bring a window forward; pass that on to the settings window.
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    if let Err(e) = spawn_detached(Command::new(exe).arg("--settings").arg("--config").arg(config)) {
        crate::warn!("設定画面を開けません: {e}");
    }
}
