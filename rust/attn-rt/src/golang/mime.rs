//! Go's mime.TypeByExtension, with the types it knows and those of the system's own list, and http.DetectContentType.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::text::to_lower;
use super::tolerant_text;
use crate::files::Fs;

const GLOBS: [&str; 2] = ["/usr/local/share/mime/globs2", "/usr/share/mime/globs2"];

const TYPE_FILES: [&str; 4] = [
    "/etc/mime.types",
    "/etc/apache2/mime.types",
    "/etc/apache/mime.types",
    "/etc/httpd/conf/mime.types",
];

const BUILTIN: &[(&str, &str)] = &[
    (".ai", "application/postscript"),
    (".apk", "application/vnd.android.package-archive"),
    (".apng", "image/apng"),
    (".avif", "image/avif"),
    (".bin", "application/octet-stream"),
    (".bmp", "image/bmp"),
    (".com", "application/octet-stream"),
    (".css", "text/css; charset=utf-8"),
    (".csv", "text/csv; charset=utf-8"),
    (".doc", "application/msword"),
    (
        ".docx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    ),
    (".ehtml", "text/html; charset=utf-8"),
    (".eml", "message/rfc822"),
    (".eps", "application/postscript"),
    (".exe", "application/octet-stream"),
    (".flac", "audio/flac"),
    (".gif", "image/gif"),
    (".gz", "application/gzip"),
    (".htm", "text/html; charset=utf-8"),
    (".html", "text/html; charset=utf-8"),
    (".ico", "image/vnd.microsoft.icon"),
    (".ics", "text/calendar; charset=utf-8"),
    (".jfif", "image/jpeg"),
    (".jpeg", "image/jpeg"),
    (".jpg", "image/jpeg"),
    (".js", "text/javascript; charset=utf-8"),
    (".json", "application/json"),
    (".m4a", "audio/mp4"),
    (".mjs", "text/javascript; charset=utf-8"),
    (".mp3", "audio/mpeg"),
    (".mp4", "video/mp4"),
    (".oga", "audio/ogg"),
    (".ogg", "audio/ogg"),
    (".ogv", "video/ogg"),
    (".opus", "audio/ogg"),
    (".pdf", "application/pdf"),
    (".pjp", "image/jpeg"),
    (".pjpeg", "image/jpeg"),
    (".png", "image/png"),
    (".ppt", "application/vnd.ms-powerpoint"),
    (
        ".pptx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    ),
    (".ps", "application/postscript"),
    (".rdf", "application/rdf+xml"),
    (".rtf", "application/rtf"),
    (".shtml", "text/html; charset=utf-8"),
    (".svg", "image/svg+xml"),
    (".text", "text/plain; charset=utf-8"),
    (".tif", "image/tiff"),
    (".tiff", "image/tiff"),
    (".txt", "text/plain; charset=utf-8"),
    (".vtt", "text/vtt; charset=utf-8"),
    (".wasm", "application/wasm"),
    (".wav", "audio/wav"),
    (".weba", "audio/webm"),
    (".webm", "video/webm"),
    (".webp", "image/webp"),
    (".xbl", "text/xml; charset=utf-8"),
    (".xbm", "image/x-xbitmap"),
    (".xht", "application/xhtml+xml"),
    (".xhtml", "application/xhtml+xml"),
    (".xls", "application/vnd.ms-excel"),
    (
        ".xlsx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ),
    (".xml", "text/xml; charset=utf-8"),
    (".xsl", "text/xml; charset=utf-8"),
    (".zip", "application/zip"),
];

#[derive(Default)]
struct Types {
    exact: HashMap<String, String>,
    lower: HashMap<String, String>,
}

static TYPES: OnceLock<Types> = OnceLock::new();

/// Empty for an extension that nothing names. The system's list is read once.
pub fn by_extension(fs: &Fs, ext: &str) -> &'static str {
    let types = TYPES.get_or_init(|| Types::load(fs));
    let found = types.exact.get(ext);
    let found = found.or_else(|| types.lower.get(&to_lower(ext)));
    found.map_or("", String::as_str)
}

impl Types {
    fn load(fs: &Fs) -> Types {
        let mut types = Types::default();
        for (ext, kind) in BUILTIN {
            types.exact.insert((*ext).into(), (*kind).into());
            types.lower.insert((*ext).into(), (*kind).into());
        }
        for path in GLOBS {
            if let Ok(globs) = fs.read(path) {
                types.add_globs(&tolerant_text(&globs));
                return types;
            }
        }
        for path in TYPE_FILES {
            let listed = fs.read(path).unwrap_or_default();
            types.add_type_file(&tolerant_text(&listed));
        }
        types
    }

    fn add(&mut self, ext: &str, kind: &str) {
        let is_text = kind.starts_with("text/") && !kind.contains("charset");
        let kind = if is_text {
            format!("{}; charset=utf-8", to_lower(kind))
        } else {
            kind.to_string()
        };
        self.lower.insert(to_lower(ext), kind.clone());
        self.exact.insert(ext.into(), kind);
    }

    /// Lines of weight:type:glob, the heaviest first.
    fn add_globs(&mut self, globs: &str) {
        for line in globs.lines().filter(|line| !line.starts_with('#')) {
            let mut fields = line.split(':').skip(1);
            let (Some(kind), Some(glob)) = (fields.next(), fields.next()) else {
                continue;
            };
            let ext = glob.strip_prefix('*').unwrap_or_default();
            let is_bare = ext.len() > 1 && ext.starts_with('.') && !ext.contains(['?', '*', '[']);
            if is_bare && !self.exact.contains_key(ext) {
                self.add(ext, kind);
            }
        }
    }

    /// Lines of a type and its extensions.
    fn add_type_file(&mut self, listed: &str) {
        for line in listed.lines().filter(|line| !line.starts_with('#')) {
            let mut fields = line.split_whitespace();
            let Some(kind) = fields.next().filter(|kind| !kind.starts_with('#')) else {
                continue;
            };
            for ext in fields.take_while(|ext| !ext.starts_with('#')) {
                self.add(&format!(".{ext}"), kind);
            }
        }
    }
}

/// How many bytes `detect` looks at.
pub const SNIFF_LEN: usize = 512;

const TAGS: [&[u8]; 17] = [
    b"<!DOCTYPE HTML",
    b"<HTML",
    b"<HEAD",
    b"<SCRIPT",
    b"<IFRAME",
    b"<H1",
    b"<DIV",
    b"<FONT",
    b"<TABLE",
    b"<A",
    b"<STYLE",
    b"<TITLE",
    b"<B",
    b"<BODY",
    b"<BR",
    b"<P",
    b"<!--",
];

/// A `?` in a pattern stands for any byte.
const PATTERNS: &[(&[u8], &str)] = &[
    (b"%PDF-", "application/pdf"),
    (b"%!PS-Adobe-", "application/postscript"),
    (b"\xFE\xFF??", "text/plain; charset=utf-16be"),
    (b"\xFF\xFE??", "text/plain; charset=utf-16le"),
    (b"\xEF\xBB\xBF?", "text/plain; charset=utf-8"),
    (b"\x00\x00\x01\x00", "image/x-icon"),
    (b"\x00\x00\x02\x00", "image/x-icon"),
    (b"BM", "image/bmp"),
    (b"GIF87a", "image/gif"),
    (b"GIF89a", "image/gif"),
    (b"RIFF????WEBPVP", "image/webp"),
    (b"\x89PNG\r\n\x1A\n", "image/png"),
    (b"\xFF\xD8\xFF", "image/jpeg"),
    (b"FORM????AIFF", "audio/aiff"),
    (b"ID3", "audio/mpeg"),
    (b"OggS\x00", "application/ogg"),
    (b"MThd\x00\x00\x00\x06", "audio/midi"),
    (b"RIFF????AVI ", "video/avi"),
    (b"RIFF????WAVE", "audio/wave"),
];

const LATER_PATTERNS: &[(&[u8], &str)] = &[
    (b"\x1A\x45\xDF\xA3", "video/webm"),
    (
        b"??????????????????????????????????LP",
        "application/vnd.ms-fontobject",
    ),
    (b"\x00\x01\x00\x00", "font/ttf"),
    (b"OTTO", "font/otf"),
    (b"ttcf", "font/collection"),
    (b"wOFF", "font/woff"),
    (b"wOF2", "font/woff2"),
    (b"\x1F\x8B\x08", "application/x-gzip"),
    (b"PK\x03\x04", "application/zip"),
    (b"Rar!\x1A\x07\x00", "application/x-rar-compressed"),
    (b"Rar!\x1A\x07\x01\x00", "application/x-rar-compressed"),
    (b"\x00asm", "application/wasm"),
];

/// The type that the first bytes of a file show, or application/octet-stream.
pub fn detect(data: &[u8]) -> &'static str {
    let data = &data[..data.len().min(SNIFF_LEN)];
    let is_space = |byte: &u8| matches!(byte, b'\t' | b'\n' | 0x0C | b'\r' | b' ');
    let start = data.iter().take_while(|byte| is_space(byte)).count();
    let words = &data[start..];
    if TAGS.iter().any(|tag| opens_with_tag(words, tag)) {
        return "text/html; charset=utf-8";
    }
    if words.starts_with(b"<?xml") {
        return "text/xml; charset=utf-8";
    }
    let of = |patterns: &[(&[u8], &'static str)]| {
        let found = patterns.iter().find(|(pattern, _)| matches(data, pattern));
        found.map(|(_, kind)| *kind)
    };
    if let Some(kind) = of(PATTERNS) {
        return kind;
    }
    if is_mp4(data) {
        return "video/mp4";
    }
    if let Some(kind) = of(LATER_PATTERNS) {
        return kind;
    }
    let is_binary = |byte: &u8| matches!(byte, 0..=0x08 | 0x0B | 0x0E..=0x1A | 0x1C..=0x1F);
    match words.iter().any(is_binary) {
        true => "application/octet-stream",
        false => "text/plain; charset=utf-8",
    }
}

fn matches(data: &[u8], pattern: &[u8]) -> bool {
    data.len() >= pattern.len()
        && (data.iter().zip(pattern)).all(|(byte, wanted)| *wanted == b'?' || byte == wanted)
}

fn opens_with_tag(words: &[u8], tag: &[u8]) -> bool {
    let name = words.get(..tag.len());
    name.is_some_and(|name| name.eq_ignore_ascii_case(tag))
        && matches!(words.get(tag.len()), Some(b' ' | b'>'))
}

fn is_mp4(data: &[u8]) -> bool {
    let Some((size, _)) = data.split_first_chunk::<4>().filter(|_| data.len() >= 12) else {
        return false;
    };
    let size = u32::from_be_bytes(*size) as usize;
    if data.len() < size || !size.is_multiple_of(4) || &data[4..8] != b"ftyp" {
        return false;
    }
    let brands = (8..size).step_by(4).filter(|at| *at != 12);
    brands.into_iter().any(|at| &data[at..at + 3] == b"mp4")
}
