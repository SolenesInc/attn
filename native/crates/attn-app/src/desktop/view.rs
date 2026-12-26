use attn_client::{Desktop, Pane};
use attn_protocol::Session;
use attn_protocol::session_id::short;
use attn_term::mouse;
use attn_ui::Tokens;
use attn_ui::blocks::{HeaderPiece, Settling, SettlingChip, Shelf, Tabs, TileHeader};
use attn_ui::colors::TerminalColors;
use attn_ui::system::{Button as SystemButton, IconSize, Look, Size, icon_button};
use rune::{Drag, El, Mods, PointerButton, Tx, col, el, memo};

use super::Area;
use super::fit::{Level, Piece, Row, Widths, fit};
use super::header_pop::What;
use super::layout::{Direction, Leaf, LeafKind, Node};
use crate::State;
use crate::browser::Step;
use crate::files::place::From;
use crate::shell::Holder;
use crate::sidebar::queue;
use crate::terminal::{Release, Terminals, accelerator};
use crate::tile_kinds::TileKind;

/// The tile area's element.
pub(super) const TILES: &str = "tiles";
/// The strip over the line between two tiles that drags it.
pub(super) const DIVIDER_PX: f32 = 9.0;
/// The rows a terminal keeps clear under the notices over it: three whole rows, main's at the
/// smallest window with the largest text, and the one the band's foot may cut.
const ROWS_UNDER_NOTICES: f32 = 4.0;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Settle {
    Counting(String),
    Held,
    Kept,
    Frozen,
}

impl Settle {
    fn of(session: &attn_protocol::Session, facts: &attn_client::Facts) -> Option<Settle> {
        let counts = session
            .auto_settle_fires_at
            .as_deref()
            .is_some_and(|at| !at.is_empty())
            || session.auto_settle_held == Some(true);
        if crate::outpost::offline(session, facts) {
            return counts.then_some(Settle::Frozen);
        }
        match &session.auto_settle_fires_at {
            Some(at) if !at.is_empty() => Some(Settle::Counting(at.clone())),
            _ if session.auto_settle_held == Some(true) => Some(Settle::Held),
            _ if session.auto_settle_dismiss_armed == Some(true) => Some(Settle::Kept),
            _ => None,
        }
    }
}

pub(crate) fn area(state: &State, t: &Tokens, scale: f32, reduced: bool) -> El {
    let facts = &state.facts;
    let desk = &state.window.desk;
    let desktop = facts.current_desktop();
    let holder = state.window.keyboard.clone();
    let composing = state.window.keyboard_terminal(facts).and_then(|id| {
        let terminals = &state.terminals;
        let font = terminals
            .cell_font(&id)
            .map(|(size, h)| [size, h].map(f32::to_bits));
        Some((terminals.preedit(&id)?.to_owned(), font))
    });
    let row_state = desktop.map(|d| desk.row(&d.id));
    let area_bits = desk
        .area()
        .map(|a| [a.w, a.h, a.px_per_col].map(f32::to_bits));
    let dragging = desk
        .drag
        .as_ref()
        .and_then(|d| d.dragging())
        .map(str::to_owned);
    let keep = header_keys(state).keep;
    let headers = desktop.map_or_else(Vec::new, |d| {
        agent_headers(d, facts, desk, keep.as_deref(), 0.0)
    });
    let focus_style = super::FocusStyle::chosen();
    let tile_look = super::TileLook::chosen();
    let arranging = super::arrange::open(state);
    let nudged = super::nudge::shown(desk, reduced);
    let still = reduced || !crate::visibility::tiles_show(state, true);
    let reads = (
        (
            version(&facts.desktops),
            version(&facts.profiles),
            version(&facts.settings),
            version(&facts.harnesses),
        ),
        (holder.clone(), state.window.control_focused),
        desk.shown_row.clone(),
        composing,
        state.terminals.pointing_link().map(str::to_owned),
        row_state,
        area_bits,
        dragging.clone(),
        (
            ratio_bits(&desk.ratios),
            desk.peeks.unsent(),
            headers.clone(),
        ),
        (
            *t,
            scale.to_bits(),
            focus_style,
            tile_look,
            arranging,
            still,
            nudged
                .as_ref()
                .map(|(leaf, [x, y])| (leaf.clone(), x.to_bits(), y.to_bits())),
        ),
    );
    let settles = desktop.map_or_else(Vec::new, |d| settles(d, facts));
    let keys = header_keys(state);
    let names: Vec<crate::sidebar::AgentRow> = desktop
        .map(|d| {
            d.panes
                .iter()
                .filter_map(|p| facts.sessions.iter().find(|s| s.id == p.session_id))
                .map(|s| crate::sidebar::AgentRow::of(s, facts, false))
                .collect()
        })
        .unwrap_or_default();
    let reads = (
        reads,
        settles.clone(),
        keys.clone(),
        names,
        state.terminals.find_bars(),
        state.terminals.filter_panels(),
        state.terminals.annotation_layers(),
        (
            stale_builds(&facts.sessions, desk),
            super::fork_offer::offers(&facts.sessions, &facts.desktops, &facts.harnesses),
            desktop.map(|d| {
                super::shared_conversation::notices(&facts.sessions, &facts.desktops, &d.id)
            }),
            desktop.map(|d| crate::review::setup::reads(facts, &d.id, state.window.now_ms)),
        ),
        (
            desk.held_split().map(str::to_owned),
            (crate::visibility::SurfaceVisibility::layout(state)
                .unseen_leaves
                .into_iter())
            .map(|tile| {
                let requests = &state.window.tile_requests;
                (requests.marks(&tile), requests.open(&tile), tile)
            })
            .collect::<Vec<_>>(),
        ),
        (
            super::arrival::keys(&desk.rings),
            (desk.refusals.keys(), desk.file_drops.revision()),
            reaches(state, desktop),
        ),
        (
            facts.tile_contents.revision,
            std::sync::Arc::as_ptr(&facts.modules) as usize,
            (
                std::sync::Arc::as_ptr(&facts.bots) as usize,
                std::sync::Arc::as_ptr(&facts.bot_versions) as usize,
                std::sync::Arc::as_ptr(&facts.automations) as usize,
                std::sync::Arc::as_ptr(&facts.automation_versions) as usize,
            ),
            crate::sidebar::bots::enabled(facts),
            (
                crate::module::notices_read(state),
                crate::module::dragged_over(state).cloned(),
            ),
        ),
        (
            outpost_names(&facts.outposts),
            state.pictures.revision,
            (
                std::sync::Arc::as_ptr(&facts.garden) as usize,
                state.window.garden.revision,
                desktop
                    .is_some_and(holds_a_seed)
                    .then_some(state.window.now_ms / 60_000),
                (desktop.is_some_and(holds_a_seed) && crate::garden::v2::enabled(state)).then(
                    || {
                        (
                            version(&facts.sessions),
                            version(&facts.asks),
                            crate::setting::on(&facts.settings, queue::QUEUE_MODE),
                            crate::setting::on(&facts.settings, queue::QUEUE_CREW),
                        )
                    },
                ),
                crate::garden::model::has_chief(&facts.sessions, &facts.profiles.selected),
            ),
            (
                state.drafts.revision,
                state.readings.revision,
                ((
                    state.scripts.revision(),
                    state
                        .window
                        .ephemeral
                        .focus
                        .scripted_inside()
                        .map(str::to_owned),
                ),),
                desk.header_pop.mark_anchor(),
                state.window.ephemeral.hints.shown().cloned(),
            ),
            (
                state.notebook.revision,
                state.notebook.finder.as_ref().map(|f| f.query.focused),
                (
                    state.browser.revision(&state.shared),
                    desktop.map_or_else(Vec::new, |d| {
                        (d.leaves().iter())
                            .filter(|leaf| is_browser(leaf))
                            .map(|leaf| browser_controls_room(desk, &leaf.id, 0.0))
                            .collect()
                    }),
                ),
                desk.launch_tiles.revision(),
                desktop.map(|d| crate::launch_tile::reads(facts, d)),
            ),
            (
                crate::chat::reads(state),
                crate::asks::reads(state),
                crate::machines::reads(state),
                crate::artifact::tile::reads(state),
                (
                    state.terminals.reads(),
                    crate::files::player::revision(state),
                    crate::files::player::enabled(state),
                    state.pictures.full_video.is_some(),
                ),
            ),
        ),
    );
    let launcher = desktop
        .filter(|d| super::holds_nothing(d))
        .and_then(|_| crate::picker::inline(state, t));
    let content = launcher.unwrap_or_else(|| {
        memo("tiles.area", reads, || {
            col().w_full().h_full().min_w(0.0).min_h(0.0).child(screen(
                state,
                desktop,
                (&settles, &keys, &headers),
                holder.as_ref(),
                (
                    &state.terminals,
                    &state.pictures,
                    &state.notebook,
                    &crate::garden::TileReads::of(state),
                    (&state.drafts, &state.readings),
                    (
                        state.window.ephemeral.hints.shown(),
                        &state.window.machines,
                        &crate::chat::chips(state),
                    ),
                ),
                (
                    t,
                    scale,
                    state.window.now_ms,
                    (focus_style, arranging, nudged.as_ref()),
                    still,
                ),
            ))
        })
    });
    let tabs = desktop.and_then(|d| review_tabs(d, desk.row(&d.id).view.clone(), t));
    let islands = desktop.is_some_and(|d| super::lays_out_islands(d, &facts.settings));
    let tiles = col()
        .key(TILES)
        .on_drag(|state: &mut State, d: &mut rune::Drag, tx: &mut Tx| {
            super::drag::gesture(state, d, tx, super::drag::Owner::Tiles)
        })
        .role("main")
        .label("Tiles")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .on_layout_tx(move |state: &mut State, rect, tx: &mut Tx| {
            let area = Some(Area::at(
                rect,
                state.terminals.metrics().cell_points(scale).0,
            ));
            if state.window.desk.reported_area == area {
                tx.live_only();
                return;
            }
            state.window.desk.reported_area = area;
            super::settle(state, tx);
        })
        .child(content);
    let tiles = if islands {
        super::tile_look::island_area(tiles, t)
    } else {
        tiles
    };
    moves_with_the_row(col().key("tiles.column"))
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .children(tabs)
        .child(attn_ui::blocks::tile_area(tiles))
}

fn review_tabs(desktop: &Desktop, view: super::layout::View, t: &Tokens) -> Option<El> {
    let super::layout::View::Focused(shown) = view else {
        return None;
    };
    let documents: Vec<(String, String)> = desktop
        .leaves()
        .into_iter()
        .filter_map(|leaf| match leaf.tile()? {
            (kind @ ("markdown" | "seed"), params) => {
                let name = crate::sidebar::model::document_tab(kind, params);
                Some((leaf.id.clone(), name))
            }
            _ => None,
        })
        .collect();
    if documents.len() < 2 || !documents.iter().any(|(id, _)| *id == shown) {
        return None;
    }
    let tabs = documents.into_iter().fold(
        Tabs::new("review.tabs", "Open review documents"),
        |tabs, (id, name)| {
            let (desktop, leaf) = (desktop.id.clone(), id.clone());
            tabs.tab(
                format!("review.tab.{id}"),
                name,
                id == shown,
                None,
                t,
                move |state: &mut State, tx: &mut Tx| {
                    super::actions::focus_leaf(state, &desktop, &leaf, tx)
                },
            )
        },
    );
    Some(tabs.build(t))
}

/// What an agent's header says, and how much of each piece fits its tile.
#[derive(Clone, Debug, PartialEq, Hash)]
struct AgentHeader {
    name: String,
    doing: Option<String>,
    working: bool,
    room: Option<u32>,
    seed: Option<super::seed_chip::Chip>,
    /// What the second line says where no seed's title stands.
    otherwise: String,
    role: Option<super::chain::Trigger>,
    host: Option<String>,
    offline: bool,
    delegates: Option<super::delegates::Delegates>,
    usage: Option<super::usage::Badge>,
    usage_open: bool,
    provenance: Option<super::provenance::Line>,
    ask: Option<crate::asks::Chip>,
    verdict: Option<super::verdict::Chip>,
    levels: Vec<(Piece, Level)>,
    host_below: bool,
    about_is_a_mark: bool,
    actions_over_name: bool,
}

impl AgentHeader {
    fn level(&self, piece: Piece) -> Level {
        self.levels
            .iter()
            .find(|(p, _)| *p == piece)
            .map_or(Level::Full, |(_, level)| *level)
    }

    fn shows(&self, piece: Piece) -> Option<Level> {
        Some(self.level(piece)).filter(|level| *level != Level::Hidden)
    }

    fn untold_seed(&self) -> Option<&super::seed_chip::Chip> {
        self.seed.as_ref().filter(|seed| !seed.repeats_title)
    }

    /// Fits both lines in a tile `width` wide, less the `leading` room the window takes.
    fn fit(&mut self, (width, leading): (f32, f32), settling: Option<Widths>, keep: &[Piece]) {
        use attn_ui::system::{Type, width_of};
        let room = TileHeader::agent_room(width) - leading;
        self.room = Some(room.max(0.0) as u32);
        self.host_below = self.offline && width < HOST_BELOW;
        self.about_is_a_mark = self.host_below && room <= ABOUT_AS_A_MARK;
        let host = (self.host.as_deref())
            .map(|name| (Piece::Host, super::host::widths(name, self.offline)));
        let above = [
            (self.role.as_ref()).map(|r| (Piece::Role, super::chain::widths(r))),
            (self.delegates.as_ref()).map(|d| (Piece::Routing, super::delegates::widths(d))),
            settling.map(|widths| (Piece::Settling, widths)),
            (self.verdict.as_ref()).map(|v| (Piece::Verdict, super::verdict::widths(v))),
            (self.ask.as_ref()).map(|a| (Piece::Ask, crate::asks::chip_widths(a))),
            host.filter(|_| !self.host_below),
        ];
        let below = [
            (self.seed.as_ref())
                .and_then(|s| Some((Piece::Plot, super::seed_chip::plot_widths(s)?))),
            (self.provenance.as_ref()).map(|l| (Piece::Provenance, super::provenance::widths(l))),
            (self.usage.as_ref()).map(|u| (Piece::Usage, super::usage::width(u))),
            host.filter(|_| self.host_below),
        ];
        let name_wanted = if room < NARROW_ROOM {
            NAME_WANTED_NARROW
        } else {
            NAME_WANTED
        };
        let whole_name = width_of(self.name.clone(), Type::Name);
        let least_name = TileHeader::title_under_hover(HOVER_ACTIONS);
        let name = whole_name.clamp(least_name, name_wanted);
        let about = if self.about_is_a_mark {
            (self.seed.as_ref()).map_or(0.0, super::seed_chip::mark_width)
        } else {
            (self.untold_seed()).map_or(OTHERWISE_WANTED, super::seed_chip::wanted_width)
        };
        let line = |pieces: &[Option<(Piece, Widths)>], first: f32, rank| {
            let pieces: Vec<(Piece, Widths)> = pieces.iter().copied().flatten().collect();
            fit(&Row {
                available: room,
                gap: TileHeader::fact_gap(),
                fixed: &[first],
                pieces: &pieces,
                rank,
                keep,
            })
        };
        self.levels = line(&above, name, super::fit::HEADLINE_RANK);
        let shown = |piece: Piece| {
            let (_, widths) = above.iter().flatten().find(|(p, _)| *p == piece)?;
            widths.at(self.level(piece))
        };
        self.actions_over_name = shown(Piece::Role).is_some_and(|role| {
            let all = |pieces: &[Piece]| pieces.iter().copied().filter_map(shown).collect();
            let facts: Vec<f32> = all(&[Piece::Routing, Piece::Host]);
            let signals: Vec<f32> = all(&[Piece::Settling, Piece::Verdict, Piece::Ask]);
            TileHeader::spare_room(room, whole_name, role, &facts, &signals)
                < TileHeader::hover_room(HOVER_ACTIONS)
        });
        self.levels
            .extend(line(&below, about, super::fit::SUBLINE_RANK));
    }
}

/// Design A on s-1kgw4h, drawn at 1420, 710, 355 and 180 points: an offline machine goes under
/// the name in a tile narrower than `HOST_BELOW`, and leaves the seed its mark alone in a line
/// of `ABOUT_AS_A_MARK` or less. A name, and the words that stand in for a seed, want this much
/// of their line before the pieces beside them give up room.
const HOST_BELOW: f32 = 300.0;
const ABOUT_AS_A_MARK: f32 = 200.0;
const NARROW_ROOM: f32 = 260.0;
const NAME_WANTED_NARROW: f32 = 100.0;
const NAME_WANTED: f32 = 200.0;
const OTHERWISE_WANTED: f32 = 110.0;
/// The most an agent's header shows under the pointer: rename, copy id, focus and pop out.
const HOVER_ACTIONS: usize = 4;

/// `title` without the role its last part repeats, which the header draws beside the name.
fn without_role(title: String, session: &Session) -> String {
    let role = session.delegation_role.as_ref().map(|r| r.name.as_str());
    match (title.rsplit_once(" · "), role) {
        (Some((name, last)), Some(role)) if last.eq_ignore_ascii_case(role) => name.to_owned(),
        _ => title,
    }
}

fn harness_and_folder(session: &Session, facts: &attn_client::Facts) -> String {
    let harness = crate::sidebar::model::harness_label(&facts.harnesses, &session.agent);
    match session.directory.rsplit('/').find(|part| !part.is_empty()) {
        Some(folder) => format!("{harness} in {folder}"),
        None => harness.to_string(),
    }
}

/// How much a document or browser tile's header shows, by the tile's width: under 720 pt its
/// overall-note button goes and its Focus pill becomes an icon, and under 480 pt its notes
/// count loses its word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Room {
    Narrow,
    Medium,
    Wide,
}

impl Room {
    pub(crate) fn of(leaf: &str) -> Room {
        rune::memo::layout_with(&format!("tile.{leaf}"), |[_, _, w, _]| {
            if w <= 480.0 {
                Room::Narrow
            } else if w <= 720.0 {
                Room::Medium
            } else {
                Room::Wide
            }
        })
        .unwrap_or(Room::Medium)
    }
}

fn agent_headers(
    desktop: &Desktop,
    facts: &attn_client::Facts,
    desk: &super::Desk,
    keep_key: Option<&str>,
    leading: f32,
) -> Vec<(String, AgentHeader)> {
    let settles = settles(desktop, facts);
    let seeds = facts.garden.of(&facts.profiles.selected);
    let dispatchers = super::chain::Dispatchers::of(facts);
    desktop
        .panes
        .iter()
        .filter_map(|p| {
            let s = facts.sessions.iter().find(|s| s.id == p.session_id)?;
            let host = super::header_pop::Host::Tile(p.pane_id.clone());
            let open = (desk.header_pop.open.as_ref())
                .filter(|pop| pop.host == host)
                .map(|pop| pop.what);
            let name = without_role(crate::sidebar::display_name(s, &facts.harnesses), s);
            let provenance = super::provenance::line(s);
            let otherwise = (provenance.as_ref())
                .and_then(super::provenance::title)
                .filter(|title| !super::seed_chip::titles_repeat(title, &name))
                .map_or_else(|| harness_and_folder(s, facts), str::to_owned);
            let mut header = AgentHeader {
                seed: super::seed_chip::of(s, seeds, &name),
                name,
                doing: s.activity.as_ref().map(|a| a.replace('`', "")),
                working: s.state == "working",
                room: None,
                otherwise,
                role: dispatchers.trigger(s),
                host: super::host::name(s, &crate::machine::Machines::of(facts)),
                offline: crate::outpost::offline(s, facts),
                delegates: super::delegates::of(s, facts),
                usage: super::usage::badge(s),
                usage_open: open == Some(What::Usage),
                provenance,
                ask: crate::asks::chip_of(facts, s),
                verdict: super::verdict::of(s),
                levels: Vec::new(),
                host_below: false,
                about_is_a_mark: false,
                actions_over_name: false,
            };
            if let Some([_, _, width, _]) = desk.rects.get(&format!("tile.{}", p.pane_id)) {
                let settling = settles
                    .iter()
                    .find(|(l, _)| *l == p.pane_id)
                    .map(|(_, settle)| settling_widths(settle, keep_key));
                let popped = open.and_then(|what| match what {
                    What::Usage => Some(Piece::Usage),
                    What::Details => Some(Piece::Provenance),
                    What::Chain => Some(Piece::Role),
                    What::Ask | What::Seed | What::SeedCard => None,
                });
                let keep: Vec<Piece> = (popped.into_iter())
                    .chain(header.offline.then_some(Piece::Host))
                    .collect();
                header.fit((*width, leading), settling, &keep);
            }
            Some((p.pane_id.clone(), header))
        })
        .collect()
}

fn settles(desktop: &Desktop, facts: &attn_client::Facts) -> Vec<(String, Settle)> {
    desktop
        .panes
        .iter()
        .filter_map(|p| {
            let session = facts.sessions.iter().find(|s| s.id == p.session_id)?;
            Some((p.pane_id.clone(), Settle::of(session, facts)?))
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
struct HeaderKeys {
    keep: Option<String>,
    pop_out: Option<String>,
    new_tab: Option<String>,
    back: Option<String>,
    forward: Option<String>,
    pin: Option<String>,
    devtools: Option<String>,
    focus: Option<String>,
    send_annotations: Option<String>,
    send_marks: Option<String>,
    notebook: crate::notebook::Keys,
    machines: crate::machines::Keys,
}

fn header_keys(state: &State) -> HeaderKeys {
    let key_of = |action: &crate::action::Action| {
        state.keymap.binding(action).map(|b| state.keymap.label(b))
    };
    HeaderKeys {
        keep: key_of(&crate::action::Action::SessionCancelCountdown),
        pop_out: key_of(&crate::action::Action::TilePopOut),
        new_tab: key_of(&crate::action::Action::BrowserNewTab),
        back: key_of(&crate::action::Action::SessionHistoryBack),
        forward: key_of(&crate::action::Action::SessionHistoryForward),
        pin: key_of(&crate::action::Action::BrowserTogglePin),
        devtools: key_of(&crate::action::Action::BrowserDevTools),
        send_marks: key_of(&crate::action::Action::MarkdownSendAnnotations),
        focus: key_of(&crate::action::Action::TerminalToggleMaximize),
        send_annotations: key_of(&crate::action::Action::TerminalSendAnnotations),
        notebook: crate::notebook::Keys::of(&state.keymap),
        machines: crate::machines::Keys::of(&state.keymap),
    }
}

fn with_key(label: &str, key: Option<&String>) -> String {
    match key {
        Some(key) => format!("{label} ({key})"),
        None => label.to_owned(),
    }
}

pub(super) fn lone(
    state: &State,
    desktop: &Desktop,
    leaf: &Leaf,
    t: &Tokens,
    (scale, still): (f32, bool),
    chrome_leading: f32,
) -> El {
    let settles = settles(desktop, &state.facts);
    let keys = header_keys(state);
    let unsent = state.window.desk.peeks.unsent();
    let headers = agent_headers(
        desktop,
        &state.facts,
        &state.window.desk,
        keys.keep.as_deref(),
        chrome_leading,
    );
    let seeds = crate::garden::TileReads::of(state);
    let terminal_colors = crate::color_scheme(&state.facts.settings)
        .colors(t.dark)
        .terminal;
    let cx = TileCx {
        state,
        desktop,
        seeds: &seeds,
        sessions: &state.facts.sessions,
        headers: &headers,
        unsent: &unsent,
        settles: &settles,
        keys: &keys,
        focused: None,
        drains: &state.window.desk.settling,
        dividers: false,
        dragging: None,
        rings: &[],
        refusals: &state.window.desk.refusals,
        nudged: None,
        mark_anchor: state.window.desk.header_pop.mark_anchor(),
        hints: state.window.ephemeral.hints.shown(),
        launch_tiles: &state.window.desk.launch_tiles,
        chats: &state.window.desk.chats,
        chips: &crate::chat::chips(state),
        screen: super::tile_look::Screen {
            islands: false,
            marking: None,
            zoomed: false,
            focus: false,
            lone: true,
            arranging: false,
        },
        holder: state.window.keyboard.as_ref(),
        terminals: &state.terminals,
        terminal_colors: &terminal_colors,
        contents: &state.facts.tile_contents,
        outposts: &state.facts.outposts,
        pictures: &state.pictures,
        notebook: &state.notebook,
        machines: &state.window.machines,
        acting: &leaf.id,
        facts: &state.facts,
        marks: (&state.drafts, &state.readings),
        stale: &stale_builds(&state.facts.sessions, &state.window.desk),
        folded: &[],
        forks: &super::fork_offer::offers(
            &state.facts.sessions,
            &state.facts.desktops,
            &state.facts.harnesses,
        ),
        shared: &super::shared_conversation::notices(
            &state.facts.sessions,
            &state.facts.desktops,
            &desktop.id,
        ),
        t,
        scale,
        still,
        now_ms: state.window.now_ms,
        chrome_leading,
        unseen: false,
    };
    tile(leaf, &cx).w_full().h_full()
}

type HeaderReads<'a> = (
    &'a [(String, Settle)],
    &'a HeaderKeys,
    &'a [(String, AgentHeader)],
);

type Drawing<'a> = (
    &'a Tokens,
    f32,
    i64,
    (super::FocusStyle, bool, Option<&'a super::nudge::Shown>),
    bool,
);

type Stores<'a> = (
    &'a Terminals,
    &'a crate::markdown::Pictures,
    &'a crate::notebook::Notebook,
    &'a crate::garden::TileReads<'a>,
    (&'a crate::markdown::Drafts, &'a crate::markdown::Readings),
    (
        Option<&'a crate::hints::Shown>,
        &'a crate::machines::Machines,
        &'a [crate::chat::Chip],
    ),
);

fn screen(
    state: &State,
    desktop: Option<&Desktop>,
    (settles, keys, headers): HeaderReads,
    holder: Option<&Holder>,
    (terminals, pictures, notebook, seeds, marks, (hints, machines, chips)): Stores,
    (t, scale, now_ms, (focus_style, arranging, nudged), still): Drawing,
) -> El {
    let (desk, facts) = (&state.window.desk, &state.facts);
    match desktop {
        None => empty(t, "No desktop"),
        Some(_) if desk.area().is_none() => col(),
        Some(desktop) => match desk.plan(facts, desktop) {
            None => empty(t, "Empty desktop"),
            Some((tree, plan)) => {
                let view = desk.row(&desktop.id).view;
                let rendered = plan.rendered(&tree, &view, &desktop.active_pane_id);
                let dragging = desk.drag.as_ref().and_then(|d| d.dragging());
                let unsent = desk.peeks.unsent();
                let stale = stale_builds(&facts.sessions, desk);
                let forks =
                    super::fork_offer::offers(&facts.sessions, &facts.desktops, &facts.harnesses);
                let shared = super::shared_conversation::notices(
                    &facts.sessions,
                    &facts.desktops,
                    &desktop.id,
                );
                let terminal_colors = crate::color_scheme(&facts.settings).colors(t.dark).terminal;
                let acting = desk.acting_leaf(desktop);
                let folded = desk.folded(&desktop.id, &rendered);
                let cx = TileCx {
                    state,
                    desktop,
                    seeds,
                    sessions: &facts.sessions,
                    headers,
                    unsent: &unsent,
                    settles,
                    keys,
                    focused: match &view {
                        super::layout::View::Focused(leaf) => Some(leaf.as_str()),
                        _ => None,
                    },
                    drains: &desk.settling,
                    dividers: view == super::layout::View::Normal,
                    dragging,
                    rings: &desk.rings,
                    refusals: &desk.refusals,
                    nudged,
                    mark_anchor: desk.header_pop.mark_anchor(),
                    hints,
                    screen: super::tile_look::Screen {
                        islands: super::lays_out_islands(desktop, &facts.settings),
                        marking: (rendered.leaves().len() > 1).then_some(focus_style),
                        zoomed: view == super::layout::View::Zoomed,
                        focus: matches!(view, super::layout::View::Focused(_)),
                        lone: false,
                        arranging,
                    },
                    holder,
                    terminals,
                    terminal_colors: &terminal_colors,
                    contents: &facts.tile_contents,
                    outposts: &facts.outposts,
                    pictures,
                    notebook,
                    machines,
                    acting: &acting,
                    facts,
                    marks,
                    stale: &stale,
                    launch_tiles: &desk.launch_tiles,
                    chats: &desk.chats,
                    chips,
                    forks: &forks,
                    shared: &shared,
                    t,
                    scale,
                    still,
                    now_ms,
                    chrome_leading: 0.0,
                    folded: &folded,
                    unseen: false,
                };
                let placed = desk.placement(&desktop.id, &rendered);
                let held = desk.held_divider(&placed);
                let shown = super::row_slide::ShownRow::of(
                    &plan,
                    &placed,
                    desk.area().map_or(0.0, |a| a.w),
                );
                let leaves = tree.leaves();
                let asked = crate::visibility::SurfaceVisibility::layout(state).unseen_leaves;
                let unseen = asked.iter().filter_map(|id| {
                    let leaf = leaves.iter().find(|leaf| leaf.id == *id)?;
                    let place = desk.place_once_active(facts, desktop, id)?;
                    Some(unseen_tile(leaf, place, &cx))
                });
                laid_out(
                    &rendered,
                    &placed,
                    held,
                    (desk.shown_row.as_ref(), shown),
                    &cx,
                )
                .children(unseen)
            }
        },
    }
}

fn stale_builds(sessions: &[Session], desk: &super::Desk) -> Vec<String> {
    sessions
        .iter()
        .filter(|s| s.terminal_build_stale == Some(true))
        .filter(|s| !desk.stale_build_dismissed.contains(&s.id))
        .map(|s| s.id.clone())
        .collect()
}

fn ratio_bits(
    ratios: &std::collections::HashMap<String, super::divider::RatioOverride>,
) -> Vec<(String, u32)> {
    let mut bits: Vec<(String, u32)> = ratios
        .iter()
        .map(|(k, o)| (k.clone(), o.ratio.to_bits()))
        .collect();
    bits.sort();
    bits
}

fn version<T>(arc: &std::sync::Arc<T>) -> usize {
    std::sync::Arc::as_ptr(arc) as usize
}

fn empty(t: &Tokens, message: &str) -> El {
    col()
        .w_full()
        .h_full()
        .center()
        .child(attn_ui::system::words(
            message.to_owned(),
            attn_ui::system::Type::Body,
            t.text_tertiary,
        ))
}

#[derive(Clone)]
struct TileCx<'a> {
    state: &'a State,
    desktop: &'a Desktop,
    seeds: &'a crate::garden::TileReads<'a>,
    sessions: &'a [Session],
    headers: &'a [(String, AgentHeader)],
    unsent: &'a [(String, String)],
    settles: &'a [(String, Settle)],
    keys: &'a HeaderKeys,
    focused: Option<&'a str>,
    drains: &'a std::collections::HashMap<String, attn_ui::blocks::Countdown>,
    dividers: bool,
    dragging: Option<&'a str>,
    rings: &'a [super::arrival::Ring],
    refusals: &'a super::refusal::Refusals,
    nudged: Option<&'a super::nudge::Shown>,
    mark_anchor: Option<super::header_pop::Anchor>,
    hints: Option<&'a crate::hints::Shown>,
    screen: super::tile_look::Screen,
    holder: Option<&'a Holder>,
    terminals: &'a Terminals,
    terminal_colors: &'a TerminalColors,
    contents: &'a attn_client::TileContents,
    outposts: &'a [attn_protocol::OutpostInfo],
    pictures: &'a crate::markdown::Pictures,
    notebook: &'a crate::notebook::Notebook,
    machines: &'a crate::machines::Machines,
    acting: &'a str,
    facts: &'a attn_client::Facts,
    marks: (&'a crate::markdown::Drafts, &'a crate::markdown::Readings),
    stale: &'a [String],
    launch_tiles: &'a crate::launch_tile::LaunchTiles,
    chats: &'a crate::chat::Tiles,
    chips: &'a [crate::chat::Chip],
    forks: &'a [(String, String)],
    shared: &'a [(String, String)],
    now_ms: i64,
    t: &'a Tokens,
    scale: f32,
    still: bool,
    chrome_leading: f32,
    folded: &'a [String],
    unseen: bool,
}

fn laid_out(
    rendered: &Node,
    placed: &super::layout::Placement,
    held: Option<(String, Direction, [f32; 4])>,
    (was, shown): (
        Option<&super::row_slide::ShownRow>,
        super::row_slide::ShownRow,
    ),
    cx: &TileCx,
) -> El {
    let slide = was.map_or(0.0, |was| was.slide_to(&shown));
    let leaves = rendered.leaves();
    let tiles = placed.leaves.iter().filter_map(|(id, rect)| {
        let leaf = leaves.iter().find(|l| l.id == *id)?;
        let tile = super::nudge::apply(tile(leaf, cx), cx.nudged, &leaf.id);
        let enters = was.filter(|was| !was.shows(id));
        let tile = match enters {
            Some(_) if slide != 0.0 && slides(&leaf.kind) => tile.transition(
                super::row_slide::joining(slide, Shelf::row_spring(), tile_transition(&leaf.kind)),
            ),
            Some(was) if was.vacates(*rect, &shown) => tile.enter_delay(TILE_EXIT_FADED),
            _ => tile,
        };
        Some(pinned(tile, cx.screen.place(*rect)))
    });
    let dividers = placed
        .splits
        .iter()
        .map(|s| (s.id.clone(), s.direction, s.divider, cx.dividers))
        .chain(held.map(|(id, direction, rect)| (id, direction, rect, true)))
        .map(|(id, direction, rect, live)| pinned(divider(id, direction, live), rect));
    let row = el()
        .w_full()
        .h_full()
        .fill(cx.screen.backdrop(cx.t))
        .children(tiles)
        .children(dividers)
        .child(shown.marker());
    if slide == 0.0 {
        return row;
    }
    row.child_exit(super::row_slide::leaving(slide, Shelf::row_spring()))
}

/// Tells the request of `mark` that a frame drew its tile.
fn drawn_mark(mark: crate::tile_agent::Mark) -> El {
    el().key(format!("unseen.drawn.{}.{}", mark.request, mark.look))
        .absolute(0.0, 0.0)
        .on_drawn_layout_tx(move |state: &mut State, _, tx| {
            crate::tile_agent::drawn(state, &mark, tx);
        })
}

/// Rune draws a layer above 0.001, as a video needs before it can load. Below 1/512 a layer leaves the
/// window's 8-bit colors as they were.
const UNSEEN: f32 = 0.0015;

/// A tile an agent's shot or press waits on, laid out where the person would see it and drawn for
/// nobody. It takes no input but an agent's press, for which it opens under a cover that keeps the
/// person's pointer off it.
fn unseen_tile(leaf: &Leaf, place: [f32; 4], cx: &TileCx) -> El {
    let cx = TileCx {
        folded: &[],
        unseen: true,
        ..cx.clone()
    };
    let drawn = col()
        .key(crate::tile_agent::unseen_key(&leaf.id))
        .w_full()
        .h_full()
        .fill(cx.screen.backdrop(cx.t))
        .child(
            tile(leaf, &cx)
                .w_full()
                .h_full()
                .transition(rune::Transition::none()),
        );
    let cover = el()
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .hit()
        .on_press(|_: &mut State| {});
    let layer = el()
        .a11y_hidden()
        .transition(rune::Transition::none())
        .paint_order(-1)
        .child(el().w_full().h_full().layer_opacity(UNSEEN).child(drawn))
        .child(cover);
    let requests = &cx.state.window.tile_requests;
    let layer = layer.children(requests.marks(&leaf.id).into_iter().map(drawn_mark));
    let layer = if requests.open(&leaf.id) {
        layer
    } else {
        layer.inert()
    };
    pinned(layer, cx.screen.place(place))
}

fn pinned(child: El, [x, y, w, h]: [f32; 4]) -> El {
    child.pin(Some(x), Some(y), None, None).w(w).h(h)
}

fn divider(split: String, direction: Direction, live: bool) -> El {
    let key = format!("divider.{split}");
    let bar = rune::el();
    if !live {
        return bar;
    }
    bar.key(key)
        .paint_order(1)
        .role("separator")
        .on_drag({
            let split = split.clone();
            move |state: &mut State, d: &mut rune::Drag, tx: &mut Tx| {
                super::divider::gesture(state, d, tx, &split, direction)
            }
        })
        .cursor(match direction {
            Direction::Vertical => rune::Cursor::ResizeColumn,
            Direction::Horizontal => rune::Cursor::ResizeRow,
        })
        .on_layout_tx(move |state: &mut State, rect, tx: &mut Tx| {
            let dividers = &mut state.window.desk.dividers;
            if dividers.get(&split) == Some(&(rect, direction)) {
                tx.live_only();
                return;
            }
            dividers.insert(split.clone(), (rect, direction));
        })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn leaf_title(
    desktop: &Desktop,
    sessions: &[Session],
    harnesses: &[attn_protocol::Harness],
    contents: &attn_client::TileContents,
    modules: &crate::module::Modules,
    seeds: &[std::sync::Arc<attn_protocol::Seed>],
    (garden, notebook, artifacts): (
        Option<&crate::garden::Garden>,
        Option<&crate::notebook::Notebook>,
        Option<&crate::AppStore>,
    ),
    leaf: &Leaf,
) -> String {
    match &leaf.kind {
        LeafKind::Tile { kind, params, .. } => {
            let key = attn_client::TileKey {
                desktop: desktop.id.clone(),
                tile: leaf.id.clone(),
            };
            crate::sidebar::model::tile_title_with_draft(
                kind,
                params.as_deref().unwrap_or(""),
                modules,
                contents.get(&key).map(|c| &*c.message),
                notebook.and_then(|n| n.tile_document_title(&leaf.id)),
                seeds,
                garden,
                artifacts,
            )
        }
        LeafKind::Pane => {
            let pane = pane_of(desktop, &leaf.id);
            pane.and_then(|p| sessions.iter().find(|s| s.id == p.session_id))
                .map(|s| crate::sidebar::display_name(s, harnesses))
                .or_else(|| pane.map(|p| p.title.clone()).filter(|t| !t.is_empty()))
                .unwrap_or_else(|| "Terminal".into())
        }
    }
}

fn terminal_name(title: &str, session: Option<&Session>) -> String {
    match session {
        Some(session) => format!(
            "{title} · {}",
            crate::sidebar::AgentState::parse(&session.state).spoken()
        ),
        None => title.to_owned(),
    }
}

pub(crate) fn pane_of<'a>(desktop: &'a Desktop, id: &str) -> Option<&'a Pane> {
    desktop.panes.iter().find(|p| p.pane_id == id)
}

pub(crate) fn session_of_leaf(desktop: &Desktop, id: &str) -> Option<String> {
    if let Some(pane) = pane_of(desktop, id).filter(|p| !p.session_id.is_empty()) {
        return Some(pane.session_id.clone());
    }
    match desktop.tree()?.find_leaf(id)? {
        Node::Leaf(Leaf {
            kind: LeafKind::Tile { session, .. },
            ..
        }) => session.clone(),
        _ => None,
    }
}

fn tile(leaf: &Leaf, cx: &TileCx) -> El {
    let t = cx.t;
    let desktop = cx.desktop;
    let active = leaf.id == desktop.active_pane_id;
    let held = cx.holder.is_some_and(|h| h.pane == leaf.id);
    let read_here = held && !cx.state.window.control_focused;
    let title = leaf_title(
        desktop,
        cx.sessions,
        cx.seeds.harnesses,
        cx.contents,
        &cx.state.facts.modules,
        cx.seeds.seeds,
        (
            Some(cx.seeds.garden),
            Some(cx.notebook),
            Some(&cx.state.shared),
        ),
        leaf,
    );
    let holder = Holder {
        desktop: desktop.id.clone(),
        pane: leaf.id.clone(),
    };
    let folded = cx.folded.contains(&leaf.id);
    let body = (!folded).then(|| match (&leaf.kind, pane_of(desktop, &leaf.id)) {
        (LeafKind::Pane, Some(pane))
            if let Some(session) = cx.sessions.iter().find(|s| s.id == pane.session_id)
                && let Some(launch) = session.launch.as_ref() =>
        {
            crate::launch_tile::tile(session, launch, &title, cx.facts, cx.launch_tiles, t)
        }
        (LeafKind::Pane, Some(pane)) if let Some(runtime) = pane.terminal() => {
            let caret = held
                .then(|| ime_caret(cx.terminals, runtime, cx.terminal_colors))
                .flatten();
            let pointing_link = cx.terminals.pointing_link() == Some(runtime)
                || cx.terminals.pointing_mark(runtime);
            let session = cx.sessions.iter().find(|s| s.id == pane.session_id);
            let slot = terminal_slot(
                cx.terminals.slot(runtime, cx.scale),
                (runtime, &pane.session_id),
                (&terminal_name(&title, session), read_here),
                holder.clone(),
                caret,
                pointing_link,
                (cx.terminal_colors, cx.scale),
            );
            let drops = &cx.state.window.desk.file_drops;
            let terminal = (runtime, pane.session_id.as_str());
            let slot = super::file_drop::zone(slot, terminal, holder.clone(), drops, t);
            let slot = match cx.terminals.finding(runtime) {
                Some(finding) => slot.child(super::find_bar::bar(runtime, finding, t)),
                None => slot,
            };
            let slot = match cx.terminals.filtering(runtime) {
                Some(filtering) => slot.child(super::filter_panel::panel(
                    runtime,
                    filtering,
                    cx.terminals.filter_results_height(runtime),
                    t,
                )),
                None => slot,
            };
            let shared = cx
                .shared
                .iter()
                .find(|(s, _)| *s == pane.session_id)
                .map(|(s, lead)| super::shared_conversation::notice(s, lead, t));
            let stale = cx
                .stale
                .contains(&pane.session_id)
                .then(|| super::stale_build::notice(&pane.session_id, t));
            let fork = cx
                .forks
                .iter()
                .find(|(s, _)| *s == pane.session_id)
                .map(|(s, named)| super::fork_offer::notice(s, named, t));
            let bringing = super::file_drop::notice(drops, runtime, t);
            let notices = (bringing.into_iter())
                .chain(shared)
                .chain(stale)
                .chain(fork)
                .collect();
            let slot = under_notices(slot, runtime, notices, cx.terminals, t);
            let slot = match cx.terminals.marking(runtime) {
                Some(marking) => slot.children(super::annotating::layers(
                    runtime,
                    marking,
                    (
                        cx.terminals.slot_size(runtime).unwrap_or_default(),
                        super::annotating::Room::of(cx.terminals, runtime),
                    ),
                    (
                        held.then_some(cx.keys.send_annotations.as_deref())
                            .flatten(),
                        unreachable_host(cx, pane).as_deref(),
                    ),
                    t,
                )),
                None => slot,
            };
            let slot = slot.children(cx.mark_anchor.as_ref().and_then(|(place, at)| {
                let [x, y, w, h] = at.map(f32::from_bits);
                let anchor = || el().key(super::header_pop::mark_anchor(place));
                let here = place.runtime() == Some(runtime);
                here.then(|| anchor().absolute(x, y).w(w).h(h))
            }));
            let slot = slot.children(cx.refusals.flash(runtime, t));
            let slot = slot.children(cx.hints.and_then(|shown| {
                let size = cx.terminals.slot_size(runtime)?;
                crate::hints::layer(shown, runtime, size, cx.terminal_colors, t)
            }));
            let unsent = cx
                .unsent
                .iter()
                .find(|(r, _)| *r == runtime)
                .map(|(runtime, reply)| super::peek::unsent_strip(runtime, reply, t));
            let slot = if cx.screen.islands {
                attn_ui::blocks::island_terminal(slot, attn_ui::colors::rgb(cx.terminal_colors.bg))
            } else {
                slot
            };
            let (notice, screen_on) = reach_strip(cx, pane);
            let refused = cx.refusals.strip(runtime, notice, screen_on, t);
            if unsent.is_none() && refused.is_none() {
                slot
            } else {
                col()
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .child(slot)
                    .children(refused)
                    .children(unsent)
            }
        }
        (LeafKind::Pane, Some(pane)) if pane.is_chat() => crate::chat::body(
            cx.chats,
            (&holder, &pane.session_id, read_here),
            (
                cx.facts,
                (cx.chips.iter())
                    .find(|(session, _)| *session == pane.session_id)
                    .map(|(_, said)| said),
            ),
            cx.pictures,
            (cx.now_ms, cx.still),
            t,
        ),
        (LeafKind::Pane, _) => empty(t, "Starting…"),
        (
            LeafKind::Tile {
                kind,
                params,
                session,
                ..
            },
            _,
        ) => {
            let params = params.as_deref().unwrap_or("");
            match TileKind::parse(kind) {
                Some(TileKind::Markdown) => {
                    let key = attn_client::TileKey {
                        desktop: desktop.id.clone(),
                        tile: leaf.id.clone(),
                    };
                    let content = cx.contents.get(&key);
                    let keep_dirty = cx
                        .notebook
                        .tiles
                        .get(&leaf.id)
                        .and_then(|s| s.open())
                        .is_some_and(|o| {
                            o.live.is_some()
                                || o.block_ot
                                || o.dirty()
                                || o.save.writing.is_some()
                                || o.save.conflict.is_some()
                        });
                    let show_editor =
                        crate::markdown::plain_markdown_tile(params, content, keep_dirty).is_some()
                            || (content.is_none() && cx.notebook.tiles.contains_key(&leaf.id));
                    if show_editor {
                        let agent = crate::notebook::agent::shown_in_tile(
                            cx.facts,
                            cx.notebook,
                            cx.marks.0,
                            &leaf.id,
                            session.as_deref(),
                        );
                        let body = crate::notebook::tile_body(
                            cx.notebook,
                            cx.facts,
                            cx.marks,
                            &leaf.id,
                            (&cx.keys.notebook, agent),
                            cx.now_ms,
                            t,
                        );
                        attn_ui::system::holds_keys(
                            col()
                                .key(format!("tile.{}.document", leaf.id))
                                .role("document")
                                .label(&title),
                            read_here,
                        )
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0)
                        .child(body)
                    } else {
                        let machines = crate::machine::Machines::of(cx.facts);
                        crate::markdown::body(
                            (&leaf.id, read_here),
                            &title,
                            session.as_deref(),
                            content,
                            (
                                machines,
                                crate::review::setup::Servers {
                                    sessions: &cx.facts.sessions,
                                    settings: &cx.facts.settings,
                                    harnesses: &cx.facts.harnesses,
                                    now_ms: cx.now_ms,
                                },
                            ),
                            (cx.pictures, cx.marks.0, cx.marks.1),
                            t,
                        )
                    }
                }
                Some(TileKind::Seed) => crate::garden::tile_body(
                    &desktop.id,
                    &leaf.id,
                    params,
                    cx.seeds,
                    Some(cx.marks.0),
                    t,
                ),
                Some(TileKind::Notebook) => {
                    let agent = crate::notebook::agent::shown_in_tile(
                        cx.facts,
                        cx.notebook,
                        cx.marks.0,
                        &leaf.id,
                        session.as_deref(),
                    );
                    crate::notebook::tile_body(
                        cx.notebook,
                        cx.facts,
                        cx.marks,
                        &leaf.id,
                        (&cx.keys.notebook, agent),
                        cx.now_ms,
                        t,
                    )
                }
                Some(TileKind::Machines) => crate::machines::tile_body(
                    cx.machines,
                    cx.facts,
                    &cx.keys.machines,
                    cx.now_ms,
                    t,
                ),
                Some(TileKind::Browser) => {
                    crate::browser::page_area(cx.state, &browser_page(desktop, leaf), t)
                }
                Some(TileKind::Artifact) => {
                    crate::artifact::tile::body(cx.state, &desktop.id, &leaf.id, params, t)
                }
                Some(TileKind::Module) => {
                    crate::module::tile_body(cx.state, &desktop.id, &leaf.id, params, t)
                }
                Some(TileKind::Surface) => {
                    crate::surface::tile_body(cx.state, &desktop.id, &leaf.id, params, t)
                }
                Some(TileKind::Video) => {
                    crate::files::player::tile_body(cx.state, &desktop.id, &leaf.id, params, t)
                }
                None => empty(t, kind),
            }
        }
    });
    let look = super::tile_look::Look::of(
        matches!(leaf.kind, LeafKind::Pane),
        active,
        cx.dragging == Some(leaf.id.as_str()),
        cx.screen,
    );
    let recorded = format!("tile.{}", leaf.id);
    let unseen = cx.unseen;
    let frame = col()
        .key(recorded.clone())
        .min_w(0.0)
        .min_h(0.0)
        .on_layout_tx(move |state: &mut State, rect, tx: &mut Tx| {
            let rects = &mut state.window.desk.rects;
            if unseen || rects.get(&recorded) == Some(&rect) {
                tx.live_only();
                return;
            }
            rects.insert(recorded.clone(), rect);
        })
        .fill(t.bg_tile)
        .role("group")
        .label(title.clone())
        .on_press_within(move |state: &mut State, tx: &mut Tx| press_tile(state, &holder, tx))
        .transition(tile_transition(&leaf.kind));
    let key = format!("tile.{}", leaf.id);
    let below = TileHeader::height(pane_of(desktop, &leaf.id).is_some());
    let content = col()
        .key(format!("{key}.content"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(if folded {
            folded_header(leaf, &title, &look, cx)
        } else {
            header(leaf, &title, &look, cx)
        })
        .children(body)
        .children(look.veil(&key, below, t).filter(|_| !folded))
        .children(look.marks(&key, t))
        .children(look.outline(&key, t))
        .children(look.edge(&key, t))
        .children(super::arrival::overlay(cx.rings, &leaf.id, t));
    look.frame(frame, t)
        .child(attn_ui::blocks::tile_content(content))
}

fn browser_page(desktop: &Desktop, leaf: &Leaf) -> attn_client::TileKey {
    attn_client::TileKey {
        desktop: desktop.id.clone(),
        tile: leaf.id.clone(),
    }
}

fn holds_a_seed(desktop: &Desktop) -> bool {
    desktop
        .leaves()
        .iter()
        .any(|l| matches!(l.tile(), Some(("seed", _))))
}

fn document_controls(leaf: &Leaf, cx: &TileCx) -> Option<El> {
    let LeafKind::Tile {
        kind,
        session,
        params,
        ..
    } = &leaf.kind
    else {
        return None;
    };
    let (uri, to) = match kind.as_str() {
        "markdown" => {
            let raw_params = params.as_deref().unwrap_or("");
            let content = cx.contents.get(&attn_client::TileKey {
                desktop: cx.desktop.id.clone(),
                tile: leaf.id.clone(),
            });
            let (path, host, review) = match content {
                Some(content) => {
                    if content.message.path.is_empty() {
                        return None;
                    }
                    (
                        content.message.path.clone(),
                        content.message.host.clone().filter(|h| !h.is_empty()),
                        content.message.review.is_some(),
                    )
                }
                None if cx.notebook.tiles.contains_key(&leaf.id) => {
                    let path = crate::markdown::path_from_params(raw_params)?;
                    (path, crate::markdown::host_from_params(raw_params), false)
                }
                None => return None,
            };
            let uri = crate::markdown::drafts::Source::File { path, host }.uri();
            (
                uri,
                crate::markdown::sending::Kind::File {
                    bound: session.clone(),
                    review,
                },
            )
        }
        "seed" => {
            let id = params.as_deref().filter(|p| !p.is_empty())?;
            let seed = crate::garden::shown_seed(cx.seeds.garden, cx.seeds.seeds, id)?;
            let uri = crate::markdown::drafts::Source::Seed(id.to_owned()).uri();
            (uri, crate::markdown::sending::Kind::seed(seed))
        }
        _ => return None,
    };
    let collab_btn = if matches!(
        to,
        crate::markdown::sending::Kind::File { review: false, .. }
    ) {
        crate::notebook::collab::button_for_tile(cx.notebook, &leaf.id, cx.t)
    } else {
        None
    };
    let collab_active = cx
        .notebook
        .tiles
        .get(&leaf.id)
        .and_then(crate::notebook::collab::active_collab)
        .is_some();
    let sending = (!collab_active).then(|| {
        crate::markdown::sending::controls(
            cx.marks,
            cx.sessions,
            cx.seeds.harnesses,
            cx.desktop,
            &leaf.id,
            &uri,
            &to,
            cx.keys.send_marks.as_deref(),
            cx.t,
        )
    });
    Some(
        attn_ui::blocks::Inline::joined()
            .children(collab_btn)
            .children(sending),
    )
}

pub(crate) fn paint_order_in_row(index: usize, len: usize) -> i16 {
    i16::MAX - (index + len) as i16
}

pub(super) fn moves_with_the_row(el: El) -> El {
    el.motion(Shelf::row_spring())
        .motion_intent(rune::MotionIntent::OVERSHOOT | rune::MotionIntent::IMPULSE)
}

fn tile_transition(kind: &LeafKind) -> rune::Transition {
    use rune::{SpringPair, Transition};
    if !slides(kind) {
        return Transition::none();
    }
    Transition::asymmetric(Transition::scale(0.9), Transition::scale(0.92)).springs(SpringPair {
        enter: Shelf::row_spring(),
        exit: TILE_EXIT,
    })
}

const TILE_EXIT: rune::Spring = rune::Spring::new(0.11, 0.0);

/// How long a tile that takes a leaving tile's place holds its entrance, so the two headers
/// never show at once: by then `TILE_EXIT` has faded the leaving tile to 0.8 %.
const TILE_EXIT_FADED: f32 = 0.12;

fn slides(kind: &LeafKind) -> bool {
    !matches!(kind, LeafKind::Tile { kind, .. }
        if kind == crate::browser::KIND || kind == crate::artifact::tile::KIND)
}

fn unreachable_host(cx: &TileCx, pane: &Pane) -> Option<String> {
    let session = cx.sessions.iter().find(|s| s.id == pane.session_id)?;
    crate::outpost::offline(session, cx.facts)
        .then(|| super::host::outpost_of(session, cx.outposts))
        .flatten()
}

fn reach_strip(cx: &TileCx, pane: &Pane) -> (Option<String>, Option<String>) {
    let Some(session) = cx.sessions.iter().find(|s| s.id == pane.session_id) else {
        return (None, None);
    };
    let notice = crate::outpost::tile_notice(session, cx.facts);
    let unseen = crate::outpost::offline(session, cx.facts)
        && pane.terminal().and_then(|r| cx.terminals.away(r)) == Some(false);
    let screen_on = unseen
        .then(|| super::host::outpost_of(session, cx.outposts))
        .flatten();
    (notice, screen_on)
}

fn reaches(
    state: &State,
    desktop: Option<&Desktop>,
) -> Vec<(String, Option<String>, Option<bool>)> {
    let facts = &state.facts;
    desktop
        .into_iter()
        .flat_map(|d| &d.panes)
        .filter_map(|p| {
            let s = facts.sessions.iter().find(|s| s.id == p.session_id)?;
            let notice = crate::outpost::tile_notice(s, facts);
            if notice.is_none() {
                s.host.as_ref()?;
            }
            let runtime = p.terminal()?;
            Some((runtime.to_owned(), notice, state.terminals.away(runtime)))
        })
        .collect()
}

fn outpost_names(outposts: &[attn_protocol::OutpostInfo]) -> Vec<(String, String)> {
    outposts
        .iter()
        .map(|o| (o.id.clone(), o.name.clone()))
        .collect()
}

pub(crate) fn header_source(state: &State, leaf: &str) -> Option<super::drag::Source> {
    let facts = &state.facts;
    let desktop = facts.current_desktop()?;
    let (tree, _) = state.window.desk.plan(facts, desktop)?;
    let kind = &tree.leaves().into_iter().find(|l| l.id == leaf)?.kind;
    Some(super::drag::Source::Header {
        desktop: desktop.id.clone(),
        leaf: leaf.to_owned(),
        label: super::shelf::title(
            desktop,
            facts,
            (
                Some(&state.window.garden),
                Some(&state.notebook),
                Some(&state.shared),
            ),
            &tree,
            leaf,
        ),
        movable: matches!(kind, LeafKind::Tile { .. }) || tree.leaves().len() > 1,
    })
}

fn header(leaf: &Leaf, title: &str, look: &super::tile_look::Look, cx: &TileCx) -> El {
    let t = cx.t;
    let key = format!("tile.{}", leaf.id);
    let settle = cx
        .settles
        .iter()
        .find(|(l, _)| *l == leaf.id)
        .map(|(_, s)| s);
    let pane = pane_of(cx.desktop, &leaf.id);
    let session = pane.and_then(|p| cx.sessions.iter().find(|s| s.id == p.session_id));
    if let Some(session) = session
        && let Some(bot) = crate::sidebar::bots::bot_for_session(cx.facts, session)
    {
        return bot_header(leaf, session, bot, look, cx);
    }
    let focused = cx.focused == Some(leaf.id.as_str());
    let popped = leaf.window.is_some();
    let agent = cx
        .headers
        .iter()
        .find(|(pane, _)| *pane == leaf.id)
        .map(|(_, agent)| agent);
    if attn_ui::blocks::proto().is_some()
        && let (Some(agent), Some(session), Some(pane)) = (agent, session, pane)
    {
        let mark = crate::sidebar::state_mark(
            &key,
            &crate::sidebar::AgentRow::of(session, cx.facts, false),
            attn_ui::system::DotSize::Small,
            t,
        );
        return look.header(
            proto_lines(leaf, &pane.session_id, (agent, settle), mark, look, cx),
            t,
        );
    }
    let header = match pane {
        Some(_) => TileHeader::agent(&key),
        None => TileHeader::tile(&key),
    }
    .leading(cx.chrome_leading);
    let header = match session {
        Some(s) => header.mark(crate::sidebar::state_mark(
            &key,
            &crate::sidebar::AgentRow::of(s, cx.facts, false),
            attn_ui::system::DotSize::Small,
            t,
        )),
        None => header,
    };
    let browser = if is_browser(leaf) {
        browser_controls(&key, leaf, focused, cx)
    } else {
        BrowserControls::default()
    };
    let header = match &leaf.kind {
        LeafKind::Tile { kind, params, .. } if kind == crate::browser::KIND => {
            let page = browser_page(cx.desktop, leaf);
            let stored = params.as_deref().unwrap_or("");
            header.before_title(browser.before).title_field(
                crate::browser::address_input(cx.state, &page, stored),
                crate::browser::hosts_pages().then(|| new_tab_button(&key, page, cx)),
                t,
            )
        }
        _ => header.title(
            agent.map_or(title, |agent| agent.name.as_str()),
            look.title(t),
        ),
    };
    let header = match pane {
        Some(pane) => header.hover(
            [
                session.map(|s| rename_button(&key, s, title, t)),
                Some(copy_id_button(&key, &pane.session_id, t)),
                (!focused && !popped)
                    .then(|| focus_button(&key, &cx.desktop.id, &leaf.id, title, cx)),
                Some(pop_out_button(
                    &cx.desktop.id,
                    &leaf.id,
                    popped,
                    Place::Agent,
                    cx,
                )),
            ]
            .into_iter()
            .flatten()
            .collect(),
            look.header_under(t),
        ),
        None => header,
    };
    let header = match (agent, pane) {
        (Some(agent), Some(pane)) => {
            let place = (leaf.id.as_str(), pane.session_id.as_str());
            agent_lines(header, place, (agent, settle), look.subline_opacity(), cx)
        }
        _ => header,
    };
    let is_tile = matches!(leaf.kind, LeafKind::Tile { .. });
    let is_document =
        matches!(&leaf.kind, LeafKind::Tile { kind, .. } if kind == "markdown" || kind == "seed");
    let header = header
        .push_all(match &leaf.kind {
            LeafKind::Tile { kind, params, .. } if kind == "notebook" => {
                let params = params.as_deref().unwrap_or("");
                let at = crate::notebook::Params::parse(params);
                Some(if at.host.is_some() {
                    crate::notebook::machine_and_folder(cx.facts, &leaf.id, &at, t)
                } else if at.is_copy() {
                    crate::notebook::read_only_copy(&leaf.id, t)
                } else {
                    let acting = (cx.desktop, cx.acting);
                    crate::notebook::root_picker(cx.facts, cx.notebook, acting, &leaf.id, params, t)
                })
            }
            LeafKind::Tile { kind, params, .. } if kind == "markdown" => {
                let params = params.as_deref().unwrap_or("");
                let path = crate::markdown::path_from_params(params);
                (path.filter(|path| crate::files::brought_name(path).is_some()))
                    .map(|_| crate::notebook::read_only_copy(&leaf.id, t))
            }
            _ => None,
        })
        .push_all(document_controls(leaf, cx));
    let header = if is_tile || focused {
        header.actions(
            [
                focused.then(|| return_to_row(&key, &cx.desktop.id, cx)),
                (is_document && !focused && !popped)
                    .then(|| focus_document_button(&key, &cx.desktop.id, &leaf.id, cx)),
            ]
            .into_iter()
            .flatten()
            .chain(browser.after)
            .chain(
                [
                    (is_tile && !crate::home::is_home_module(leaf))
                        .then(|| pop_out_button(&cx.desktop.id, &leaf.id, popped, Place::Tile, cx)),
                    is_tile.then(|| close_tile_button(&key, &cx.desktop.id, &leaf.id, cx.t)),
                ]
                .into_iter()
                .flatten(),
            )
            .collect(),
        )
    } else {
        header
    };
    let header = match (settle, pane) {
        (Some(settle), Some(pane)) => {
            match settling_track(&leaf.id, settle, cx.drains.get(&pane.session_id), cx.t) {
                Some(track) => header.track(track),
                None => header,
            }
        }
        _ => header,
    };
    look.header(header.build(), t)
}

/// Prototype for s-p5q96x: who the agent is, what it does or needs, and the facts a person pins.
fn proto_lines(
    leaf: &Leaf,
    session: &str,
    (agent, settle): (&AgentHeader, Option<&Settle>),
    mark: El,
    look: &super::tile_look::Look,
    cx: &TileCx,
) -> El {
    use attn_ui::blocks::{Proto, ProtoHeader, Says, Verdict};
    use attn_ui::system::{Type, width_of};
    let t = cx.t;
    let kind = attn_ui::blocks::proto().unwrap_or(Proto::Now);
    let id = leaf.id.as_str();
    let width = agent.room.unwrap_or(400) as f32;
    let wash = if t.dark { 0.15 } else { 0.13 };
    let ask = agent.ask.as_ref();
    let verdict: Option<(Verdict, &str, &str)> = None;
    let marks_only = kind == Proto::Line && width < 230.0 || kind == Proto::Bare && width < 300.0;
    let mut marks: Vec<El> = Vec::new();
    let settling_mark = |only: bool| {
        settle.map(|s| settling_chip(id, s, session, cx.keys.keep.as_deref(), only, t))
    };
    let verdict_mark = |only: bool| {
        (agent.verdict.as_ref())
            .filter(|_| verdict.is_some())
            .map(|chip| super::verdict::view(id, chip, only, t))
    };
    let ask_mark = |level| ask.map(|chip| crate::asks::chip(id, session, chip, level, t));
    let calm = |text: String| Says {
        text,
        strong: None,
        ink: if agent.working {
            t.text_secondary
        } else {
            t.text_tertiary
        },
        wash: None,
        mark: None,
        keys: None,
    };
    let doing = agent.doing.clone().unwrap_or_else(|| {
        (agent.seed.as_ref())
            .filter(|seed| !seed.repeats_title)
            .map_or_else(|| agent.otherwise.clone(), |seed| seed.title().to_owned())
    });
    let says = if marks_only || kind == Proto::Bare {
        marks.extend(settling_mark(true));
        marks.extend(verdict_mark(marks_only));
        marks.extend(ask_mark(if marks_only {
            crate::asks::ChipLevel::Icon
        } else {
            crate::asks::ChipLevel::Full
        }));
        (kind == Proto::Line && ask.is_none() && settle.is_none() && verdict.is_none())
            .then(|| calm(doing))
    } else if let Some(ask) = ask {
        marks.extend(settling_mark(true));
        marks.extend(verdict_mark(true));
        Some(Says {
            text: ask.subject.clone(),
            strong: None,
            ink: t.accent,
            wash: Some(t.accent.alpha(wash)),
            mark: Some(&attn_ui::icon::ASKS),
            keys: None,
        })
    } else if let Some(settle) = settle {
        marks.extend(verdict_mark(true));
        let (_, _, verb, _) = settling_said(settle);
        let said = match settle {
            Settle::Counting(_) => "Closing soon",
            Settle::Held | Settle::Frozen => "Closing paused",
            Settle::Kept => "Stays open",
        };
        Some(Says {
            text: said.into(),
            strong: None,
            ink: t.settle_ink,
            wash: Some(t.settle.alpha(wash)),
            mark: None,
            keys: (cx.keys.keep.as_ref())
                .filter(|_| !verb.is_empty())
                .map(|key| format!("{key} {verb}")),
        })
    } else if let Some((verdict, said, reason)) = verdict {
        let mut said = said.to_owned();
        if let Some(first) = said.get_mut(0..1) {
            first.make_ascii_uppercase();
        }
        let open = verdict == Verdict::Open;
        Some(Says {
            text: reason.to_owned(),
            strong: Some(said),
            ink: if open {
                t.text_primary
            } else {
                t.text_secondary
            },
            wash: Some(t.text_primary.alpha(0.08)),
            mark: Some(if open {
                &attn_ui::icon::EYE
            } else {
                &attn_ui::icon::CHECK
            }),
            keys: None,
        })
    } else if agent.offline {
        Some(Says {
            text: doing,
            strong: Some(format!("{} offline", agent.host.as_deref().unwrap_or(""))),
            ink: t.warning,
            wash: None,
            mark: Some(&attn_ui::icon::MACHINE),
            keys: None,
        })
    } else {
        Some(calm(doing))
    };
    static PINS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let wanted = PINS.get_or_init(|| {
        std::env::var("ATTN_PINS")
            .unwrap_or_else(|_| "role,plot,pr,machine".into())
            .split(',')
            .map(str::to_owned)
            .collect()
    });
    let name_w = width_of(agent.name.clone(), Type::Name);
    let mut left = match kind {
        Proto::Now => width - name_w.min(width * 0.75) - 26.0 * marks.len() as f32 - 8.0,
        Proto::Line => width - name_w.min(width * 0.42) - 26.0 * marks.len() as f32 - 200.0,
        Proto::Bare => 0.0,
    };
    let mut pins: Vec<El> = Vec::new();
    for pin in wanted {
        let piece: Option<(Vec<(Level, f32)>, Box<dyn Fn(Level) -> El>)> = match pin.as_str() {
            "role" => agent.role.as_ref().map(|r| {
                let w = super::chain::widths(r);
                let sizes = [Level::Full, Level::Icon];
                let sizes = sizes.iter().filter_map(|l| Some((*l, w.at(*l)?))).collect();
                (
                    sizes,
                    Box::new(move |l| super::chain::piece(id, session, r, l, t)) as _,
                )
            }),
            "plot" => agent.seed.as_ref().and_then(|s| {
                let w = super::seed_chip::plot_widths(s)?;
                let sizes = [Level::Full, Level::Short];
                let sizes = sizes.iter().filter_map(|l| Some((*l, w.at(*l)?))).collect();
                Some((
                    sizes,
                    Box::new(move |l| super::seed_chip::plot(id, s, l, t)) as _,
                ))
            }),
            "pr" => agent.provenance.as_ref().map(|p| {
                let w = super::provenance::widths(p);
                let sizes = [Level::Short, Level::Icon];
                let sizes = sizes.iter().filter_map(|l| Some((*l, w.at(*l)?))).collect();
                (
                    sizes,
                    Box::new(move |l| super::provenance::piece(id, session, p, l, t)) as _,
                )
            }),
            "machine" if !agent.offline => agent.host.as_ref().map(|h| {
                let w = super::host::widths(h, false);
                let sizes = [Level::Full, Level::Short];
                let sizes = sizes.iter().filter_map(|l| Some((*l, w.at(*l)?))).collect();
                (
                    sizes,
                    Box::new(move |l| super::host::piece(id, h, false, l, t)) as _,
                )
            }),
            "cost" => agent.usage.as_ref().map(|u| {
                let sizes = vec![(Level::Full, super::usage::width(u).full)];
                (
                    sizes,
                    Box::new(move |_| super::usage::piece(id, session, u, false, t)) as _,
                )
            }),
            "id" => Some((
                vec![(
                    Level::Full,
                    width_of(short(session).into_owned(), Type::Mono),
                )],
                Box::new(move |_| {
                    attn_ui::system::words(short(session).into_owned(), Type::Mono, t.text_tertiary)
                }) as _,
            )),
            _ => None,
        };
        let Some((sizes, draw)) = piece else {
            continue;
        };
        if let Some((level, w)) = sizes.into_iter().find(|(_, w)| w + 14.0 <= left) {
            left -= w + 14.0;
            pins.push(draw(level));
        }
    }
    let track = settle.and_then(|settle| settling_track(id, settle, cx.drains.get(session), t));
    attn_ui::blocks::proto_header(
        ProtoHeader {
            key: format!("tile.{id}"),
            width,
            leading: cx.chrome_leading,
            mark,
            name: agent.name.clone(),
            name_ink: look.title(t),
            says,
            pins,
            marks,
            ground: look.header_under(t),
            track,
            opacity: look.subline_opacity(),
        },
        t,
    )
}

fn is_browser(leaf: &Leaf) -> bool {
    matches!(&leaf.kind, LeafKind::Tile { kind, .. } if kind == crate::browser::KIND)
}

/// The width a browser's header keeps for its address before its controls go.
const ADDRESS_MINIMUM: f32 = 120.0;

/// How many controls a browser tile's header has room for beside Back, Forward and its address. A
/// tile not laid out yet has room for all.
fn browser_controls_room(desk: &super::Desk, leaf: &str, leading: f32) -> usize {
    let address = ADDRESS_MINIMUM + Size::Small.height();
    (desk.rects.get(&format!("tile.{leaf}"))).map_or(BROWSER_CONTROLS, |[_, _, width, _]| {
        TileHeader::actions_that_fit(width - leading, 2, address).min(BROWSER_CONTROLS)
    })
}

/// The favorite, Return to row, a pin, Reload, DevTools, Pop out and Close.
const BROWSER_CONTROLS: usize = 7;

/// A browser tile's own controls on each side of its address.
#[derive(Default)]
struct BrowserControls {
    before: Vec<El>,
    after: Vec<El>,
}

/// In a tile too narrow for them all, Back, Forward and Reload stay and the others give way:
/// DevTools first, then the pin and the favorite.
fn browser_controls(key: &str, leaf: &Leaf, focused: bool, cx: &TileCx) -> BrowserControls {
    let page = browser_page(cx.desktop, leaf);
    let kept = 3 + usize::from(focused);
    let mut spare = browser_controls_room(&cx.state.window.desk, &leaf.id, cx.chrome_leading)
        .saturating_sub(kept);
    let mut fits = |shown: bool| {
        let fits = shown && spare > 0;
        spare -= usize::from(fits);
        fits
    };
    let favorite = crate::browser::favorites::shown_is_one(cx.state, &page)
        .filter(|_| fits(crate::browser::hosts_pages()));
    let pin = fits(crate::browser::shows_one_page(cx.state, &page));
    let devtools = fits(crate::browser::inspectable(&page));
    BrowserControls {
        before: [
            Some(step_button(key, &page, Step::Back, cx)),
            Some(step_button(key, &page, Step::Forward, cx)),
            favorite.map(|on| favorite_button(key, page.clone(), on, cx.t)),
        ]
        .into_iter()
        .flatten()
        .collect(),
        after: [
            pin.then(|| pin_tab_button(key, page.clone(), cx)),
            Some(reload_button(key, page.clone(), cx.t)),
            devtools.then(|| devtools_button(key, page, cx)),
        ]
        .into_iter()
        .flatten()
        .collect(),
    }
}

fn bot_header(
    leaf: &Leaf,
    session: &Session,
    bot: &attn_protocol::Bot,
    look: &super::tile_look::Look,
    cx: &TileCx,
) -> El {
    let t = cx.t;
    let key = format!("tile.{}", leaf.id);
    let dot = crate::sidebar::state_mark(
        &key,
        &crate::sidebar::AgentRow::of(session, cx.facts, false),
        attn_ui::system::DotSize::Small,
        t,
    );
    let description = bot.description.as_deref().filter(|d| !d.is_empty());
    let page_open = cx.desktop.leaves().into_iter().any(|l| {
        let Some((kind, params)) = l.tile() else {
            return false;
        };
        if kind != crate::module::KIND {
            return false;
        }
        serde_json::from_str::<serde_json::Value>(params).is_ok_and(|v| {
            v.get("module").and_then(serde_json::Value::as_str) == Some("bots")
                && v.get("screen").and_then(serde_json::Value::as_str) == Some("page")
                && v.get("subject")
                    .and_then(|s| s.get("bot"))
                    .and_then(serde_json::Value::as_str)
                    == Some(bot.id.as_str())
        })
    });
    let bot_id = bot.id.clone();
    let page_btn = El::from(
        attn_ui::system::Button::new("Page")
            .look(if page_open {
                attn_ui::system::Look::Quiet
            } else {
                attn_ui::system::Look::Plain
            })
            .size(attn_ui::system::Size::Compact)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                if let Err(why) = crate::sidebar::bots::open_page(state, &bot_id, tx) {
                    state.window.notify(why, tx);
                }
            })
            .build(t)
            .key(format!("{key}.bot.page")),
    )
    .label(format!("Open {}'s page", bot.name));
    let name_line = attn_ui::blocks::Inline::joined()
        .child(
            attn_ui::system::words(bot.name.clone(), attn_ui::system::Type::Name, look.title(t))
                .single_line()
                .truncate()
                .shrink(),
        )
        .child(dot);
    let title = match description {
        Some(desc) => col().min_w(0.0).child(name_line).child(
            attn_ui::system::words(
                desc.to_owned(),
                attn_ui::system::Type::Small,
                t.text_secondary,
            )
            .single_line()
            .truncate()
            .shrink(),
        ),
        None => name_line,
    };
    let header = TileHeader::tile(&key)
        .leading(cx.chrome_leading)
        .mark(attn_ui::blocks::monogram(
            &bot.name,
            attn_ui::blocks::MonogramSize::Regular,
            t,
        ))
        .title_control(title)
        .push(page_btn);
    look.header(header.build(), t)
}

fn folded_header(leaf: &Leaf, title: &str, look: &super::tile_look::Look, cx: &TileCx) -> El {
    let t = cx.t;
    let key = format!("tile.{}", leaf.id);
    let session = pane_of(cx.desktop, &leaf.id)
        .and_then(|pane| cx.sessions.iter().find(|s| s.id == pane.session_id));
    let header = match session {
        Some(_) => TileHeader::agent(&key),
        None => TileHeader::tile(&key),
    }
    .folded()
    .leading(cx.chrome_leading)
    .title(title.to_owned(), look.title(t));
    let header = match session {
        Some(session) => {
            let agent = crate::sidebar::AgentRow::of(session, cx.facts, false);
            let mark = crate::sidebar::state_mark(&key, &agent, attn_ui::system::DotSize::Small, t);
            let waiting = matches!(
                agent.state,
                crate::sidebar::AgentState::WaitingInput
                    | crate::sidebar::AgentState::PendingApproval
            );
            let mark = if waiting {
                glowing(mark, agent.state.ink(t), t)
            } else {
                mark
            };
            header.mark(mark).push(
                attn_ui::system::words(
                    short(&session.id).into_owned(),
                    attn_ui::system::Type::Mono,
                    t.text_tertiary,
                )
                .single_line(),
            )
        }
        None => header,
    };
    look.header(header.build(), t)
}

fn glowing(mark: El, ink: rune::Color, t: &Tokens) -> El {
    let (reach, blur) = FOLDED_GLOW;
    let alpha = if t.dark { 0.6 } else { 0.35 };
    let glow = attn_ui::system::rounded(rune::el(), attn_ui::system::Radius::Round)
        .pin(Some(-reach), Some(-reach), Some(-reach), Some(-reach))
        .fill(ink.alpha(alpha))
        .blur(blur)
        .inert();
    rune::el().child(glow).child(mark)
}

/// The halo behind a waiting agent's mark in a folded header: how far it reaches past the mark,
/// and how far it blurs, in points.
const FOLDED_GLOW: (f32, f32) = (3.0, 6.0);

/// The two lines of an agent's header: what it is at their start, and facts about it at their
/// end.
fn agent_lines(
    header: TileHeader,
    (leaf, session): (&str, &str),
    (agent, settle): (&AgentHeader, Option<&Settle>),
    opacity: f32,
    cx: &TileCx,
) -> TileHeader {
    let t = cx.t;
    let role = (agent.role.as_ref())
        .zip(agent.shows(Piece::Role))
        .map(|(role, level)| super::chain::piece(leaf, session, role, level, t));
    let routing = (agent.delegates.as_ref())
        .filter(|_| agent.shows(Piece::Routing).is_some())
        .map(|delegates| super::delegates::piece(leaf, delegates, t));
    let host = (agent.host.as_ref())
        .zip(agent.shows(Piece::Host))
        .map(|(name, level)| super::host::piece(leaf, name, agent.offline, level, t));
    let (host_below, host_above) = if agent.host_below {
        (host, None)
    } else {
        (None, host)
    };
    let settling = settle.map(|settle| {
        let icon = agent.level(Piece::Settling) == Level::Icon;
        settling_chip(leaf, settle, session, cx.keys.keep.as_deref(), icon, t)
    });
    let verdict = agent.verdict.as_ref().map(|chip| {
        let icon = agent.level(Piece::Verdict) == Level::Icon;
        super::verdict::view(leaf, chip, icon, t)
    });
    let ask = agent.ask.as_ref().map(|chip| {
        let level = match agent.level(Piece::Ask) {
            Level::Icon | Level::Hidden => crate::asks::ChipLevel::Icon,
            Level::Short => crate::asks::ChipLevel::Short,
            Level::Full => crate::asks::ChipLevel::Full,
        };
        crate::asks::chip(leaf, session, chip, level, t)
    });

    let plot = (agent.seed.as_ref())
        .filter(|seed| super::seed_chip::plot_widths(seed).is_some())
        .zip(agent.shows(Piece::Plot))
        .map(|(seed, level)| super::seed_chip::plot(leaf, seed, level, t));
    let usage = (agent.usage.as_ref())
        .filter(|_| agent.shows(Piece::Usage).is_some())
        .map(|usage| super::usage::piece(leaf, session, usage, agent.usage_open, t));
    let provenance = (agent.provenance.as_ref())
        .zip(agent.shows(Piece::Provenance))
        .map(|(line, level)| {
            let piece = super::provenance::piece(leaf, session, line, level, t);
            let last = usage.is_none() && host_below.is_none();
            if last && super::provenance::ends_in_a_press(line, level) {
                HeaderPiece::ends_line(piece)
            } else {
                piece
            }
        });
    let usage = match host_below {
        None => usage.map(HeaderPiece::ends_line),
        Some(_) => usage,
    };

    let titled = agent.untold_seed().is_some() && !agent.about_is_a_mark;
    let seed =
        (agent.seed.as_ref()).map(|seed| super::seed_chip::piece(leaf, session, seed, titled, t));
    let otherwise = (!titled && !agent.about_is_a_mark).then(|| {
        attn_ui::system::words(
            agent.otherwise.clone(),
            attn_ui::system::Type::Small,
            t.text_tertiary,
        )
        .single_line()
        .truncate()
        .shrink()
        .min_w(0.0)
    });
    let header = match role {
        Some(role) => header.beside_title(role),
        None => header,
    };
    header
        .hover_over_title(agent.actions_over_name)
        .facts(routing.into_iter().chain(host_above).collect())
        .signals(settling.into_iter().chain(verdict).chain(ask).collect())
        .subline(
            format!("tile.{leaf}.subline"),
            seed.into_iter().chain(otherwise).collect(),
            [plot, provenance, usage, host_below]
                .into_iter()
                .flatten()
                .collect(),
            opacity,
        )
}

fn copy_id_button(key: &str, session: &str, t: &Tokens) -> El {
    let id = session.to_owned();
    header_button(
        format!("{key}.id"),
        format!("Copy session id {}", short(session)),
        &attn_ui::icon::COPY,
        Place::Agent,
        t,
        move |_, tx| tx.copy(id.clone()),
    )
}

fn rename_button(key: &str, session: &Session, title: &str, t: &Tokens) -> El {
    let (id, under) = (session.id.clone(), format!("{key}.rename"));
    header_button(
        under.clone(),
        format!("Rename session {title}"),
        &attn_ui::icon::PENCIL,
        Place::Agent,
        t,
        move |state, tx| {
            let opener = crate::sidebar::rename::Opener::Control(under.clone());
            crate::sidebar::rename::session(state, &id, opener, tx)
        },
    )
}

fn focus_button(key: &str, desktop: &str, leaf: &str, title: &str, cx: &TileCx) -> El {
    let (desktop, leaf) = (desktop.to_owned(), leaf.to_owned());
    header_button(
        format!("{key}.focus"),
        with_key(&format!("Focus agent {title}"), cx.keys.focus.as_ref()),
        &attn_ui::icon::FOCUS_AGENT,
        Place::Agent,
        cx.t,
        move |state, tx| super::actions::focus_leaf(state, &desktop, &leaf, tx),
    )
}

fn focus_document_button(key: &str, desktop: &str, leaf: &str, cx: &TileCx) -> El {
    let room = Room::of(leaf);
    let (desktop, leaf) = (desktop.to_owned(), leaf.to_owned());
    let help = with_key("Focus document", cx.keys.focus.as_ref());
    let press = move |state: &mut State, tx: &mut Tx| {
        super::actions::focus_leaf(state, &desktop, &leaf, tx)
    };
    let button: El = match room {
        Room::Wide => SystemButton::new("Focus")
            .look(Look::Plain)
            .size(Size::Compact)
            .help(help)
            .on_press(press)
            .build(cx.t)
            .into(),
        Room::Medium | Room::Narrow => icon_button(
            format!("{key}.focus"),
            "Focus document",
            &attn_ui::icon::FOCUS_DOCUMENT,
            IconSize::Regular,
        )
        .size(Size::Compact)
        .help(help)
        .on_press(press)
        .build(cx.t)
        .into(),
    };
    button.key(format!("{key}.focus")).label("Focus document")
}

fn close_tile_button(key: &str, desktop: &str, leaf: &str, t: &Tokens) -> El {
    let (desktop, leaf) = (desktop.to_owned(), leaf.to_owned());
    header_button(
        format!("{key}.close"),
        "Close tile".to_owned(),
        attn_ui::glyph::TIMES,
        Place::Tile,
        t,
        move |state, tx| super::actions::remove_tile(state, desktop.clone(), leaf.clone(), tx),
    )
}

fn return_to_row(key: &str, desktop: &str, cx: &TileCx) -> El {
    let desktop = desktop.to_owned();
    header_button(
        format!("{key}.return"),
        with_key("Return to row", cx.keys.focus.as_ref()),
        &attn_ui::icon::UNFOCUS,
        Place::Tile,
        cx.t,
        move |state, tx| super::actions::return_to_row(state, &desktop, tx),
    )
}

#[derive(Clone, Copy)]
enum Place {
    Agent,
    Tile,
}

fn header_button(
    key: String,
    label: String,
    glyph: impl Into<attn_ui::Glyph>,
    place: Place,
    t: &Tokens,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let (size, icon, ink) = match place {
        Place::Agent => (Size::Small, IconSize::Small, t.text_dimmed),
        Place::Tile => (Size::Compact, IconSize::Regular, t.text_muted),
    };
    icon_button(key, label, glyph, icon)
        .size(size)
        .ink(ink)
        .on_press(press)
        .build(t)
        .into()
}

fn new_tab_button(key: &str, page: attn_client::TileKey, cx: &TileCx) -> El {
    icon_button(
        format!("{key}.new-tab"),
        with_key("New tab", cx.keys.new_tab.as_ref()),
        attn_ui::glyph::PLUS,
        IconSize::Small,
    )
    .size(Size::Small)
    .ink(cx.t.text_muted)
    .on_press(move |state: &mut State, tx: &mut Tx| crate::browser::new_tab(state, &page, tx))
    .build(cx.t)
    .into()
}

fn favorite_button(key: &str, page: attn_client::TileKey, on: bool, t: &Tokens) -> El {
    let (label, icon, ink) = match on {
        true => (
            "Remove from favorites",
            &attn_ui::icon::STAR_SOLID,
            t.accent,
        ),
        false => ("Add to favorites", &attn_ui::icon::STAR, t.text_muted),
    };
    icon_button(format!("{key}.favorite"), label, icon, IconSize::Regular)
        .size(Size::Compact)
        .ink(ink)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            crate::browser::favorites::toggle_shown(state, &page, tx)
        })
        .build(t)
        .into()
}

fn pin_tab_button(key: &str, page: attn_client::TileKey, cx: &TileCx) -> El {
    header_button(
        format!("{key}.pin-tab"),
        with_key(crate::browser::pin_label(false), cx.keys.pin.as_ref()),
        &attn_ui::icon::PIN,
        Place::Tile,
        cx.t,
        move |state, tx| crate::browser::toggle_pin(state, &page, None, tx),
    )
}

fn step_button(key: &str, page: &attn_client::TileKey, step: Step, cx: &TileCx) -> El {
    let (name, label, icon, chord) = match step {
        Step::Back => ("back", "Back", &attn_ui::icon::BACK, &cx.keys.back),
        Step::Forward => (
            "forward",
            "Forward",
            &attn_ui::icon::FORWARD,
            &cx.keys.forward,
        ),
    };
    let allowed = crate::browser::history(cx.state, page).allows(step);
    let (pressed, aside) = (page.clone(), page.clone());
    let button: El = icon_button(
        format!("{key}.{name}"),
        with_key(label, chord.as_ref()),
        icon,
        IconSize::Regular,
    )
    .size(Size::Compact)
    .ink(cx.t.text_muted)
    .disabled(!allowed)
    .on_press(move |_: &mut State, tx: &mut Tx| crate::browser::step(&pressed, step, tx))
    .build(cx.t)
    .into();
    if !allowed {
        return button;
    }
    button.on_middle_press(move |_: &mut State, _: &mut Tx| {
        crate::browser::open_step_behind(&aside, step);
    })
}

fn reload_button(key: &str, page: attn_client::TileKey, t: &Tokens) -> El {
    header_button(
        format!("{key}.reload"),
        "Reload browser".into(),
        attn_ui::glyph::RELOAD,
        Place::Tile,
        t,
        move |_, _| crate::browser::reload(&page),
    )
}

fn devtools_button(key: &str, page: attn_client::TileKey, cx: &TileCx) -> El {
    let page = crate::browser::PageId::Tile(page);
    header_button(
        format!("{key}.devtools"),
        with_key("Show or hide DevTools", cx.keys.devtools.as_ref()),
        &attn_ui::icon::DEVTOOLS,
        Place::Tile,
        cx.t,
        move |_, _| {
            crate::browser::toggle_devtools(&page);
        },
    )
}

fn pop_out_button(desktop: &str, leaf: &str, popped: bool, place: Place, cx: &TileCx) -> El {
    let (label, glyph) = if popped {
        ("Bring back tile", &attn_ui::icon::BRING_BACK)
    } else {
        ("Pop out tile", &attn_ui::icon::POP_OUT)
    };
    let (desktop, leaf_id) = (desktop.to_owned(), leaf.to_owned());
    header_button(
        format!("tile.{leaf}.popout"),
        with_key(label, cx.keys.pop_out.as_ref()),
        glyph,
        place,
        cx.t,
        move |state, tx| super::windows::toggle_leaf(state, &desktop, &leaf_id, tx),
    )
}

fn settling_said(settle: &Settle) -> (&'static str, &'static str, &'static str, Settling) {
    match settle {
        Settle::Counting(_) => ("Keep this turn", "SETTLING…", "keep", Settling::Counting),
        Settle::Held => (
            "Keep this turn",
            "SETTLING PAUSED",
            "keep",
            Settling::Paused,
        ),
        Settle::Kept => (
            "Turn kept; undo to let it auto-settle again",
            "TURN KEPT",
            "undo",
            Settling::Kept,
        ),
        Settle::Frozen => (
            "Settling paused while the host is unreachable",
            "SETTLING PAUSED",
            "",
            Settling::Paused,
        ),
    }
}

fn settling_widths(settle: &Settle, keep_key: Option<&str>) -> Widths {
    let (_, said, verb, _) = settling_said(settle);
    let keys = keep_key
        .filter(|_| *settle != Settle::Frozen)
        .map(|key| (key, verb));
    let (full, mark) = SettlingChip::widths(said, keys);
    Widths {
        full,
        short: None,
        icon: Some(mark),
    }
}

fn settling_chip(
    leaf: &str,
    settle: &Settle,
    session: &str,
    keep_key: Option<&str>,
    icon: bool,
    t: &Tokens,
) -> El {
    let (label, said, verb, stands) = settling_said(settle);
    let session = session.to_owned();
    let frozen = *settle == Settle::Frozen;
    SettlingChip::new(format!("tile.{leaf}.settling"), label, said, stands)
        .keys(
            keep_key
                .filter(|_| !frozen)
                .map(|key| (key.to_owned(), verb)),
        )
        .mark_only(icon)
        .disabled(frozen)
        .build(t, move |state: &mut State| {
            let _ = state.daemon.send(&attn_protocol::CancelCountdownMessage {
                session_id: session.clone(),
                ..attn_protocol::CancelCountdownMessage::new()
            });
        })
}

fn settling_track(
    leaf: &str,
    settle: &Settle,
    drain: Option<&attn_ui::blocks::Countdown>,
    t: &Tokens,
) -> Option<El> {
    if *settle == Settle::Kept {
        return None;
    }
    let line = rune::Shape::new().view_box(1.0, 1.0).line(
        [0.0, 0.5],
        [1.0, 0.5],
        1.0,
        rune::LineCap::Butt,
        t.settle,
    );
    let fill = rune::canvas(line)
        .key(format!("tile.{leaf}.settling.track"))
        .w_full()
        .h_full();
    let fill = match (settle, drain) {
        (Settle::Counting(_), Some(c)) => fill.live_trim(&c.drain),
        _ => fill.opacity(0.45),
    };
    Some(
        el().w_full()
            .h_full()
            .fill(t.settle.alpha(0.16))
            .child(fill),
    )
}

fn ime_caret(terminals: &Terminals, runtime_id: &str, theme: &TerminalColors) -> Option<El> {
    let at = terminals.caret(runtime_id)?;
    let key = format!("terminal.{runtime_id}.caret");
    let (Some(preedit), Some((size, h))) = (
        terminals.preedit(runtime_id),
        terminals.cell_font(runtime_id),
    ) else {
        return Some(el().key(key).absolute(0.0, 0.0).live_rect(at).ime_cursor());
    };
    let caret = el().key(key).absolute(0.0, 0.0).live_rect(at).ime_cursor();
    let color = attn_ui::colors::rgb;
    Some(
        caret.child(
            attn_ui::blocks::preedit(
                preedit.to_owned(),
                size,
                h,
                color(theme.fg),
                color(theme.bg),
            )
            .key(format!("terminal.{runtime_id}.preedit"))
            .absolute(0.0, 0.0),
        ),
    )
}

pub(crate) fn ask_terminal(
    state: &State,
    (runtime, session): (&str, &str),
    held: bool,
    scale: f32,
    t: &Tokens,
) -> El {
    let colors = crate::color_scheme(&state.facts.settings)
        .colors(t.dark)
        .terminal;
    let slot = embedded_terminal(state, &colors, (runtime, session), held, scale);
    let nowhere = Holder {
        desktop: String::new(),
        pane: String::new(),
    };
    let drops = &state.window.desk.file_drops;
    let slot = super::file_drop::zone(slot, (runtime, session), nowhere, drops, t);
    let bringing = super::file_drop::notice(drops, runtime, t);
    under_notices(
        slot,
        runtime,
        bringing.into_iter().collect(),
        &state.terminals,
        t,
    )
}

fn under_notices(
    slot: El,
    runtime: &str,
    notices: Vec<attn_ui::blocks::Block>,
    terminals: &Terminals,
    t: &Tokens,
) -> El {
    if notices.is_empty() {
        return slot;
    }
    let (_, slot_h) = terminals.slot_size(runtime).unwrap_or_default();
    let rows = ROWS_UNDER_NOTICES * terminals.row_height().unwrap_or_default();
    slot.child(attn_ui::blocks::terminal_notices(
        format!("terminal.{runtime}.notices"),
        notices,
        (slot_h - rows).max(0.0),
        t,
    ))
}

pub(crate) fn embedded_terminal(
    state: &State,
    colors: &TerminalColors,
    (runtime, session): (&str, &str),
    held: bool,
    scale: f32,
) -> El {
    let terminals = &state.terminals;
    let caret = held
        .then(|| ime_caret(terminals, runtime, colors))
        .flatten();
    let pointing_link =
        terminals.pointing_link() == Some(runtime) || terminals.pointing_mark(runtime);
    let nowhere = Holder {
        desktop: String::new(),
        pane: String::new(),
    };
    terminal_slot(
        terminals.slot(runtime, scale),
        (runtime, session),
        ("Terminal", held && !state.window.control_focused),
        nowhere,
        caret,
        pointing_link,
        (colors, scale),
    )
}

fn terminal_slot(
    slot: El,
    (runtime_id, session): (&str, &str),
    (title, held): (&str, bool),
    tile: Holder,
    caret: Option<El>,
    pointing_link: bool,
    (theme, scale): (&TerminalColors, f32),
) -> El {
    let id = runtime_id.to_owned();
    let (pointing, pressing, wheeling, leaving) = (id.clone(), id.clone(), id.clone(), id.clone());
    let (moved_over, left, reader) = (session.to_owned(), session.to_owned(), session.to_owned());
    let slot = attn_ui::system::holds_keys(slot, held)
        .key(crate::terminal::slot_key(runtime_id))
        .label(title.to_owned())
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(attn_ui::colors::rgb(theme.bg))
        .effect(crate::terminal::mark(runtime_id))
        .on_layout_tx(move |state: &mut State, [_, _, w, h], tx: &mut Tx| {
            state.terminals.laid_out(&id, (w, h), scale, tx);
            tx.live_only();
        })
        .on_pointer_move_local(move |state: &mut State, p, tx: &mut Tx| {
            let mods = (report_mods(tx.mods()), accelerator(tx.mods()));
            let now = tx.clock();
            let held = p.pressing;
            let pointing_changed =
                state
                    .terminals
                    .pointer_moved(&pointing, (p.x, p.y), held, mods, now);
            let over_mark = (tx.mods().alt && !held).then_some((p.x, p.y));
            let mark_changed = state.terminals.hover_mark(&pointing, over_mark);
            super::header_pop::pointer(state, &pointing, &moved_over, !held, tx);
            if !pointing_changed && !mark_changed {
                tx.live_only();
            }
        })
        .on_hover_change(move |state: &mut State, inside, tx: &mut Tx| {
            if !inside {
                super::header_pop::pointer(state, &leaving, &left, false, tx);
            }
            let mark_changed = !inside && state.terminals.hover_mark(&leaving, None);
            if (inside || !state.terminals.pointer_left(&leaving)) && !mark_changed {
                tx.live_only();
            }
        })
        .cursor(if pointing_link {
            rune::Cursor::Pointer
        } else {
            rune::Cursor::Text
        })
        .pointer_buttons([PointerButton::Middle, PointerButton::Secondary])
        .on_drag(move |state: &mut State, d: &mut Drag, tx: &mut Tx| {
            let mods = report_mods(tx.mods());
            match d.phase {
                rune::Phase::Down => {
                    super::arrange::end(&mut state.window);
                    crate::annotations::draft::pressed_anywhere(state, tx);
                    let button = match tx.button() {
                        PointerButton::Middle => mouse::MIDDLE,
                        PointerButton::Secondary => mouse::SECONDARY,
                        _ => mouse::PRIMARY,
                    };
                    let opens = button == mouse::PRIMARY
                        && accelerator(tx.mods())
                        && state.terminals.presses_mark(&pressing, (d.x, d.y));
                    let reported = !opens
                        && state
                            .terminals
                            .pointer_pressed(&pressing, button, (d.x, d.y), mods);
                    if !reported
                        && button == mouse::PRIMARY
                        && let Some(text) = state.terminals.select_press(
                            &pressing,
                            (d.x, d.y),
                            d.clicks,
                            tx.mods().alt,
                        )
                    {
                        tx.copy(text);
                    }
                }
                rune::Phase::Move => {
                    state.terminals.select_drag(&pressing, (d.x, d.y));
                    tx.live_only();
                }
                rune::Phase::Up => {
                    let at = (!d.cancelled()).then_some((d.x, d.y));
                    let mods = if d.cancelled() { 0 } else { mods };
                    state.terminals.pointer_released(&pressing, at, mods);
                    let at = (d.x, d.y);
                    match state.terminals.select_release(&pressing) {
                        Release::Copied(text) => tx.copy(text),
                        Release::Opened(mark) if !d.cancelled() => {
                            crate::annotations::draft::opened(state, &pressing, &mark, at, tx);
                        }
                        Release::Anchored(anchor) if !d.cancelled() => {
                            crate::annotations::draft::anchored(state, &pressing, &anchor, at, tx);
                        }
                        Release::Missed(miss, text) => {
                            if !d.cancelled() {
                                crate::annotations::draft::missed(state, &pressing, miss, at, tx);
                            }
                            if let Some(text) = text {
                                tx.copy(text);
                            }
                        }
                        Release::Click if !d.cancelled() && accelerator(tx.mods()) => {
                            let from = From::terminal(state, &tile, &reader);
                            if let Some(mark) = state.terminals.mark_at(&pressing, at) {
                                let place = super::header_pop::Place::Terminal {
                                    runtime: pressing.clone(),
                                    reader: reader.clone(),
                                };
                                super::header_pop::open_mark(state, place, mark, from, tx);
                                return;
                            }
                            let beside = tx.mods().shift && !tile.desktop.is_empty();
                            let in_app = (from.in_ask() || beside) && crate::browser::hosts_pages();
                            let opened =
                                state
                                    .terminals
                                    .open_link_at(&pressing, (d.x, d.y), in_app, tx);
                            crate::terminal::show_opened(state, opened, &tile, &reader, tx);
                        }
                        Release::Click if !d.cancelled() => {
                            state.terminals.click(&pressing, (d.x, d.y));
                        }
                        _ => {}
                    }
                    if !d.cancelled() && tx.button() == PointerButton::Secondary {
                        super::terminal_menu::open(
                            state,
                            &pressing,
                            (d.x, d.y),
                            d.window_point(),
                            tx,
                        );
                    }
                    tx.live_only();
                }
            }
        });
    let screen = el().absolute(0.0, 0.0).w_full().h_full().on_wheel(
        move |state: &mut State, e, tx: &mut Tx| {
            tx.live_only();
            state.terminals.wheel(&wheeling, &e, tx.clock())
        },
    );
    slot.child(screen).children(caret)
}

fn press_tile(state: &mut State, tile: &Holder, tx: &mut Tx) {
    super::peek::dismiss(state, tx);
    super::actions::activate_pressed(state, &tile.desktop, &tile.pane, tx);
}

fn report_mods(mods: Mods) -> u8 {
    mouse::modifiers(mods.shift, mods.alt, mods.ctrl)
}
