use std::sync::Arc;
use std::time::SystemTime;

use attn_harness::Error;
use attn_harness::harness::{AssistantReply, TranscriptWatcher, WatcherLine, capability_env};
use attn_rt::files;
use attn_transcript::transcript::{
    self, CodexUsageSourceResolver, Format, UsageSourceResolver, one_line,
};

use super::harness::{CODEX_ID, facts};

pub const FORMAT: Format = Format::Codex;

/// Whether attn itself interrupted the turn. It answers so once for each interrupt.
pub type TookOwnInterrupt = Arc<dyn Fn(&str) -> bool + Send + Sync>;

pub fn watcher(took_own_interrupt: TookOwnInterrupt) -> Option<Box<dyn TranscriptWatcher>> {
    if !facts().signals.stops_readable
        || capability_env(CODEX_ID, "TRANSCRIPT_WATCHER") == Some(false)
    {
        return None;
    }
    Some(Box::new(CodexTranscriptWatcher { took_own_interrupt }))
}

pub fn usage_sources(root: &str) -> Box<dyn UsageSourceResolver> {
    Box::new(CodexUsageSourceResolver::new(root))
}

pub async fn last_assistant(path: &str, max: usize) -> Result<AssistantReply, Error> {
    let path = path.to_string();
    let turn =
        files::outside(move |fs| transcript::extract_last_assistant_turn(fs, &path, max)).await?;
    Ok(AssistantReply {
        text: turn.content,
        turn: String::new(),
        at: turn.timestamp,
    })
}

const FOLDER_TRUST_CHOICE: &str = "Trust and continue";

pub fn shows_folder_trust_question(screen: &str) -> bool {
    one_line(screen).contains(FOLDER_TRUST_CHOICE)
}

struct CodexTranscriptWatcher {
    took_own_interrupt: TookOwnInterrupt,
}

impl TranscriptWatcher for CodexTranscriptWatcher {
    fn handle_line(&mut self, line: &[u8]) -> WatcherLine {
        let Some(abort) = transcript::codex_turn_aborted(line) else {
            return WatcherLine::default();
        };
        let only_said = |log| WatcherLine {
            log,
            ..WatcherLine::default()
        };
        if (self.took_own_interrupt)(&abort.turn) {
            return only_said(format!(
                "transcript watcher: codex turn {} ended by attn's interrupt; the next turn carries on",
                abort.turn
            ));
        }
        let reason = abort.reason;
        if !abort.user_halt {
            return only_said(format!(
                "transcript watcher: codex turn aborted without a user halt reason={reason}"
            ));
        }
        WatcherLine {
            log: format!("transcript watcher: codex turn aborted reason={reason}"),
            title: String::new(),
            aborted: true,
            abort_detail: reason,
            abort_at: abort.at,
        }
    }

    fn deduplicate_assistant_events(&self) -> bool {
        true
    }

    fn quiet_since(&self, _last_assistant_at: Option<SystemTime>) -> Option<SystemTime> {
        None
    }

    fn skip_classification(
        &self,
        _state: &str,
        _last_seen: &str,
        _now: SystemTime,
    ) -> Option<String> {
        Some(
            "transcript watcher: skipping classification, codex classification is hook-owned"
                .into(),
        )
    }
}
