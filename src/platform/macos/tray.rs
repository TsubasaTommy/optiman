//! The menu bar icon: a small process launchd starts at login (`optiman tray`). It only waits in
//! the AppKit run loop. Its menu opens the settings app and stops or resumes conversion.

use std::cell::OnceCell;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSImage, NSMenu, NSMenuDelegate, NSMenuItem, NSStatusBar,
    NSVariableStatusItemLength,
};
use objc2_foundation::{NSData, NSObject, NSObjectProtocol, NSSize, NSString};

use super::autostart;
use crate::app::{self, ui_text as text};

/// `scripts/render_icon.py`: 36 px, shown at 18 pt as a template (tinted to match the menu bar).
const ICON: &[u8] = include_bytes!("../../../assets/menubar.png");

pub struct Ivars {
    config_path: PathBuf,
    toggle: OnceCell<Retained<NSMenuItem>>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; Target does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct Target;

    unsafe impl NSObjectProtocol for Target {}

    unsafe impl NSMenuDelegate for Target {
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, _menu: &NSMenu) {
            if let Some(item) = self.ivars().toggle.get() {
                let title = if autostart::is_loaded() { text::STOP } else { text::RESUME };
                item.setTitle(&NSString::from_str(title));
            }
        }
    }

    impl Target {
        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _sender: Option<&AnyObject>) {
            if let Err(e) = open_settings(&self.ivars().config_path) {
                crate::warn!("設定画面を開けません: {e:#}");
            }
        }

        #[unsafe(method(toggle:))]
        fn toggle(&self, _sender: Option<&AnyObject>) {
            // Stopping waits for a running conversion to end, so keep it off the menu's thread.
            let config = self.ivars().config_path.clone();
            std::thread::spawn(move || {
                let result = if autostart::is_loaded() { app::stop_agent(&config) } else { autostart::start() };
                if let Err(e) = result {
                    crate::warn!("変換を切り替えられません: {e:#}");
                }
            });
        }
    }
);

impl Target {
    fn new(mtm: MainThreadMarker, config_path: &Path) -> Retained<Self> {
        let this =
            Self::alloc(mtm).set_ivars(Ivars { config_path: config_path.to_path_buf(), toggle: OnceCell::new() });
        unsafe { msg_send![super(this), init] }
    }

    fn item(&self, title: &str, action: Sel) -> Retained<NSMenuItem> {
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(self.mtm()),
                &NSString::from_str(title),
                Some(action),
                &NSString::new(),
            )
        };
        unsafe { item.setTarget(Some(self)) };
        item
    }
}

/// The settings app (one window, brought to the front if already open); the command line for a
/// non-standard config, which the app would not use.
fn open_settings(config_path: &Path) -> Result<()> {
    let app = autostart::app_bundle_path();
    let mut command = if config_path == app::default_config_path() && app.exists() {
        let mut open = Command::new("/usr/bin/open");
        open.arg(app);
        open
    } else {
        let mut cli = Command::new(std::env::current_exe()?);
        cli.arg("--config").arg(config_path).arg("settings");
        cli
    };
    command.spawn().context("起動できません")?;
    Ok(())
}

/// Shows the icon and waits until the process is stopped.
pub fn run(config_path: &Path) -> Result<()> {
    let mtm = MainThreadMarker::new().context("メニューバーのアイコンはメインスレッドで動かす必要があります")?;
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
    let button = item.button(mtm).context("メニューバーにアイコンを置けません")?;
    if let Some(icon) = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(ICON)) {
        icon.setSize(NSSize::new(18.0, 18.0));
        icon.setTemplate(true);
        button.setImage(Some(&icon));
    }
    button.setToolTip(Some(&NSString::from_str(crate::DISPLAY_NAME)));

    let target = Target::new(mtm, config_path);
    let menu = NSMenu::new(mtm);
    menu.addItem(&target.item(text::OPEN_SETTINGS, sel!(openSettings:)));
    let toggle = target.item(text::STOP, sel!(toggle:));
    menu.addItem(&toggle);
    let _ = target.ivars().toggle.set(toggle);
    menu.setDelegate(Some(ProtocolObject::from_ref(&*target)));
    item.setMenu(Some(&menu));
    app.run();
    Ok(())
}
