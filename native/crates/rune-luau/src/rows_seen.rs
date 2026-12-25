//! What a script puts in each container, for a host that measures its parts beside each other.

use std::cell::RefCell;
use std::rc::Rc;

use rune::El;

use crate::ScriptOptions;

/// A `ui.row`, `ui.col`, `ui.box` or `ui.spacer` a script gave children, by the key of its
/// element and of each child's, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub key: String,
    pub parts: Vec<String>,
}

/// The containers built since the host put an empty list here; nothing is kept while it holds
/// `None`.
pub type Rows = Rc<RefCell<Option<Vec<Row>>>>;

impl ScriptOptions {
    /// Keeps each container the script builds in `rows`, while the host has a list there. An
    /// element the script gave no key takes one from its place, so that the host can look it up.
    pub fn rows(mut self, rows: Rows) -> Self {
        self.rows = rows;
        self
    }
}

pub(crate) fn key_of(e: &mut El, prefix: &str, place: impl FnOnce() -> String) -> String {
    if let Some(key) = e.key_ref() {
        return key.to_string();
    }
    let key = format!("{prefix}~{}", place());
    e.set_key(key.clone());
    key
}
