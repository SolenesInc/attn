use std::rc::Rc;

use crate::reads::Reads as _;
use attn_client::{Desktop, Reply, TileKey};
use attn_protocol::{TilePoint, TileRequestMessage, TileResultMessage};
use attn_tile::input_tag;
use base64::Engine as _;
use rune::{Key, KeyEvent, Mods, Tx};

use crate::State;
use crate::markdown::Shows;
use crate::scripts;
use crate::shell::View;
use crate::tile_kinds::TileKind;
use crate::visibility::SurfaceVisibility;

/// How long a tile out of view may take to draw before attn acts on it as it is: half of the
/// daemon's `tileTimeout`, so the answer still reaches the agent.
const DRAWS_WITHIN_S: f64 = 5.0;

/// The shots and presses that wait on a tile the person does not see, whose tile counts as shown
/// and is drawn unseen until its request is answered, and the pictures being taken.
#[derive(Default)]
pub(crate) struct Requests {
    waiting: Vec<Waiting>,
    pictured: Vec<Pictured>,
}

/// A shot whose picture is on its way back from the GPU, which hands it over only to a window that
/// draws: an idle one would answer at its next frame, seconds later.
struct Pictured {
    request: String,
    since: f64,
}

struct Waiting {
    place: TileKey,
    request: TileRequestMessage,
    since: f64,
    stage: Stage,
    looks: u32,
}

/// Drawn with a tile out of view for a request that acts once a frame has drawn the tile.
#[derive(Clone, PartialEq, Hash)]
pub(crate) struct Mark {
    pub(crate) request: String,
    pub(crate) look: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Drawing,
    /// All that the tile waited on is there. A frame draws it, open to the pointer that the agent
    /// presses with, and may ask for more.
    Looking,
    Acting,
}

impl Requests {
    pub(crate) fn tiles_on<'a>(&'a self, desktop: &'a str) -> impl Iterator<Item = &'a str> {
        (self.waiting.iter())
            .filter(move |waiting| waiting.place.desktop == desktop)
            .map(|waiting| waiting.place.tile.as_str())
    }

    /// Whether `tile` takes an agent's pointer.
    pub(crate) fn open(&self, tile: &str) -> bool {
        (self.waiting.iter())
            .any(|w| w.place.tile == tile && w.stage != Stage::Drawing && points(&w.request))
    }

    pub(crate) fn marks(&self, tile: &str) -> Vec<Mark> {
        (self.waiting.iter())
            .filter(|w| w.place.tile == tile && w.stage == Stage::Looking)
            .map(|w| Mark {
                request: w.request.request_id.clone(),
                look: w.looks,
            })
            .collect()
    }

    fn enter(&mut self, id: &str, stage: Stage) {
        for waiting in &mut self.waiting {
            if waiting.request.request_id == id {
                waiting.stage = stage;
                waiting.looks += u32::from(stage == Stage::Looking);
            }
        }
    }

    fn answered(&mut self, id: &str) {
        (self.waiting).retain(|waiting| waiting.request.request_id != id);
        (self.pictured).retain(|pictured| pictured.request != id);
    }

    fn draw_until_pictured(&mut self, now: f64, tx: &mut Tx) {
        (self.pictured).retain(|pictured| now < pictured.since + DRAWS_WITHIN_S);
        if !self.pictured.is_empty() {
            tx.wake_after(std::time::Duration::ZERO);
        }
    }
}

pub(crate) fn receive(state: &mut State, reply: &Reply, tx: &mut Tx) -> bool {
    if reply.event != "tile_request" {
        return false;
    }
    let Some(request) = reply.parse::<TileRequestMessage>() else {
        return true;
    };
    let place = TileKey {
        desktop: request.desktop_id.clone(),
        tile: request.tile_id.clone(),
    };
    if !holds(state, &place) {
        return false;
    }
    match sight(state, &place, tx) {
        Err(why) => answer(state, &request.request_id, refused(why)),
        Ok(target) if target.unseen => {
            state.window.tile_requests.waiting.push(Waiting {
                place,
                request,
                since: tx.clock(),
                stage: Stage::Drawing,
                looks: 0,
            });
        }
        Ok(target) => act(state, target, &place, request, tx),
    }
    true
}

/// Has a frame draw each tile that a request waits on once all it waited on is there, acts on a
/// tile that came into view, and refuses the request when the tile can no longer be drawn.
pub(crate) fn follow(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let waiting: Vec<_> = (state.window.tile_requests.waiting.iter())
        .map(|w| (w.place.clone(), w.request.clone(), w.since, w.stage))
        .collect();
    let mut changed = false;
    for (place, request, since, stage) in waiting {
        if stage == Stage::Acting {
            continue;
        }
        let seen = if holds(state, &place) {
            sight(state, &place, tx)
        } else {
            Err(attn_protocol::TileRefusal::NotShown)
        };
        let target = match seen {
            Ok(target) => target,
            Err(why) => {
                answer(state, &request.request_id, refused(why));
                changed = true;
                continue;
            }
        };
        if target.unseen {
            if stage == Stage::Drawing && !still_loading(state, target, &place, since, now, tx) {
                (state.window.tile_requests).enter(&request.request_id, Stage::Looking);
                changed = true;
            }
            continue;
        }
        changed = true;
        (state.window.tile_requests).enter(&request.request_id, Stage::Acting);
        act(state, target, &place, request, tx);
    }
    (state.window.tile_requests).draw_until_pictured(now, tx);
    changed
}

/// Acts for the request of `mark` now that a frame drew its tile, unless the tile asked for more
/// in it.
pub(crate) fn drawn(state: &mut State, mark: &Mark, tx: &mut Tx) {
    let id = &mark.request;
    let waiting = (state.window.tile_requests.waiting.iter())
        .find(|w| w.request.request_id == *id && w.stage == Stage::Looking && w.looks == mark.look)
        .map(|w| (w.place.clone(), w.request.clone(), w.since));
    let Some((place, request, since)) = waiting else {
        return tx.live_only();
    };
    let target = match sight(state, &place, tx) {
        Ok(target) => target,
        Err(why) => return answer(state, id, refused(why)),
    };
    let now = tx.clock();
    if target.unseen && still_loading(state, target, &place, since, now, tx) {
        return (state.window.tile_requests).enter(id, Stage::Drawing);
    }
    (state.window.tile_requests).enter(id, Stage::Acting);
    act(state, target, &place, request, tx);
}

/// Whether attn still waits for what the tile shows, which it does until `DRAWS_WITHIN_S`.
fn still_loading(
    state: &State,
    target: Target,
    place: &TileKey,
    since: f64,
    now: f64,
    tx: &mut Tx,
) -> bool {
    let latest = since + DRAWS_WITHIN_S;
    let loading = now < latest && !caught_up(state, target.kind, place);
    if loading {
        tx.wake_at(latest);
    }
    loading
}

fn points(request: &TileRequestMessage) -> bool {
    request.action == attn_protocol::TileAction::Press && request.keys.is_none()
}

pub(crate) fn unseen_key(tile: &str) -> String {
    format!("unseen.{tile}")
}

fn holds(state: &State, place: &TileKey) -> bool {
    match &state.window.tile {
        Some(own) => own.desktop == place.desktop && own.leaf == place.tile,
        None => !(state.facts.desktops.iter())
            .find(|d| d.id == place.desktop)
            .and_then(|d| d.tree())
            .is_some_and(|tree| tree.popped().iter().any(|leaf| leaf.id == place.tile)),
    }
}

fn act(
    state: &mut State,
    target: Target,
    place: &TileKey,
    request: TileRequestMessage,
    tx: &mut Tx,
) {
    let id = request.request_id.clone();
    match &request.action {
        attn_protocol::TileAction::Shot => {
            shoot(&mut state.window.tile_requests, id, target, place, tx)
        }
        attn_protocol::TileAction::Press => press(state, id, target, place, request, tx),
        attn_protocol::TileAction::Unrecognized(other) => answer(
            state,
            &id,
            failed(format!("the app does not know the action {other}")),
        ),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    kind: TargetKind,
    unseen: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetKind {
    Surface,
    Module,
    Drawn,
}

/// How this window can act on the tile at `place`, or the `TileRefusal` that says why it cannot.
fn sight(state: &State, place: &TileKey, tx: &Tx) -> Result<Target, attn_protocol::TileRefusal> {
    let vis = SurfaceVisibility::of(state, tx);
    let shown = (vis.desktop(&state.facts)).filter(|desktop| desktop.id == place.desktop);
    let Some(desktop) = shown else {
        return Err(if behind_home(state, place) {
            attn_protocol::TileRefusal::Covered
        } else {
            attn_protocol::TileRefusal::OtherDesktop
        });
    };
    if !vis.window_visible {
        return Err(attn_protocol::TileRefusal::WindowHidden);
    }
    if vis.tiles_obscured {
        return Err(attn_protocol::TileRefusal::Covered);
    }
    let leaves = desktop.leaves();
    let leaf = (leaves.iter())
        .find(|leaf| leaf.id == place.tile)
        .ok_or(attn_protocol::TileRefusal::NotShown)?;
    let unseen = !vis.body_leaves.contains(&place.tile) || vis.unseen_leaves.contains(&place.tile);
    let kind = leaf.tile().and_then(|(kind, _)| TileKind::parse(kind));
    let target = match kind {
        Some(TileKind::Surface) => TargetKind::Surface,
        Some(TileKind::Module) => TargetKind::Module,
        _ => TargetKind::Drawn,
    };
    if unseen {
        match kind {
            _ if !vis.has_area => return Err(attn_protocol::TileRefusal::NotShown),
            None if !is_chat(desktop, &place.tile) => {
                return Err(attn_protocol::TileRefusal::Terminal);
            }
            _ => {}
        }
    } else if target == TargetKind::Drawn && crate::visibility::pages_covered(state, tx).tiles {
        return Err(attn_protocol::TileRefusal::Covered);
    }
    Ok(Target {
        kind: target,
        unseen,
    })
}

/// Whether the window shows Home in the place of the tile's desktop.
fn behind_home(state: &State, place: &TileKey) -> bool {
    state.window.tile.is_none()
        && state.window.view == View::Home
        && (state.facts.current_desktop()).is_some_and(|desktop| desktop.id == place.desktop)
}

fn is_chat(desktop: &Desktop, tile: &str) -> bool {
    (desktop.panes.iter())
        .find(|pane| pane.pane_id == tile)
        .is_some_and(attn_client::Pane::is_chat)
}

fn caught_up(state: &State, target: TargetKind, place: &TileKey) -> bool {
    match target {
        TargetKind::Surface | TargetKind::Module => {
            state.scripts.caught_up(place)
                && !(state.pictures).loading(&state.scripts.pictures(place))
                && !crate::files::parts::loading(state, place)
        }
        TargetKind::Drawn => !loading(state, place),
    }
}

/// Whether what a document, a note, a seed, a chat or the machines show is still on its way.
fn loading(state: &State, place: &TileKey) -> bool {
    let tile = &place.tile;
    let desktop = (state.facts.desktops.iter()).find(|d| d.id == place.desktop);
    let Some(desktop) = desktop else {
        return false;
    };
    let leaves = desktop.leaves();
    let Some((kind, params)) = (leaves.iter())
        .find(|leaf| leaf.id == *tile)
        .and_then(|leaf| leaf.tile())
    else {
        return (desktop.panes.iter())
            .find(|pane| pane.pane_id == *tile)
            .is_some_and(|pane| {
                crate::chat::opening(state, &pane.session_id)
                    || state.pictures.loading_in_chat(&pane.session_id)
            });
    };
    match TileKind::parse(kind) {
        Some(TileKind::Markdown) => {
            let content = state.facts.tile_contents.get(place);
            let as_note = crate::markdown::plain_markdown_tile(params, content, false).is_some();
            content.is_none()
                || (as_note && crate::notebook::tile_loading(state, tile))
                || state.pictures.loading_in(&Shows::Tile(tile.clone()))
        }
        Some(TileKind::Notebook) => {
            crate::notebook::tile_loading(state, tile)
                || state.pictures.loading_in(&Shows::Tile(tile.clone()))
        }
        Some(TileKind::Seed) => {
            crate::garden::seed_loading(state, params)
                || state.pictures.loading_in(&Shows::Seed(params.to_owned()))
        }
        Some(TileKind::Machines) => crate::machines::loading(state),
        _ => false,
    }
}

fn picture_key(target: Target, tile: &str) -> String {
    match target.kind {
        TargetKind::Surface => scripts::key(tile),
        TargetKind::Module => crate::module::body_key(tile),
        TargetKind::Drawn if target.unseen => unseen_key(tile),
        TargetKind::Drawn => format!("tile.{tile}"),
    }
}

fn pressable_key(target: Target, tile: &str) -> Option<String> {
    match target.kind {
        TargetKind::Surface => Some(scripts::key(tile)),
        TargetKind::Module => Some(crate::module::body_key(tile)),
        TargetKind::Drawn => None,
    }
}

fn shoot(requests: &mut Requests, id: String, target: Target, place: &TileKey, tx: &mut Tx) {
    tx.settle_keep_scroll();
    let key = picture_key(target, &place.tile);
    if target.kind == TargetKind::Drawn && !target.unseen {
        return tx.layout_of(key, move |state: &mut State, rect, tx: &mut Tx| {
            let Some(rect) = rect else {
                return answer(state, &id, refused(attn_protocol::TileRefusal::NotShown));
            };
            tx.capture_frame_rect(rect, move |state: &mut State, taken, _| {
                let reply = (taken.map_err(|why| why.to_string()))
                    .and_then(|f| png_of(f.width, f.height, &f.rgba, f.scale));
                answer(state, &id, reply.map_or_else(failed, |png| pictured(&png)));
            });
        });
    }
    capture(requests, id.clone(), key, tx, move |state, png, _| {
        answer(state, &id, png.map_or_else(failed, |png| pictured(&png)));
    });
}

pub(crate) fn picture_of(
    state: &mut State,
    key: String,
    then: impl FnOnce(&mut State, Result<Vec<u8>, String>, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    let id = state.next_request_id();
    capture(&mut state.window.tile_requests, id, key, tx, then);
}

fn capture(
    requests: &mut Requests,
    id: String,
    key: String,
    tx: &mut Tx,
    then: impl FnOnce(&mut State, Result<Vec<u8>, String>, &mut Tx) + 'static,
) {
    requests.pictured.push(Pictured {
        request: id.clone(),
        since: tx.clock(),
    });
    requests.draw_until_pictured(tx.clock(), tx);
    tx.capture_subtree(key, move |state: &mut State, taken, tx: &mut Tx| {
        state.window.tile_requests.answered(&id);
        let scale = tx.scale();
        let png = taken.and_then(|pixels| {
            let (width, height, rgba) = pixels
                .to_rgba()
                .ok_or("the tile's picture holds no pixels")?;
            png_of(width, height, &rgba, scale)
        });
        then(state, png, tx);
    });
}

fn png_of(width: u32, height: u32, rgba: &[u8], scale: f32) -> Result<Vec<u8>, String> {
    let (width, height, rgba) = in_points(width, height, rgba, scale);
    let framed = rune::FramePixels {
        width,
        height,
        scale: 1.0,
        rgba: rgba.into(),
    };
    framed
        .to_png()
        .ok_or_else(|| "the tile's picture did not encode as PNG".into())
}

fn pictured(png: &[u8]) -> TileResultMessage {
    TileResultMessage {
        success: true,
        png: Some(base64::engine::general_purpose::STANDARD.encode(png)),
        ..TileResultMessage::new()
    }
}

fn in_points(width: u32, height: u32, rgba: &[u8], scale: f32) -> (u32, u32, Vec<u8>) {
    if scale <= 1.0 || width == 0 || height == 0 {
        return (width, height, rgba.to_vec());
    }
    let side = |n: u32| ((n as f32 / scale).round() as u32).max(1);
    let (w, h) = (side(width), side(height));
    let span = |i: u32, limit: u32| {
        let start = ((i as f32 * scale).floor() as u32).min(limit - 1);
        let end = (((i + 1) as f32 * scale).ceil() as u32).clamp(start + 1, limit);
        start..end
    };
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (mut sum, mut alpha, mut count) = ([0u64; 3], 0u64, 0u64);
            for sy in span(y, height) {
                for sx in span(x, width) {
                    let at = ((sy * width + sx) * 4) as usize;
                    let a = u64::from(rgba[at + 3]);
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += u64::from(rgba[at + c]) * a;
                    }
                    alpha += a;
                    count += 1;
                }
            }
            for s in sum {
                out.push(s.checked_div(alpha).unwrap_or(0) as u8);
            }
            out.push((alpha / count) as u8);
        }
    }
    (w, h, out)
}

fn press(
    state: &mut State,
    id: String,
    target: Target,
    place: &TileKey,
    request: TileRequestMessage,
    tx: &mut Tx,
) {
    let Some(within) = pressable_key(target, &place.tile) else {
        return answer(
            state,
            &id,
            failed("a press in this tile would count as the user's own".into()),
        );
    };
    let agent: Rc<str> = request.agent.unwrap_or_default().into();
    if let Some(names) = request.keys {
        let _tag = input_tag::scope(Some(agent));
        let missed = (names.into_iter())
            .filter(|name| !give_key(state, place, name, tx))
            .collect();
        return answer(
            state,
            &id,
            TileResultMessage {
                success: true,
                missed: Some(missed),
                ..TileResultMessage::new()
            },
        );
    }
    let pointer = match (request.at, request.drag, request.hover) {
        (Some(at), ..) => Pointer::Press(at),
        (None, Some(drag), _) => Pointer::Drag(drag.from, drag.to),
        (None, None, Some(hover)) => Pointer::Hover(hover),
        (None, None, None) => {
            return answer(
                state,
                &id,
                failed("the press names no keys, point, hover or drag".into()),
            );
        }
    };
    let tile = picture_key(target, &place.tile);
    tx.layout_of(tile.clone(), move |state: &mut State, rect, tx: &mut Tx| {
        let Some([x, y, ..]) = rect else {
            return answer(state, &id, refused(attn_protocol::TileRefusal::NotShown));
        };
        let at = |p: &TilePoint| [x + p.x as f32, y + p.y as f32];
        tx.set_input_tag(Some(agent));
        match &pointer {
            Pointer::Hover(p) => tx.point_in(within, at(p)),
            Pointer::Press(p) => tx.press_in(within, at(p)),
            Pointer::Drag(from, to) => tx.drag_in(within, at(from), at(to)),
        }
        answer_once_given(id, tile, tx);
    });
}

fn answer_once_given(id: String, tile: String, tx: &mut Tx) {
    tx.layout_of(tile, move |state: &mut State, _, _| {
        answer(
            state,
            &id,
            TileResultMessage {
                success: true,
                ..TileResultMessage::new()
            },
        );
    });
}

enum Pointer {
    Hover(TilePoint),
    Press(TilePoint),
    Drag(TilePoint, TilePoint),
}

fn give_key(state: &mut State, place: &TileKey, name: &str, tx: &mut Tx) -> bool {
    let Some(ev) = key_event(name) else {
        return false;
    };
    if state.scripts.press_surface_key(place, &ev, tx) {
        return true;
    }
    let script = state.scripts.agents_keys(place, tx);
    script.iter().any(|keys| keys.press(state, &ev, tx))
}

fn key_event(name: &str) -> Option<KeyEvent> {
    let (shift, name) = match name.strip_prefix("Shift+") {
        Some(rest) => (true, rest),
        None => (false, name),
    };
    let key = match name {
        "Up" => Key::Up,
        "Down" => Key::Down,
        "Left" => Key::Left,
        "Right" => Key::Right,
        "Enter" => Key::Enter,
        "Escape" => Key::Escape,
        "Home" => Key::Home,
        "End" => Key::End,
        "PageUp" => Key::PageUp,
        "PageDown" => Key::PageDown,
        "Backspace" => Key::Backspace,
        "Delete" => Key::Delete,
        "Space" => Key::Text(" ".into()),
        text if text.chars().count() == 1 => Key::Text(text.into()),
        _ => return None,
    };
    Some(KeyEvent {
        key,
        mods: Mods {
            shift,
            ..Mods::default()
        },
    })
}

fn refused(why: attn_protocol::TileRefusal) -> TileResultMessage {
    TileResultMessage {
        refused: Some(why),
        ..TileResultMessage::new()
    }
}

fn failed(error: String) -> TileResultMessage {
    TileResultMessage {
        error: Some(error),
        ..TileResultMessage::new()
    }
}

fn answer(state: &mut State, request_id: &str, result: TileResultMessage) {
    state.window.tile_requests.answered(request_id);
    let _ = state.daemon.send(&TileResultMessage {
        request_id: request_id.to_owned(),
        ..result
    });
}
