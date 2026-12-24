pub const MAX_LINE_RUNES: usize = 90;

/// The status line in a model's answer, or nothing when it holds none.
pub fn sanitize(raw: &str) -> Option<String> {
    let line = first_meaningful_line(raw).trim_matches('`').trim();
    let quoted = |mark: char| line.strip_prefix(mark)?.strip_suffix(mark);
    let line = quoted('"').or_else(|| quoted('\'')).unwrap_or(line).trim();
    let line = line.trim_end_matches([' ', '.', '…']).trim();
    if line.is_empty() {
        return None;
    }
    if line.chars().count() <= MAX_LINE_RUNES {
        return Some(line.into());
    }
    let cut: String = line.chars().take(MAX_LINE_RUNES - 1).collect();
    Some(format!(
        "{}…",
        cut.trim_end_matches([' ', ',', ';', ':', '-'])
    ))
}

fn first_meaningful_line(raw: &str) -> &str {
    let mut lines = raw.split('\n').map(str::trim);
    let line = lines.find(|line| !line.is_empty() && !line.starts_with("```"));
    let line = line.unwrap_or_default();
    let line = line.strip_prefix("- ").unwrap_or(line);
    line.strip_prefix("* ").unwrap_or(line).trim()
}
