//! Go's internal/store/migration_1792371295625260_split_session_labels.go.

use attn_rt::golang;
use regex::Regex;
use rusqlite::{Connection, params};

use super::migration_1792096233604386_crew_member_file_names::base;
use crate::error::Result;
use crate::scan;

pub(super) fn apply(tx: &Connection) -> Result<()> {
    tx.execute_batch(
        r"ALTER TABLE sessions RENAME COLUMN label TO user_label;
 ALTER TABLE sessions ADD COLUMN harness_title TEXT NOT NULL DEFAULT '';",
    )?;
    let mut labels = Vec::new();
    {
        let mut statement = tx.prepare(
            r"SELECT id,user_label,directory FROM sessions WHERE user_label<>'' AND agent<>'shell'",
        )?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            labels.push((
                scan::text(row, 0)?,
                scan::text(row, 1)?,
                scan::text(row, 2)?,
            ));
        }
    }
    let id_shape = Regex::new(
        r"^(?:s-)?[a-z0-9]{6}$|^[0-9a-f]{6,}$|^[A-Z][A-Z0-9]*-[0-9]+$|^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f-]{4,}$",
    )
    .expect("the pattern compiles");
    let word = Regex::new(r"^(?:s-)?[a-z]{6}$").expect("the pattern compiles");
    for (id, label, directory) in labels {
        let trimmed = trim_space(&label.0);
        let mut default = base(&directory.0);
        if matches!(default, b"" | b"." | b"/") {
            default = &id.0;
        }
        let runes = golang::tolerant_text(default);
        let truncated = match runes.char_indices().nth(48) {
            Some((end, _)) => runes[..end]
                .trim_end_matches(['-', '_', '.', ' ', '\t'])
                .as_bytes(),
            None => default,
        };
        let shaped = std::str::from_utf8(trimmed)
            .is_ok_and(|label| id_shape.is_match(label) && !word.is_match(label));
        if trimmed != default && trimmed != truncated && !shaped {
            continue;
        }
        tx.execute(
            r"UPDATE sessions SET user_label='',harness_title=? WHERE id=?",
            params![label, id],
        )?;
    }
    Ok(())
}

fn trim_space(mut text: &[u8]) -> &[u8] {
    let space = |part: &[u8]| std::str::from_utf8(part).is_ok_and(|part| part.trim().is_empty());
    while let Some(length) = (1..=text.len().min(4)).find(|&length| space(&text[..length])) {
        text = &text[length..];
    }
    while let Some(length) =
        (1..=text.len().min(4)).find(|&length| space(&text[text.len() - length..]))
    {
        text = &text[..text.len() - length];
    }
    text
}
