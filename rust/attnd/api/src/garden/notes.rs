use std::time::SystemTime;

use attn_garden::garden::Note;
use attn_rt::bus::Event;
use attn_rt::docstore;
use attn_rt::docstore::Write;

use crate::prelude::*;
use attnd_base::garden::error::{Error, Result};
use attnd_base::garden::log::{LogEntry, MINT_ATTEMPTS, SeedChange, every_note_id_taken};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Writes a note under a new id through `commit`, which may write more beside it.
    pub async fn mint_and_write_note<F: Future<Output = docstore::Result<()>>>(
        &self,
        entry: LogEntry,
        commit: impl Fn(Write, Vec<Event>, SystemTime) -> F,
    ) -> Result<(Note, SystemTime)> {
        let change = SeedChange {
            entries: vec![entry],
            ..SeedChange::default()
        };
        let mut attempt = 0;
        loop {
            attempt += 1;
            let mut log = change.log()?;
            let (Some(write), Some(note)) = (log.writes.pop(), log.notes.pop()) else {
                return Err(Error::Other("a note writes one entry".into()));
            };
            let now = self.clock.wall();
            match commit(write, log.events, now).await {
                Ok(()) => {
                    self.announce_garden_commit().await;
                    return Ok((note, now));
                }
                Err(docstore::DocError::Conflict(taken)) => {
                    if attempt == MINT_ATTEMPTS {
                        let taken = docstore::DocError::Conflict(taken);
                        return Err(every_note_id_taken(&taken).into());
                    }
                }
                Err(err) => return Err(err.into()),
            }
        }
    }
}
