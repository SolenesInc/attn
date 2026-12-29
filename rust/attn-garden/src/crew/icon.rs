use attn_rt::golang::quote;
use attn_rt::golang::text::to_lower;

use crate::emoji::is_emoji;

pub const BUILTIN_ICONS: [&str; 9] = [
    "search", "diamond", "code", "arrow", "list", "bug", "spark", "circle", "layers",
];

/// A named icon, one emoji, or empty for the crew's sun.
pub fn parse_icon(raw: &str) -> Result<String, String> {
    let icon = raw.trim();
    let named = to_lower(icon);
    if icon.is_empty() || BUILTIN_ICONS.contains(&&named[..]) {
        return Ok(named);
    }
    if is_emoji(icon) {
        return Ok(icon.into());
    }
    Err(format!(
        "{} is not an icon: pass one emoji, one of {}, or empty for the crew sun; an SVG goes in --icon-svg",
        quote(raw),
        BUILTIN_ICONS.join(", ")
    ))
}
