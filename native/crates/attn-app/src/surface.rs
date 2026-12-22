use attn_client::{Facts, TileKey};
use attn_protocol::{SurfaceActionMessage, SurfaceActionResultEvent};
use attn_tile::Data;
use rune::{El, Tx, col};

use crate::State;
use crate::setting;

pub(crate) const KIND: &str = "surface";
pub(crate) const OWNER: &str = attn_client::MODULE_SURFACES;
pub(crate) const ENABLED: &str = "surfaces_enabled";

pub(crate) fn enabled(facts: &Facts) -> bool {
    setting::on(&facts.settings, ENABLED)
}

pub(crate) fn is_id(text: &str) -> bool {
    text.strip_prefix("sf-").is_some_and(|body| {
        !body.is_empty()
            && body
                .bytes()
                .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
    })
}

pub(crate) fn link(href: &str) -> Option<String> {
    let rest = href.trim().strip_prefix("attn://surface/")?;
    let id = rest.split_once('#').map_or(rest, |(id, _)| id);
    is_id(id).then(|| id.to_owned())
}

pub(crate) fn parse_params(params: &str) -> Option<(String, Option<String>, Option<String>)> {
    let v: serde_json::Value = serde_json::from_str(params).ok()?;
    let id = v.get("surface")?.as_str()?.to_owned();
    let title = v.get("title").and_then(|t| t.as_str()).map(str::to_owned);
    let host = v.get("host").and_then(|h| h.as_str()).map(str::to_owned);
    Some((id, title, host))
}

pub(crate) fn tile_title(params: &str) -> String {
    match parse_params(params) {
        Some((_, Some(title), _)) if !title.is_empty() => title,
        Some((id, _, _)) => id,
        None => "Surface".to_owned(),
    }
}

fn meta_str<'a>(facts: &'a Facts, id: &str, field: &str) -> Option<&'a str> {
    let attn_client::ModuleData::Map(surfaces) = facts.module_data.get(OWNER)?.as_ref() else {
        return None;
    };
    let attn_client::ModuleData::Map(surface) = surfaces.get(id)?.as_ref() else {
        return None;
    };
    let attn_client::ModuleData::Value(serde_json::Value::String(value)) =
        surface.get(field)?.as_ref()
    else {
        return None;
    };
    (!value.is_empty()).then_some(value.as_str())
}

pub(crate) fn host_of(facts: &Facts, id: &str) -> Option<String> {
    meta_str(facts, id, "host").map(str::to_owned).or_else(|| {
        tiles(facts).find_map(|(_, params)| {
            let (surface, _, host) = parse_params(params)?;
            (surface == id)
                .then_some(host)
                .flatten()
                .filter(|h| !h.is_empty())
        })
    })
}

pub(crate) fn title_of(facts: &Facts, id: &str) -> Option<String> {
    meta_str(facts, id, "title").map(str::to_owned).or_else(|| {
        tiles(facts).find_map(|(_, params)| {
            let (surface, title, _) = parse_params(params)?;
            (surface == id)
                .then_some(title)
                .flatten()
                .filter(|t| !t.is_empty())
        })
    })
}

pub(crate) fn tile_body(
    state: &State,
    desktop: &str,
    leaf: &str,
    params: &str,
    t: &attn_ui::Tokens,
) -> El {
    if !enabled(&state.facts) {
        return missing(leaf, format!("Surfaces show while {ENABLED} is on"), t);
    }
    let Some((id, _, host)) = parse_params(params) else {
        return missing(leaf, "This surface tile names no surface".to_owned(), t);
    };
    let key = TileKey {
        desktop: desktop.to_owned(),
        tile: leaf.to_owned(),
    };
    let host = host
        .filter(|h| !h.is_empty())
        .or_else(|| host_of(&state.facts, &id));
    let pictures = state.pictures.of(host.as_deref());
    let drawn = state
        .views
        .scripts
        .draw_surface_screen(&key, leaf, OWNER, &id, Some(&pictures), t.dark)
        .fill(t.bg_tile);
    crate::module::escape_order(drawn, key, true)
}

pub(crate) fn panel_body(state: &State, place: &TileKey, id: &str, t: &attn_ui::Tokens) -> El {
    if !enabled(&state.facts) {
        return missing(
            &place.tile,
            format!("Surfaces show while {ENABLED} is on"),
            t,
        );
    }
    let host = host_of(&state.facts, id);
    let pictures = state.pictures.of(host.as_deref());
    state
        .views
        .scripts
        .draw_surface_screen(place, &place.tile, OWNER, id, Some(&pictures), t.dark)
}

pub(crate) fn tile_images_key(state: &State) -> u64 {
    use std::hash::{Hash, Hasher};
    if !enabled(&state.facts) {
        return 0;
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for (key, params) in tiles(&state.facts) {
        let host = parse_params(params).and_then(|(id, _, host)| {
            host.filter(|h| !h.is_empty())
                .or_else(|| host_of(&state.facts, &id))
        });
        key.tile.hash(&mut hasher);
        host.hash(&mut hasher);
    }
    for (key, id) in crate::asks::panel::surface_tabs(state) {
        let host = host_of(&state.facts, &id);
        key.tile.hash(&mut hasher);
        host.hash(&mut hasher);
    }
    hasher.finish()
}

pub(crate) fn tile_images(state: &State) -> Vec<(String, Option<String>, String)> {
    if !enabled(&state.facts) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (key, params) in tiles(&state.facts) {
        let host = parse_params(params).and_then(|(id, _, host)| {
            host.filter(|h| !h.is_empty())
                .or_else(|| host_of(&state.facts, &id))
        });
        for (path, _) in state.views.scripts.pictures(&key) {
            out.push((key.tile.clone(), host.clone(), path));
        }
    }
    for (key, id) in crate::asks::panel::surface_tabs(state) {
        let host = host_of(&state.facts, &id);
        for (path, _) in state.views.scripts.pictures(&key) {
            out.push((key.tile.clone(), host.clone(), path));
        }
    }
    out
}

fn missing(leaf: &str, why: String, t: &attn_ui::Tokens) -> El {
    col()
        .key(format!("surface.{leaf}.missing"))
        .w_full()
        .grow(1.0)
        .center()
        .child(attn_ui::system::words(
            why,
            attn_ui::system::Type::Small,
            t.text_muted,
        ))
}

pub(crate) fn tiles(facts: &Facts) -> impl Iterator<Item = (TileKey, &str)> + '_ {
    let on = enabled(facts);
    let selected = &facts.profiles.selected;
    facts
        .desktops
        .iter()
        .filter(move |d| {
            on && (selected.is_empty() || d.profile_id.is_empty() || d.profile_id == *selected)
        })
        .flat_map(|d| d.leaves().into_iter().map(move |leaf| (d, leaf)))
        .filter_map(|(d, leaf)| {
            let (kind, params) = leaf.tile()?;
            (kind == KIND).then(|| {
                (
                    TileKey {
                        desktop: d.id.clone(),
                        tile: leaf.id.clone(),
                    },
                    params,
                )
            })
        })
}

pub(crate) fn has_tile(state: &State, place: &TileKey) -> bool {
    tiles(&state.facts).any(|(key, _)| key == *place)
        || crate::asks::panel::surface_places(state).contains(place)
}

pub(crate) fn held(state: &State) -> Option<String> {
    if !state.window.tiles_in_front() || !enabled(&state.facts) {
        return None;
    }
    let holder = state.window.keyboard.as_ref()?;
    tiles(&state.facts)
        .find(|(key, _)| key.desktop == holder.desktop && key.tile == holder.pane)
        .map(|(key, _)| key.tile)
}

pub(crate) fn act(
    state: &mut State,
    place: &TileKey,
    command: String,
    args: &Data,
    mut outcome: attn_tile::Outcome,
    tx: &mut Tx,
) {
    let args_val = crate::view::value_of(args);
    let obj = match args_val {
        serde_json::Value::Object(map) => map,
        _ => serde_json::Map::new(),
    };
    let surface = obj
        .get("surface")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_owned();
    let node_id = obj
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_owned();
    let profile_id = state.facts.profiles.selected.clone();
    let run_id = state.next_request_id();
    outcome.run(&run_id);
    let map: std::collections::BTreeMap<String, serde_json::Value> = obj.into_iter().collect();
    let place = place.clone();
    state.ask(
        |request_id| SurfaceActionMessage {
            action: command,
            args: Some(map),
            node_id,
            profile_id,
            request_id: Some(request_id),
            run_id,
            surface,
            ..SurfaceActionMessage::new()
        },
        move |state, answer, tx| {
            match answer.parse::<SurfaceActionResultEvent>() {
                Some(SurfaceActionResultEvent {
                    success: true,
                    outcome: Some(ref out),
                    reason,
                    ..
                }) => match out.as_str() {
                    "ok" => outcome.ok(),
                    "refused" => outcome.refused(reason.unwrap_or_default()),
                    _ => outcome.unknown(reason),
                },
                Some(SurfaceActionResultEvent {
                    success: true,
                    outcome: None,
                    ..
                }) => outcome.ok(),
                Some(SurfaceActionResultEvent {
                    success: false,
                    error,
                    ..
                }) => outcome.refused(error.unwrap_or_default()),
                _ => drop(outcome),
            }
            crate::focus::apply_pending_script_focus(state, &place, tx);
        },
        tx,
    );
}

pub(crate) fn open_beside(state: &mut State, anchor: Option<&TileKey>, id: String, tx: &mut Tx) {
    if !enabled(&state.facts) {
        state.window.notify(
            "Surfaces are off: turn on surfaces_enabled in Settings".to_owned(),
            tx,
        );
        return;
    }
    let desktop = anchor
        .map(|t| t.desktop.clone())
        .or_else(|| state.facts.current_desktop().map(|d| d.id.clone()));
    let Some(desktop_id) = desktop else {
        return;
    };
    let shown = (state.facts.desktops.iter())
        .find(|d| d.id == desktop_id)
        .and_then(|d| {
            d.leaves().into_iter().find(|leaf| {
                leaf.tile().is_some_and(|(k, p)| {
                    k == KIND && parse_params(p).is_some_and(|(s, ..)| s == id)
                })
            })
        })
        .map(|leaf| leaf.id.clone());
    let params = serde_json::json!({ "surface": id }).to_string();
    let docked = crate::desktop::Docked {
        desktop: desktop_id,
        anchor: None,
        tile: format!("tile-surface-{id}"),
        kind: KIND,
        params,
        refused: "Could not open the surface",
    };
    crate::desktop::show_or_dock(state, shown, docked, tx);
}
