use attn_protocol::go_values::{MARKDOWN_FILE_TYPES, TEXT_FILE_NAMES, TEXT_FILE_TYPES};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileKind {
    Markdown,
    AttnDoc,
    Text,
    Binary,
}

pub(crate) fn file_kind(path: &str) -> FileKind {
    let name = path.rsplit('/').next().unwrap_or(path);
    let extension = name
        .rfind('.')
        .filter(|&dot| dot > 0)
        .map(|dot| name[dot + 1..].to_ascii_lowercase())
        .unwrap_or_default();
    if extension == "attndoc" {
        FileKind::AttnDoc
    } else if MARKDOWN_FILE_TYPES.contains(&extension.as_str()) {
        FileKind::Markdown
    } else if TEXT_FILE_TYPES.contains(&extension.as_str())
        || TEXT_FILE_NAMES.contains(&name.to_ascii_lowercase().as_str())
    {
        FileKind::Text
    } else {
        FileKind::Binary
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_opens_as_a_note_known_text_as_text_and_everything_else_stays_closed() {
        for (path, kind) in [
            ("notes/NOTES.MARKDOWN", FileKind::Markdown),
            ("a.md", FileKind::Markdown),
            ("plan.attndoc", FileKind::AttnDoc),
            ("NOTES/PLAN.ATTNDOC", FileKind::AttnDoc),
            ("config.json", FileKind::Text),
            ("Makefile", FileKind::Text),
            ("docs/README", FileKind::Text),
            ("clip.MP4", FileKind::Binary),
            ("fonts.woff2", FileKind::Binary),
            ("installer.pkg", FileKind::Binary),
            ("attachment", FileKind::Binary),
            (".gitignore", FileKind::Binary),
        ] {
            assert_eq!(file_kind(path), kind, "{path}");
        }
    }
}
