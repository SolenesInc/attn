//! Terminals whose host runs an older build than this daemon.

use std::sync::Arc;
use std::time::Duration;

use attn_foundation::buildinfo;
use attn_rt::CancelCtx;
use attn_rt::bus::Event;
use futures_util::future::join_all;

use crate::prelude::*;
use attnd_base::daemon::facts::SESSION_TERMINAL_BUILD_CHANGED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

const UPGRADE_TIMEOUT: Duration = Duration::from_secs(30);

const IN_PLACE_UPGRADE: &str = "ATTN_WORKER_INPLACE_UPGRADE";

pub fn register(f: &mut Features) {
    f.step(Step::UpgradeStaleTerminals, |d, _| async move {
        d.upgrade_stale_terminals().await;
        d.set_terminals_ready();
        Ok(())
    });
}

#[methods]
impl Daemon {
    pub fn runs_on_another_build(&self, terminal: &str) -> bool {
        let format = self.backend.session_terminal_build(terminal);
        format.is_some_and(|format| format != buildinfo::get().snapshot_format)
    }

    /// Moves the terminals of the run before to a host of this build. The programs in them run on.
    async fn upgrade_stale_terminals(self: &Arc<Self>) {
        let in_place = std::env::var(IN_PLACE_UPGRADE).as_deref() != Ok("0");
        let (mut upgrades, mut outdated) = (Vec::new(), Vec::new());
        for session in self
            .store
            .across_profiles("upgrades stale terminals across all profiles")
            .sessions("")
            .await
        {
            for terminal in self.terminals.of(&session.id) {
                if !self.runs_on_another_build(&terminal) {
                    continue;
                }
                if !in_place {
                    outdated.push(Event::new(SESSION_TERMINAL_BUILD_CHANGED, &session.id));
                    continue;
                }
                let ours = &buildinfo::get().snapshot_format;
                self.logf(&format!(
                    "terminal build: session={} terminal={terminal} daemon={ours}; upgrading in place",
                    session.id
                ));
                let (d, session) = (self.clone(), session.id.clone());
                upgrades.push(async move { d.upgrade_terminal(&session, &terminal).await });
            }
        }
        #[expect(
            clippy::disallowed_methods,
            reason = "the build of a terminal host is not in the store"
        )]
        self.publish_facts(outdated).await;
        join_all(upgrades).await;
    }

    async fn upgrade_terminal(self: &Arc<Self>, session: &str, terminal: &str) {
        let (ctx, _done) = CancelCtx::background().with_timeout(UPGRADE_TIMEOUT);
        match self.backend.upgrade_worker(&ctx, terminal).await {
            Ok(()) => self.logf(&format!(
                "terminal upgrade: session={session} worker swapped in place"
            )),
            Err(err) => {
                self.logf(&format!("terminal upgrade: session={session} failed within {}s ({err}); offering a reload instead", UPGRADE_TIMEOUT.as_secs()));
                #[expect(
                    clippy::disallowed_methods,
                    reason = "the build of a terminal host is not in the store"
                )]
                self.publish_fact(SESSION_TERMINAL_BUILD_CHANGED, session)
                    .await;
            }
        }
    }
}
