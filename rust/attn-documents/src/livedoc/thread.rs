use attn_rt::golang::zero_if_null;
use serde::{Deserialize, Serialize};

use super::{Author, Document, Splice, Time, does_not_fit, fits, is_false, moved, slice};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThreadKind {
    #[default]
    Comment,
    Question,
    #[serde(untagged)]
    Other(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadMessage {
    pub id: String,
    pub author: Author,
    pub text: String,
    #[serde(default)]
    pub created_at: Time,
    #[serde(default, skip_serializing_if = "is_false")]
    pub pending: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thread {
    pub id: String,
    pub start: i64,
    pub end: i64,
    pub quote: String,
    pub kind: ThreadKind,
    #[serde(default, skip_serializing_if = "is_false")]
    pub resolved: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub orphan: bool,
    #[serde(default, deserialize_with = "zero_if_null")]
    pub messages: Vec<ThreadMessage>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Collab {
    pub active: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub profile_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collaborators: Vec<Author>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub policy: String,
}

impl Document {
    pub fn open_thread(&mut self, mut thread: Thread) -> Result<(), String> {
        if thread.id.is_empty() {
            return Err("a thread needs an id".to_owned());
        }
        if thread.messages.is_empty() {
            return Err(format!("thread {} needs an opening message", thread.id));
        }
        if thread.kind != ThreadKind::Question {
            thread.kind = ThreadKind::Comment;
        }
        let (start, end) = (thread.start, thread.end);
        let text = &self.fragment.text;
        if !fits(text, start, end) {
            return Err(does_not_fit("thread", &thread.id, start, end, text));
        }
        match self.threads.iter_mut().find(|old| old.id == thread.id) {
            Some(old) => *old = thread,
            None => self.threads.push(thread),
        }
        Ok(())
    }

    fn thread_mut(&mut self, id: &str) -> Result<&mut Thread, String> {
        self.threads
            .iter_mut()
            .find(|thread| thread.id == id)
            .ok_or_else(|| format!("no thread {id}"))
    }

    pub fn reply_thread(
        &mut self,
        thread_id: &str,
        message: ThreadMessage,
        resolve: bool,
    ) -> Result<(), String> {
        let thread = self.thread_mut(thread_id)?;
        if message.id.is_empty() {
            return Err("a reply needs an id".to_owned());
        }
        if thread.messages.iter().all(|old| old.id != message.id) {
            thread.messages.push(message);
        }
        thread.resolved |= resolve;
        Ok(())
    }

    pub fn resolve_thread(&mut self, thread_id: &str, resolved: bool) -> Result<(), String> {
        self.thread_mut(thread_id)?.resolved = resolved;
        Ok(())
    }

    /// Publishes the drafts of these threads that these messages name. An empty list names them all.
    pub fn publish_thread_drafts(&mut self, thread_ids: &[String], message_ids: &[String]) {
        let named = |ids: &[String], id: &String| ids.is_empty() || ids.contains(id);
        for thread in &mut self.threads {
            if !named(thread_ids, &thread.id) {
                continue;
            }
            for message in &mut thread.messages {
                message.pending &= !named(message_ids, &message.id);
            }
        }
    }
}

impl Thread {
    /// Moves the thread through splices that ended in this text.
    pub fn go_through(&mut self, text: &str, splices: &[Splice]) {
        if self.quote.is_empty() {
            (self.start, self.end, self.orphan) = (0, 0, false);
            return;
        }
        if !self.orphan {
            let mut damaged = false;
            for splice in splices {
                let changed;
                (self.start, self.end, changed) = moved(self.start, self.end, splice);
                damaged |= changed;
            }
            if !damaged && self.start < self.end && self.end <= text.len() as i64 {
                return;
            }
        }
        if self.resolved || !self.found_again(text) {
            self.orphan = true;
        }
    }

    pub fn fit_anchor(&mut self, text: &str) {
        if self.quote.is_empty() {
            (self.start, self.end, self.orphan) = (0, 0, false);
        } else if slice(text, self.start, self.end) == Some(&self.quote) {
            self.orphan = false;
        } else if !self.found_again(text) {
            (self.start, self.end, self.orphan) = (0, 0, true);
        }
    }

    fn found_again(&mut self, text: &str) -> bool {
        let Some(at) = unique_index(text, &self.quote) else {
            return false;
        };
        self.start = at as i64;
        self.end = (at + self.quote.len()) as i64;
        self.orphan = false;
        true
    }
}

fn unique_index(text: &str, needle: &str) -> Option<usize> {
    let first = text.find(needle)?;
    let step = needle.chars().next()?.len_utf8();
    (!text[first + step..].contains(needle)).then_some(first)
}
