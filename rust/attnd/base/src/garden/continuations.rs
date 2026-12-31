use attn_garden::garden::Execution;
use attn_git::checkout::Verdict;
use attn_protocol::{KeptConversation, SeedContinuation};

use crate::garden::commands::some_text;
use crate::garden::waits::Scrutiny;
use crate::machines::awaited::bridge_answered;

/// What is known of the folder that an execution ran in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Directory {
    Present,
    Missing,
    Unavailable,
    /// No folder or no machine was saved.
    Unknown,
    /// It is on an outpost that nobody asked.
    Unchecked,
    Unreachable,
}

impl Directory {
    pub fn as_str(self) -> &'static str {
        match self {
            Directory::Present => "present",
            Directory::Missing => "missing",
            Directory::Unavailable => "unavailable",
            Directory::Unknown => "unknown",
            Directory::Unchecked => "unchecked",
            Directory::Unreachable => "unreachable",
        }
    }
}

impl From<&Verdict> for Directory {
    fn from(folder: &Verdict) -> Directory {
        if folder.present() {
            Directory::Present
        } else if folder.missing() {
            Directory::Missing
        } else {
            Directory::Unavailable
        }
    }
}

/// Why somebody asks for a continuation, which decides how much is looked at.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// To show it. An outpost is not asked.
    Show,
    /// To say whether a wait could wake it.
    Wake(Scrutiny),
    /// To resume it. The machine that it ran on is asked.
    Resume,
}

/// Why another part of attn, or another machine, gave no answer.
pub struct NoAnswer {
    pub text: String,
    /// The machine was reached, and refused.
    pub answered: bool,
}

impl From<attn_git::Error> for NoAnswer {
    fn from(err: attn_git::Error) -> NoAnswer {
        NoAnswer {
            answered: bridge_answered(&err),
            text: err.to_string(),
        }
    }
}

pub struct Continuation {
    pub execution: Execution,
    /// The name of the outpost that the execution ran on, or the empty string.
    pub outpost: String,
    /// The harness's own id of the conversation.
    pub resume: String,
    pub source: &'static str,
    pub session_live: bool,
    pub directory: Directory,
    pub kept_conversation: Option<KeptConversation>,
    pub resume_available: bool,
    pub resume_reason: String,
    pub check_failed: bool,
    pub outpost_lost: bool,
    pub placement: &'static str,
    pub placement_reason: String,
}

impl From<Continuation> for SeedContinuation {
    fn from(from: Continuation) -> SeedContinuation {
        let execution = from.execution;
        SeedContinuation {
            execution_id: execution.session_id.to_string(),
            kept_conversation: from.kept_conversation,
            source: from.source.into(),
            session_live: from.session_live,
            directory_state: from.directory.as_str().into(),
            resume_available: from.resume_available,
            handover_placement: from.placement.into(),
            outpost: some_text(&from.outpost),
            native_conversation_id: some_text(&from.resume),
            repository_root: Some(execution.repository_root.trimmed())
                .filter(|path| !path.is_empty()),
            repository_subdir: some_text(execution.repository_subdir.trim()),
            branch: some_text(execution.branch.trim()),
            resume_reason: some_text(from.resume_reason.trim()),
            placement_reason: some_text(from.placement_reason.trim()),
            agent: execution.agent,
            cwd: execution.cwd,
        }
    }
}
