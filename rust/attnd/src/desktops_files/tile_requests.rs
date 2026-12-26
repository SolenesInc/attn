//! What an app is asked about a tile that it draws: a picture of it, or a press in it.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::command::{
    CODE_APP_UNAVAILABLE, CODE_BAD_CAPTURE, CODE_NOT_SHOWN, CODE_REFUSED, CODE_UNKNOWN_KEY,
    CODE_WRITE_FAILED, Caller, HandlerError, Refusal, TilePressArgs, refuse, usage,
};
use attn_modules::modules::codes;
use attn_protocol::{
    TileDrag, TilePoint, TileRequestMessage, TileResultMessage, TileShotWriteMessage,
};
use attn_rt::CancelCtx;
use attn_rt::files;
use attn_rt::golang::{decode_base64, duration_string, png, quote};
use attn_rt::receive::{From, Holds, PartError, Recovery, Rules, everyone};
use parking_lot::Mutex;
use serde_json::Value;

use super::ANSWERS_A_REQUEST;
use super::commands_browser::write_private_file;
use super::tile_commands::PlacedTile;
use crate::daemon::websocket::WsClient;
use crate::daemon::{Daemon, Features};

// How long a shot or a press waits for the app. A shot waits for the app's next frame (16 ms at 60 Hz) and a press for one
// turn of its loop. A tile out of the user's view draws first, for at most 5 s (DRAWS_WITHIN_S in tile_agent.rs). 10 s is
// past all three, and under pi-mcp's 30 s tool-call limit, the shortest of the harnesses that call attn's tools.
const TILE_TIMEOUT: Duration = Duration::from_secs(10);

const KEY_NAMES: &[&str] = &[
    "Up",
    "Down",
    "Left",
    "Right",
    "Enter",
    "Escape",
    "Home",
    "End",
    "PageUp",
    "PageDown",
    "Backspace",
    "Delete",
    "Space",
];

/// Why a window does not draw a tile. A later one says more about the tile, because each window that is asked gives its own.
const REFUSALS: &[&str] = &["not_shown", OTHER_DESKTOP, WINDOW_HIDDEN, COVERED, TERMINAL];
const OTHER_DESKTOP: &str = "other_desktop";
const WINDOW_HIDDEN: &str = "window_hidden";
const COVERED: &str = "covered";
const TERMINAL: &str = "terminal";

/// Who sent each press that an app was given, by the id of its request. What a press leads to in the app, at once or
/// later, names that id, so each is kept until the app leaves.
#[derive(Default)]
pub struct TilePresses(Mutex<HashMap<String, TilePress>>);

struct TilePress {
    app: u64,
    presser: Caller,
}

impl TilePresses {
    fn given(&self, app: &WsClient, request_id: &str, presser: &Caller) {
        let presser = presser.clone();
        let press = TilePress {
            app: app.id,
            presser,
        };
        self.0.lock().insert(request_id.into(), press);
    }

    fn not_taken(&self, request_id: &str) {
        self.0.lock().remove(request_id);
    }

    fn presser(&self, app: &WsClient, request_id: &str) -> Option<Caller> {
        let presses = self.0.lock();
        let press = presses
            .get(request_id)
            .filter(|press| press.app == app.id)?;
        Some(press.presser.clone())
    }

    pub fn forget(&self, app: &WsClient) {
        self.0.lock().retain(|_, press| press.app != app.id);
    }
}

/// The caller as the one whose press leads to something in a screen of the profile.
pub fn presser_in(profile: &str, caller: &Caller) -> Caller {
    Caller {
        session: caller.session.clone(),
        profile: profile.into(),
        only_reads: caller.only_reads,
        pressed: true,
        ..Caller::default()
    }
}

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

pub fn tile_press_request(args: TilePressArgs) -> Result<TileRequestMessage, Refusal> {
    let mut request = TileRequestMessage {
        action: "press".into(),
        ..TileRequestMessage::default()
    };
    if !args.keys.is_empty() {
        let keys = args.keys.iter().map(|raw| {
            tile_key(raw).ok_or_else(|| {
                let (raw, names) = (quote(raw), KEY_NAMES.join(", "));
                refuse(CODE_UNKNOWN_KEY, format!("unknown key {raw}; keys are {names}, or one character, each with an optional Shift+"))
            })
        });
        request.keys = Some(keys.collect::<Result<_, _>>()?);
    } else if !args.at.is_empty() {
        request.at = Some(tile_point("at", &args.at)?);
    } else if !args.hover.is_empty() {
        request.hover = Some(tile_point("hover", &args.hover)?);
    } else {
        match (args.from.is_empty(), args.to.is_empty()) {
            (false, false) => {
                request.drag = Some(TileDrag {
                    from: tile_point("from", &args.from)?,
                    to: tile_point("to", &args.to)?,
                });
            }
            (true, true) => {
                return Err(usage("pass {keys}, {at}, {hover}, or {from} and {to}"));
            }
            _ => return Err(usage("a drag needs both {from} and {to}")),
        }
    }
    Ok(request)
}

fn tile_key(raw: &str) -> Option<String> {
    let (shift, name) = match raw.split_once('+') {
        Some((prefix, rest)) if prefix.eq_ignore_ascii_case("shift") && !rest.is_empty() => {
            ("Shift+", rest)
        }
        _ => ("", raw),
    };
    if name.chars().count() == 1 {
        return Some(format!("{shift}{name}"));
    }
    let known = KEY_NAMES
        .iter()
        .find(|known| known.eq_ignore_ascii_case(name))?;
    Some(format!("{shift}{known}"))
}

fn tile_point(arg: &str, raw: &str) -> Result<TilePoint, Refusal> {
    let point = raw.split_once(',').and_then(|(x, y)| {
        let (x, y): (f64, f64) = (x.trim().parse().ok()?, y.trim().parse().ok()?);
        (x.is_finite() && y.is_finite()).then_some(TilePoint { x, y })
    });
    point.ok_or_else(|| {
        let raw = quote(raw);
        usage(format!(
            "{{{arg}}} {raw} is not a point; write it as x,y, such as 120,80"
        ))
    })
}

impl Daemon {
    fn profile_apps(&self, profile: &str) -> Vec<Arc<WsClient>> {
        let mut apps = self.hub.clients();
        apps.retain(|client| client.is_trusted() && client.selected_profile() == profile);
        apps
    }

    async fn ask_tile(
        &self,
        app: &Arc<WsClient>,
        tile: &PlacedTile,
        mut request: TileRequestMessage,
        presser: Option<&Caller>,
    ) -> Result<TileResultMessage, Refusal> {
        request.desktop_id.clone_from(&tile.desktop_id);
        request.tile_id.clone_from(&tile.tile_id);
        let tiles = &self.desktops_files.tile_requests;
        let presses = &self.desktops_files.tile_presses;
        let mut asked = String::new();
        let send = |id: &str| {
            asked = id.into();
            request.request_id = id.into();
            if let Some(presser) = presser {
                presses.given(app, id, presser);
            }
            let sent = self.send_to_client(app, &request);
            if !sent {
                presses.not_taken(id);
            }
            sent
        };
        let unavailable = Err("the attn app is unavailable".into());
        let within = duration_string(TILE_TIMEOUT);
        let timed_out = Err(format!(
            "the attn app did not answer within {within}; a covered or minimized window draws nothing"
        ));
        let asking = tiles.ask(app, TILE_TIMEOUT, send, unavailable, timed_out);
        let answered = asking.await;
        if answered.as_ref().is_ok_and(|result| !result.success) {
            presses.not_taken(&asked);
        }
        answered.map_err(|reason| refuse(CODE_APP_UNAVAILABLE, reason))
    }

    /// Who asks for what an app sends for a screen: the person in the profile, or with `press` the agent whose press led
    /// to it.
    pub async fn caller_in_app(
        &self,
        app: &WsClient,
        profile: &str,
        press: Option<&str>,
    ) -> Result<Caller, HandlerError> {
        let person = Caller {
            profile: profile.into(),
            ..Caller::default()
        };
        let Some(press) = press else {
            return Ok(person);
        };
        let Some(presser) = self.desktops_files.tile_presses.presser(app, press) else {
            let reason = "attn no longer knows which agent sent the press that led to this, so it did nothing. Press again";
            return Err(refuse(codes::NOT_ALLOWED, reason).into());
        };
        if self.modules_profile(&person).await? != presser.profile {
            let reason = "the agent that sent this press belongs to another profile";
            return Err(refuse(codes::NOT_ALLOWED, reason).into());
        }
        Ok(presser)
    }

    /// Asks each window of the profile about each of the tiles until one draws it. The tiles are those that show the
    /// target. A press names its `presser`.
    pub async fn ask_placed_tiles(
        &self,
        profile: &str,
        target: &str,
        tiles: &[PlacedTile],
        request: TileRequestMessage,
        presser: Option<&Caller>,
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
                match self.ask_tile(app, tile, request.clone(), presser).await {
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
