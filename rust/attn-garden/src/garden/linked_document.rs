use attn_protocol::go_values::{
    NOTE_KIND_ATTACH, NOTE_KIND_DETACH, REFUSAL_INVALID_INPUT, REFUSAL_LIMIT,
};
use attn_rt::gojson::{from_json, is_default, to_json};
use attn_rt::golang::quote;
use attn_rt::golang::text::to_lower;

use super::{Note, Refusable, refuse};

pub const DOCUMENT_MARKDOWN_FILE: &str = "markdown_file";
pub const DOCUMENT_NOTEBOOK: &str = "notebook";
pub const DOCUMENT_REPOSITORY: &str = "repository";
pub const DOCUMENT_URL: &str = "url";

pub const DOCUMENT_KINDS: [&str; 4] = [
    DOCUMENT_MARKDOWN_FILE,
    DOCUMENT_NOTEBOOK,
    DOCUMENT_REPOSITORY,
    DOCUMENT_URL,
];

pub const MAX_LINKED_DOCUMENT_FIELD_CHARS: usize = 2048;

from_json! {
    #[derive(Clone, PartialEq, Eq, serde::Serialize)]
    pub struct LinkedDocument {
        pub kind: String,
        #[serde(skip_serializing_if = "is_default")]
        pub notebook_document_id: String,
        #[serde(skip_serializing_if = "is_default")]
        pub repository: String,
        #[serde(skip_serializing_if = "is_default")]
        pub path: String,
        #[serde(skip_serializing_if = "is_default")]
        pub url: String,
    }
}
to_json!(LinkedDocument);

struct Fields {
    required: &'static [&'static str],
    allowed: &'static [&'static str],
}

fn fields_of(kind: &str) -> Option<Fields> {
    let (required, allowed): (&[&str], &[&str]) = match kind {
        DOCUMENT_MARKDOWN_FILE => (&["path"], &["path", "repository"]),
        DOCUMENT_NOTEBOOK => (&["notebook_document_id"], &["notebook_document_id"]),
        DOCUMENT_REPOSITORY => (&["repository", "path"], &["repository", "path"]),
        DOCUMENT_URL => (&["url"], &["url"]),
        _ => return None,
    };
    Some(Fields { required, allowed })
}

/// The document with its fields trimmed, when its kind carries exactly them.
pub fn validate_linked_document(raw: &LinkedDocument) -> Refusable<LinkedDocument> {
    let document = LinkedDocument {
        kind: to_lower(&raw.kind).trim().into(),
        notebook_document_id: raw.notebook_document_id.trim().into(),
        repository: raw.repository.trim().into(),
        path: raw.path.trim().into(),
        url: raw.url.trim().into(),
    };
    let kind = &document.kind;
    let kinds = DOCUMENT_KINDS.join(", ");
    if kind.is_empty() {
        return refuse(
            REFUSAL_INVALID_INPUT,
            format!("a linked document needs a kind; the kinds are {kinds}"),
        );
    }
    let Some(Fields { required, allowed }) = fields_of(kind) else {
        return refuse(
            REFUSAL_INVALID_INPUT,
            format!(
                "{} is not a kind of linked document; the kinds are {kinds}",
                quote(&raw.kind)
            ),
        );
    };
    let fields = [
        ("notebook_document_id", &document.notebook_document_id),
        ("repository", &document.repository),
        ("path", &document.path),
        ("url", &document.url),
    ];
    for (name, value) in fields {
        if value.len() > MAX_LINKED_DOCUMENT_FIELD_CHARS {
            return refuse(
                REFUSAL_LIMIT,
                format!(
                    "max_linked_document_field_chars={MAX_LINKED_DOCUMENT_FIELD_CHARS}, asked for {} on {name}; a reference points at a document, it does not carry one",
                    value.len()
                ),
            );
        }
    }
    let missing = |(name, value): &(&str, &String)| required.contains(name) && value.is_empty();
    if fields.iter().any(missing) {
        return refuse(
            REFUSAL_INVALID_INPUT,
            format!("a {kind} link needs {}", required.join(" and ")),
        );
    }
    for (name, value) in fields {
        if !value.is_empty() && !allowed.contains(&name) {
            return refuse(
                REFUSAL_INVALID_INPUT,
                format!(
                    "a {kind} link carries {}, not {name}",
                    allowed.join(" and ")
                ),
            );
        }
    }
    Ok(document)
}

impl LinkedDocument {
    pub fn label(&self) -> &str {
        let named = [
            &self.path,
            &self.notebook_document_id,
            &self.url,
            &self.repository,
        ];
        let named = named.into_iter().find(|name| !name.is_empty());
        named.unwrap_or(&self.kind)
    }

    pub fn identity(&self) -> String {
        let parts: [&str; 5] = [
            &self.kind,
            &self.path,
            &self.notebook_document_id,
            &self.repository,
            &self.url,
        ];
        parts.join("\0")
    }
}

pub fn default_note_body(kind: &str, document: &LinkedDocument) -> String {
    let verb = match kind {
        NOTE_KIND_DETACH => "detached",
        _ => "attached",
    };
    let label = document.label();
    match document.repository.is_empty() || document.path.is_empty() {
        true => format!("{verb} {label}"),
        false => format!("{verb} {label} ({})", document.repository),
    }
}

/// The documents that a log, read from its newest entry, leaves attached, in the order they were attached.
pub fn current_linked_documents(notes: &[Note]) -> Vec<LinkedDocument> {
    let mut current: Vec<LinkedDocument> = Vec::new();
    for note in notes.iter().rev() {
        let Some(document) = &note.document else {
            continue;
        };
        if carries(note) {
            current.retain(|held| held != document);
        }
        if note.kind == NOTE_KIND_ATTACH {
            current.push(document.clone());
        }
    }
    current
}

fn carries(note: &Note) -> bool {
    super::carries_document(&note.kind)
}
