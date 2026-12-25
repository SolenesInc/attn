//! A session's terminals end one at a time, and the last one ends the session.

use std::sync::Arc;
use std::time::Duration;

use attn_harness::harness::TerminalEvent;
use attn_links::bridge::{self, ANSWER_WITHIN, Route};
use attn_protocol::{
    GetScreenSnapshotMessage, GetScreenSnapshotResultMessage, TerminalExitedMessage,
    TerminalKillMessage, TerminalRemoveMessage,
};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, KeyedGuard, pausepoint};
use attn_terminals::ptybackend::{self, ExitInfo, Kind};

use crate::daemon::facts::PROFILE_ARRANGEMENT_CHANGED;
use crate::daemon::{BRIDGE_CALL, Daemon, Nothing};
use crate::pausepoints;

// Go's own numbers, unmeasured there too: removeRetrying tries 4 more times from 250 ms, each within 2 s.
const REMOVAL_TIMEOUT: Duration = Duration::from_secs(2);
const REMOVAL_BACKOFF: Duration = Duration::from_millis(250);
const REMOVAL_RETRIES: usize = 4;
const REMOVAL_RETRY_TIMER: &str = "pty-removal-retry";

/// Held while the end of a session's terminals is settled.
pub struct TerminalEnds {
    d: Arc<Daemon>,
    session: String,
    _held: KeyedGuard<String>,
}

impl TerminalEnds {
    /// Whether another terminal of the session runs than those that close.
    pub async fn others_run(&self, closing: &[&str]) -> bool {
        let live = self.d.live_terminals().await;
        let shown = self.d.terminals.of(&self.session);
        let mut others = shown
            .iter()
            .filter(|terminal| !closing.contains(&&terminal[..]));
        others.any(|terminal| live.contains(terminal))
    }

    /// False when the session runs on in its other terminals, and then this one is dropped.
    pub async fn end_terminal(&self, terminal: &str) -> bool {
        if !self.others_run(&[terminal]).await {
            return true;
        }
        self.d.drop_terminal(terminal).await;
        false
    }
}

pub fn no_such_terminal(err: &PartError) -> bool {
    if let Some(err) = err.downcast_ref::<ptybackend::Error>() {
        return err.is(Kind::SessionNotFound);
    }
    let rejected = err.downcast_ref::<bridge::Error>().map(bridge::Error::kind);
    matches!(rejected, Some(bridge::Kind::Rejected(call)) if call.reason.contains("session not found"))
}

pub fn gone(err: &PartError) -> bool {
    let local = err.downcast_ref::<ptybackend::Error>();
    no_such_terminal(err) || local.is_some_and(ptybackend::Error::gone)
}

impl Daemon {
    pub async fn lock_terminal_ends(self: &Arc<Self>, session: &str) -> TerminalEnds {
        TerminalEnds {
            d: self.clone(),
            session: session.into(),
            _held: self.terminals.lock_end(session.into()).await,
        }
    }

    /// Whether it is the session's last. The caller then closes the session, and nothing is stopped here.
    pub async fn close_terminal(self: &Arc<Self>, session: &str, terminal: &str) -> bool {
        let _lifecycle = self.lock_session_lifecycle(session).await;
        let ends = self.lock_terminal_ends(session).await;
        if !ends.others_run(&[terminal]).await {
            return true;
        }
        match self.kill_terminal_runtime(terminal, libc::SIGTERM).await {
            Err(err) if !no_such_terminal(&err) => {
                self.logf(&format!("stopping terminal {terminal}: {err}"));
            }
            _ => {}
        }
        self.drop_terminal(terminal).await;
        false
    }

    pub async fn drop_terminal(self: &Arc<Self>, terminal: &str) {
        let owner = self.terminals.showing(terminal).unwrap_or_default();
        self.terminals.forget_title(terminal);
        self.terminals.typed.lock().remove(terminal);
        self.terminal_event(terminal, TerminalEvent::Dropped).await;
        let removed = self.remove_pty_session(terminal).await;
        if let Err(err) = &removed {
            self.logf(&format!(
                "removing the runtime of terminal {terminal}: {err}"
            ));
        }
        if self.copied_session(&owner).await {
            let removed = removed.map(|()| terminal.to_string());
            let removed = Vec::from_iter(removed.ok());
            let (d, terminal) = (self.clone(), terminal.to_string());
            self.life.go("reportTerminalExit", async move {
                let exited = TerminalExitedMessage {
                    running: d.running_session_terminals(&owner, &removed).await,
                    session_id: owner,
                    ..TerminalExitedMessage::default()
                };
                let told: Result<Nothing, _> = d.call(d.life.ctx(), exited).await;
                if let Err(err) = told {
                    d.logf(&format!(
                        "reporting exit of terminal {terminal}: {err}; bridge recovery will reconcile it"
                    ));
                }
            });
            return;
        }
        self.remove_terminal_tile(terminal).await;
    }

    async fn remove_terminal_tile(self: &Arc<Self>, terminal: &str) {
        match self.store.remove_terminal_tile(terminal).await {
            Ok(Some(desktop)) => {
                self.publish_fact(PROFILE_ARRANGEMENT_CHANGED, &desktop.profile_id)
                    .await;
            }
            Ok(None) => {}
            Err(err) => self.logf(&format!("removing the tile of terminal {terminal}: {err}")),
        }
    }

    pub async fn terminal_exited(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: TerminalExitedMessage,
    ) -> Result<Nothing, PartError> {
        if let Some(origin) = self.origin_of(&ctx)
            && self.session_host(&m.session_id).await != origin.host
        {
            let (id, name) = (m.session_id, &origin.name);
            return Err(format!("session {id} does not run on {name}").into());
        }
        let done = self
            .reconcile_remote_terminals(&ctx, &m.session_id, &m.running)
            .await;
        let failed = done.as_ref().err().map(ToString::to_string);
        pausepoint::done(pausepoints::TERMINAL_EXIT_RECONCILED, failed.as_deref()).await;
        done.map(|()| Nothing {})
    }

    pub async fn reconcile_remote_terminals(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        running: &[String],
    ) -> Result<(), PartError> {
        let _lifecycle = self.lock_session_lifecycle(session).await;
        let _ends = self.lock_terminal_ends(session).await;
        for terminal in self.terminals.of(session) {
            if running.contains(&terminal) || self.terminals.of(session).len() <= 1 {
                continue;
            }
            if !self.outpost_terminal_running(ctx, &terminal).await? {
                self.drop_terminal(&terminal).await;
            }
        }
        Ok(())
    }

    pub async fn launched_terminal_running(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        terminal: &str,
    ) -> Result<bool, PartError> {
        if self.session_host(session).await.is_empty() {
            return Ok(self.local_live_terminals().contains(terminal));
        }
        self.outpost_terminal_running(ctx, terminal).await
    }

    async fn outpost_terminal_running(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
    ) -> Result<bool, PartError> {
        let (ctx, _limit) = ctx.with_timeout(ANSWER_WITHIN);
        let asked = GetScreenSnapshotMessage {
            id: terminal.into(),
            ..GetScreenSnapshotMessage::default()
        };
        let seen: Result<GetScreenSnapshotResultMessage, _> = self.call(&ctx, asked).await;
        match seen {
            Ok(seen) => Ok(seen.running.unwrap_or_default()),
            Err(err) if no_such_terminal(&err) => Ok(false),
            Err(err) => Err(err),
        }
    }

    pub async fn kill_terminal_runtime(
        self: &Arc<Self>,
        terminal: &str,
        signal: i32,
    ) -> Result<(), PartError> {
        let kill = TerminalKillMessage {
            terminal_id: terminal.into(),
            signal: signal_name(signal).into(),
            ..TerminalKillMessage::default()
        };
        let killed: Result<Nothing, _> = self.call(&CancelCtx::background(), kill).await;
        killed.map(drop)
    }

    /// Reached through the session that shows the terminal, or the one that just let it go.
    pub async fn remove_terminal_runtime(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
    ) -> Result<(), PartError> {
        let remove = TerminalRemoveMessage {
            terminal_id: terminal.into(),
            ..TerminalRemoveMessage::default()
        };
        let owner = self.terminals.owner(terminal).unwrap_or_default();
        let host = self.session_host(&owner).await;
        if host.is_empty() {
            return self
                .clone()
                .remove_terminal(ctx.clone(), remove)
                .await
                .map(drop);
        }
        let conn = self.outpost_conn(&host).await?;
        conn.call(ctx, BRIDGE_CALL, &remove, &Route::new()).await?;
        Ok(())
    }

    /// Whether it is removed. What fails is tried again on its own.
    pub async fn remove_pty_session(self: &Arc<Self>, terminal: &str) -> Result<(), PartError> {
        self.forget_adapter_terminal(terminal).await;
        self.removed_or_retrying(terminal, None).await
    }

    /// As `remove_pty_session`, only while the terminal is in the run that exited.
    pub async fn remove_exited_pty_session(self: &Arc<Self>, info: &ExitInfo) {
        let removed = self.removed_or_retrying(&info.id, Some(&info.lifecycle_id));
        if let Err(err) = removed.await {
            self.logf(&format!(
                "pty backend remove on exit failed for {}: {err}",
                info.id
            ));
        }
    }

    async fn remove_once(
        self: &Arc<Self>,
        terminal: &str,
        exited: Option<&str>,
    ) -> Result<(), PartError> {
        let (ctx, _limit) = CancelCtx::background().with_timeout(REMOVAL_TIMEOUT);
        let removed = match exited {
            Some(run) => {
                let removed = self.remove_exited_runtime(&ctx, terminal, run).await;
                removed.map_err(Into::into)
            }
            None => self.remove_terminal_runtime(&ctx, terminal).await,
        };
        removed.or_else(|err| if gone(&err) { Ok(()) } else { Err(err) })
    }

    async fn removed_or_retrying(
        self: &Arc<Self>,
        terminal: &str,
        exited: Option<&str>,
    ) -> Result<(), PartError> {
        let Err(first) = self.remove_once(terminal, exited).await else {
            return Ok(());
        };
        let said = first.to_string();
        let (d, terminal) = (self.clone(), terminal.to_string());
        let exited = exited.map(str::to_string);
        self.life.go("removePTYSession", async move {
            let mut backoff = REMOVAL_BACKOFF;
            for _ in 0..REMOVAL_RETRIES {
                let mut retry = d.clock.new_timer(REMOVAL_RETRY_TIMER, backoff);
                tokio::select! {
                    biased;
                    () = d.life.done().cancelled() => return,
                    _ = retry.fired() => {}
                }
                if d.remove_once(&terminal, exited.as_deref()).await.is_ok() {
                    return;
                }
                backoff *= 2;
            }
            d.logf(&format!(
                "pty backend remove still failing after retries for {terminal}: {said}"
            ));
        });
        Err(first)
    }
}

pub fn signal_name(signal: i32) -> &'static str {
    match signal {
        libc::SIGINT => "SIGINT",
        libc::SIGHUP => "SIGHUP",
        libc::SIGKILL => "SIGKILL",
        _ => "SIGTERM",
    }
}

pub fn parse_signal(name: &str) -> i32 {
    match &name.trim().to_uppercase()[..] {
        "SIGINT" | "INT" => libc::SIGINT,
        "SIGHUP" | "HUP" => libc::SIGHUP,
        "SIGKILL" | "KILL" => libc::SIGKILL,
        _ => libc::SIGTERM,
    }
}
