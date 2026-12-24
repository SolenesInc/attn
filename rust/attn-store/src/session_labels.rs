use std::sync::LazyLock;

use attn_rt::golang::filepath;
use regex::Regex;
use rusqlite::{Connection, Row};

use crate::error::Result;
use crate::files::Files;
use crate::sql::{Sql, Text};
use crate::store::Store;

pub const SESSION_NAME_RUNES: usize = 48;

/// The name that the user gave a session, and the title that its harness did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionLabels {
    pub user_label: String,
    pub harness_title: String,
}

impl SessionLabels {
    pub(crate) fn shown(&self, id: &str, directory: &str, agent: &str) -> String {
        if !self.user_label.is_empty() {
            return self.user_label.clone();
        }
        if !self.harness_title.is_empty() {
            return self.harness_title.clone();
        }
        if agent == "shell" {
            return String::new();
        }
        default_session_label(directory, id)
    }
}

/// The name of the folder, or the session's id where the folder has none.
pub fn default_session_label(directory: &str, id: &str) -> String {
    match filepath::base(directory) {
        "" | "." | "/" => id.into(),
        label => label.into(),
    }
}

/// Whether nobody chose the label: it is the default one, or looks like an id.
pub fn session_label_is_placeholder(label: &str, directory: &str, id: &str) -> bool {
    static SHAPED_AS_ID: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:s-)?[a-z0-9]{6}$|^[0-9a-f]{6,}$|^[A-Z][A-Z0-9]*-[0-9]+$|^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f-]{4,}$")
            .expect("the pattern is written here")
    });
    static SIX_LETTER_WORD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:s-)?[a-z]{6}$").expect("the pattern is written here"));
    let label = label.trim();
    let default = default_session_label(directory, id);
    let truncated = match default.char_indices().nth(SESSION_NAME_RUNES) {
        Some((end, _)) => default[..end].trim_end_matches(['-', '_', '.', ' ', '\t']),
        None => &default,
    };
    label == default
        || label == truncated
        || (SHAPED_AS_ID.is_match(label) && !SIX_LETTER_WORD.is_match(label))
}

/// Go's sessionLabelTx.
#[allow(dead_code)]
pub(crate) fn session_label_in(tx: &Connection, id: &str) -> Result<String> {
    let shown = |row: &Row| {
        let text = |column| Ok::<_, rusqlite::Error>(row.get::<_, Text>(column)?.0);
        let labels = SessionLabels {
            user_label: text(0)?,
            harness_title: text(1)?,
        };
        Ok(labels.shown(id, &text(2)?, &text(3)?))
    };
    let query =
        "SELECT user_label,harness_title,directory,agent FROM sessions_with_runtime WHERE id=?";
    Ok(tx.one(query, [id], shown)?)
}

impl Store {
    pub async fn session_labels(&self, id: &str) -> SessionLabels {
        let id = id.to_string();
        let read = move |files: &Files| {
            let query = "SELECT user_label,harness_title FROM sessions_with_runtime WHERE id=?";
            let labels = files.of_session(&id).0.one(query, [&id], |row| {
                Ok(SessionLabels {
                    user_label: row.get::<_, Text>(0)?.0,
                    harness_title: row.get::<_, Text>(1)?.0,
                })
            });
            Ok(labels?)
        };
        self.0.read(read).await.unwrap_or_default()
    }
}
