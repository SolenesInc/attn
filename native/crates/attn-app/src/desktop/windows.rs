use std::sync::Arc;

use attn_protocol::{DesktopBringBackLeafMessage, DesktopPopOutLeafMessage, TileWindowFrame};
use parking_lot::Mutex;
use rune::{El, Tx, col};

use super::layout::{Direction, Frame, Node};
use crate::action::Action;
use crate::app_store::{AppStore, DeliverIf};
use crate::requests::Refused;
use crate::terminal::InputTrace;
use crate::{State, Update, UpdateIf};

/// The smallest window a tile pops out into, in points.
const MIN_WIDTH: f64 = 320.0;
const MIN_HEIGHT: f64 = 200.0;

pub(crate) fn toggle(state: &mut State, tx: &mut Tx) {
    let Some((desktop, leaf)) = state.window.acting(&state.facts) else {
        return;
    };
    let desktop = desktop.id.clone();
    toggle_leaf(state, &desktop, &leaf, tx);
}

pub(crate) fn toggle_leaf(state: &mut State, desktop: &str, leaf: &str, tx: &mut Tx) {
    if is_popped(state, desktop, leaf) {
        bring_back(state, desktop, leaf, tx);
    } else if pops_out(state, desktop, leaf) {
        pop_out(state, desktop, leaf, tx);
    }
}

pub(crate) fn pops_out(state: &State, desktop: &str, leaf: &str) -> bool {
    state
        .facts
        .desktops
        .iter()
        .find(|d| d.id == desktop)
        .and_then(attn_client::Desktop::tree)
        .is_some_and(|tree| {
            matches!(tree.find_leaf(leaf), Some(Node::Leaf(leaf)) if !crate::home::is_home_module(leaf))
        })
}

pub(crate) fn is_popped(state: &State, desktop: &str, leaf: &str) -> bool {
    state
        .facts
        .desktops
        .iter()
        .find(|d| d.id == desktop)
        .and_then(attn_client::Desktop::tree)
        .is_some_and(|tree| tree.popped().iter().any(|l| l.id == leaf))
}

/// The desktop and leaf a chat popped out from, while it is in a window of its own.
pub(crate) fn popped_chat(state: &State, session: &str) -> Option<(String, String)> {
    let desktop = (state.facts.desktops.iter())
        .find(|d| (d.panes.iter()).any(|p| p.is_chat() && p.session_id == session))?;
    let pane = (desktop.panes.iter()).find(|p| p.is_chat() && p.session_id == session)?;
    is_popped(state, &desktop.id, &pane.pane_id).then(|| (desktop.id.clone(), pane.pane_id.clone()))
}

fn pop_out(state: &mut State, desktop: &str, leaf: &str, tx: &mut Tx) {
    let Some(&[x, y, w, h]) = state.window.desk.rects.get(&format!("tile.{leaf}")) else {
        return;
    };
    let (left, top) = crate::frame::main_content_origin();
    let frame = TileWindowFrame {
        x: left + f64::from(x),
        y: top + f64::from(y),
        width: f64::from(w).max(MIN_WIDTH),
        height: f64::from(h).max(MIN_HEIGHT),
    };
    let (desktop_id, leaf_id) = (desktop.to_owned(), leaf.to_owned());
    state.act(
        |request_id| DesktopPopOutLeafMessage {
            request_id,
            desktop_id,
            leaf_id,
            frame,
            ..DesktopPopOutLeafMessage::new()
        },
        Refused::Prefixed("Could not pop the tile out"),
        |_, _, _| {},
        tx,
    );
}

pub(crate) fn bring_back(state: &mut State, desktop: &str, leaf: &str, tx: &mut Tx) {
    let (desktop_id, leaf_id) = (desktop.to_owned(), leaf.to_owned());
    state.act(
        |request_id| DesktopBringBackLeafMessage {
            request_id,
            desktop_id,
            leaf_id,
            ..DesktopBringBackLeafMessage::new()
        },
        Refused::Prefixed("Could not bring the tile back"),
        |_, _, _| {},
        tx,
    );
}

pub type Placement = Box<dyn Fn() -> Option<Frame> + Send>;

pub trait Opener: Send + Sync {
    fn open(&self, key: &str, frame: &Frame, setup: Setup) -> Box<dyn Opened>;
}

pub trait Opened {
    fn place(&self, frame: &Frame);
    fn pop_out(&self, frame: &Frame);
    fn focus(&self);
    fn hide(&self);
    fn update(&self, update: UpdateIf);
}

pub struct Setup {
    pub key: String,
    pub desktop: String,
    pub leaf: String,
    pub shared: Arc<AppStore>,
    pub terminals: crate::TerminalInbox,
    trace: Arc<Mutex<InputTrace>>,
    held: crate::terminal::HeldInput,
}

impl Setup {
    pub fn into_update(
        self,
        placement: Placement,
        terminals: crate::TerminalInbox,
        deliver: DeliverIf,
    ) -> Update {
        let Setup {
            key,
            desktop,
            leaf,
            shared,
            trace,
            held,
            ..
        } = self;
        let woken = deliver.clone();
        let wake: rune::Waker = Arc::new(move || woken(Box::new(|_, _| true)));
        shared.register_pop_out(key.clone(), desktop.clone(), leaf.clone(), deliver);
        Box::new(move |state: &mut State, tx: &mut Tx| {
            state.attach_shared(shared.clone());
            state.pictures.start(wake.clone());
            state.shared.start_artifact_feeds();
            state.scripts.set_waker(wake.clone());
            state.logos.start(wake);
            let (daemon, machine) = shared.links();
            let wall = shared.wall();
            state.terminals.trace.lock().started_at(wall.clone());
            state.wall = wall;
            state.terminals.links.home = daemon.clone();
            state.daemon = daemon;
            state.terminals.links.machine = machine;
            state.terminals.inbox = terminals;
            if let Some(debug_dir) = shared.debug_dir() {
                state.terminals.latency.log_to(&debug_dir);
                state.terminals.trace.lock().log_to(&debug_dir);
            }
            state.terminals.trace = trace;
            state.terminals.held = held;
            state.window.hold_keyboard(&desktop, &leaf);
            state.set_window_key(Some(key.clone()));
            state.window.tile = Some(TileWindow {
                key,
                desktop,
                leaf,
                placement,
                quitting: false,
                title: None,
            });
            crate::sync_tile_window_snapshot(state, tx);
            follow_title(state, tx);
            crate::follow_terminals(state, tx);
            crate::focus::sync_tile_keyboard(state, tx);
        })
    }
}

pub struct TileWindow {
    key: String,
    pub(crate) desktop: String,
    pub(crate) leaf: String,
    placement: Placement,
    quitting: bool,
    title: Option<String>,
}

impl TileWindow {
    pub(crate) fn key(&self) -> &str {
        &self.key
    }
}

pub fn tile_window_leaf(state: &State) -> Option<(String, String)> {
    let tile = state.window.tile.as_ref().filter(|t| !t.leaf.is_empty())?;
    Some((tile.desktop.clone(), tile.leaf.clone()))
}

fn changes(update: Update) -> UpdateIf {
    Box::new(move |state, tx| {
        update(state, tx);
        true
    })
}

fn park_tile_window(state: &mut State, tx: &mut Tx) {
    state.reset_ephemeral_window(tx);
    crate::garden::plan_editor::detach_all(state);
    crate::module::forget_screens(state);
    if let Some(tile) = &mut state.window.tile {
        state.shared.set_pop_out_target(&tile.key, None);
        tile.leaf.clear();
        tile.title = None;
    }
    crate::chat::follow(state, tx);
    let empty_vis = crate::visibility::SurfaceVisibility::of(state, tx);
    crate::browser::follow(state, &empty_vis, tx);
    crate::scripts::follow(state, tx.clock(), &empty_vis, tx);
    crate::follow_terminals(state, tx);
    crate::focus::sync_tile_keyboard(state, tx);
}

fn assign_tile_window(state: &mut State, desktop: String, leaf: String, tx: &mut Tx) {
    state.reset_ephemeral_window(tx);
    crate::module::forget_screens(state);
    state.window.hold_keyboard(&desktop, &leaf);
    if let Some(tile) = &mut state.window.tile {
        tile.desktop = desktop.clone();
        tile.leaf = leaf.clone();
        tile.title = None;
        state
            .shared
            .set_pop_out_target(&tile.key, Some((desktop, leaf)));
    }
    crate::take_shared_snapshot(state, tx);
    crate::follow_tile_window(state, tx);
}

/// The window's tile went to another desktop with its window, which keeps all it shows.
fn move_tile_window(state: &mut State, desktop: String, leaf: String, tx: &mut Tx) {
    state.window.hold_keyboard(&desktop, &leaf);
    if let Some(tile) = &mut state.window.tile {
        tile.desktop.clone_from(&desktop);
        tile.leaf.clone_from(&leaf);
        state
            .shared
            .set_pop_out_target(&tile.key, Some((desktop, leaf)));
    }
    crate::sync_tile_window_snapshot(state, tx);
    follow_title(state, tx);
    crate::follow_terminals(state, tx);
    crate::focus::sync_tile_keyboard(state, tx);
}

#[derive(Default)]
pub struct Pool {
    pub opener: Option<Arc<dyn Opener>>,
    pub main_hidden: bool,
    windows: Vec<Pooled>,
    opened: usize,
}

impl Pool {
    pub(crate) fn shows_a_window(&self) -> bool {
        self.windows.iter().any(|w| w.held.is_some() && !w.closed)
    }

    pub(crate) fn focus_window(&self, desktop: &str, leaf: &str, update: Update) -> bool {
        let Some(pooled) = self.window_for(desktop, leaf).filter(|p| !p.closed) else {
            return false;
        };
        pooled.window.update(changes(update));
        pooled.window.focus();
        true
    }

    fn window_for(&self, desktop: &str, leaf: &str) -> Option<&Pooled> {
        self.windows.iter().find(|p| {
            p.held
                .as_ref()
                .is_some_and(|h| h.desktop == desktop && h.leaf == leaf)
        })
    }
}

struct Pooled {
    key: String,
    held: Option<Held>,
    window: Box<dyn Opened>,
    closed: bool,
}

#[derive(Clone, PartialEq)]
struct Held {
    desktop: String,
    leaf: String,
    frame: Frame,
}

pub(crate) fn follow(state: &mut State, tiles_moved: bool) {
    if state.window.tile.is_some() {
        return;
    }
    let shared = state.shared.clone();
    let terminals = state.terminals.inbox.clone();
    let trace = state.terminals.trace.clone();
    let held_input = state.terminals.held.clone();
    let pool = &mut state.window.desk.windows;
    let Some(opener) = pool.opener.clone() else {
        return;
    };
    let desk = crate::connection::shows_desk(&state.facts);
    let home = crate::connection::shows_desktops(&state.facts.connection);
    let facts = &state.facts;
    let runs_here = |desktop: &attn_client::Desktop, leaf: &str| {
        desktop
            .panes
            .iter()
            .find(|p| p.pane_id == leaf)
            .and_then(|p| {
                facts
                    .sessions
                    .iter()
                    .find(|s| s.id.as_str() == p.session_id)
            })
            .is_some_and(|s| facts.machine.runs(s.host.as_deref()))
    };
    let wanted: Vec<Held> = facts
        .desktops
        .iter()
        .filter(|d| desk && d.profile_id.as_str() == facts.profiles.selected)
        .filter_map(|d| Some((d, d.tree()?)))
        .flat_map(|(d, tree)| {
            tree.popped()
                .into_iter()
                .filter(|leaf| home || runs_here(d, &leaf.id))
                .filter_map(|leaf| {
                    Some(Held {
                        desktop: d.id.clone(),
                        leaf: leaf.id.clone(),
                        frame: leaf.window?,
                    })
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let is_wanted =
        |desktop: &str, leaf: &str| (wanted.iter()).any(|w| w.desktop == desktop && w.leaf == leaf);
    let mut hidden_keys = Vec::new();
    for pooled in &mut pool.windows {
        if tiles_moved && let Some(held) = &mut pooled.held {
            let mut moved = false;
            for (from, to) in facts.moved_tiles.iter() {
                if from.desktop == held.desktop && from.tile == held.leaf {
                    held.desktop.clone_from(&to.desktop);
                    held.leaf.clone_from(&to.tile);
                    moved = true;
                }
            }
            if moved && is_wanted(&held.desktop, &held.leaf) {
                let (desktop, leaf) = (held.desktop.clone(), held.leaf.clone());
                pooled.window.update(changes(Box::new(move |state, tx| {
                    move_tile_window(state, desktop, leaf, tx);
                })));
            }
        }
        let gone = (pooled.held.as_ref()).is_some_and(|held| !is_wanted(&held.desktop, &held.leaf));
        if gone && !pooled.closed {
            pooled.window.hide();
        }
        if gone {
            hidden_keys.push(pooled.key.clone());
            pooled.window.update(changes(Box::new(park_tile_window)));
            pooled.held = None;
            pooled.closed = false;
        }
    }
    for want in wanted {
        let held = pool.windows.iter_mut().find(|p| {
            p.held
                .as_ref()
                .is_some_and(|h| h.desktop == want.desktop && h.leaf == want.leaf)
        });
        if let Some(pooled) = held {
            if !pooled.closed && pooled.held.as_ref().map(|h| h.frame) != Some(want.frame) {
                pooled.window.place(&want.frame);
                pooled.held = Some(want);
            }
            continue;
        }
        let (desktop, leaf) = (want.desktop.clone(), want.leaf.clone());
        match pool.windows.iter_mut().find(|p| p.held.is_none()) {
            Some(pooled) => {
                pooled.window.update(changes(Box::new(move |state, tx| {
                    assign_tile_window(state, desktop, leaf, tx);
                })));
                pooled.window.pop_out(&want.frame);
                pooled.held = Some(want);
            }
            None => {
                pool.opened += 1;
                let key = format!("tile-window-{}", pool.opened);
                let window = opener.open(
                    &key,
                    &want.frame,
                    Setup {
                        key: key.clone(),
                        desktop,
                        leaf,
                        shared: shared.clone(),
                        terminals: terminals.clone(),
                        trace: trace.clone(),
                        held: held_input.clone(),
                    },
                );
                pool.windows.push(Pooled {
                    key,
                    held: Some(want),
                    window,
                    closed: false,
                });
            }
        }
    }
    if pool.main_hidden && !pool.shows_a_window() {
        pool.main_hidden = false;
        crate::frame::open_main();
    }
    for key in hidden_keys {
        state.shared.remove_tile_focus(&key);
    }
}

fn forget(state: &mut State, key: &str) {
    state.shared.remove_tile_focus(key);
    let pool = &mut state.window.desk.windows;
    if let Some(pooled) = pool.windows.iter_mut().find(|p| p.key == key) {
        pooled.closed = true;
    }
    follow(state, false);
}

pub(crate) fn to_main(state: &State, update: Update) -> bool {
    if state.window.tile.is_none() {
        return false;
    }
    state.shared.to_main(update)
}

pub(crate) fn open_main_then(
    state: &State,
    run: impl FnOnce(&mut State, &mut Tx) + Send + 'static,
) {
    to_main(
        state,
        Box::new(move |state: &mut State, tx: &mut Tx| {
            state.window.desk.windows.main_hidden = false;
            crate::frame::open_main();
            run(state, tx);
        }),
    );
}

pub(crate) fn forward(state: &mut State, action: Action) -> bool {
    let Some(tile) = &state.window.tile else {
        return false;
    };
    let (desktop, leaf) = (tile.desktop.clone(), tile.leaf.clone());
    state
        .shared
        .to_main(Box::new(move |state: &mut State, tx: &mut Tx| {
            run_from(state, &desktop, &leaf, action, tx)
        }))
}

pub(crate) fn run_from(state: &mut State, desktop: &str, leaf: &str, action: Action, tx: &mut Tx) {
    use Action::*;
    match action {
        TilePopOut | SessionClose | TerminalClose => bring_back(state, desktop, leaf, tx),
        BrowserOpenTile => crate::browser::open_for_address(state, tx),
        BrowserReopenTab => {
            let keys = attn_client::TileKey {
                desktop: desktop.into(),
                tile: leaf.into(),
            };
            crate::browser::closed::reopen_last(state, Some(keys), tx);
        }
        TerminalSplitVertical => {
            super::actions::split_at(state, desktop, leaf, Direction::Vertical, tx)
        }
        TerminalSplitHorizontal => {
            super::actions::split_at(state, desktop, leaf, Direction::Horizontal, tx)
        }
        ShelfCarryLeft
        | ShelfCarryRight
        | ShelfSendToShelf
        | ShelfEqualizeStack
        | ArrangeToggle
        | MoveInStack { .. }
        | ResizeTile { .. }
        | Restack { .. }
        | AccordionStack {}
        | ShelfFewerTiles
        | ShelfMoreTiles
        | TerminalToggleZoom
        | TerminalToggleMaximize
        | TerminalFocusLeft
        | TerminalFocusRight
        | TerminalFocusUp
        | TerminalFocusDown
        | TerminalOpen => {}
        action => {
            let outcome = crate::shell::with_acting_tile(
                state,
                crate::shell::Holder {
                    desktop: desktop.into(),
                    pane: leaf.into(),
                },
                |state| crate::dispatch::run(state, action, tx),
            );
            if outcome == crate::dispatch::Outcome::Ran {
                crate::frame::raise_main();
            }
        }
    }
}

pub(crate) fn view(state: &State, cx: &mut rune::Cx<State>) -> El {
    cx.controls_preserve_focus_on_press();
    cx.labelled_buttons_keep_text();
    cx.no_focus_rescue();
    crate::told_whether_read_aloud(state, cx);
    let t = crate::colors(&state.facts.settings, cx.system_dark()).ui;
    (state.scripts).draw_in(&crate::color_scheme(&state.facts.settings));
    (state.scripts).show_card(super::header_pop::Marked::of(state).on_module_rows());
    cx.zoom(crate::settings::text_scale(&state.facts.settings));
    let shown = state.window.tile.as_ref().and_then(|tile| {
        let desktop = state.facts.desktops.iter().find(|d| d.id == tile.desktop)?;
        let tree = desktop.tree()?;
        let Some(Node::Leaf(leaf)) = tree.find_leaf(&tile.leaf) else {
            return None;
        };
        Some(super::view::lone(
            state,
            desktop,
            leaf,
            &t,
            (cx.env().scale, cx.is_reduced_motion()),
            cx.chrome_insets().leading,
        ))
    });
    let root = col()
        .key("window")
        .w_full()
        .h_full()
        .fill(t.bg_app)
        .on_window_focus(|state: &mut State, focused, tx| {
            crate::terminal::window_focused(state, focused, tx);
            if focused {
                crate::browser::window_focused(state);
            }
            state.scripts.window_focused(focused);
        })
        .on_focus_within_change(|state: &mut State, focused, tx: &mut Tx| {
            state.window.control_focused = focused;
            crate::browser::sync_focus(state, tx);
        })
        .on_paste_content(crate::keys::on_paste)
        .on_layout(|state: &mut State, [_, _, w, _]: [f32; 4]| {
            if state.notebook.window_w != w {
                state.notebook.window_w = w;
                state.notebook.revision += 1;
            }
        })
        .children(shown)
        .children(super::header_pop::words_anchor(state));
    let mut layers: Vec<El> = crate::module::fill::layer(state, cx, &t)
        .into_iter()
        .collect();
    crate::garden::overlay(state, &t, &mut layers);
    crate::machines::overlay(state, &t, &mut layers);
    crate::settings::route_overlay(state, &t, cx.env().scale, &mut layers);
    crate::chat::overlays(state, &t, &mut layers);
    if state.window.layer() == Some(crate::shell::Layer::RemoveBot) {
        layers.extend(crate::sidebar::bots::remove_confirmation(state, &t));
    }
    layers.extend(crate::home::pull_requests::merge_confirmation(state, &t));
    layers.extend(crate::module::confirmation(state, &t));
    layers.extend(crate::notebook::boards::delete_confirmation(state, &t));
    if super::shows_card_in_tile_window(state) {
        layers.extend(super::header_popover(state, &t));
    }
    layers.extend(crate::module::popovers(state, &t));
    layers.extend(crate::sidebar::snooze::view(state, cx, &t));
    layers.extend(crate::harness_menu::view(state, cx, &t));
    layers.extend(crate::sidebar::rename::view(state, cx, &t));
    layers.extend(crate::shell::chrome_overlays(state, &t));
    crate::markdown::with_image_preview(root, layers, state, cx, &t)
        .children(crate::hints::words_layers(state, &t))
        .children(crate::markdown::annotating::layers(state, cx, &t))
        .children(crate::markdown::sending::layers(state, cx, &t))
        .children(crate::notebook::refine_menus(state, &t))
        .children(crate::references::copied_layers(
            state,
            cx.is_reduced_motion(),
            &t,
        ))
        .children(crate::context_menu::layers(state, &t))
}

pub(crate) fn follow_title(state: &mut State, tx: &mut Tx) {
    let Some(tile) = &state.window.tile else {
        return;
    };
    let title = state
        .facts
        .desktops
        .iter()
        .find(|d| d.id == tile.desktop)
        .and_then(|d| {
            let tree = d.tree()?;
            match tree.find_leaf(&tile.leaf)? {
                Node::Leaf(leaf) => Some(super::view::leaf_title(
                    d,
                    &state.facts.sessions,
                    &state.facts.harnesses,
                    &state.facts.tile_contents,
                    (&state.facts.modules, &state.facts.bots),
                    crate::garden::seeds(state),
                    (
                        Some(&state.window.profile.garden),
                        Some(&state.notebook),
                        Some(&state.shared),
                    ),
                    leaf,
                )),
                Node::Split(_) => None,
            }
        });
    if let Some(tile) = &mut state.window.tile
        && let Some(title) = title
        && tile.title.as_ref() != Some(&title)
    {
        tx.set_title(title.clone());
        tile.title = Some(title);
    }
}

pub(crate) fn on_focus(state: &mut State, focused: bool, _: &mut Tx) {
    if !focused {
        report_frame(state);
    }
    if let Some(tile) = &state.window.tile {
        state.shared.set_tile_focus(&tile.key, focused);
    }
}

fn report_frame(state: &State) {
    let Some(tile) = &state.window.tile else {
        return;
    };
    let Some(frame) = (tile.placement)() else {
        return;
    };
    let kept = state
        .facts
        .desktops
        .iter()
        .find(|d| d.id == tile.desktop)
        .and_then(attn_client::Desktop::tree)
        .and_then(|tree| tree.popped().iter().find(|l| l.id == tile.leaf)?.window);
    if kept.is_none() || kept == Some(frame) {
        return;
    }
    let _ = state.daemon.send(&DesktopPopOutLeafMessage {
        request_id: super::request_id(),
        desktop_id: tile.desktop.clone(),
        leaf_id: tile.leaf.clone(),
        frame: TileWindowFrame {
            x: frame.x,
            y: frame.y,
            width: frame.width,
            height: frame.height,
        },
        ..DesktopPopOutLeafMessage::new()
    });
}

pub fn on_quit(state: &mut State, tx: &mut Tx) {
    report_frame(state);
    crate::places::quit(state, tx);
    if let Some(tile) = &mut state.window.tile {
        tile.quitting = true;
    }
}

pub fn on_close(state: &mut State, tx: &mut Tx) {
    crate::places::quit(state, tx);
    let Some(tile) = &state.window.tile else {
        return;
    };
    if tile.quitting {
        return;
    }
    let (key, desktop, leaf) = (tile.key.clone(), tile.desktop.clone(), tile.leaf.clone());
    state
        .shared
        .to_main(Box::new(move |state: &mut State, tx: &mut Tx| {
            forget(state, &key);
            bring_back_or_reopen(state, &desktop, &leaf, &key, tx);
        }));
}

fn bring_back_or_reopen(state: &mut State, desktop: &str, leaf: &str, key: &str, tx: &mut Tx) {
    let (desktop_id, leaf_id, key) = (desktop.to_owned(), leaf.to_owned(), key.to_owned());
    state.ask(
        |request_id| DesktopBringBackLeafMessage {
            request_id,
            desktop_id,
            leaf_id,
            ..DesktopBringBackLeafMessage::new()
        },
        move |state: &mut State, answer, tx: &mut Tx| {
            let Err(reason) = answer.outcome() else {
                return;
            };
            state
                .window
                .notify(format!("Could not bring the tile back: {reason}"), tx);
            let pool = &mut state.window.desk.windows;
            if let Some(pooled) = pool.windows.iter_mut().find(|p| p.key == key) {
                pooled.closed = false;
                if let Some(held) = &pooled.held {
                    pooled.window.place(&held.frame);
                }
            }
        },
        tx,
    );
}
