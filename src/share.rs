//! 「PNG でコピー」「JPEG でコピー」 (right-click a .jxl file): puts the image on the clipboard as
//! PNG or JPEG for apps that cannot show JPEG XL yet (Discord, X, …). The clipboard gets the
//! image itself and a file of it, so apps that take pasted images and apps that take pasted
//! files (which keeps a JPEG a JPEG) both work.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};

use crate::image::ExportFormat;
use crate::jxl::{self, Decoded};
use crate::platform;

pub fn copy(path: &Path, format: ExportFormat) -> Result<()> {
    let data = fs::read(path).with_context(|| format!("読み込めません: {}", path.display()))?;
    let mut image = jxl::decode_upright(&data).map_err(|e| anyhow!("JPEG XL として読めません: {e}"))?;
    let bytes = match format {
        ExportFormat::Png => platform::image::encode(&image, format),
        // A JPEG made from a JPEG gives back the original file, byte for byte.
        ExportFormat::Jpeg => match jxl::reconstruct_jpeg(&data).map_err(|e| anyhow!(e))? {
            Some(original) => Ok(original),
            None => {
                flatten_onto_white(&mut image);
                platform::image::encode(&image, format)
            }
        },
    }
    .map_err(|e| anyhow!(e))?;
    let file = temp_file(path, format)?;
    fs::write(&file, &bytes).with_context(|| format!("書き込めません: {}", file.display()))?;
    platform::share::put_on_clipboard(&image, &bytes, format, &file)
}

/// `<temp>/optiman-copy/<name>.png|jpg`, keeping the name for the pasted attachment. The folder
/// holds only the latest copy.
fn temp_file(path: &Path, format: ExportFormat) -> Result<PathBuf> {
    let dir = std::env::temp_dir().join("optiman-copy");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).with_context(|| format!("作成できません: {}", dir.display()))?;
    let stem = path.file_stem().context("ファイル名が不明")?;
    Ok(dir.join(stem).with_extension(format.extension()))
}

/// JPEG has no alpha: composite transparent pixels onto white (8-bit RGBA).
fn flatten_onto_white(image: &mut Decoded) {
    for px in image.pixels.as_chunks_mut::<4>().0 {
        let alpha = u32::from(px[3]);
        for c in &mut px[..3] {
            *c = ((u32::from(*c) * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
        }
        px[3] = 255;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transparency_turns_white() {
        let mut image = Decoded {
            width: 3,
            height: 1,
            bits: 8,
            orientation: 1,
            channels: 4,
            pixels: vec![10, 20, 30, 255, 10, 20, 30, 0, 0, 0, 0, 128],
            icc: None,
        };
        flatten_onto_white(&mut image);
        assert_eq!(image.pixels, vec![10, 20, 30, 255, 255, 255, 255, 255, 127, 127, 127, 255]);
    }
}
