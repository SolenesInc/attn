//! What the next start makes of a move: it swaps the databases before anything opens them, and takes up the role that the
//! move has left this machine.

use std::sync::Arc;

use attn_asks::homemove::{Side, Step};

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub(super) async fn resume_home_move_at_start(self: &Arc<Self>) {
        let mut record = match self.latest_home_move().await {
            Err(err) => return self.logf(&format!("home move: {err}")),
            Ok(None) => return,
            Ok(Some(record)) => record,
        };
        let (id, to) = (record.id.clone(), record.to.name.clone());
        let ctx = self.life.ctx();
        match (&record.side, &record.step) {
            (Side::From, Step::Done) | (Side::To, Step::RolledBack) => {
                if let Err(err) = self.remove_home_unit(ctx).await {
                    self.logf(&format!(
                        "home move {id}: remove the systemd unit that started the home: {err}"
                    ));
                }
            }
            (Side::To, Step::Applied) => {
                if let Err(err) = self.keep_home_unit(ctx).await {
                    self.logf(&format!(
                        "home move {id}: install the systemd unit that starts the home: {err}"
                    ));
                }
            }
            (Side::From, Step::Applied) => self.close_notebook_sync(),
            (Side::From, Step::RolledBack) if !record.target_returned => {
                self.logf(&format!(
                    "home move {id}: rolled back; running no home role until {to} is an outpost again"
                ));
                self.start_yielded();
            }
            (Side::From, Step::Staged) => {
                record.step = Step::Aborted;
                if let Err(err) = self.write_home_move(&record).await {
                    self.logf(&format!("home move {id}: end the staged move: {err}"));
                }
            }
            (Side::From, Step::Committing) => {
                self.logf(&format!(
                    "home move {id}: committing to {to}; holding until attn home move or attn home rollback"
                ));
                self.start_held();
            }
            _ => {}
        }
    }
}
