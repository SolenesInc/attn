//! A script's keys, led by its host's prefix on the elements they name.

use std::rc::Rc;

use crate::ScriptOptions;

impl ScriptOptions {
    /// Leads each key the script gives a node with `prefix` on the element, so two scripts that
    /// key a part alike, or one script drawn twice under two prefixes, never name each other's
    /// elements in a lookup by key (`Tx::focus`, `El::anchored`, a scroll request). The events
    /// the script hears carry the key as it wrote it. A host node that reads its own `key` keys
    /// what it builds itself, and leads that key with the prefix when it wants the same.
    pub fn key_prefix(mut self, prefix: &str) -> Self {
        self.key_prefix = Rc::from(prefix);
        self
    }
}
