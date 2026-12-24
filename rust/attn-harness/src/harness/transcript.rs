use std::time::{Duration, SystemTime};

use attn_protocol::GetScreenSnapshotResultMessage;
use attn_rt::CancelCtx;
use attn_transcript::transcript::{Format, UsageSourceResolver};
use futures_util::future::BoxFuture;

use crate::Error;
use crate::error::errors;

/// The optional part of a harness whose transcripts attn reads.
pub trait Transcript: Send + Sync {
    fn format(&self) -> Format;

    fn watcher(&self) -> Option<Box<dyn TranscriptWatcher>>;

    fn usage_sources(&self, root: &str) -> Option<Box<dyn UsageSourceResolver>>;

    fn last_assistant<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        path: &'a str,
        max: usize,
        ask: &'a VerdictAsk,
    ) -> BoxFuture<'a, Result<AssistantReply, Error>>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerdictAsk {
    pub at: SystemTime,
    pub judged_turn: String,
    pub unjudged: Option<UnjudgedReplies>,
}

/// The replies written between two times, which no verdict has judged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnjudgedReplies {
    pub after: SystemTime,
    pub before: SystemTime,
}

impl UnjudgedReplies {
    pub fn include(&self, written: SystemTime) -> bool {
        self.known(written) && written > self.after
    }

    fn known(&self, written: SystemTime) -> bool {
        written < self.before
    }
}

impl VerdictAsk {
    pub fn owes(&self, written: Option<SystemTime>, freshness: Duration) -> bool {
        let Some(written) = written else {
            return true;
        };
        match &self.unjudged {
            Some(unjudged) if unjudged.known(written) => unjudged.include(written),
            _ => written + freshness >= self.at,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssistantReply {
    pub text: String,
    pub turn: String,
    pub at: Option<SystemTime>,
}

errors! {
    NoNewAssistantTurn = "no new assistant turn";
}

/// Reads one transcript's lines as they are written.
pub trait TranscriptWatcher: Send {
    fn handle_line(&mut self, line: &[u8]) -> WatcherLine;

    fn deduplicate_assistant_events(&self) -> bool;

    fn quiet_since(&self, last_assistant_at: Option<SystemTime>) -> Option<SystemTime>;

    /// What to log when the session's state makes a verdict needless.
    fn skip_classification(&self, state: &str, last_seen: &str, now: SystemTime) -> Option<String>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WatcherLine {
    pub log: String,
    pub title: String,
    pub aborted: bool,
    pub abort_detail: String,
    pub abort_at: Option<SystemTime>,
}

pub trait FolderTrustReader: Send + Sync {
    fn shows_folder_trust_question(&self, screen: &str) -> bool;
}

pub trait ScreenReader: Send + Sync {
    fn shows_composer_suggestion(&self, snapshot: &GetScreenSnapshotResultMessage) -> bool;
}
