use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::sessionref;
use attn_protocol::go_values::MAX_NOTE_BYTES;
use attn_protocol::{SessionID, TerminalReadTextMessage, TerminalText};
use attn_rt::golang::rfc3339_nano;
use attn_rt::{CancelCtx, clock};
use attn_store::SessionExitScreen;

use super::delegate::LaunchFailure;
use crate::daemon::Daemon;
use crate::garden::NewNote;
use crate::sessions::launch_watch::{LaunchOutcome, LaunchWatch};

const FIRST_TURN_LIMIT: Duration = Duration::from_secs(90); // Go's own number, not measured there either.
const FIRST_TURN_LIMIT_SAID: &str = "1m30s";
const FIRST_TURN_TIMER: &str = "delegation-first-turn";
const SCREEN_TIMEOUT: Duration = Duration::from_secs(3); // Go's own number, not measured there either.
const SCREEN_IN_NOTE: usize = MAX_NOTE_BYTES as usize / 2;

/// How the first turn of a delegate went, as the answer of the delegation tells it.
#[derive(Debug, Default)]
pub struct FirstTurn {
    pub at: Option<String>,
    pub unconfirmed: Option<String>,
}

fn describe_exit(exit: &SessionExitScreen) -> String {
    match exit.exit_signal.as_str() {
        "" => format!("code {}", exit.exit_code),
        signal => format!("code {} ({signal})", exit.exit_code),
    }
}

fn went_wrong(exit: &SessionExitScreen) -> bool {
    exit.exit_code != 0 || !exit.exit_signal.is_empty()
}

fn indented(text: &str, by: &str) -> String {
    text.split('\n')
        .map(|line| format!("{by}{line}\n"))
        .collect()
}

pub fn exit_error(agent: &str, session: &str, exit: &SessionExitScreen) -> String {
    let (how, short) = (describe_exit(exit), sessionref::short(session));
    let mut text = format!("{agent} exited with {how} before its first turn (session {short})");
    if went_wrong(exit) {
        text += &format!("; `attn agent peek {short}` shows what it left");
    }
    let screen = exit.text.trim_end_matches('\n');
    if !screen.is_empty() {
        text += &format!("\nscreen at exit:\n{}", indented(screen, "  "));
    }
    text.trim_end_matches('\n').into()
}

/// The end of a screen, which says why the agent ended.
pub fn screen_tail(text: &str) -> String {
    let text = text.trim_end_matches('\n');
    match text.len().checked_sub(SCREEN_IN_NOTE) {
        None | Some(0) => text.into(),
        Some(cut) => {
            let kept = String::from_utf8_lossy(&text.as_bytes()[cut..]);
            format!("[first {cut} bytes omitted]\n{kept}")
        }
    }
}

impl Daemon {
    /// Waits until the delegate starts its first turn. An agent that says nothing for too long is up all the same.
    pub async fn confirm_delegated_launch(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        operation_id: &str,
        session: &SessionID,
        agent: &str,
        watch: LaunchWatch,
    ) -> Result<FirstTurn, LaunchFailure> {
        let waiting = format!("waiting for {agent}'s first turn");
        let _ = self
            .note_delegation_progress(operation_id, &waiting, "", "")
            .await;
        let outcome = {
            let _let_go = clock::let_go(ctx);
            self.await_delegated_launch(session, &watch).await
        };
        match outcome {
            None => Err(LaunchFailure::Interrupted),
            Some(LaunchOutcome::Started(at)) => Ok(FirstTurn {
                at: Some(rfc3339_nano(at)),
                ..FirstTurn::default()
            }),
            Some(LaunchOutcome::Unconfirmed(why)) => Ok(FirstTurn {
                unconfirmed: Some(self.note_delegated_stall(agent, session, why).await),
                ..FirstTurn::default()
            }),
            Some(LaunchOutcome::Exited(exit) | LaunchOutcome::RelaunchFailed { exit, .. }) => {
                self.note_delegated_exit(agent, session, &exit).await;
                Err(LaunchFailure::Exited(exit_error(agent, session, &exit)))
            }
        }
    }

    /// None when the daemon stops first.
    async fn await_delegated_launch(
        &self,
        session: &str,
        watch: &LaunchWatch,
    ) -> Option<LaunchOutcome> {
        let launched = self.store.session_launched_at(session).await;
        let passed = launched.and_then(|at| SystemTime::now().duration_since(at).ok());
        let left = FIRST_TURN_LIMIT.saturating_sub(passed.unwrap_or_default());
        let mut limit = self.clock.new_timer(FIRST_TURN_TIMER, left);
        let outcome = tokio::select! {
            biased;
            outcome = watch.settled() => Some(outcome),
            () = self.life.done().cancelled() => None,
            _ = limit.fired() => {
                self.logf(&format!(
                    "delegation first turn unconfirmed: session={session} no harness report within {FIRST_TURN_LIMIT_SAID}"
                ));
                let short = sessionref::short(session);
                Some(LaunchOutcome::Unconfirmed(format!(
                    "no turn reported by the agent within {FIRST_TURN_LIMIT_SAID}; the session is up, `attn agent peek {short}` shows its pane"
                )))
            }
        };
        self.sessions.launch_watches().forget(session, watch);
        outcome
    }

    async fn note_on_crown(&self, session: &SessionID, what: &str, text: &str) {
        let Some(seed) = self.dispatch_crown(session).await else {
            return;
        };
        let by = self.party_of_session(session).await.actor();
        let note = NewNote {
            body: text.trim_end_matches('\n'),
            attention_requested: true,
            cause: session.clone(),
            ..NewNote::default()
        };
        if let Err(err) = self.append_seed_note(&seed, Some(by), note).await {
            self.logf(&format!("delegation {what} not noted on {seed}: {err}"));
        }
    }

    async fn note_delegated_exit(
        &self,
        agent: &str,
        session: &SessionID,
        exit: &SessionExitScreen,
    ) {
        let how = describe_exit(exit);
        let mut text = format!(
            "The delegated agent ({agent}) exited with {how} before starting its first turn, so nothing here was worked on. Session: {session}."
        );
        if went_wrong(exit) {
            let short = sessionref::short(session);
            text += &format!(" `attn agent peek {short}` shows the screen it left.");
        }
        let screen = screen_tail(&exit.text);
        if !screen.is_empty() {
            text += &format!("\n\nScreen at exit:\n\n{}", indented(&screen, "    "));
        }
        self.note_on_crown(session, "exit", &text).await;
    }

    async fn delegate_screen(self: &Arc<Self>, session: &str) -> String {
        if self.store.session(session).await.is_none() {
            return String::new();
        }
        let (ctx, _done) = CancelCtx::background().with_timeout(SCREEN_TIMEOUT);
        let asked = TerminalReadTextMessage {
            terminal_id: self.primary_terminal(session).await,
            mode: "screen".into(),
            ..TerminalReadTextMessage::new()
        };
        let read: Result<TerminalText, _> = self.call(&ctx, asked).await;
        read.map(|read| read.text).unwrap_or_default()
    }

    /// The question that the delegate is stopped at, or the empty string, and its screen.
    pub async fn delegate_stopped_at(
        self: &Arc<Self>,
        agent: &str,
        session: &str,
    ) -> (String, String) {
        let screen = self.delegate_screen(session).await;
        let adapter = self
            .harnesses()
            .adapter_of(agent, self.kind_of(session).await);
        let asks = adapter
            .folder_trust_reader()
            .is_some_and(|reader| reader.shows_folder_trust_question(&screen));
        let question = match asks {
            false => String::new(),
            true => format!(
                "{agent} is stopped at its folder-trust question and starts only after someone answers it in session {}",
                sessionref::short(session)
            ),
        };
        (question, screen)
    }

    async fn note_delegated_stall(
        self: &Arc<Self>,
        agent: &str,
        session: &SessionID,
        unconfirmed: String,
    ) -> String {
        let (stopped_at, screen) = self.delegate_stopped_at(agent, session).await;
        let (mut text, unconfirmed) = match stopped_at.as_str() {
            "" => {
                let short = sessionref::short(session);
                let text = format!(
                    "The delegated agent ({agent}) reported no first turn within {FIRST_TURN_LIMIT_SAID}, so nothing here may be being worked on. Session: {session}. `attn agent peek {short}` shows its pane."
                );
                (text, unconfirmed)
            }
            stopped_at => (
                format!("Nothing here is being worked on: {stopped_at}."),
                format!("{stopped_at}; {unconfirmed}"),
            ),
        };
        let screen = screen_tail(&screen);
        if !screen.is_empty() {
            text += &format!("\n\nScreen now:\n\n{}", indented(&screen, "    "));
        }
        self.note_on_crown(session, "stall", &text).await;
        unconfirmed
    }
}
