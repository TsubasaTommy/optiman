//! 「PNG でコピー」「JPEG でコピー」 (right-click a .jxl file): puts the image on the clipboard as
//! PNG or JPEG for apps that cannot show JPEG XL yet (Discord, X, …). The clipboard gets the
//! image itself and a file of it, so apps that take pasted images and apps that take pasted
//! files (which keeps a JPEG a JPEG) both work.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};

use crate::image::ExportFormat;
use crate::jxl;
use crate::platform;

pub fn copy(path: &Path, format: ExportFormat) -> Result<()> {
    let data = fs::read(path).with_context(|| format!("読み込めません: {}", path.display()))?;
    let decode = || jxl::decode_upright(&data).map_err(|e| anyhow!("JPEG XL として読めません: {e}"));
    // A JPEG made from a JPEG gives back the original file, byte for byte.
    let original = match format {
        ExportFormat::Jpeg => jxl::reconstruct_jpeg(&data).map_err(|e| anyhow!(e))?,
        ExportFormat::Png => None,
    };
    let (bytes, pixels) = match original {
        Some(original) => (original, if platform::share::NEEDS_PIXELS { Some(decode()?) } else { None }),
        None => {
            let image = decode()?;
            (platform::image::encode(&image, format).map_err(|e| anyhow!(e))?, Some(image))
        }
    };
    let file = temp_file(path, format)?;
    fs::write(&file, &bytes).with_context(|| format!("書き込めません: {}", file.display()))?;
    platform::share::put_on_clipboard(pixels.as_ref(), &bytes, format, &file)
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
