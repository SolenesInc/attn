//! What an app is asked about a tile that it draws: a picture of it, or a press in it.

use std::sync::Arc;
use std::time::Duration;

use attn_foundation::command::{
    CODE_APP_UNAVAILABLE, CODE_BAD_CAPTURE, CODE_NOT_SHOWN, CODE_REFUSED, CODE_WRITE_FAILED,
    Caller, HandlerError, Refusal, refuse,
};
use attn_protocol::{TileRequestMessage, TileResultMessage, TileShotWriteMessage};
use attn_rt::golang::{decode_base64, duration_string, png};
use attn_rt::receive::{From, Holds, PartError, Recovery, Rules, everyone};
use attn_rt::{CancelCtx, files};
use serde_json::Value;

use crate::ANSWERS_A_REQUEST;
use crate::commands_browser::write_private_file;
use crate::prelude::*;
use attnd_base::desktops_files::tile_commands::PlacedTile;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

// How long a shot or a press waits for the app. A shot waits for the app's next frame (16 ms at 60 Hz) and a press for one
// turn of its loop. A tile out of the user's view draws first, for at most 5 s (DRAWS_WITHIN_S in tile_agent.rs). 10 s is
// past all three, and under pi-mcp's 30 s tool-call limit, the shortest of the harnesses that call attn's tools.
const TILE_TIMEOUT: Duration = Duration::from_secs(10);

/// Why a window does not draw a tile. A later one says more about the tile, because each window that is asked gives its own.
const REFUSALS: &[&str] = &["not_shown", OTHER_DESKTOP, WINDOW_HIDDEN, COVERED, TERMINAL];

const OTHER_DESKTOP: &str = "other_desktop";

const WINDOW_HIDDEN: &str = "window_hidden";

const COVERED: &str = "covered";

const TERMINAL: &str = "terminal";

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::tile_result,
        Holds,
        everyone(ANSWERS_A_REQUEST),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.machine(false, Daemon::write_tile_shot);
}

fn not_drawn(target: &str, desktops: &str, why: &str) -> String {
    match why {
        OTHER_DESKTOP => {
            let on_users = match target.contains('/') {
                true => ". {attn module open} puts the screen on the user's desktop",
                false => "",
            };
            format!(
                "attn draws only the tiles of the desktop the user is on, and {target} is on {desktops}{on_users}"
            )
        }
        WINDOW_HIDDEN => format!(
            "attn's window is hidden, minimized or covered, so it does not draw {target}. Try again when the user has the window on screen"
        ),
        COVERED => format!(
            "Home, a panel or a dialog covers the user's desktop in attn's window, so it does not draw {target}. Try again when the user is back on the desktop"
        ),
        TERMINAL => format!(
            "{target} is a terminal out of the user's view, and attn draws a terminal only in view. {{attn terminal read}} returns its text"
        ),
        _ => format!(
            "no window draws {target} now: its tile is on {desktops}. Try again when the user has that desktop on screen"
        ),
    }
}

#[methods]
impl Daemon {
    fn profile_apps(&self, profile: &str) -> Vec<Arc<WsClient>> {
        #[expect(
            clippy::disallowed_methods,
            reason = "it keeps only the trusted apps that show the profile"
        )]
        let mut apps = self.hub.clients();
        apps.retain(|client| client.is_trusted() && client.selected_profile() == profile);
        apps
    }

    async fn ask_tile(
        &self,
        app: &Arc<WsClient>,
        tile: &PlacedTile,
        mut request: TileRequestMessage,
    ) -> Result<TileResultMessage, Refusal> {
        request.desktop_id.clone_from(&tile.desktop_id);
        request.tile_id.clone_from(&tile.tile_id);
        let tiles = &self.desktops_files.tile_requests;
        let send = |id: &str| {
            request.request_id = id.into();
            self.send_to_client(app, &request)
        };
        let unavailable = Err("the attn app is unavailable".into());
        let within = duration_string(TILE_TIMEOUT);
        let timed_out = Err(format!(
            "the attn app did not answer within {within}; a covered or minimized window draws nothing"
        ));
        let asking = tiles.ask(app, TILE_TIMEOUT, send, unavailable, timed_out);
        let answered = asking.await;
        answered.map_err(|reason| refuse(CODE_APP_UNAVAILABLE, reason))
    }

    /// The agent that presses, as what its press submits names it, or none outside a session.
    pub async fn presser(&self, caller: &Caller) -> Option<String> {
        let session = Some(&caller.session[..]).filter(|session| !session.is_empty())?;
        let name = self.launch_requester(session, session).await;
        Some(format!("Agent {name}"))
    }

    /// Asks each window of the profile about each of the tiles until one draws it. The tiles are those that show the target.
    pub async fn ask_placed_tiles(
        &self,
        profile: &str,
        target: &str,
        tiles: &[PlacedTile],
        request: TileRequestMessage,
    ) -> Result<TileResultMessage, Refusal> {
        let apps = self.profile_apps(profile);
        if apps.is_empty() {
            return Err(refuse(
                CODE_NOT_SHOWN,
                format!(
                    "no window shows {target}: the attn app is not open on this profile. Ask the user to open it, then try again"
                ),
            ));
        }
        let mut failed = None;
        let mut desktops: Vec<&str> = Vec::new();
        let mut why = 0;
        for tile in tiles {
            if !desktops.contains(&tile.desktop.as_str()) {
                desktops.push(&tile.desktop);
            }
            for app in &apps {
                match self.ask_tile(app, tile, request.clone()).await {
                    Err(err) => failed = Some(err),
                    Ok(TileResultMessage {
                        refused: Some(refused),
                        ..
                    }) => {
                        let at = REFUSALS.iter().position(|known| *known == refused);
                        why = why.max(at.unwrap_or_default());
                    }
                    Ok(result) if result.success => return Ok(result),
                    Ok(result) => {
                        let said = result.error.filter(|err| !err.is_empty());
                        let said =
                            said.unwrap_or_else(|| "the app could not act on the tile".into());
                        return Err(refuse(CODE_REFUSED, said));
                    }
                }
            }
        }
        Err(failed.unwrap_or_else(|| {
            let desktops = desktops.join(" and ");
            refuse(CODE_NOT_SHOWN, not_drawn(target, &desktops, REFUSALS[why]))
        }))
    }

    /// Writes the picture on the caller's machine, and gives its width and height.
    pub async fn save_shot(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        to: &str,
        png: String,
    ) -> Result<(i64, i64), HandlerError> {
        let picture = decode_base64(&png).map_err(|err| {
            let reason = format!("the app's picture is not base64: {err}");
            refuse(CODE_BAD_CAPTURE, reason)
        })?;
        let size = png::size(&picture).map_err(|err| {
            let reason = format!("the app's picture is not a PNG: {err}");
            refuse(CODE_BAD_CAPTURE, reason)
        })?;
        let host = self.origin_host(ctx);
        let write = TileShotWriteMessage {
            path: to.into(),
            png,
            host: (!host.is_empty()).then_some(host),
            ..TileShotWriteMessage::default()
        };
        let written = self.call::<_, Value>(ctx, write).await;
        written.map_err(|err| refuse(CODE_WRITE_FAILED, format!("write {to}: {err}")))?;
        Ok(size)
    }

    async fn write_tile_shot(
        self: Arc<Self>,
        _: CancelCtx,
        msg: TileShotWriteMessage,
    ) -> Result<Value, PartError> {
        let picture = decode_base64(&msg.png)?;
        let path = msg.path;
        files::outside(move |fs| write_private_file(fs, &path, &picture)).await?;
        Ok(Value::Object(Default::default()))
    }

    async fn tile_result(self: Arc<Self>, from: From<Self>, msg: TileResultMessage) {
        let client = &from.client;
        if !client.is_trusted() {
            self.send_command_error(client, &msg.cmd, "trusted app required");
            return;
        }
        let id = msg.request_id.clone();
        self.desktops_files
            .tile_requests
            .answer(client, &id, Ok(msg));
    }
}
