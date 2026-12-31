use std::sync::LazyLock;
use std::time::{Duration, SystemTime};

use attn_foundation::protocol::timestamp_time;
use attn_harness::Error;
use attn_harness::harness::{
    AssistantReply, FolderTrustReader, ScreenReader, Transcript, TranscriptWatcher, VerdictAsk,
    WatcherLine, capability_env,
};
use attn_protocol::GetScreenSnapshotResultMessage;
use attn_protocol::SessionState;
use attn_rt::CancelCtx;
use attn_transcript::transcript::{
    ClaudeUsageSourceResolver, Format, UsageSourceResolver, claude_custom_title,
    claude_turn_aborted,
};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use futures_util::future::BoxFuture;
use regex::bytes::Regex;

use super::ClaudeHarness;
use super::cli::{extract_last_assistant_with_retry, shows_folder_trust_question};
use super::harness::{CLAUDE_ID, facts};

const CLAUDE_HOOK_STALE_THRESHOLD: Duration = Duration::from_mins(2);

impl Transcript for ClaudeHarness {
    fn format(&self) -> Format {
        Format::Claude
    }

    fn watcher(&self) -> Option<Box<dyn TranscriptWatcher>> {
        let refused = capability_env(CLAUDE_ID, "TRANSCRIPT_WATCHER") == Some(false);
        if !facts().signals.stops_readable || refused {
            return None;
        }
        Some(Box::new(ClaudeTranscriptWatcher))
    }

    fn usage_sources(&self, root: &str) -> Option<Box<dyn UsageSourceResolver>> {
        Some(Box::new(ClaudeUsageSourceResolver::new(root)))
    }

    fn last_assistant<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        path: &'a str,
        max: usize,
        ask: &'a VerdictAsk,
    ) -> BoxFuture<'a, Result<AssistantReply, Error>> {
        Box::pin(extract_last_assistant_with_retry(ctx, path, max, ask))
    }
}

impl FolderTrustReader for ClaudeHarness {
    fn shows_folder_trust_question(&self, screen: &str) -> bool {
        shows_folder_trust_question(screen)
    }
}

impl ScreenReader for ClaudeHarness {
    fn shows_composer_suggestion(&self, snapshot: &GetScreenSnapshotResultMessage) -> bool {
        let cells = snapshot.screen_snapshot.as_deref().unwrap_or_default();
        let cells = BASE64_STANDARD.decode(cells);
        cells.is_ok_and(|cells| shows_suggestion(&cells))
    }
}

/// Go reads a byte that is not UTF-8 as a character of its own, so the suggestion's first one may be such a byte.
static CLAUDE_SUGGESTION_CELLS: LazyLock<Option<Regex>> = LazyLock::new(|| {
    let sgr = r"\x1b\[[0-9;]*m";
    let cell = r"(?:[^\x1b]|(?-u:[\x80-\xff]))";
    let inverse = r"\x1b\[(?:[0-9;]*;)?7m";
    let faint = r"\x1b\[(?:[0-9;]*;)?2m";
    let prompt = r"❯[ \x{a0}]";
    let under_cursor = format!("{prompt}(?:{sgr})*{inverse}{cell}(?:{sgr})*{faint}");
    let composer = r"❯\x{a0}";
    let faint_alone = r"\x1b\[(?:0;)?2m";
    let without_cursor = format!("{composer}(?:{sgr})*{faint_alone}");
    Regex::new(&format!("{under_cursor}|{without_cursor}")).ok()
});

pub(super) fn shows_suggestion(cells: &[u8]) -> bool {
    let suggestion = CLAUDE_SUGGESTION_CELLS.as_ref();
    suggestion.is_some_and(|suggestion| suggestion.is_match(cells))
}

pub(super) struct ClaudeTranscriptWatcher;

impl TranscriptWatcher for ClaudeTranscriptWatcher {
    fn handle_line(&mut self, line: &[u8]) -> WatcherLine {
        if let Some(title) = claude_custom_title(line) {
            return WatcherLine {
                title,
                ..WatcherLine::default()
            };
        }
        let Some(abort) = claude_turn_aborted(line) else {
            return WatcherLine::default();
        };
        WatcherLine {
            aborted: true,
            abort_detail: abort.reason,
            abort_at: abort.at,
            log: "transcript watcher: claude turn aborted by user".into(),
            ..WatcherLine::default()
        }
    }

    fn deduplicate_assistant_events(&self) -> bool {
        false
    }

    fn quiet_since(&self, last_assistant_at: Option<SystemTime>) -> Option<SystemTime> {
        last_assistant_at
    }

    fn skip_classification(&self, state: &str, last_seen: &str, now: SystemTime) -> Option<String> {
        match SessionState::parse_known(state) {
            Some(SessionState::Scheduled) => {
                return Some(
                    "transcript watcher: skipping classification, session scheduled".into(),
                );
            }
            Some(SessionState::Working | SessionState::PendingApproval) => {}
            _ => return None,
        }
        let seen = timestamp_time(last_seen)?;
        let active = now < seen + CLAUDE_HOOK_STALE_THRESHOLD;
        active.then(|| "transcript watcher: skipping classification, hooks active".into())
    }
}
