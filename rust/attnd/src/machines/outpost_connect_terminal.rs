//! The terminal in which a person answers what ssh asks before an outpost can be dialed.

use std::collections::HashMap;
use std::sync::Arc;

use attn_foundation::who::Actor;
use attn_protocol::SessionID;
use attn_session_monitor::Exit;
use attn_store::SessionClose;

use crate::daemon::{Daemon, Features, Step};

const CUT: i32 = -1;

pub fn register(f: &mut Features) {
    f.step(Step::ReconcileOutpostCommandTerminals, |d, _| async move {
        d.reconcile_outpost_command_terminals().await;
        Ok(())
    });
}

impl Daemon {
    pub async fn release_outpost_command(&self, session: &SessionID, id: &str, code: i32) {
        let outposts = &self.machines.outposts;
        let _commands = outposts.commands.lock().await;
        outposts.release_command(session, id, code);
    }

    /// Tells the dial that waits for a connection terminal how that ended. False for any other session.
    pub async fn finish_command_terminal(&self, session: &str, exit: &Exit) -> bool {
        let intent = self.store.launch_intent(session).await;
        let Some(command) = intent.and_then(|intent| intent.command) else {
            return false;
        };
        let cut = exit.stopped || !exit.signal.is_empty();
        let code = if cut { CUT } else { exit.code as i32 };
        self.release_outpost_command(&session.into(), &command.outpost_id, code)
            .await;
        true
    }

    pub async fn close_outpost_command(self: &Arc<Self>, id: &str) {
        let commands = match self.store.unfinished_outpost_terminals(id).await {
            Ok(commands) => commands,
            Err(err) => return self.logf(&format!("read outpost connection terminals: {err}")),
        };
        for session in commands {
            let closed = SessionClose {
                by: Some(Actor::ATTN),
                reason: "outpost connection cancelled".into(),
                ..SessionClose::default()
            };
            match self.begin_session_close(&session, closed, None).await {
                Ok(Some(teardown)) => {
                    self.terminate_session_async(teardown, libc::SIGTERM)
                        .await
                        .cancelled()
                        .await
                }
                Ok(None) => {}
                Err(err) => self.logf(&format!("close outpost connection terminal: {err}")),
            }
        }
    }

    /// Tells each dial that waits for a terminal which ended while no daemon ran.
    async fn reconcile_outpost_command_terminals(&self) {
        let outposts = &self.machines.outposts;
        let waiting: HashMap<SessionID, String> = outposts
            .dials()
            .into_iter()
            .filter_map(|(id, dial)| Some((dial.view().command?, id)))
            .collect();
        let running = self.backend.terminal_ids();
        let runs = |session: &str| {
            let terminals = self.terminals.of(session);
            terminals.iter().any(|terminal| running.contains(terminal))
        };
        for (session, outpost) in waiting {
            if let Some(exit) = self.store.session_exit(&session).await {
                let signalled = exit.signal.is_some_and(|signal| !signal.is_empty());
                let code = if signalled { CUT } else { exit.code as i32 };
                self.release_outpost_command(&session, &outpost, code).await;
            } else if !runs(&session) {
                self.release_outpost_command(&session, &outpost, CUT).await;
            }
        }
    }
}
