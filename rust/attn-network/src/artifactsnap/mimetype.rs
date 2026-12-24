//! Go's mime.TypeByExtension: the types it knows, and those of the system's own list.

use std::collections::HashMap;
use std::sync::OnceLock;

use attn_rt::files::Fs;
use attn_rt::golang::text::to_lower;
use attn_rt::golang::tolerant_text;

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
