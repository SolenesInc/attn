use attn_client::{Reply, TileKey};
use attn_protocol::{ViewTilePoint, ViewTileRequestMessage, ViewTileResultMessage};
use base64::Engine as _;
use rune::{Key, KeyEvent, Mods, Tx};

use crate::State;
use crate::view::keys::{self, Hands};
use crate::view::script;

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
    let Some(target) = target_kind(state, &place, tx) else {
        return answer(state, id, refused("not_shown"));
    };
    match request.action.as_str() {
        "shot" => shoot(id, target, &place, tx),
        "press" => press(state, id, target, &place, request, tx),
        other => answer(
            state,
            id,
            failed(format!("the app does not know the action {other}")),
        ),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetKind {
    View,
    Surface,
    Module,
    Drawn,
}

fn target_kind(state: &State, place: &TileKey, tx: &Tx) -> Option<TargetKind> {
    let vis = crate::visibility::SurfaceVisibility::of(state, tx);
    let on_screen = vis.bodies(&state.facts).is_some_and(|(desktop, leaves)| {
        desktop.id == place.desktop && leaves.contains(&place.tile)
    });
    if !on_screen {
        return None;
    }
    if (state.facts.tile_contents.get(place)).is_some_and(|c| c.message.view.is_some()) {
        return Some(TargetKind::View);
    }
    let desktop = state
        .facts
        .desktops
        .iter()
        .find(|d| d.id == place.desktop)?;
    let leaves = desktop.leaves();
    let leaf = leaves.iter().find(|leaf| leaf.id == place.tile)?;
    match leaf.tile() {
        Some((crate::surface::KIND, _)) => Some(TargetKind::Surface),
        Some((crate::module::KIND, _)) => Some(TargetKind::Module),
        _ => (!crate::visibility::covered(state, tx).tiles).then_some(TargetKind::Drawn),
    }
}

fn view_key(tile: &str) -> String {
    format!("tile.{tile}.view")
}

fn picture_key(target: TargetKind, tile: &str) -> String {
    match target {
        TargetKind::View => view_key(tile),
        TargetKind::Surface => script::key(tile),
        TargetKind::Module => crate::module::body_key(tile),
        TargetKind::Drawn => format!("tile.{tile}"),
    }
}

fn pressable_key(target: TargetKind, tile: &str) -> Option<String> {
    match target {
        TargetKind::View | TargetKind::Surface => Some(script::key(tile)),
        TargetKind::Module => Some(crate::module::body_key(tile)),
        TargetKind::Drawn => None,
    }
}

fn shoot(id: String, target: TargetKind, place: &TileKey, tx: &mut Tx) {
    tx.settle();
    let key = picture_key(target, &place.tile);
    if target == TargetKind::Drawn {
        return tx.read_layout(key, move |state: &mut State, rect, tx: &mut Tx| {
            let Some(rect) = rect else {
                return answer(state, id, refused("not_shown"));
            };
            tx.capture_frame_rect(rect, move |state: &mut State, taken, _| {
                let reply = (taken.map_err(|why| why.to_string()))
                    .and_then(|f| picture(f.width, f.height, &f.rgba, f.scale));
                answer(state, id, reply.unwrap_or_else(failed));
            });
        });
    }
    tx.capture_subtree(key, move |state: &mut State, taken, tx: &mut Tx| {
        let scale = tx.scale();
        let reply = taken.and_then(|pixels| {
            let (width, height, rgba) = pixels
                .to_rgba()
                .ok_or("the tile's picture holds no pixels")?;
            picture(width, height, &rgba, scale)
        });
        answer(state, id, reply.unwrap_or_else(failed));
    });
}

fn picture(
    width: u32,
    height: u32,
    rgba: &[u8],
    scale: f32,
) -> Result<ViewTileResultMessage, String> {
    let (width, height, rgba) = in_points(width, height, rgba, scale);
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
    target: TargetKind,
    place: &TileKey,
    request: ViewTileRequestMessage,
    tx: &mut Tx,
) {
    let Some(within) = pressable_key(target, &place.tile) else {
        return answer(
            state,
            id,
            failed("a press in this tile would count as the user's own".into()),
        );
    };
    if let Some(names) = request.keys {
        let missed = (names.into_iter())
            .filter(|name| !give_key(state, target, place, name, tx))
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
    if target == TargetKind::View {
        let scripted = (state.facts.tile_contents.get(place))
            .and_then(|c| c.message.view.as_ref())
            .and_then(script::of)
            .is_some();
        if !scripted {
            return answer(state, id, refused("needs_script"));
        }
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
    let tile = picture_key(target, &place.tile);
    tx.read_layout(tile.clone(), move |state: &mut State, rect, tx: &mut Tx| {
        let Some([x, y, ..]) = rect else {
            return answer(state, id, refused("not_shown"));
        };
        let at = |p: &ViewTilePoint| [x + p.x as f32, y + p.y as f32];
        match &pointer {
            Pointer::Hover(p) => tx.point_in(within, at(p)),
            Pointer::Press(p) => tx.press_in(within, at(p)),
            Pointer::Drag(from, to) => tx.drag_in(within, at(from), at(to)),
        }
        answer_once_given(id, tile, tx);
    });
}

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

enum Pointer {
    Hover(ViewTilePoint),
    Press(ViewTilePoint),
    Drag(ViewTilePoint, ViewTilePoint),
}

fn give_key(
    state: &mut State,
    target: TargetKind,
    place: &TileKey,
    name: &str,
    tx: &mut Tx,
) -> bool {
    let Some(ev) = key_event(name) else {
        return false;
    };
    if target != TargetKind::View {
        if state.views.scripts.press_surface_key(place, &ev, tx) {
            return true;
        }
        let script = state.views.scripts.keys(place);
        return script.iter().any(|keys| keys.press(state, &ev, tx));
    }
    let script = state.views.scripts.keys(place);
    script.iter().any(|keys| keys.press(state, &ev, tx))
        || keys::take(state, place, &ev, Hands::Agent, tx)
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
