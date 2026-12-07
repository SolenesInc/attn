//! An agent's `view shot` and `view press` of a view tile this window shows: a picture of the
//! tile, one pixel a point, and keys, pointer moves, presses and drags given to it without the
//! keyboard or the pointer, so the person keeps both.

use attn_client::{Reply, TileKey};
use attn_protocol::{ViewTilePoint, ViewTileRequestMessage, ViewTileResultMessage};
use base64::Engine as _;
use rune::{Key, KeyEvent, Mods, Pixels, Tx};

use super::keys::{self, Hands};
use crate::State;

/// Answers a `view_tile_request` for a tile this window holds; false for any other reply, which
/// the main window hands on to its tile windows.
pub(crate) fn receive(state: &mut State, reply: &Reply, tx: &mut Tx) -> bool {
    if reply.event != "view_tile_request" {
        return false;
    }
    let Some(request) = reply.parse::<ViewTileRequestMessage>() else {
        return true;
    };
    let place = TileKey {
        desktop: request.desktop_id.clone(),
        tile: request.tile_id.clone(),
    };
    if !holds(state, &place) {
        return false;
    }
    act(state, place, request, tx);
    true
}

/// Whether this window draws the leaf at `place`: a tile window its own, the main window every
/// leaf that is not out in a window of its own.
fn holds(state: &State, place: &TileKey) -> bool {
    match &state.window.tile {
        Some(own) => own.desktop == place.desktop && own.leaf == place.tile,
        None => !(state.facts.desktops.iter())
            .find(|d| d.id == place.desktop)
            .and_then(|d| d.tree())
            .is_some_and(|tree| tree.popped().iter().any(|leaf| leaf.id == place.tile)),
    }
}

fn act(state: &mut State, place: TileKey, request: ViewTileRequestMessage, tx: &mut Tx) {
    let id = request.request_id.clone();
    if !shown(state, &place, tx) {
        return answer(state, id, refused("not_shown"));
    }
    match request.action.as_str() {
        "shot" => shoot(id, &place, tx),
        "press" => press(state, id, &place, request, tx),
        other => answer(
            state,
            id,
            failed(format!("the app does not know the action {other}")),
        ),
    }
}

fn shown(state: &State, place: &TileKey, tx: &Tx) -> bool {
    let on_screen = crate::desktop::bodies_on_screen(state, tx).is_some_and(|(desktop, leaves)| {
        desktop.id == place.desktop && leaves.contains(&place.tile)
    });
    on_screen && (state.facts.tile_contents.get(place)).is_some_and(|c| c.message.view.is_some())
}

fn view_key(tile: &str) -> String {
    format!("tile.{tile}.view")
}

/// Pictures the tile at rest: motion still running, such as a row's fill fading to its new
/// selection after a press, lands first, so the picture shows where the tile is going.
fn shoot(id: String, place: &TileKey, tx: &mut Tx) {
    tx.settle();
    tx.capture_subtree(
        view_key(&place.tile),
        move |state: &mut State, taken, tx: &mut Tx| {
            let scale = tx.scale();
            let reply = taken.and_then(|pixels| picture(&pixels, scale));
            answer(state, id, reply.unwrap_or_else(failed));
        },
    );
}

fn picture(pixels: &Pixels, scale: f32) -> Result<ViewTileResultMessage, String> {
    let (width, height, rgba) = pixels
        .to_rgba()
        .ok_or("the tile's picture holds no pixels")?;
    let (width, height, rgba) = in_points(width, height, &rgba, scale);
    let framed = rune::FramePixels {
        width,
        height,
        scale: 1.0,
        rgba: rgba.into(),
    };
    let png = framed
        .to_png()
        .ok_or("the tile's picture did not encode as PNG")?;
    Ok(ViewTileResultMessage {
        success: true,
        png: Some(base64::engine::general_purpose::STANDARD.encode(png)),
        ..ViewTileResultMessage::new()
    })
}

/// The picture at one pixel a point, so a point read off it is the point `view press` takes:
/// each pixel the alpha-weighted mean of the device pixels it covers.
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
    place: &TileKey,
    request: ViewTileRequestMessage,
    tx: &mut Tx,
) {
    if let Some(names) = request.keys {
        let missed = (names.into_iter())
            .filter(|name| !give_key(state, place, name, tx))
            .collect();
        return answer(
            state,
            id,
            ViewTileResultMessage {
                success: true,
                missed: Some(missed),
                ..ViewTileResultMessage::new()
            },
        );
    }
    let scripted = (state.facts.tile_contents.get(place))
        .and_then(|c| c.message.view.as_ref())
        .and_then(super::script::of)
        .is_some();
    if !scripted {
        return answer(state, id, refused("needs_script"));
    }
    let pointer = match (request.at, request.drag, request.hover) {
        (Some(at), ..) => Pointer::Press(at),
        (None, Some(drag), _) => Pointer::Drag(drag.from, drag.to),
        (None, None, Some(hover)) => Pointer::Hover(hover),
        (None, None, None) => {
            return answer(
                state,
                id,
                failed("the press names no keys, point, hover or drag".into()),
            );
        }
    };
    let script = super::script::key(&place.tile);
    let tile = view_key(&place.tile);
    tx.read_layout(tile.clone(), move |state: &mut State, rect, tx: &mut Tx| {
        let Some([x, y, ..]) = rect else {
            return answer(state, id, refused("not_shown"));
        };
        let at = |p: &ViewTilePoint| [x + p.x as f32, y + p.y as f32];
        match &pointer {
            Pointer::Hover(p) => tx.point_in(script, at(p)),
            Pointer::Press(p) => tx.press_in(script, at(p)),
            Pointer::Drag(from, to) => tx.drag_in(script, at(from), at(to)),
        }
        answer_once_given(id, tile, tx);
    });
}

/// Answers a pointer press once the frame that gives it to the tile has run: `Tx::press_in` and
/// its kin queue the input for the next frame, so an answer sent at once lets the agent's next
/// shot reach the window in that frame and picture the press before it lands.
fn answer_once_given(id: String, tile: String, tx: &mut Tx) {
    tx.read_layout(tile, move |state: &mut State, _, _| {
        answer(
            state,
            id,
            ViewTileResultMessage {
                success: true,
                ..ViewTileResultMessage::new()
            },
        );
    });
}

/// What an agent's press does with the tile's pointer, in points from the tile's top left.
enum Pointer {
    Hover(ViewTilePoint),
    Press(ViewTilePoint),
    Drag(ViewTilePoint, ViewTilePoint),
}

/// Gives the key named `name` to the tile at `place`: to its script's `ui.keys`, else to the
/// view's own keys. Whether either took it.
fn give_key(state: &mut State, place: &TileKey, name: &str, tx: &mut Tx) -> bool {
    let Some(ev) = key_event(name) else {
        return false;
    };
    let script = state.views.scripts.keys(place);
    script.iter().any(|keys| keys.press(state, &ev, tx))
        || keys::take(state, place, &ev, Hands::Agent, tx)
}

/// The key the daemon names `name`, as `ui.keys` names keys, with an optional `Shift+`.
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

fn refused(why: &str) -> ViewTileResultMessage {
    ViewTileResultMessage {
        refused: Some(why.to_owned()),
        ..ViewTileResultMessage::new()
    }
}

fn failed(error: String) -> ViewTileResultMessage {
    ViewTileResultMessage {
        error: Some(error),
        ..ViewTileResultMessage::new()
    }
}

fn answer(state: &State, request_id: String, result: ViewTileResultMessage) {
    let _ = state.daemon.send(&ViewTileResultMessage {
        request_id,
        ..result
    });
}
