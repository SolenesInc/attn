use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};

use serde::{Deserialize, Serialize};

use super::entry::{Entry, StateLine, quote, read_line};
use crate::claudesdk::json_stringify;
use crate::claudesdk::opt::{Null, Raw, is_false, marshal, present, zero};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ForkCopyOptions {
    /// The fork's. The copy then ends with the state lines the fork needs under its own id.
    #[serde(deserialize_with = "zero", skip_serializing_if = "String::is_empty")]
    pub session_id: String,
    /// The uuid of the first message to leave out.
    #[serde(deserialize_with = "zero", skip_serializing_if = "String::is_empty")]
    pub before: String,
    /// Leaves the copy at the cut: enough to show, not to resume.
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub end_at_cut: bool,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub without_names: bool,
    /// Renames the source's plan to the caller's copy of it.
    #[serde(deserialize_with = "zero", skip_serializing_if = "ForkPlan::is_zero")]
    pub plan: ForkPlan,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ForkPlan {
    #[serde(deserialize_with = "zero")]
    pub from: String,
    #[serde(deserialize_with = "zero")]
    pub to: String,
}

impl ForkPlan {
    fn is_zero(&self) -> bool {
        *self == ForkPlan::default()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ForkCopyResult {
    pub was_cut: bool,
    /// Text from the transcript: show it, never open it.
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub left_worktree: Option<String>,
}

/// Copies a session's transcript into the transcript of a fork and drops destination, on an error too. The caller
/// opens both files, and messages keep their uuids.
pub fn copy_transcript_for_fork(
    source: impl Read,
    destination: impl Write,
    o: ForkCopyOptions,
) -> io::Result<ForkCopyResult> {
    let mut c = ForkCopy {
        o,
        out: BufWriter::new(destination),
        failed: None,
        result: ForkCopyResult::default(),
        sessions: Vec::new(),
        unnamed: false,
        states: HashMap::new(),
        seen: 0,
        rewind_to: Null::Absent,
        links: HashMap::new(),
        leaf: Null::Absent,
        owner: None,
    };
    let copied = c.copy(source);
    let flushed = c.out.flush();
    copied?;
    if let Some(failed) = c.failed.take() {
        return Err(failed);
    }
    flushed?;
    Ok(c.result)
}

/// A line of the conversation's chain. A turn is a user or assistant message. A place in the chain is a turn's uuid,
/// null for the start of a conversation, or absent when the chain does not say.
struct Link {
    turn: bool,
    parent: Null<String>,
}

/// The place of a conversation that was moved to a line with no turn above it.
fn elsewhere() -> Null<String> {
    Null::Some(String::new())
}

pub(super) struct ForkCopy<W: Write> {
    pub(super) o: ForkCopyOptions,
    out: BufWriter<W>,
    failed: Option<io::Error>,
    pub(super) result: ForkCopyResult,
    sessions: Vec<String>,
    unnamed: bool,
    states: HashMap<String, StateLine>,
    seen: usize,
    rewind_to: Null<String>,
    links: HashMap<String, Link>,
    leaf: Null<String>,
    owner: Option<Raw>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Rewound<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    leaf_uuid: Null<String>,
    explicit: bool,
    rewound: bool,
    #[serde(rename = "sessionId", skip_serializing_if = "Option::is_none")]
    session_id: Option<Raw>,
}

impl<W: Write> ForkCopy<W> {
    fn copy(&mut self, source: impl Read) -> io::Result<()> {
        let mut lines = BufReader::new(source);
        let mut line = Vec::new();
        loop {
            line.clear();
            let read = lines.read_until(b'\n', &mut line)?;
            let whole = line.last() == Some(&b'\n');
            if whole {
                line.pop();
            }
            if !line.is_empty() || whole {
                self.line(&line);
                if self.result.was_cut && self.o.end_at_cut {
                    break;
                }
            }
            if read == 0 || !whole {
                break;
            }
        }
        self.rewind();
        if !self.o.end_at_cut {
            self.finish();
        }
        Ok(())
    }

    fn write(&mut self, line: &[u8]) {
        if self.failed.is_none() {
            self.failed = self
                .out
                .write_all(line)
                .and_then(|()| self.out.write_all(b"\n"))
                .err();
        }
    }

    fn line(&mut self, raw: &[u8]) {
        let e = read_line(raw);
        if !self.result.was_cut
            && !self.o.before.is_empty()
            && e.text.contains(&format!("\"uuid\":\"{}\"", self.o.before))
        {
            self.result.was_cut = true;
            self.rewind_to = e.parent();
            if self.rewind_to.is_null() && !(e.root() && self.knows(&e)) {
                self.rewind_to = Null::Absent;
            }
        }
        if !self.result.was_cut {
            if let Some(lines) = self.rewrite(&e) {
                for line in lines {
                    self.write(line.as_bytes());
                }
                return;
            }
            let renamed = self.rename_plan(raw);
            self.write(&renamed);
            self.follow(&e);
        }
        if let Some(mut state) = e.state() {
            self.seen += 1;
            state.seen = self.seen;
            state.after_cut = self.result.was_cut;
            self.states.insert(state.holds(), state);
        }
    }

    /// Keeps what the end of the copy needs to know of a line above the cut: whose session it is, and where the
    /// conversation stands.
    fn follow(&mut self, e: &Entry) {
        let session = e.fields.last("sessionId").cloned();
        let chained = e.fields.last("parentUuid").is_some()
            || !e.object
                && e.text
                    .trim_start_matches('\0')
                    .starts_with("{\"parentUuid\":");
        if e.root() {
            self.sessions.clear();
            self.unnamed = false;
            self.links.clear();
            self.leaf = Null::Absent;
            let session = session.as_ref().map_or("", |s| s.get());
            self.states.retain(|_, s| s.session() == session);
        }
        let uuid = e.str("uuid").unwrap_or_default();
        if chained && !uuid.is_empty() {
            let turn = e.kind == "user" || e.kind == "assistant";
            let mut parent = e.parent();
            if parent.is_null() && !e.root() {
                parent = Null::Absent;
            }
            let moves = turn || parent.is_null();
            self.links.insert(uuid.clone(), Link { turn, parent });
            if moves {
                self.leaf = self.turn_at(&uuid);
            }
        }
        if chained {
            self.owner = session.clone();
        }
        if e.kind == "last-prompt" && e.is("explicit") {
            let leaf = e.str("leafUuid").unwrap_or_default();
            if self.links.contains_key(&leaf) || e.is("rewound") {
                self.leaf = self.turn_at(&leaf);
                if leaf.is_empty() {
                    self.leaf = Null::Null;
                } else if self.leaf.is_absent() {
                    self.leaf = elsewhere();
                }
            }
        }
        if !chained && e.state().is_none() || self.knows(e) {
            return;
        }
        match session {
            None => self.unnamed = true,
            Some(session) => self.sessions.push(json_stringify(session.get())),
        }
    }

    /// Whether an earlier line of this conversation names the session that e names, or none as e does.
    fn knows(&self, e: &Entry) -> bool {
        match e.fields.last("sessionId") {
            None => self.unnamed,
            Some(session) => self.sessions.contains(&json_stringify(session.get())),
        }
    }

    /// The turn a line hangs from: the line itself, or the nearest one above it.
    fn turn_at(&self, uuid: &str) -> Null<String> {
        let mut uuid = uuid.to_string();
        for _ in 0..self.links.len() {
            let Some(link) = self.links.get(&uuid) else {
                break;
            };
            if link.turn {
                return Null::Some(uuid);
            }
            if link.parent.is_null() {
                return Null::Null;
            }
            uuid = link.parent.get().cloned().unwrap_or_default();
        }
        Null::Absent
    }

    /// Points the fork at the message the cut one answered, when the last message kept is on another branch.
    fn rewind(&mut self) {
        let at = match &self.rewind_to {
            Null::Some(to) => self.turn_at(to),
            other => other.clone(),
        };
        if at.is_absent() || self.leaf.is_absent() || at == self.leaf {
            return;
        }
        let line = Rewound {
            kind: "last-prompt",
            leaf_uuid: if at.is_null() {
                at
            } else {
                self.rewind_to.clone()
            },
            explicit: true,
            rewound: true,
            session_id: self.owner.clone(),
        };
        let line = json_stringify(&marshal(&line));
        self.write(line.as_bytes());
    }

    /// Writes the state lines a resumed session reads. With one session in the source its own are in place already,
    /// but for those from after the cut.
    fn finish(&mut self) {
        let mut states: Vec<StateLine> = self.states.values().cloned().collect();
        states.sort_by_key(|s| s.seen);
        let sessions = self.sessions.clone();
        for session in &sessions {
            self.state_lines(&states, session, sessions.len() == 1);
        }
        let fork = quote(&self.o.session_id);
        if !self.o.session_id.is_empty() && !sessions.contains(&fork) {
            self.state_lines(&states, &fork, false);
        }
    }

    fn state_lines(&mut self, states: &[StateLine], session: &str, only_after_cut: bool) {
        for s in states {
            if s.after_cut || !only_after_cut {
                self.write(s.of(session).as_bytes());
            }
        }
    }
}
