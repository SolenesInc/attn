use std::sync::Arc;

use attn_client::{Desktop, Facts, TileKey};
use attn_protocol::{DesktopDockTileMessage, DesktopUpdateTileMessage};
use attn_ui::Tokens;
use attn_ui::blocks::{Sheet, Stack};
use attn_ui::system::{Button, Look, Size, Type, words};
use rune::{El, Tx, col};

use super::Shown;
use crate::State;
use crate::app_store::AppStore;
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
pub(crate) struct Kept {
    of: Arc<Vec<Desktop>>,
    profile: String,
}

impl Kept {
    pub(crate) fn matches(&self, facts: &Facts) -> bool {
        Arc::ptr_eq(&self.of, &facts.desktops) && self.profile == facts.profiles.selected
    }
}

pub(super) fn keep(state: &mut State) -> bool {
    let facts = &state.facts;
    let mut shared = state.shared.artifacts.lock().unwrap();
    if shared.kept.matches(facts) {
        return false;
    }
    let wanted: Vec<(TileKey, String)> = tiles_of(facts).collect();
    shared.kept = Kept {
        of: facts.desktops.clone(),
        profile: facts.profiles.selected.clone(),
    };
    let before = shared.tiles.len();
    shared.tiles.retain(|key, shown| {
        (wanted.iter())
            .any(|(k, link)| k == key && super::link(link).is_some_and(|(id, _)| id == shown.id))
    });
    let mut changed = shared.tiles.len() != before;
    for (key, link) in wanted {
        let Some((id, at)) = super::link(&link) else {
            continue;
        };
        shared.tiles.entry(key).or_insert_with(|| {
            changed = true;
            Shown {
                state: at,
                ..Shown::new(id)
            }
        });
    }
    if changed {
        shared.revision += 1;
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

pub(crate) fn page_url(state: &State, key: &TileKey, link: &str) -> Option<String> {
    let shared = state.shared.artifacts.lock().unwrap();
    match shared.tiles.get(key) {
        Some(shown) => Some(shown.url()),
        None => super::link(link).map(|(id, at)| super::page_url(&id, None, at.as_deref())),
    }
}

pub(crate) fn reads(state: &State) -> (u64, usize) {
    (
        state.shared.artifact_revision(),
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
                edge: attn_protocol::LayoutDockEdge::Right,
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
            super::with_shown_mut(state, &PageId::Tile(page.clone()), |shown| {
                shown.state = at;
                shown.pinned = None;
                shown.at_latest = None;
            });
            crate::browser::show_page(state, &page, tx);
        },
        tx,
    );
}

fn acting_page(state: &State) -> Option<PageId> {
    let (desktop, leaf) = state.window.acting(&state.facts)?;
    let key = TileKey {
        desktop: desktop.id.clone(),
        tile: leaf,
    };
    let exists = state
        .shared
        .artifacts
        .lock()
        .unwrap()
        .tiles
        .contains_key(&key);
    exists.then_some(PageId::Tile(key))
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

pub(crate) fn title(shared: Option<&AppStore>, link: &str) -> String {
    let Some((id, _)) = super::link(link) else {
        return link.to_owned();
    };
    shared
        .and_then(|shared| shared.artifact_name(&id))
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
    let name = title(Some(&state.shared), link);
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
            .on_press(move |state: &mut State, tx: &mut Tx| {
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
        .items_center()
        .justify_center()
        .child(
            Stack::loose()
                .items_center()
                .child(said)
                .children(button.map(El::from)),
        )
}
