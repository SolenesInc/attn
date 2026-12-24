use std::io::Write;

use serde::Serialize;

use super::entry::{Entry, Fields, literal, quote, read_fields};
use super::fork::ForkCopy;
use crate::claudesdk::json_stringify;
use crate::claudesdk::opt::{Raw, marshal};

/// The kinds of line a copy drops or writes anew.
const CHANGED_KINDS: [&str; 4] = [
    "file-history-delta",
    "file-history-snapshot",
    "worktree-state",
    "bridge-session",
];

const NAME_KINDS: [&str; 3] = ["custom-title", "ai-title", "agent-name"];

impl<W: Write> ForkCopy<W> {
    /// What the fork's transcript holds for a line above the cut whose state belongs to the source session alone. None
    /// for any other line, which goes over as it is.
    pub(super) fn rewrite(&mut self, e: &Entry) -> Option<Vec<String>> {
        if !e.object {
            return self.names_changed_kind(&e.text).then(Vec::new);
        }
        match e.kind.as_str() {
            "file-history-delta" => Some(Vec::new()),
            "custom-title" | "ai-title" | "agent-name" => self.o.without_names.then(Vec::new),
            "file-history-snapshot" => Some(vec![without_backups(e)]),
            "worktree-state" => Some(vec![self.leave_worktree(e)]),
            "bridge-session" => Some(leave_bridge(e).unwrap_or_default()),
            _ => None,
        }
    }

    fn names_changed_kind(&self, text: &str) -> bool {
        let names = NAME_KINDS.iter().filter(|_| self.o.without_names);
        CHANGED_KINDS
            .iter()
            .chain(names)
            .any(|kind| text.contains(&format!("\"{kind}\"")))
    }

    fn leave_worktree(&mut self, e: &Entry) -> String {
        let mut f = e.canonical();
        let inner = object(&f, "worktreeSession");
        self.result.left_worktree = inner.str("worktreePath");
        f.set("worktreeSession", literal("null"));
        f.text()
    }

    /// Renames the plan in the last slug the line names, as text.
    pub(super) fn rename_plan(&self, raw: &[u8]) -> Vec<u8> {
        let from = format!("\"slug\":{}", quote(&self.o.plan.from)).into_bytes();
        let found = raw.windows(from.len()).rposition(|w| w == from);
        let Some(i) = found.filter(|_| !self.o.plan.from.is_empty()) else {
            return raw.to_vec();
        };
        let to = format!("\"slug\":{}", quote(&self.o.plan.to));
        [&raw[..i], to.as_bytes(), &raw[i + from.len()..]].concat()
    }
}

fn object(f: &Fields, key: &str) -> Fields {
    f.last(key)
        .and_then(|raw| read_fields(raw.get()))
        .unwrap_or_default()
}

fn without_backups(e: &Entry) -> String {
    let mut f = e.canonical();
    let mut inner = object(&f, "snapshot");
    inner.set("trackedFileBackups", literal("{}"));
    f.set("snapshot", literal(&inner.text()));
    f.text()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ClosedBridge {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    session_id: Option<Raw>,
    bridge_session_id: String,
    last_sequence_num: i64,
}

/// Follows an open Remote Control bridge with the line that closes it.
fn leave_bridge(e: &Entry) -> Option<Vec<String>> {
    if !e.is("bridgeSessionId") {
        return None;
    }
    let closed = ClosedBridge {
        kind: "bridge-session",
        session_id: e.fields.last("sessionId").cloned(),
        bridge_session_id: String::new(),
        last_sequence_num: 0,
    };
    Some(vec![e.text.clone(), json_stringify(&marshal(&closed))])
}
