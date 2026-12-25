use attn_protocol::go_values;
use attn_rt::golang::{filepath, text};

pub use attn_protocol::go_values::{
    DOCUMENT_FILE_TYPES as SYSTEM_DOCUMENTS, IMAGE_FILE_TYPES as IMAGES,
    MARKDOWN_FILE_TYPES as MARKDOWN, PLAYER_FILE_TYPES as PLAYABLE, SCRIPT_FILE_TYPES as SCRIPTS,
    TEXT_FILE_NAMES as TEXT_NAMES, TEXT_FILE_TYPES as TEXT, VIDEO_FILE_TYPES as VIDEOS,
};

pub fn image_mime(file_type: &str) -> Option<&'static str> {
    Some(match file_type {
        "bmp" => "image/bmp",
        "gif" => "image/gif",
        "jpeg" | "jpg" => "image/jpeg",
        "png" => "image/png",
        "tif" | "tiff" => "image/tiff",
        "webp" => "image/webp",
        _ => return None,
    })
}

pub fn media_type(path: &str) -> &'static str {
    let file_type = of(path);
    image_mime(&file_type).unwrap_or(match &file_type[..] {
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        "m4v" => "video/x-m4v",
        "mov" => "video/quicktime",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    })
}

pub fn of(path: &str) -> String {
    let name = filepath::base(path);
    match filepath::ext(name) {
        extension if extension == name => String::new(),
        extension => text::to_lower(extension.strip_prefix('.').unwrap_or(extension)),
    }
}

pub fn opens_in_system_app(file_type: &str) -> bool {
    [
        go_values::IMAGE_FILE_TYPES,
        go_values::VIDEO_FILE_TYPES,
        go_values::DOCUMENT_FILE_TYPES,
    ]
    .iter()
    .any(|types| types.contains(&file_type))
}
