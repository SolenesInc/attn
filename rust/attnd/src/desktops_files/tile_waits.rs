//! Waiting for what a module says through the tile that shows it.

use std::sync::Arc;
use std::time::Duration;

use attn_foundation::command::{
    CODE_NO_EVENT, CODE_NOT_RUNNING, CODE_TILE_CLOSED, CODE_TIMEOUT, Caller, HandlerError, Then,
    TileWaitArgs, refuse, usage,
};
use attn_modules::modules::Event;
use attn_protocol::TileEvent;
use attn_protocol::go_values::REFUSAL_WRONG_STATE;
use attn_rt::CancelCtx;
use attn_rt::golang::duration_string;
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};

use super::tile_commands::{PlacedTile, declared_type, names_or_none};
use crate::daemon::facts::{PROFILE_ARRANGEMENT_CHANGED, PROFILE_DELETED, SETTING_CHANGED};
use crate::daemon::{Daemon, Features, STOPPING};

const DEFAULT_WAIT: Duration = Duration::from_secs(40); // A script's call ends after 50 s (scriptCallLimit); tile_ls and 2 tile_show beside a wait took 16 ms at most (20 calls, 2026-12-22).

const TILE_WAIT_TIMER: &str = "tile-wait";

pub fn register(f: &mut Features) {
    f.catalog("tile wait", Daemon::run_tile_wait);
    let changes = [
        PROFILE_ARRANGEMENT_CHANGED,
        PROFILE_DELETED,
        SETTING_CHANGED,
    ];
    f.reactions.on(changes, |d, _| async move {
        d.recheck_tile_waits();
    });
}

struct TileWait {
    profile: String,
    /// The full name of the tile.
    tile: String,
    module: String,
    event: String,
    heard: mpsc::Sender<Value>,
    recheck: Notify,
}

#[derive(Default)]
pub struct TileWaits(Mutex<Vec<Arc<TileWait>>>);

impl TileWaits {
    fn recheck(&self) {
        for wait in &*self.0.lock() {
            wait.recheck.notify_one();
        }
    }

    /// Tells who waits for the event of the module's program. An empty tile stands for all that show the module.
    fn said(&self, profile: &str, module: &str, event: &str, tile: &str, value: Option<Value>) {
        let value = value.unwrap_or_else(|| json!({}));
        for wait in &*self.0.lock() {
            let waits = wait.profile == profile
                && wait.module == module
                && wait.event == event
                && (tile.is_empty() || tile == wait.tile);
            if waits {
                let _ = wait.heard.try_send(value.clone());
            }
        }
    }
}

fn no_event(tile: &PlacedTile, event: &str, declared: &[Event]) -> HandlerError {
    let names = names_or_none(declared.iter().map(|event| event.name.as_str()));
    let (name, kind) = (&tile.name, &tile.kind);
    let reason = format!("{name} is a {kind} tile with no event {event}; its events: {names}");
    refuse(CODE_NO_EVENT, reason).into()
}

impl Daemon {
    pub fn recheck_tile_waits(&self) {
        self.desktops_files.tile_waits.recheck();
    }

    /// Tells who waits that the module's program said the event. An empty tile stands for all that show the module.
    pub fn module_event_said(
        &self,
        profile: &str,
        module: &str,
        event: &str,
        tile: &str,
        value: Option<&str>,
    ) {
        let value = value.and_then(|value| serde_json::from_str(value).ok());
        let waits = &self.desktops_files.tile_waits;
        waits.said(profile, module, event, tile, value);
    }

    pub(super) async fn tile_events(
        self: &Arc<Self>,
        caller: &Caller,
        tile: &PlacedTile,
    ) -> Result<Vec<TileEvent>, HandlerError> {
        if !tile.is_module() {
            return Ok(Vec::new());
        }
        let (source, _) = self.tile_module(caller, tile).await?;
        let events = source.manifest.events.iter().map(|declared| TileEvent {
            name: declared.name.clone(),
            value: declared.value.as_ref().map(declared_type),
        });
        Ok(events.collect())
    }

    async fn run_tile_wait(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: TileWaitArgs,
    ) -> Result<Then, HandlerError> {
        let limit = match args.timeout {
            None => DEFAULT_WAIT,
            Some(seconds) => {
                let positive = u64::try_from(seconds).ok().filter(|seconds| *seconds > 0);
                let refused = || usage(format!("{{timeout}} must be positive; got {seconds}"));
                Duration::from_secs(positive.ok_or_else(refused)?)
            }
        };
        let tile = self.callers_tile(&caller, &args.tile).await?;
        if !tile.is_module() {
            return Err(no_event(&tile, &args.event, &[]));
        }
        let (source, _) = self.tile_module(&caller, &tile).await?;
        let (heard, hears) = mpsc::channel(1);
        let wait = Arc::new(TileWait {
            profile: tile.profile_id.clone(),
            tile: tile.full_name(),
            module: source.manifest.name,
            event: args.event,
            heard,
            recheck: Notify::new(),
        });
        let waits = &self.desktops_files.tile_waits;
        waits.0.lock().push(wait.clone());
        let heard = self
            .hear_tile(&ctx, &caller, &tile, &wait, hears, limit)
            .await;
        waits.0.lock().retain(|open| !Arc::ptr_eq(open, &wait));
        Then::answer(&heard?)
    }

    async fn hear_tile(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        tile: &PlacedTile,
        wait: &TileWait,
        mut hears: mpsc::Receiver<Value>,
        limit: Duration,
    ) -> Result<Value, HandlerError> {
        let mut timer = self.clock.new_timer(TILE_WAIT_TIMER, limit);
        loop {
            if let Err(err) = self.may_still_hear(caller, tile, wait).await {
                return hears.try_recv().map_err(|_| err);
            }
            tokio::select! {
                biased;
                Some(value) = hears.recv() => return Ok(value),
                () = wait.recheck.notified() => {}
                _ = timer.fired() => {
                    let (event, name) = (&wait.event, &tile.name);
                    let within = duration_string(limit);
                    let late = format!("no event {event} from {name} in {within}");
                    return Err(refuse(CODE_TIMEOUT, late).into());
                }
                cause = ctx.done() => {
                    return Err(match self.life.ended() {
                        true => STOPPING.into(),
                        false => cause.into(),
                    });
                }
            }
        }
    }

    async fn may_still_hear(
        self: &Arc<Self>,
        caller: &Caller,
        waited_on: &PlacedTile,
        wait: &TileWait,
    ) -> Result<(), HandlerError> {
        self.tiles_profile(caller).await?;
        if let Some(refusal) = self.role.refusal("only the home runs modules") {
            return Err(refuse(REFUSAL_WRONG_STATE, refusal).into());
        }
        let mut tiles = self.placed_tiles(&wait.profile).await?.into_iter();
        let name = &waited_on.name;
        let tile = tiles.find(|tile| tile.full_name() == wait.tile).ok_or_else(|| {
            let reason = format!("{name} was closed or moved to another desktop; if it moved, {{attn tile ls}} lists it under its new name");
            refuse(CODE_TILE_CLOSED, reason)
        })?;
        let (source, _) = self.tile_module(caller, &tile).await?;
        let manifest = &source.manifest;
        if manifest.name != wait.module || manifest.event_named(&wait.event).is_none() {
            return Err(no_event(&tile, &wait.event, &manifest.events));
        }
        if !self.runs_a_module_program(&wait.profile, &source).await {
            let module = &wait.module;
            let reason = format!("no program of {module} is started, so {name} says nothing");
            return Err(refuse(CODE_NOT_RUNNING, reason).into());
        }
        Ok(())
    }
}
