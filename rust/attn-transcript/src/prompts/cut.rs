/// At most this many bytes of the text, without a part of a character.
pub fn cut_at_rune(text: &str, limit: usize) -> &str {
    &text[..text.floor_char_boundary(limit)]
}
