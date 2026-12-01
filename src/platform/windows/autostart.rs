//! Per-user autostart through `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`: the agent,
//! and the tray icon (its own process, so it stays while conversion is stopped). Both run the
//! GUI-subsystem executable (no console window); the agent reads the folders from the config.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteValueW};
use windows::core::{PCWSTR, w};

use super::{deleted, reg_string, set_reg_sz, spawn_detached, with_hkcu_key};

use crate::platform::AgentSpec;

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE_NAME: PCWSTR = w!("optiman");
const TRAY_VALUE: PCWSTR = w!("optiman-tray");
pub const AGENT_EXE: &str = "optiman-agent.exe";
/// Logs written by the system for the agent (none on Windows).
pub const LOG_FILES: &[&str] = &[];

/// The windowless agent shipped next to the CLI (or this executable, if it is the agent).
pub fn agent_executable() -> Result<PathBuf> {
    let exe = std::env::current_exe().context("実行ファイルのパスを取得できません")?;
    let agent = exe.with_file_name(AGENT_EXE);
    if !agent.exists() {
        bail!("{AGENT_EXE} が見つかりません ({} と同じフォルダに置いてください)", exe.display());
    }
    Ok(agent)
}

fn command_line(exe: &Path, config: &Path) -> String {
    format!("\"{}\" --config \"{}\"", exe.display(), config.display())
}

/// Splits the command line we wrote ("exe" --config "path").
fn parse_command_line(s: &str) -> Option<(PathBuf, PathBuf)> {
    let mut parts = s.split('"').filter(|p| !p.trim().is_empty());
    let exe = parts.next()?;
    let flag = parts.next()?.trim();
    let config = parts.next()?;
    (flag == "--config").then(|| (PathBuf::from(exe), PathBuf::from(config)))
}

fn registered_command() -> Option<String> {
    reg_string(HKEY_CURRENT_USER, RUN_KEY, VALUE_NAME)
}

pub fn is_registered() -> bool {
    registered_command().is_some()
}

/// Conversion is on while the resident agent runs.
pub fn conversion_on(config: &Path) -> bool {
    crate::app::agent_running(config)
}

/// Writes the Run entries and starts the agent and the tray icon if asked (the caller stops a
/// running agent first). Not starting leaves them to the next sign-in (installs through winget).
pub fn install(spec: &AgentSpec, start_now: bool) -> Result<()> {
    std::fs::create_dir_all(&spec.log_dir).ok();
    set_run_value(VALUE_NAME, &command_line(&spec.exe, &spec.config))?;
    if spec.tray_icon {
        set_run_value(TRAY_VALUE, &format!("\"{}\" tray --config \"{}\"", spec.exe.display(), spec.config.display()))?;
        if start_now {
            super::tray::start(&spec.exe, &spec.config);
        }
    } else {
        delete_run_value(TRAY_VALUE)?;
        super::tray::close();
    }
    if start_now {
        start()?;
    }
    Ok(())
}

fn set_run_value(name: PCWSTR, command: &str) -> Result<()> {
    with_hkcu_key(RUN_KEY, |key| set_reg_sz(key, name, command)).context("自動起動を登録できません")
}

fn delete_run_value(name: PCWSTR) -> Result<()> {
    with_hkcu_key(RUN_KEY, |key| {
        let r = unsafe { RegDeleteValueW(key, name) };
        if !deleted(r) {
            bail!("自動起動を解除できません ({r:?})");
        }
        Ok(())
    })
}

/// Starts whatever is registered but not running: the agent and the tray icon (the Start menu
/// entry, e.g. after a winget install, which starts nothing).
pub fn resume(config: &Path) -> Result<()> {
    if !is_registered() {
        return Ok(());
    }
    if !crate::app::agent_running(config) {
        start()?;
    }
    if reg_string(HKEY_CURRENT_USER, RUN_KEY, TRAY_VALUE).is_some() {
        super::tray::start(&agent_executable()?, config);
    }
    Ok(())
}

pub fn start() -> Result<()> {
    let cmd = registered_command().context("自動起動が未登録です。先に `install` を実行してください")?;
    let (exe, config) = parse_command_line(&cmd).context("登録内容を解釈できません")?;
    spawn_detached(Command::new(&exe).arg("--config").arg(&config))
        .with_context(|| format!("起動できません: {}", exe.display()))?;
    Ok(())
}

/// Asks the registered agent to exit through its control pipe.
pub fn stop() -> Result<()> {
    if let Some((_, config)) = registered_command().as_deref().and_then(parse_command_line) {
        super::events::request_stop(&config);
    }
    Ok(())
}

pub fn uninstall() -> Result<()> {
    stop()?;
    super::tray::close();
    delete_run_value(TRAY_VALUE)?;
    delete_run_value(VALUE_NAME)
}

pub fn describe() -> String {
    format!("HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\\{}", crate::APP_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_roundtrip() {
        let exe = Path::new(r"C:\Users\a b\AppData\Local\Programs\Optiman\optiman-agent.exe");
        let cfg = Path::new(r"C:\Users\a b\AppData\Roaming\optiman\config.toml");
        let (e, c) = parse_command_line(&command_line(exe, cfg)).unwrap();
        assert_eq!(e, exe);
        assert_eq!(c, cfg);
    }
}
