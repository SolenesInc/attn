//! The shells that an ask holds in place of a pane. Each ends once its ask is no longer open.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use attn_foundation::crashpoint;
use attn_rt::pausepoint;

use crate::prelude::*;
use attnd_base::daemon::facts::ASK_CLOSED;
use attnd_base::pausepoints::{ASK_TERMINALS_SETTLED, ASK_TERMINALS_SETTLING};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

pub fn register(f: &mut Features) {
    f.reactions.on([ASK_CLOSED], |d, _| async move {
        d.kick_ask_terminal_settling();
    });
    f.step(Step::SettleAskTerminals, |d, _| async move {
        d.settle_ask_terminals().await;
        Ok(())
    });
}

#[methods]
impl Daemon {
    pub fn kick_ask_terminal_settling(self: &Arc<Self>) {
        let unsettled = &self.terminals.ask_terminals_unsettled;
        if self.holds_no_home() || unsettled.swap(true, Ordering::SeqCst) {
            return;
        }
        let d = self.clone();
        self.life.go("settleAskTerminals", async move {
            let unsettled = &d.terminals.ask_terminals_unsettled;
            unsettled.store(false, Ordering::SeqCst);
            crashpoint::at(ASK_TERMINALS_SETTLING).await;
            d.settle_ask_terminals().await;
        });
    }

    async fn settle_ask_terminals(self: &Arc<Self>) {
        if self.holds_no_home() {
            return;
        }
        let held = match self.store.terminals_of_closed_asks().await {
            Ok(held) => held,
            Err(err) => {
                self.logf(&format!(
                    "asks: listing the terminals of asks no longer open: {err}"
                ));
                return pausepoint::done(ASK_TERMINALS_SETTLED, Some(&err.to_string())).await;
            }
        };
        for binding in held {
            let ask = &binding.ask_id;
            let reason = format!("ask {ask} that held its terminal is no longer open");
            if let Err(err) = self.end_held_shell(&binding, &reason).await {
                self.logf(&format!(
                    "asks: closing shell {}, whose ask {ask} is no longer open: {err}",
                    binding.session_id
                ));
            }
        }
        pausepoint::done(ASK_TERMINALS_SETTLED, None).await;
    }
}
