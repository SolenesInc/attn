//! The Notebook in a move of the home, when attnsync syncs it. The old home ends its role for each folder once the target has
//! everything, the target takes the role as it commits, and until both know who is the home the engine stays closed.

use std::sync::Arc;
use std::time::Duration;

use attn_links::bridge::Conn;
use attn_rt::{CancelCtx, golang, pausepoint};
use tokio_util::sync::CancellationToken;

use crate::notebook_sync::progress::{IN_SYNC, SYNCING};
use crate::notebook_sync::uses_attnsync;
use crate::prelude::*;
use attnd_base::home::home_move::target::FrozenFolder;
use attnd_base::pausepoints::HOME_MOVE_NOTEBOOK_FREEZING;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::documents::notebook_sync::ForMove;
use attnd_state::documents::sync_engine::{Attnsync, SyncEngine};

const FREEZE_TIMER: &str = "notebook-freeze";

const FREEZE_LIMIT: Duration = Duration::from_secs(5 * 60);

#[methods]
impl Daemon {
    /// Whether a move to the outpost can begin. `freeze_notebook` waits for what is still on its way. The Go engine waits for
    /// nothing.
    pub fn check_notebook_for_move(&self, daemon: &str, name: &str) -> Result<(), String> {
        let shown = self.notebook_peer_state(daemon, name);
        let on_its_way = shown.state == SYNCING && shown.need_items.is_some();
        match shown.state.as_str() {
            IN_SYNC => Ok(()),
            _ if uses_attnsync() && on_its_way => Ok(()),
            state => Err(format!(
                "the Notebook on {name} is {state}; wait until it is in sync"
            )),
        }
    }

    /// Has the engine go on while the home is held, until `freeze_notebook`.
    pub fn sync_notebook_while_held(&self) {
        if uses_attnsync() {
            self.notebook_sync().known.lock().for_move = ForMove::GoesOn;
        }
    }

    /// For a machine that does not know yet that the other one is the home.
    pub fn close_notebook_sync(&self) {
        if uses_attnsync() {
            self.notebook_sync().known.lock().for_move = ForMove::Closed;
        }
    }

    /// The move is over for the sync, however it ended.
    pub fn end_notebook_move(&self) {
        let sync = self.notebook_sync();
        sync.known.lock().for_move = ForMove::Nothing;
        sync.tell_changed();
    }

    /// A new home can ask for the sync before this machine has noted that its move is done.
    pub(super) async fn notebook_move_over(&self, ctx: &CancelCtx) {
        let sync = self.notebook_sync();
        let mut changed = sync.changed.subscribe();
        while matches!(sync.known.lock().for_move, ForMove::Closed) {
            if ctx.wait(changed.changed()).await.is_err() {
                return;
            }
        }
    }

    /// Ends the role of this held home for every folder, once the target has everything in it. The engine ends too.
    pub async fn freeze_notebook(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        conn: &Conn,
        name: &str,
    ) -> Result<Vec<FrozenFolder>, String> {
        if !uses_attnsync() {
            return Ok(Vec::new());
        }
        pausepoint::at(HOME_MOVE_NOTEBOOK_FREEZING).await;
        let frozen = self.freeze_notebook_folders(ctx, conn, name).await;
        self.end_notebook_move();
        self.configure_notebook_sync().await;
        frozen
    }

    async fn freeze_notebook_folders(
        &self,
        ctx: &CancelCtx,
        conn: &Conn,
        name: &str,
    ) -> Result<Vec<FrozenFolder>, String> {
        let (engine, failed) = {
            let known = self.notebook_sync().known.lock();
            let run = known.run.as_ref();
            let run = run.ok_or_else(|| format!("the Notebook does not sync: {}", known.error))?;
            (run.engine.clone(), run.failed.values().next().cloned())
        };
        if let Some(why) = failed {
            return Err(format!("a Notebook folder does not sync: {why}"));
        }
        let of = engine.attnsync().ok_or("the Notebook does not sync")?;
        let stops = CancellationToken::new();
        let freezes = freeze_all(&engine, of, &conn.peer().daemon_id, &stops);
        tokio::pin!(freezes);
        let mut limit = self.clock.new_timer(FREEZE_TIMER, FREEZE_LIMIT);
        let ended = tokio::select! {
            frozen = &mut freezes => {
                return frozen.map_err(|why| format!("{name} does not have all of the Notebook: {why}"));
            }
            _ = limit.fired() => format!("waited {} for it", golang::duration_string(FREEZE_LIMIT)),
            () = conn.done() => "the connection ended".into(),
            _ = engine.ctx().done() => of.failure().unwrap_or_else(|| "the sync ended".into()),
            why = ctx.done() => why.to_string(),
        };
        stops.cancel();
        match freezes.await {
            Ok(frozen) => Ok(frozen),
            Err(why) => Err(format!(
                "{name} does not have all of the Notebook: {why}; {ended}"
            )),
        }
    }

    /// Makes this machine the home of the folders. Until `end_notebook_move` no engine has them open: as an outpost's it
    /// would give them back.
    pub async fn take_over_notebook(
        self: &Arc<Self>,
        frozen: Vec<FrozenFolder>,
    ) -> Result<(), String> {
        if frozen.is_empty() {
            return Ok(());
        }
        if !uses_attnsync() {
            return Err("this machine has another sync engine than the home".into());
        }
        let wanted = self.wanted_notebook_sync().await?;
        let wanted = wanted.ok_or("the Notebook does not sync here")?;
        self.close_notebook_sync();
        self.configure_notebook_sync().await;
        let ready = self.notebook_folder_states().prepared;
        let config = self.attnsync_config(&wanted, self.attnsync_folders(&wanted, &ready));
        for folder in &frozen {
            config.take_over(folder).await?;
        }
        Ok(())
    }
}

async fn freeze_all(
    engine: &SyncEngine,
    of: &Attnsync,
    next: &str,
    stops: &CancellationToken,
) -> Result<Vec<FrozenFolder>, String> {
    let mut frozen = Vec::new();
    for spec in of.folders.values() {
        let folder = engine.freeze_folder(of, spec, next, stops).await;
        frozen.push(folder.map_err(|why| format!("{}: {why}", spec.root.display()))?);
    }
    Ok(frozen)
}
