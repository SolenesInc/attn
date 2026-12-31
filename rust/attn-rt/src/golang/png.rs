use std::fmt;

use flate2::Crc;

const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

const PALETTED: u8 = 3;

/// A file from which Go's decoder has read up to `at`.
struct Reader<'a> {
    file: &'a [u8],
    at: usize,
}

struct Header {
    width: i64,
    height: i64,
    depth: u8,
    paletted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    CutShort,
    Other(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::CutShort => f.write_str("unexpected EOF"),
            Error::Other(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Error {}

fn format(why: impl std::fmt::Display) -> Error {
    Error::Other(format!("png: invalid format: {why}"))
}

fn unsupported(why: impl std::fmt::Display) -> Error {
    Error::Other(format!("png: unsupported feature: {why}"))
}

fn number(bytes: &[u8]) -> u32 {
    (bytes.iter()).fold(0, |n, byte| n << 8 | u32::from(*byte))
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], Error> {
        let rest = &self.file[self.at..];
        let taken = rest.get(..count).ok_or(Error::CutShort)?;
        self.at += count;
        Ok(taken)
    }

    /// The body of the chunk whose kind was just read, once its checksum is found right.
    fn body(&mut self, length: u32) -> Result<&'a [u8], Error> {
        let kind = self.at - 4;
        let body = self.take(length as usize)?;
        let sum = checksum(&self.file[kind..self.at]);
        match number(self.take(4)?) == sum {
            true => Ok(body),
            false => Err(format("invalid checksum")),
        }
    }
}

/// The width and the height of a PNG, or the refusal of Go's png.DecodeConfig. That reads the palette and the
/// transparency of a picture that has one too, and nothing of the picture itself.
pub fn size(file: &[u8]) -> Result<(i64, i64), Error> {
    let mut reader = Reader { file, at: 0 };
    if reader.take(SIGNATURE.len())? != SIGNATURE {
        return Err(format("not a PNG file"));
    }
    let out_of_order = || Err(format("chunk out of order"));
    let mut header: Option<Header> = None;
    let mut palette = false;
    loop {
        let start = reader.take(8)?;
        let length = number(&start[..4]);
        match (&start[4..], &header) {
            (b"IHDR", None) => {
                let read = read_header(&mut reader, length)?;
                if !read.paletted {
                    return Ok((read.width, read.height));
                }
                header = Some(read);
            }
            (b"PLTE", Some(of)) if !palette => {
                let colors = length / 3;
                if !length.is_multiple_of(3) || colors == 0 || colors > 1 << of.depth {
                    return Err(format("bad PLTE length"));
                }
                reader.body(length)?;
                palette = true;
            }
            (b"tRNS", Some(of)) if palette => {
                if length > 256 {
                    return Err(format("bad tRNS length"));
                }
                reader.body(length)?;
                return Ok((of.width, of.height));
            }
            (b"IDAT", Some(of)) if palette => return Ok((of.width, of.height)),
            (b"IHDR" | b"PLTE" | b"tRNS" | b"IDAT" | b"IEND", _) => return out_of_order(),
            _ if length > i32::MAX as u32 => {
                return Err(format(format_args!("Bad chunk length: {length}")));
            }
            _ => {
                reader.body(length)?;
            }
        }
    }
}

fn read_header(reader: &mut Reader, length: u32) -> Result<Header, Error> {
    if length != 13 {
        return Err(format("bad IHDR length"));
    }
    let start = reader.at;
    let read = reader.take(13)?;
    let (depth, color) = (read[8], read[9]);
    match read[10..] {
        [0, 0, 0 | 1] => {}
        [0, 0, _] => return Err(format("invalid interlace method")),
        [0, _, _] => return Err(unsupported("filter method")),
        _ => return Err(unsupported("compression method")),
    }
    let side = |at: usize| i64::from(number(&read[at..at + 4]).cast_signed());
    let (width, height) = (side(0), side(4));
    if width <= 0 || height <= 0 {
        return Err(format("non-positive dimension"));
    }
    if (width * height).checked_mul(8).is_none() {
        return Err(unsupported("dimension overflow"));
    }
    let known = match color {
        0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
        PALETTED => matches!(depth, 1 | 2 | 4 | 8),
        2 | 4 | 6 => matches!(depth, 8 | 16),
        _ => false,
    };
    if !known {
        return Err(unsupported(format_args!(
            "bit depth {depth}, color type {color}"
        )));
    }
    reader.at = start;
    reader.body(length)?;
    Ok(Header {
        width,
        height,
        depth,
        paletted: color == PALETTED,
    })
}

fn checksum(bytes: &[u8]) -> u32 {
    let mut sum = Crc::new();
    sum.update(bytes);
    sum.sum()
}
