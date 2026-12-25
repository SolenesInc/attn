//! The shells that a failed check of a home's move holds open, for the user to fix what the check found. They end once the
//! check passes or no longer applies.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use attn_foundation::who::Actor;
use attn_protocol::HomeMoveCheck;
use attn_rt::receive::PartError;
use attn_store::{SessionClose, TerminalBinding};
use parking_lot::Mutex;

use crate::daemon::{Daemon, Features, Step};

/// The shells that are to end, by their terminals, and why. One stays while its machine is out of reach.
#[derive(Default)]
pub struct MoveCheckTerminals {
    pending: Mutex<HashMap<String, String>>,
    unsettled: AtomicBool,
}

pub fn register(f: &mut Features) {
    f.step(Step::SettleStartupMoveCheckTerminals, |d, _| async move {
        d.settle_startup_move_check_terminals().await;
        Ok(())
    });
}

fn by_attn(reason: &str) -> SessionClose {
    SessionClose {
        by: Some(Actor::ATTN),
        reason: reason.into(),
        ..SessionClose::default()
    }
}

impl Daemon {
    pub fn holds_no_home(&self) -> bool {
        self.role.idle_reason().is_some()
    }

    pub async fn end_held_shell(
        self: &Arc<Self>,
        held: &TerminalBinding,
        reason: &str,
    ) -> Result<(), PartError> {
        self.require_session_host(&held.session_id).await?;
        if !self
            .close_terminal(&held.session_id, &held.terminal_id)
            .await
        {
            return Ok(());
        }
        let closing = self
            .begin_session_close(&held.session_id, by_attn(reason), None)
            .await?;
        self.finish_session_close(closing).await;
        Ok(())
    }

    async fn abandon_held_shell(
        self: &Arc<Self>,
        held: &TerminalBinding,
        reason: &str,
    ) -> Result<(), PartError> {
        if !self
            .close_terminal(&held.session_id, &held.terminal_id)
            .await
        {
            return Ok(());
        }
        let closing = self
            .begin_session_close_or_abandon(&held.session_id, by_attn(reason))
            .await?;
        self.finish_session_close(closing).await;
        Ok(())
    }

    /// Ends the shells that a check of the machine held, unless the check still fails.
    pub async fn settle_move_check_terminals(
        self: &Arc<Self>,
        machine: &str,
        checks: &[HomeMoveCheck],
    ) {
        let held = match self.store.terminals_of_move_checks(machine).await {
            Ok(held) => held,
            Err(err) => {
                return self.logf(&format!(
                    "home move: listing the shells the checks of {machine} hold: {err}"
                ));
            }
        };
        for binding in held {
            let name = &binding.move_check;
            let is = |ok: bool| {
                checks
                    .iter()
                    .any(|check| check.ok == ok && check.name == *name)
            };
            if is(false) {
                continue;
            }
            let became = if is(true) {
                "passed"
            } else {
                "no longer applies"
            };
            let reason = format!(
                "the {name} check of a home move to {machine} that held its terminal {became}"
            );
            if let Err(err) = self.end_held_shell(&binding, &reason).await {
                let mut pending = self.home.move_check_terminals.pending.lock();
                pending.insert(binding.terminal_id.clone(), reason);
                drop(pending);
                self.logf(&format!(
                    "home move: closing shell {}, whose {name} check settled: {err}",
                    binding.session_id
                ));
                continue;
            }
            self.forget_move_check_terminal(&binding);
        }
    }

    /// Ends the shells that any check held, because the move to the machine begins.
    pub async fn end_move_check_terminals(self: &Arc<Self>, machine: &str) {
        let held = match self.store.terminals_of_all_move_checks().await {
            Ok(held) => held,
            Err(err) => {
                return self.logf(&format!(
                    "home move: listing the shells move checks hold: {err}"
                ));
            }
        };
        for binding in held {
            let reason = format!(
                "a home move to {machine} started, so no move is pending for the {} check that held its terminal",
                binding.move_check
            );
            match self.abandon_held_shell(&binding, &reason).await {
                Ok(()) => self.forget_move_check_terminal(&binding),
                Err(err) => self.log_shell_left(&binding, &err),
            }
        }
    }

    fn forget_move_check_terminal(&self, binding: &TerminalBinding) {
        let mut pending = self.home.move_check_terminals.pending.lock();
        pending.remove(&binding.terminal_id);
    }

    fn log_shell_left(&self, binding: &TerminalBinding, err: &PartError) {
        self.logf(&format!(
            "home move: closing shell {}, which the {} check held: {err}",
            binding.session_id, binding.move_check
        ));
    }

    async fn settle_startup_move_check_terminals(self: &Arc<Self>) {
        if self.holds_no_home() {
            return;
        }
        let held = match self.store.terminals_of_all_move_checks().await {
            Ok(held) if held.is_empty() => return,
            Ok(held) => held,
            Err(err) => {
                return self.logf(&format!(
                    "home move: listing the shells move checks hold at start: {err}"
                ));
            }
        };
        {
            let mut pending = self.home.move_check_terminals.pending.lock();
            for binding in held {
                pending.entry(binding.terminal_id).or_insert_with(|| {
                    format!(
                        "the home daemon restarted, so no move check is pending for the {} check that held its terminal",
                        binding.move_check
                    )
                });
            }
        }
        self.settle_pending_move_check_terminals().await;
    }

    /// Tries again to end what is to end, once a machine is within reach.
    pub fn kick_move_check_terminal_settling(self: &Arc<Self>) {
        let unsettled = &self.home.move_check_terminals.unsettled;
        if self.holds_no_home() || unsettled.swap(true, Ordering::SeqCst) {
            return;
        }
        let d = self.clone();
        self.life.go("settleMoveCheckTerminals", async move {
            let unsettled = &d.home.move_check_terminals.unsettled;
            unsettled.store(false, Ordering::SeqCst);
            d.settle_pending_move_check_terminals().await;
        });
    }

    async fn settle_pending_move_check_terminals(self: &Arc<Self>) {
        let pending = self.home.move_check_terminals.pending.lock().clone();
        if pending.is_empty() {
            return;
        }
        let held = match self.store.terminals_of_all_move_checks().await {
            Ok(held) => held,
            Err(err) => {
                return self.logf(&format!(
                    "home move: listing the shells move checks hold to settle: {err}"
                ));
            }
        };
        let live: HashSet<&String> = held.iter().map(|held| &held.terminal_id).collect();
        let is_gone = |id: &String| pending.contains_key(id) && !live.contains(id);
        let ending = &self.home.move_check_terminals.pending;
        ending.lock().retain(|id, _| !is_gone(id));
        for binding in &held {
            let Some(reason) = pending.get(&binding.terminal_id) else {
                continue;
            };
            match self.end_held_shell(binding, reason).await {
                Ok(()) => self.forget_move_check_terminal(binding),
                Err(err) => self.log_shell_left(binding, &err),
            }
        }
    }
}
