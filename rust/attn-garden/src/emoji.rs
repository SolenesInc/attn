use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};

/// The longest emoji are ZWJ sequences, such as a family of four with skin tones.
const MAX_EMOJI_CHARS: usize = 16;

const JOINER: char = '\u{200d}';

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

/// Whether the text is short and has only what emoji are made of.
pub fn is_emoji(text: &str) -> bool {
    text.chars().count() <= MAX_EMOJI_CHARS && text.chars().all(is_emoji_part)
}

fn is_flag_letter(c: char) -> bool {
    ('\u{1f1e6}'..='\u{1f1ff}').contains(&c)
}

pub fn is_one_emoji(text: &str) -> bool {
    let (mut pictures, mut joins, mut half_flag) = (0, false, false);
    for c in text.chars() {
        if c == JOINER {
            joins = true;
        } else if c.general_category() == GeneralCategory::OtherSymbol {
            let completes = joins || half_flag && is_flag_letter(c);
            half_flag = is_flag_letter(c) && !completes;
            pictures += i32::from(!completes);
            joins = false;
        }
    }
    is_emoji(text) && pictures == 1
}
