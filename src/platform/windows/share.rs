//! Windows side of 「PNG でコピー」「JPEG でコピー」: the clipboard, and the two verbs Explorer
//! shows for .jxl files (per user, under `HKCU\Software\Classes`; on Windows 11 they are under
//! 「その他のオプションを確認」).

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFOHEADER};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::{CF_DIB, CF_HDROP};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteTreeW};
use windows::Win32::UI::Shell::DROPFILES;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
};
use windows::core::{PCWSTR, w};

use super::{deleted, set_reg_sz, wide, with_hkcu_key};
use crate::app::ui_text as text;
use crate::image::ExportFormat;
use crate::jxl::Decoded;

const VERBS: [(ExportFormat, &str, &str); 2] =
    [(ExportFormat::Png, "Optiman.CopyPng", text::COPY_PNG), (ExportFormat::Jpeg, "Optiman.CopyJpeg", text::COPY_JPEG)];
const SHELL_KEY: &str = r"Software\Classes\SystemFileAssociations\.jxl\shell";

/// The clipboard also gets a bitmap of the pixels (CF_DIB), for apps that paste only bitmaps.
pub const NEEDS_PIXELS: bool = true;

/// The file (CF_HDROP), the encoded image ("PNG" / "JFIF") and an upright bitmap (CF_DIB).
pub fn put_on_clipboard(pixels: Option<&Decoded>, bytes: &[u8], format: ExportFormat, file: &Path) -> Result<()> {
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
    let result = fill_clipboard(owner, pixels, bytes, format, file);
    unsafe {
        let _ = DestroyWindow(owner);
    }
    result
}

fn fill_clipboard(
    owner: HWND,
    pixels: Option<&Decoded>,
    bytes: &[u8],
    format: ExportFormat,
    file: &Path,
) -> Result<()> {
    // Another program may hold the clipboard for a moment.
    let opened = (0..20).any(|_| {
        unsafe { OpenClipboard(Some(owner)) }.is_ok() || {
            std::thread::sleep(Duration::from_millis(50));
            false
        }
    });
    if !opened {
        bail!("クリップボードを開けません");
    }
    let result = (|| {
        unsafe { EmptyClipboard() }.context("クリップボードを空にできません")?;
        let name = match format {
            ExportFormat::Png => w!("PNG"),
            ExportFormat::Jpeg => w!("JFIF"),
        };
        let drop = drop_files(file);
        set(u32::from(CF_HDROP.0), drop.len(), |out| out.copy_from_slice(&drop))?;
        set(unsafe { RegisterClipboardFormatW(name) }, bytes.len(), |out| out.copy_from_slice(bytes))?;
        match pixels {
            Some(image) => set(u32::from(CF_DIB.0), dib_len(image), |out| write_dib(image, out)),
            None => Ok(()),
        }
    })();
    unsafe {
        let _ = CloseClipboard();
    }
    result
}

/// Hands `len` bytes, written in place by `fill`, to the clipboard (which then owns them).
fn set(format: u32, len: usize, fill: impl FnOnce(&mut [u8])) -> Result<()> {
    unsafe {
        let global = GlobalAlloc(GMEM_MOVEABLE, len).context("メモリ不足")?;
        let ptr = GlobalLock(global);
        if ptr.is_null() {
            let _ = GlobalFree(Some(global));
            bail!("メモリ不足");
        }
        fill(std::slice::from_raw_parts_mut(ptr.cast::<u8>(), len));
        let _ = GlobalUnlock(global);
        if SetClipboardData(format, Some(HANDLE(global.0))).is_err() {
            let _ = GlobalFree(Some(HGLOBAL(global.0)));
            bail!("クリップボードに書き込めません");
        }
    }
    Ok(())
}

/// The bytes of a plain-data Win32 struct.
fn bytes_of<T>(value: &T) -> &[u8] {
    unsafe { std::slice::from_raw_parts((value as *const T).cast::<u8>(), size_of::<T>()) }
}

/// CF_HDROP: a DROPFILES header, then the path as UTF-16 and an empty string.
fn drop_files(file: &Path) -> Vec<u8> {
    let header = DROPFILES { pFiles: size_of::<DROPFILES>() as u32, fWide: true.into(), ..Default::default() };
    let mut out = bytes_of(&header).to_vec();
    out.extend(wide(file).iter().chain(&[0]).flat_map(|u| u.to_le_bytes()));
    out
}

fn dib_len(image: &Decoded) -> usize {
    size_of::<BITMAPINFOHEADER>() + image.pixels.len()
}

/// CF_DIB: a 32-bit bottom-up bitmap (BGRA) of the upright 8-bit pixels, written into `out`.
fn write_dib(image: &Decoded, out: &mut [u8]) {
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
    let (head, body) = out.split_at_mut(size_of::<BITMAPINFOHEADER>());
    head.copy_from_slice(bytes_of(&header));
    let stride = image.width as usize * 4;
    for (dst, src) in body.chunks_exact_mut(stride).zip(image.pixels.chunks_exact(stride).rev()) {
        for (d, &[r, g, b, a]) in dst.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
            *d = [b, g, r, a];
        }
    }
}

/// Adds the two verbs for `exe` (the windowless agent, so no console flashes).
pub fn install_menu(exe: &Path) -> Result<()> {
    for (format, verb, title) in VERBS {
        let key = wide(format!(r"{SHELL_KEY}\{verb}"));
        with_hkcu_key(PCWSTR(key.as_ptr()), |key| {
            set_reg_sz(key, PCWSTR::null(), title)?;
            set_reg_sz(key, w!("Icon"), &format!("\"{}\",0", exe.display()))?;
            set_reg_sz(key, w!("MultiSelectModel"), "Single")
        })?;
        let command = format!("\"{}\" copy --format {} --dialog \"%1\"", exe.display(), format.name());
        let key = wide(format!(r"{SHELL_KEY}\{verb}\command"));
        with_hkcu_key(PCWSTR(key.as_ptr()), |key| set_reg_sz(key, PCWSTR::null(), &command))?;
    }
    Ok(())
}

pub fn remove_menu() -> Result<()> {
    for (_, verb, _) in VERBS {
        let key = wide(format!(r"{SHELL_KEY}\{verb}"));
        let r = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr())) };
        if !deleted(r) {
            bail!("右クリックメニューを削除できません ({r:?})");
        }
    }
    Ok(())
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
        let mut dib = vec![0; dib_len(&image)];
        write_dib(&image, &mut dib);
        assert_eq!(&dib[size_of::<BITMAPINFOHEADER>()..], &[7, 6, 5, 8, 3, 2, 1, 4]);
    }

    #[test]
    fn drop_list_ends_with_two_nuls() {
        let data = drop_files(Path::new(r"C:\a.png"));
        assert!(data.ends_with(&[b'g', 0, 0, 0, 0, 0]));
    }
}
