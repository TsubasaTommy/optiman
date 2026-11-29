//! Windows side of 「PNG でコピー」「JPEG でコピー」: the clipboard, and the two verbs Explorer
//! shows for .jxl files (per user, under `HKCU\Software\Classes`; on Windows 11 they are under
//! 「その他のオプションを確認」).

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFOHEADER};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::{CF_DIB, CF_HDROP};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW,
    RegDeleteTreeW, RegSetValueExW,
};
use windows::Win32::UI::Shell::DROPFILES;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
};
use windows::core::{PCWSTR, w};

use super::wide;
use crate::app::ui_text as text;
use crate::image::ExportFormat;
use crate::jxl::Decoded;

const VERBS: [(ExportFormat, &str, &str); 2] =
    [(ExportFormat::Png, "Optiman.CopyPng", text::COPY_PNG), (ExportFormat::Jpeg, "Optiman.CopyJpeg", text::COPY_JPEG)];
const SHELL_KEY: &str = r"Software\Classes\SystemFileAssociations\.jxl\shell";

/// The file (CF_HDROP), the encoded image ("PNG" / "JFIF") and an upright bitmap (CF_DIB).
pub fn put_on_clipboard(image: &Decoded, bytes: &[u8], format: ExportFormat, file: &Path) -> Result<()> {
    // The clipboard needs an owner window, or SetClipboardData fails.
    let owner = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            PCWSTR::null(),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )
    }?;
    let result = fill_clipboard(owner, image, bytes, format, file);
    unsafe {
        let _ = DestroyWindow(owner);
    }
    result
}

fn fill_clipboard(owner: HWND, image: &Decoded, bytes: &[u8], format: ExportFormat, file: &Path) -> Result<()> {
    // Another program may hold the clipboard for a moment.
    let mut opened = false;
    for _ in 0..20 {
        if unsafe { OpenClipboard(Some(owner)) }.is_ok() {
            opened = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if !opened {
        bail!("クリップボードを開けません");
    }
    let result = (|| {
        unsafe { EmptyClipboard() }.context("クリップボードを空にできません")?;
        let name = match format {
            ExportFormat::Png => w!("PNG"),
            ExportFormat::Jpeg => w!("JFIF"),
        };
        set(u32::from(CF_HDROP.0), &drop_files(file))?;
        set(unsafe { RegisterClipboardFormatW(name) }, bytes)?;
        set(u32::from(CF_DIB.0), &dib(image))
    })();
    unsafe {
        let _ = CloseClipboard();
    }
    result
}

/// Hands a copy of `data` to the clipboard (which then owns the memory).
fn set(format: u32, data: &[u8]) -> Result<()> {
    unsafe {
        let global = GlobalAlloc(GMEM_MOVEABLE, data.len()).context("メモリ不足")?;
        let ptr = GlobalLock(global);
        if ptr.is_null() {
            let _ = GlobalFree(Some(global));
            bail!("メモリ不足");
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), ptr.cast::<u8>(), data.len());
        let _ = GlobalUnlock(global);
        if SetClipboardData(format, Some(HANDLE(global.0))).is_err() {
            let _ = GlobalFree(Some(HGLOBAL(global.0)));
            bail!("クリップボードに書き込めません");
        }
    }
    Ok(())
}

/// CF_HDROP: a DROPFILES header, then the path as UTF-16 and an empty string.
fn drop_files(file: &Path) -> Vec<u8> {
    let header = DROPFILES { pFiles: size_of::<DROPFILES>() as u32, fWide: true.into(), ..Default::default() };
    let mut out =
        unsafe { std::slice::from_raw_parts((&raw const header).cast::<u8>(), size_of::<DROPFILES>()) }.to_vec();
    out.extend(wide(file).iter().chain(&[0]).flat_map(|u| u.to_le_bytes()));
    out
}

/// CF_DIB: a 32-bit bottom-up bitmap (BGRA) of the upright 8-bit pixels.
fn dib(image: &Decoded) -> Vec<u8> {
    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: image.width as i32,
        biHeight: image.height as i32,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        biSizeImage: image.width * image.height * 4,
        ..Default::default()
    };
    let mut out =
        unsafe { std::slice::from_raw_parts((&raw const header).cast::<u8>(), size_of::<BITMAPINFOHEADER>()) }.to_vec();
    for row in image.pixels.chunks_exact(image.width as usize * 4).rev() {
        out.extend(row.as_chunks::<4>().0.iter().flat_map(|&[r, g, b, a]| [b, g, r, a]));
    }
    out
}

/// Adds the two verbs for `exe` (the windowless agent, so no console flashes).
pub fn install_menu(exe: &Path) -> Result<()> {
    for (format, verb, title) in VERBS {
        let key = format!(r"{SHELL_KEY}\{verb}");
        set_value(&key, None, title)?;
        set_value(&key, Some("Icon"), &format!("\"{}\",0", exe.display()))?;
        set_value(&key, Some("MultiSelectModel"), "Single")?;
        let format = match format {
            ExportFormat::Png => "png",
            ExportFormat::Jpeg => "jpeg",
        };
        let command = format!("\"{}\" copy --format {format} --dialog \"%1\"", exe.display());
        set_value(&format!(r"{key}\command"), None, &command)?;
    }
    Ok(())
}

pub fn remove_menu() -> Result<()> {
    for (_, verb, _) in VERBS {
        let key = wide(format!(r"{SHELL_KEY}\{verb}"));
        let r = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr())) };
        if r.is_err() && r != ERROR_FILE_NOT_FOUND {
            bail!("右クリックメニューを削除できません ({r:?})");
        }
    }
    Ok(())
}

fn set_value(subkey: &str, name: Option<&str>, value: &str) -> Result<()> {
    let subkey = wide(subkey);
    let mut key = HKEY::default();
    unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        )
    }
    .ok()
    .context("右クリックメニューを登録できません")?;
    let name = name.map(wide);
    let data: Vec<u8> = wide(value).iter().flat_map(|u| u.to_le_bytes()).collect();
    let r = unsafe {
        RegSetValueExW(key, name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr())), None, REG_SZ, Some(&data))
    };
    unsafe {
        let _ = RegCloseKey(key);
    }
    r.ok().context("右クリックメニューを登録できません")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitmap_is_bottom_up_bgra() {
        let image = Decoded {
            width: 1,
            height: 2,
            bits: 8,
            orientation: 1,
            channels: 4,
            pixels: vec![1, 2, 3, 4, 5, 6, 7, 8],
            icc: None,
        };
        let dib = dib(&image);
        assert_eq!(&dib[size_of::<BITMAPINFOHEADER>()..], &[7, 6, 5, 8, 3, 2, 1, 4]);
    }

    #[test]
    fn drop_list_ends_with_two_nuls() {
        let data = drop_files(Path::new(r"C:\a.png"));
        assert!(data.ends_with(&[b'g', 0, 0, 0, 0, 0]));
    }
}
