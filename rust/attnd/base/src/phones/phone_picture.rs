//! The smaller copy of a picture that a phone gets in place of a large one.

use std::io::{Cursor, ErrorKind, Write};
use std::path::{Path, PathBuf};

use attn_rt::files::{Fs, close};
use attn_rt::golang::png;
use attn_rt::pausepoint;
use image::imageops::FilterType;
use image::{ImageFormat, ImageReader, Rgb, RgbImage, imageops};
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

/// The type and the file of the picture that a phone gets: the PNG itself, or a smaller JPEG beside it.
pub fn phone_picture(
    fs: &Fs,
    media_type: &str,
    original: &Path,
) -> Result<(String, PathBuf), String> {
    let source = (fs.read(original)).map_err(|err| failed("open", original)(err).to_string())?;
    let (width, height) = png::size(&source)?;
    if source.len() <= PHONE_PICTURE_BYTES && width * height <= PHONE_PICTURE_PIXELS {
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

/// A PNG as a JPEG on white, no larger than PHONE_PICTURE_PIXELS.
pub fn encode_phone_picture(source: &[u8]) -> Result<Vec<u8>, String> {
    let mut reader = ImageReader::with_format(Cursor::new(source), ImageFormat::Png);
    reader.no_limits();
    let full = reader.decode().map_err(|err| err.to_string())?.into_rgba8();
    let (width, height) = full.dimensions();
    let on_white = RgbImage::from_fn(width, height, |x, y| {
        let [red, green, blue, alpha] = full.get_pixel(x, y).0.map(u32::from);
        let over = |color: u32| ((color * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
        Rgb([over(red), over(green), over(blue)])
    });
    drop(full);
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
