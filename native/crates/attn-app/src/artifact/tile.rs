use std::sync::Arc;

use attn_client::{Desktop, Facts, TileKey};
use attn_protocol::{DesktopDockTileMessage, DesktopUpdateTileMessage};
use attn_ui::Tokens;
use attn_ui::blocks::{Sheet, Stack};
use attn_ui::system::{Button, Look, Size, Type, words};
use rune::{El, Tx, col};

use super::Shown;
use crate::State;
use crate::browser::PageId;
use crate::desktop::layout::LeafKind;
use crate::requests::Refused;

pub(crate) const KIND: &str = "artifact";

pub(crate) fn tile_id(id: &str) -> String {
    format!("tile-artifact-{id}")
}

fn link_of(id: &str, at: Option<&str>) -> String {
    format!("attn://artifact/{id}{}", super::fragment(at))
}

#[derive(Default)]
pub(super) struct Kept {
    of: Arc<Vec<Desktop>>,
    profile: String,
    leaf: Option<(String, String)>,
}

pub(super) fn keep(state: &mut State) -> bool {
    let mut changed = sync_shared(state);
    let window = state.window.tile.is_some();
    let leaf = crate::desktop::tile_window_leaf(state);
    let facts = &state.facts;
    let artifacts = &mut state.window.artifacts;
    let kept = &artifacts.kept;
    if Arc::ptr_eq(&kept.of, &facts.desktops)
        && kept.profile == facts.profiles.selected
        && kept.leaf == leaf
    {
        return changed;
    }
    let wanted: Vec<(TileKey, String)> = tiles_of(facts)
        .filter(|(key, _)| {
            !window || leaf.as_ref() == Some(&(key.desktop.clone(), key.tile.clone()))
        })
        .collect();
    artifacts.kept = Kept {
        of: facts.desktops.clone(),
        profile: facts.profiles.selected.clone(),
        leaf,
    };
    let before = artifacts.tiles.len();
    artifacts.tiles.retain(|key, shown| {
        (wanted.iter())
            .any(|(k, link)| k == key && super::link(link).is_some_and(|(id, _)| id == shown.id))
    });
    changed |= artifacts.tiles.len() != before;
    for (key, link) in wanted {
        let Some((id, at)) = super::link(&link) else {
            continue;
        };
        if window && let Some(handed) = state.shared.take_artifact_for_window(&key) {
            artifacts.tiles.insert(key, handed);
            changed = true;
            continue;
        }
        artifacts.tiles.entry(key).or_insert_with(|| {
            changed = true;
            Shown {
                state: at,
                ..Shown::new(id)
            }
        });
    }
    if changed {
        artifacts.revision += 1;
    }
    changed
}

pub(crate) fn sync_shared(state: &mut State) -> bool {
    if state.window.tile.is_some() {
        let Some((desktop, tile)) = crate::desktop::tile_window_leaf(state) else {
            return false;
        };
        let key = TileKey { desktop, tile };
        let Some(handed) = state.shared.take_artifact_for_window(&key) else {
            return false;
        };
        state.window.artifacts.tiles.insert(key, handed);
        state.window.artifacts.revision += 1;
        return true;
    }
    let updates = state.shared.take_artifact_updates_for_main();
    if updates.comments.is_empty() && updates.pinned.is_empty() {
        return false;
    }
    let mut changed = false;
    for (key, id, settled) in updates.comments {
        let holder = super::Holder::Tile(key);
        if let Some(shown) = super::held_mut(state, &holder, &id) {
            shown.comments = settled;
            changed = true;
        }
    }
    for (key, version) in updates.pinned {
        if let Some(shown) = super::shown_mut(state, &PageId::Tile(key)) {
            shown.pinned = Some(version);
            changed = true;
        }
    }
    changed
}

fn tiles_of(facts: &Facts) -> impl Iterator<Item = (TileKey, String)> + '_ {
    (facts.desktops.iter())
        .filter(|d| d.profile_id == facts.profiles.selected)
        .flat_map(|desktop| {
            (desktop.leaves().into_iter())
                .filter_map(|leaf| match &leaf.kind {
                    LeafKind::Tile {
                        kind,
                        params: Some(link),
                        ..
                    } if kind == KIND => Some((
                        TileKey {
                            desktop: desktop.id.clone(),
                            tile: leaf.id.clone(),
                        },
                        link.clone(),
                    )),
                    _ => None,
                })
                .collect::<Vec<_>>()
        })
}

pub(super) fn shown_ids(state: &State) -> impl Iterator<Item = String> + '_ {
    state
        .window
        .artifacts
        .tiles
        .values()
        .map(|shown| shown.id.clone())
}

pub(crate) fn page_url(state: &State, key: &TileKey, link: &str) -> Option<String> {
    match state.window.artifacts.tiles.get(key) {
        Some(shown) => Some(shown.url()),
        None => super::link(link).map(|(id, at)| super::page_url(&id, None, at.as_deref())),
    }
}

pub(crate) fn reads(state: &State) -> (u64, usize) {
    (
        state.window.artifacts.revision,
        Arc::as_ptr(&state.keymap) as usize,
    )
}

pub(crate) fn open_beside(
    state: &mut State,
    desktop: String,
    leaf: Option<String>,
    id: String,
    at: Option<String>,
    tx: &mut Tx,
) {
    if !super::on(state, tx) {
        return;
    }
    if !crate::browser::hosts_pages() {
        return super::open_in_browser(state, &id, at.as_deref(), tx);
    }
    if state.window.tile.is_some() {
        let open =
            move |state: &mut State, tx: &mut Tx| open_beside(state, desktop, leaf, id, at, tx);
        crate::desktop::to_main(state, Box::new(open));
        crate::frame::raise_main();
        return;
    }
    let page = TileKey {
        desktop: desktop.clone(),
        tile: tile_id(&id),
    };
    let link = link_of(&id, at.as_deref());
    let refused = Refused::Prefixed("Could not open the artifact");
    if !crate::browser::has_tile_of(state, &page, KIND) {
        let tile_id = page.tile.clone();
        state.act(
            |request_id| DesktopDockTileMessage {
                request_id,
                desktop_id: desktop,
                tile_id,
                tile_kind: KIND.into(),
                tile_params: Some(link),
                anchor_id: leaf,
                edge: "right".into(),
                ..DesktopDockTileMessage::new()
            },
            refused,
            move |state, _, tx| crate::browser::show_page(state, &page, tx),
            tx,
        );
        return;
    }
    let tile_id = page.tile.clone();
    state.act(
        |request_id| DesktopUpdateTileMessage {
            request_id,
            desktop_id: desktop,
            tile_id,
            tile_params: Some(link),
            ..DesktopUpdateTileMessage::new()
        },
        refused,
        move |state, _, tx| {
            if let Some(shown) = super::shown_mut(state, &PageId::Tile(page.clone())) {
                shown.state = at;
                shown.pinned = None;
                shown.at_latest = None;
            }
            crate::browser::show_page(state, &page, tx);
        },
        tx,
    );
}

pub(crate) fn hand_to_window(state: &mut State, desktop: &str, leaf: &str) {
    let key = TileKey {
        desktop: desktop.to_owned(),
        tile: leaf.to_owned(),
    };
    let Some(shown) = state.window.artifacts.tiles.get_mut(&key) else {
        return;
    };
    let handed = Shown {
        id: shown.id.clone(),
        state: shown.state.clone(),
        pinned: shown.pinned,
        at_latest: shown.at_latest,
        comments: shown.comments.take_settled().unwrap_or_default(),
    };
    state.shared.stage_artifact_for_window(key, handed);
}

pub(crate) fn hand_to_main(state: &mut State) {
    let Some((desktop, tile)) = crate::desktop::tile_window_leaf(state) else {
        return;
    };
    let key = TileKey { desktop, tile };
    let Some(shown) = state.window.artifacts.tiles.get_mut(&key) else {
        return;
    };
    let Some(comments) = shown.comments.take_settled() else {
        return;
    };
    let id = shown.id.clone();
    state
        .shared
        .stage_artifact_comments_for_main(key, id, comments);
}

fn acting_page(state: &State) -> Option<PageId> {
    let (desktop, leaf) = state.window.acting(&state.facts)?;
    let key = TileKey {
        desktop: desktop.id.clone(),
        tile: leaf,
    };
    (state.window.artifacts.tiles.contains_key(&key)).then_some(PageId::Tile(key))
}

pub(crate) fn key(state: &mut State, action: &crate::action::Action, tx: &mut Tx) -> bool {
    let Some(page) = acting_page(state) else {
        return false;
    };
    match action {
        crate::action::Action::NotebookComment => super::comments::toggle(state, &page, tx),
        action if crate::keymap::page_key(action) == Some(crate::keymap::PageKey::Reload) => {
            super::load_offered(state, &page)
        }
        _ => false,
    }
}

pub(crate) fn title(feeds: Option<&super::feeds::Feeds>, link: &str) -> String {
    let Some((id, _)) = super::link(link) else {
        return link.to_owned();
    };
    (feeds.and_then(|feeds| feeds.of(&id)))
        .and_then(|feed| feed.name.clone())
        .unwrap_or(id)
}

pub(crate) fn body(state: &State, desktop: &str, leaf: &str, link: &str, t: &Tokens) -> El {
    let key = TileKey {
        desktop: desktop.to_owned(),
        tile: leaf.to_owned(),
    };
    let page = PageId::Tile(key.clone());
    if !crate::browser::hosts_pages() {
        return elsewhere(&page, link, t);
    }
    let name = title(Some(&state.window.artifacts.feeds), link);
    let sheet = Sheet::new(super::key(&page, "sheet"), name)
        .headless()
        .drawing(crate::browser::page_slot(crate::browser::page_key(&key)));
    let sheet = match super::comments::view(state, &page, t) {
        Some(comments) => sheet.footer(comments),
        None => sheet,
    };
    let sheet = match super::bar::view(state, &page, t) {
        Some(bar) => sheet.footer(bar),
        None => sheet,
    };
    sheet.build(t)
}

fn elsewhere(page: &PageId, link: &str, t: &Tokens) -> El {
    let opened = super::link(link);
    let button = opened.map(|(id, at)| {
        Button::new("Open in browser")
            .size(Size::Compact)
            .look(Look::Quiet)
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                super::open_in_browser(state, &id, at.as_deref(), tx)
            })
            .build(t)
            .key(super::key(page, "open-in-browser"))
    });
    let said = words(
        "Artifacts open in your browser on this platform".to_owned(),
        Type::Body,
        t.text_secondary,
    )
    .key(super::key(page, "elsewhere"));
    col()
        .w_full()
        .h_full()
        .center()
        .child(Stack::loose().child(said).children(button.map(El::from)))
}
