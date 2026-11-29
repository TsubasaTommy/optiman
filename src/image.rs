//! Decoded source image, exactly as stored in the file: no colour conversion, no rotation.

/// How the source's colours are defined. The values in [`SourceImage::pixels`] are always in
/// this space; they are never converted, so no precision is lost before encoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColorInfo {
    /// sRGB (also used for untagged images) → signalled with CICP, no ICC needed.
    Srgb,
    /// Display P3 → CICP primaries 12 + sRGB transfer.
    DisplayP3,
    /// Anything else: the original ICC profile is embedded unchanged.
    Icc(Vec<u8>),
}

#[derive(Debug, Clone)]
pub struct SourceImage {
    pub width: u32,
    pub height: u32,
    /// 8 or 16. With 16, `pixels` holds native-endian `u16` samples.
    pub sample_bits: u8,
    /// RGBA, row-major, tightly packed.
    pub pixels: Vec<u8>,
    pub has_alpha: bool,
    /// Colour samples are premultiplied by alpha (kept as-is and signalled in the JPEG XL).
    pub premultiplied: bool,
    /// Grey image (R = G = B); encoded as monochrome.
    pub gray: bool,
    pub color: ColorInfo,
    /// EXIF orientation 1-8. Stored in the JPEG XL codestream; the pixels are not rotated.
    pub orientation: u16,
}

impl SourceImage {
    pub fn bytes_per_sample(&self) -> usize {
        usize::from(self.sample_bits / 8)
    }

    pub fn row_bytes(&self) -> usize {
        self.width as usize * 4 * self.bytes_per_sample()
    }

    /// True if any pixel is not fully opaque (for sources that declare alpha but do not use it).
    pub fn alpha_used(&self) -> bool {
        if !self.has_alpha {
            return false;
        }
        match self.sample_bits {
            16 => self.pixels.as_chunks::<8>().0.iter().any(|p| u16::from_ne_bytes([p[6], p[7]]) != u16::MAX),
            _ => self.pixels.as_chunks::<4>().0.iter().any(|p| p[3] != u8::MAX),
        }
    }
}

/// What the OS encoders write: PNG (restoring, copying) or JPEG (copying for apps that cannot
/// show JPEG XL yet).
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum ExportFormat {
    Png,
    Jpeg,
}

impl ExportFormat {
    /// The name on the command line (`copy --format`).
    pub fn name(self) -> &'static str {
        match self {
            ExportFormat::Png => "png",
            ExportFormat::Jpeg => "jpeg",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::Png => "png",
            ExportFormat::Jpeg => "jpg",
        }
    }
}

/// 8-bit RGBA with transparency composited onto white, for JPEG (which has no alpha); `None`
/// when every pixel is opaque.
pub fn flatten_onto_white(rgba: &[u8]) -> Option<Vec<u8>> {
    let pixels = rgba.as_chunks::<4>().0;
    if pixels.iter().all(|p| p[3] == u8::MAX) {
        return None;
    }
    let mix = |c: u8, a: u32| ((u32::from(c) * a + 255 * (255 - a) + 127) / 255) as u8;
    Some(pixels.iter().flat_map(|&[r, g, b, a]| [mix(r, a.into()), mix(g, a.into()), mix(b, a.into()), 255]).collect())
}

/// JPEG quality (0-1) for images re-encoded to share: no visible loss, a fraction of PNG's size.
pub const JPEG_QUALITY: f32 = 0.9;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transparency_turns_white() {
        assert_eq!(flatten_onto_white(&[10, 20, 30, 255]), None, "opaque images stay as they are");
        let flat = flatten_onto_white(&[10, 20, 30, 255, 10, 20, 30, 0, 0, 0, 0, 128]).unwrap();
        assert_eq!(flat, vec![10, 20, 30, 255, 255, 255, 255, 255, 127, 127, 127, 255]);
    }
}
