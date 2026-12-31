//! Waits, for a program that calls attn, until one of the sessions it names has news.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::command::{
    CODE_SESSION_NOT_FOUND, Caller, HandlerError, SessionWaitArgs, Then, refuse, usage,
};
use attn_protocol::SessionState;
use attn_protocol::{SessionID, SessionWaitEntry, SessionWaitResult};
use attn_rt::CancelCtx;
use attn_rt::bus::Filter;
use attn_rt::golang::quote;
use tokio::sync::Notify;

use crate::commands_session::session_refusal;
use crate::prelude::*;
use attnd_base::daemon::facts::{
    ASK_OPENED, SESSION_CLOSED, SESSION_PTY_EXITED, SESSION_STATE_CHANGED, SESSION_TERMINATED,
    SESSION_UNREGISTERED,
};
use attnd_macros::methods;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::{Daemon, STOPPING};

const LONGEST_SECONDS: i64 = 20;

const TIMER: &str = "session-wait";

const CLOSED: &str = "closed";

pub fn register(f: &mut Features) {
    f.catalog_legacy("session wait", Daemon::run_session_wait);
}

pub struct Awaited {
    id: SessionID,
    profile: String,
    label: String,
    /// Its state, and whether it had an open ask, when the wait began.
    began: Option<(String, bool)>,
}

/// Whether the session waits for somebody, or has ended.
fn is_notable(state: &str) -> bool {
    state == CLOSED
        || matches!(
            SessionState::parse_known(state),
            Some(SessionState::WaitingInput | SessionState::PendingApproval | SessionState::Idle)
        )
}

#[methods]
impl Daemon {
    async fn run_session_wait(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SessionWaitArgs,
    ) -> Result<Then, HandlerError> {
        if args.targets.is_empty() {
            return Err(usage("pass at least one session in {targets}").into());
        }
        let seconds = args.timeout.unwrap_or(LONGEST_SECONDS);
        if !(1..=LONGEST_SECONDS).contains(&seconds) {
            let text = format!("{{timeout}} must be between 1 and {LONGEST_SECONDS} seconds");
            return Err(usage(text).into());
        }
        let past = args.wait_past.trim();
        let mut awaited = Vec::with_capacity(args.targets.len());
        for target in &args.targets {
            awaited.push(self.awaited_session(&caller, target.trim()).await?);
        }

        let news = Arc::new(Notify::new());
        let _follows = {
            let ids: HashSet<SessionID> =
                awaited.iter().map(|session| session.id.clone()).collect();
            let news = news.clone();
            let facts = Filter::from([
                SESSION_STATE_CHANGED,
                SESSION_CLOSED,
                SESSION_UNREGISTERED,
                SESSION_PTY_EXITED,
                SESSION_TERMINATED,
                ASK_OPENED,
            ]);
            self.bus.subscribe(facts, move |event| {
                if event.name == ASK_OPENED || ids.contains(event.subject.as_str()) {
                    news.notify_one();
                }
                async {}
            })
        };
        let (mut entries, mut ready) = self.look_at_awaited(&mut awaited, past).await?;
        let limit = Duration::from_secs(seconds.unsigned_abs());
        let (bounded, _end) = self.clock.with_timeout(&ctx, TIMER, limit);
        let mut timed_out = false;
        while !ready && !timed_out {
            tokio::select! {
                () = news.notified() => {}
                _ = bounded.done() => match ctx.err() {
                    Some(ended) => return Err(ended.into()),
                    None => timed_out = true,
                },
                () = self.life.done().cancelled() => return Err(STOPPING.into()),
            }
            (entries, ready) = self.look_at_awaited(&mut awaited, past).await?;
        }
        Then::answer(&SessionWaitResult {
            entries,
            timed_out: !ready,
        })
    }

    async fn awaited_session(&self, caller: &Caller, named: &str) -> Result<Awaited, HandlerError> {
        if named.is_empty() {
            return Err(usage("{targets} contains an empty session reference").into());
        }
        let not_found = refuse(
            CODE_SESSION_NOT_FOUND,
            format!("no session {}", quote(named)),
        );
        let found = match self.resolve_target_session(named, &caller.profile).await {
            Ok(found) if caller.sees(&found.profile) => found,
            Ok(_) => return Err(not_found.into()),
            Err(err) => return Err(session_refusal(named, err, not_found)),
        };
        let store = self.store.for_profile(&found.profile);
        let entry = store.session_ledger_entry(&found.id).await;
        Ok(Awaited {
            id: SessionID::new(found.id),
            profile: found.profile,
            label: entry.map(|entry| entry.label).unwrap_or_default(),
            began: None,
        })
    }

    /// How the sessions are now, and whether that ends the wait.
    async fn look_at_awaited(
        &self,
        awaited: &mut [Awaited],
        past: &str,
    ) -> Result<(Vec<SessionWaitEntry>, bool), HandlerError> {
        let mut entries = Vec::with_capacity(awaited.len());
        let mut ready = false;
        for session in awaited {
            let store = self.store.for_profile(&session.profile);
            let (state, open_ask) = match store.session(session.id.as_str()).await {
                None => (CLOSED.to_string(), false),
                Some(live) => {
                    if !live.label.is_empty() {
                        session.label = live.label;
                    }
                    (
                        live.state.as_str().to_owned(),
                        self.store.has_open_ask_from(&live.id).await?,
                    )
                }
            };
            let now = (state, open_ask);
            let changed = *session.began.get_or_insert_with(|| now.clone()) != now;
            let (state, _) = now;
            let closed = state == CLOSED;
            ready |= closed
                || open_ask
                || match past {
                    "" => is_notable(&state) || changed,
                    past => state != past,
                };
            entries.push(SessionWaitEntry {
                id: session.id.clone(),
                label: Some(session.label.clone()).filter(|label| !label.is_empty()),
                state,
                closed,
                open_ask,
                changed,
            });
        }
        Ok((entries, ready))
    }
}
