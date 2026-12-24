/// Converts a UTF-8 byte offset within the text to an offset in UTF-16 code units.
pub fn utf8_to_utf16_offset(text: &str, offset: i64) -> Result<usize, String> {
    let at = usize::try_from(offset)
        .ok()
        .filter(|&at| at <= text.len())
        .ok_or_else(|| format!("utf-8 offset {offset} out of range [0, {}]", text.len()))?;
    let before = text
        .get(..at)
        .ok_or_else(|| format!("utf-8 offset {offset} is not on a rune boundary"))?;
    Ok(before.encode_utf16().count())
}

/// Converts an offset in UTF-16 code units within the text to a UTF-8 byte offset.
pub fn utf16_to_utf8_offset(text: &str, offset: i64) -> Result<usize, String> {
    let wanted = usize::try_from(offset)
        .map_err(|_| format!("utf-16 offset {offset} must be non-negative"))?;
    let mut units = 0;
    for (at, ch) in text.char_indices() {
        if units == wanted {
            return Ok(at);
        }
        units += ch.len_utf16();
        if units > wanted {
            return Err(format!(
                "utf-16 offset {offset} splits surrogate pair at byte {at}"
            ));
        }
    }
    if units == wanted {
        return Ok(text.len());
    }
    Err(format!("utf-16 offset {offset} out of range [0, {units}]"))
}
