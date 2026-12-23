//! The picture players see next to the server in their server list.

use crate::{write_atomic, ServerError};
use image::{imageops, DynamicImage, ImageFormat, RgbaImage};
use std::io::Cursor;
use std::path::Path;

/// Minecraft reads this file from the server's folder and takes no other size.
pub const FILE: &str = "server-icon.png";
const SIZE: u32 = 64;

/// Turn a PNG, JPEG, WebP or GIF into the server's icon. Pictures that aren't
/// square are fitted, not cut.
pub fn write(dir: &Path, picture: &[u8]) -> Result<(), ServerError> {
    let img = image::load_from_memory(picture).map_err(|e| ServerError::Invalid(format!("This picture can't be read: {e}")))?;
    let fitted = img.resize(SIZE, SIZE, imageops::FilterType::Lanczos3).into_rgba8();
    let mut out = RgbaImage::new(SIZE, SIZE);
    let (x, y) = ((SIZE - fitted.width()) / 2, (SIZE - fitted.height()) / 2);
    imageops::replace(&mut out, &fitted, x.into(), y.into());
    let mut png = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(out).write_to(&mut png, ImageFormat::Png).map_err(|e| ServerError::Invalid(e.to_string()))?;
    write_atomic(&dir.join(FILE), png.get_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_picture_becomes_64_by_64_png() {
        let d = tempfile::tempdir().unwrap();
        for (format, w, h) in [(ImageFormat::WebP, 512, 512), (ImageFormat::Jpeg, 300, 100), (ImageFormat::Gif, 16, 16), (ImageFormat::Png, 40, 90)] {
            let mut src = Cursor::new(Vec::new());
            let red = image::RgbImage::from_pixel(w, h, image::Rgb([255, 0, 0]));
            let red = if format == ImageFormat::Gif { DynamicImage::ImageRgba8(DynamicImage::ImageRgb8(red).into_rgba8()) } else { red.into() };
            red.write_to(&mut src, format).unwrap();
            write(d.path(), src.get_ref()).unwrap();
            let bytes = std::fs::read(d.path().join(FILE)).unwrap();
            assert_eq!(image::guess_format(&bytes).unwrap(), ImageFormat::Png);
            let got = image::load_from_memory(&bytes).unwrap().into_rgba8();
            assert_eq!((got.width(), got.height()), (64, 64), "{format:?}");
            assert!(got.get_pixel(32, 32)[0] > 240 && got.get_pixel(32, 32)[3] == 255);
            assert_eq!(got.get_pixel(0, 0)[3], if w == h { 255 } else { 0 }, "{format:?}: edges stay clear");
        }
        assert!(write(d.path(), b"not a picture").is_err());
    }
}
