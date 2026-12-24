use attn_rt::golang::quote;
use attn_rt::golang::text::to_lower;
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};

pub const BUILTIN_ICONS: [&str; 9] = [
    "search", "diamond", "code", "arrow", "list", "bug", "spark", "circle", "layers",
];

/// The longest emoji are ZWJ sequences, such as a family of four with skin tones.
const MAX_EMOJI_CHARS: usize = 16;

fn is_emoji_part(c: char) -> bool {
    use GeneralCategory::{EnclosingMark, Format, ModifierSymbol, NonspacingMark, OtherSymbol};
    let parts = [
        OtherSymbol,
        ModifierSymbol,
        NonspacingMark,
        EnclosingMark,
        Format,
    ];
    !c.is_ascii() && parts.contains(&c.general_category())
}

/// A named icon, one emoji, or empty for the crew's sun.
pub fn parse_icon(raw: &str) -> Result<String, String> {
    let icon = raw.trim();
    let named = to_lower(icon);
    if icon.is_empty() || BUILTIN_ICONS.contains(&&named[..]) {
        return Ok(named);
    }
    if icon.chars().count() <= MAX_EMOJI_CHARS && icon.chars().all(is_emoji_part) {
        return Ok(icon.into());
    }
    Err(format!(
        "{} is not an icon: pass one emoji, one of {}, or empty for the crew sun; an SVG goes in --icon-svg",
        quote(raw),
        BUILTIN_ICONS.join(", ")
    ))
}
