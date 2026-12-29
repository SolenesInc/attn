//! The smaller copy of a picture that a phone gets in place of a large one.

use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Cursor, ErrorKind, Seek, Write};
use std::path::{Path, PathBuf};

use attn_rt::files::{Fs, close};
use attn_rt::pausepoint;
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Rgb, RgbImage, imageops};
use jpeg_encoder::{ColorType, Encoder, SamplingFactor};

use crate::asks::attachments::{failed, failed_between};
use crate::pausepoints;
use crate::phones::awaited::PHONE_PICTURE_SUFFIX;

/// On an Android emulator behind 70 ms and 20 Mbit/s, a 2.1 MB PNG took 2.5 to 3.8 s and held the app's thread for 0.5 to
/// 1.2 s. A 16.6 MB one took 17 to 26 s, held it for 3.6 to 7.7 s, added 290 MB, and crashed the app out of memory in the
/// gallery.
pub const PHONE_PICTURE_BYTES: usize = 1 << 20;

/// Keeps a decoded picture at 21 MB, and is a whole 1440 by 900 point window at twice the scale. As JPEG at QUALITY, the
/// 2.1 MB PNG above became 664 KiB and the 16.6 MB one 639 KiB.
pub const PHONE_PICTURE_PIXELS: i64 = 2880 * 1800;

const QUALITY: u8 = 85;

pub fn picture_media_type(format: ImageFormat) -> Option<&'static str> {
    match format {
        ImageFormat::Png => Some("image/png"),
        ImageFormat::Jpeg => Some("image/jpeg"),
        ImageFormat::WebP => Some("image/webp"),
        ImageFormat::Gif => Some("image/gif"),
        _ => None,
    }
}

pub fn is_chat_picture_media_type(media_type: &str) -> bool {
    matches!(
        media_type,
        "image/png" | "image/jpeg" | "image/webp" | "image/gif"
    )
}

fn read_picture_dimensions<R: BufRead + Seek>(
    reader: R,
) -> Result<(&'static str, i64, i64), String> {
    let mut reader = ImageReader::new(reader)
        .with_guessed_format()
        .map_err(|err| err.to_string())?;
    let Some(media_type) = reader.format().and_then(picture_media_type) else {
        return Err("unsupported image format; expected PNG, JPEG, WebP, or GIF".into());
    };
    reader.no_limits();
    let mut decoder = reader.into_decoder().map_err(|err| err.to_string())?;
    let (mut width, mut height) = decoder.dimensions();
    if matches!(
        decoder.orientation().unwrap_or(Orientation::NoTransforms),
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    ) {
        std::mem::swap(&mut width, &mut height);
    }
    if width == 0 || height == 0 {
        return Err("image has zero width or height".into());
    }
    Ok((media_type, i64::from(width), i64::from(height)))
}

pub fn picture_dimensions(source: &[u8]) -> Result<(&'static str, i64, i64), String> {
    read_picture_dimensions(Cursor::new(source))
}

pub fn picture_dimensions_from_file(
    fs: &Fs,
    path: &Path,
) -> Result<(&'static str, i64, i64), String> {
    let file = fs
        .open(OpenOptions::new().read(true), path)
        .map_err(|err| failed("open", path)(err).to_string())?;
    read_picture_dimensions(BufReader::new(file))
}

/// The type and the file of the picture that a phone gets: the original itself, or a smaller JPEG beside it.
pub fn phone_picture(fs: &Fs, original: &Path) -> Result<(String, PathBuf), String> {
    let source = (fs.read(original)).map_err(|err| failed("open", original)(err).to_string())?;
    let (media_type, width, height) = picture_dimensions(&source)?;
    let pixels = (width as u64).saturating_mul(height as u64);
    if source.len() <= PHONE_PICTURE_BYTES && pixels <= PHONE_PICTURE_PIXELS as u64 {
        return Ok((media_type.into(), original.into()));
    }
    let mut smaller = original.as_os_str().to_owned();
    smaller.push(PHONE_PICTURE_SUFFIX);
    let smaller = PathBuf::from(smaller);
    match fs.metadata(&smaller) {
        Err(err) if err.kind() == ErrorKind::NotFound => {
            write_phone_picture(fs, &source, &smaller)?;
        }
        found => {
            found.map_err(|err| failed("stat", &smaller)(err).to_string())?;
        }
    }
    Ok(("image/jpeg".into(), smaller))
}

fn write_phone_picture(fs: &Fs, source: &[u8], smaller: &Path) -> Result<(), String> {
    pausepoint::at_blocking(pausepoints::CHAT_PICTURE_COPYING);
    let encoded = encode_phone_picture(source)?;
    let (dir, name) = (smaller.parent(), smaller.file_name());
    let prefix = format!("{}.", name.unwrap_or_default().to_string_lossy());
    let created = fs.create_temp(dir.unwrap_or(Path::new("")), &prefix);
    let (mut file, written) = created
        .map_err(failed("open", &smaller.with_added_extension("*")))
        .map_err(|err| err.to_string())?;
    let filled = (file.write_all(&encoded)).map_err(failed("write", &written));
    let closed = close(file).map_err(failed("close", &written));
    let kept = filled.and(closed).and_then(|()| {
        fs.rename(&written, smaller)
            .map_err(failed_between("rename", &written, smaller))
    });
    if kept.is_err() {
        let _ = fs.remove_file(&written);
    }
    kept.map_err(|err| err.to_string())
}

/// A raster picture as a JPEG on white, no larger than PHONE_PICTURE_PIXELS.
pub fn encode_phone_picture(source: &[u8]) -> Result<Vec<u8>, String> {
    let mut reader = ImageReader::new(Cursor::new(source))
        .with_guessed_format()
        .map_err(|err| err.to_string())?;
    if !reader
        .format()
        .is_some_and(|format| picture_media_type(format).is_some())
    {
        return Err("unsupported image format; expected PNG, JPEG, WebP, or GIF".into());
    }
    reader.no_limits();
    let mut decoder = reader.into_decoder().map_err(|err| err.to_string())?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut decoded = DynamicImage::from_decoder(decoder).map_err(|err| err.to_string())?;
    decoded.apply_orientation(orientation);
    let on_white = match decoded {
        DynamicImage::ImageRgb8(rgb) => rgb,
        other => {
            let full = other.into_rgba8();
            let (width, height) = full.dimensions();
            RgbImage::from_fn(width, height, |x, y| {
                let [red, green, blue, alpha] = full.get_pixel(x, y).0.map(u32::from);
                let over = |color: u32| ((color * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
                Rgb([over(red), over(green), over(blue)])
            })
        }
    };
    let (width, height) = on_white.dimensions();
    let pixels = f64::from(width) * f64::from(height);
    let scale = (PHONE_PICTURE_PIXELS as f64 / pixels).sqrt().min(1.0);
    let side = |of: u32| ((f64::from(of) * scale) as u32).max(1);
    let shown = match (side(width), side(height)) {
        (w, h) if (w, h) == (width, height) => on_white,
        (w, h) => imageops::resize(&on_white, w, h, FilterType::CatmullRom),
    };
    let sides = (u16::try_from(shown.width()), u16::try_from(shown.height()));
    let (Ok(width), Ok(height)) = sides else {
        return Err("jpeg: image is too large to encode".into());
    };
    let mut encoded = Vec::new();
    let mut encoder = Encoder::new(&mut encoded, QUALITY);
    encoder.set_sampling_factor(SamplingFactor::R_4_2_0);
    let done = encoder.encode(shown.as_raw(), width, height, ColorType::Rgb);
    done.map_err(|err| err.to_string())?;
    Ok(encoded)
}
