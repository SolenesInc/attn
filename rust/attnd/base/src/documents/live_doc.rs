use attn_documents::livedoc::{Edit, Op, Suggestion};
use attn_rt::golang;
use serde::Serialize;

use attnd_macros::methods;
use attnd_state::documents::live_doc::{Entry, EntryKind, Reconcile};

pub const WRITE_OUT_TIMER: &str = "live-doc-write-out";

pub const CRASH_AFTER_WRITTEN: &str = "live-doc-written";

/// The client of the operations that the daemon makes itself: outside writes and journal entries.
pub const DAEMON_CLIENT: &str = "attn";

#[methods]
impl EntryKind {
    fn changes_text(self) -> bool {
        matches!(self, EntryKind::Splices | EntryKind::Revert)
    }

    fn is_collab_metadata(self) -> bool {
        matches!(
            self,
            EntryKind::ThreadOpen
                | EntryKind::ThreadReply
                | EntryKind::ThreadResolve
                | EntryKind::ThreadsPublish
                | EntryKind::Collab
        )
    }
}

#[methods]
impl Entry {
    pub fn new(kind: EntryKind) -> Entry {
        Entry {
            rev: 0,
            kind,
            op: None,
            edit: None,
            edit_id: String::new(),
            suggestion: None,
            suggestion_id: String::new(),
            thread: None,
            thread_id: String::new(),
            thread_ids: Vec::new(),
            message_ids: Vec::new(),
            message: None,
            resolved: None,
            collab: None,
        }
    }

    pub fn splices(op: Op, edit: Option<Edit>) -> Entry {
        Entry {
            op: Some(op),
            edit,
            ..Entry::new(EntryKind::Splices)
        }
    }

    pub fn suggest(suggestion: Suggestion) -> Entry {
        Entry {
            suggestion: Some(suggestion),
            ..Entry::new(EntryKind::Suggest)
        }
    }
}

#[methods]
impl Reconcile {
    fn json(&self) -> String {
        golang::json(self).expect("a reconcile state is JSON")
    }
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[derive(Serialize)]
pub struct OpsMessage<'a> {
    pub event: &'static str,
    pub doc: &'a str,
    pub client: &'a str,
    pub entries: &'a [Entry],
}

pub struct WroteOut {
    pub wrote: bool,
    /// Whether the file is there, once that is known.
    pub exists: Option<bool>,
}
