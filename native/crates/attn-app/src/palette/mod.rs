mod agents;
mod asking;
mod chain;
pub(crate) mod commands;
mod said;
mod view;

pub(crate) use asking::ask;
pub(crate) use said::poll;
pub(crate) use view::{Place, row_face};

use std::rc::Rc;

use attn_protocol::{
    CommandUsage, GetCommandUsageMessage, GetCommandUsageResultMessage, ProfileID,
    RecordCommandUsageMessage, RecordCommandUsageResultMessage, Session, SessionDelegationRole,
    SetSessionRoutingMessage,
};
use rune::{Key, KeyEvent, TextEdit, Tx};

use attn_ui::finder::Hint;

use crate::keymap::Binding;
use crate::requests::Refused;
use crate::said::Conversation;
use crate::shell::{Layer, Palette};
use crate::sidebar::model::{self, AgentRow, display_name};
use crate::sidebar::queue::{self, QueueActions};
use crate::sidebar::snooze::{self, CHOICES, Choice};
use crate::{Action, State};

pub(crate) use view::{peek, view};

const FIELD: &str = "palette.field";
const COMMANDS: char = '>';

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Face {
    Agents,
    Commands,
}

fn face(query: &str) -> Face {
    if query.starts_with(COMMANDS) {
        Face::Commands
    } else {
        Face::Agents
    }
}

#[derive(Default)]
pub struct Search {
    pub(crate) query: TextEdit,
    pub(crate) tile: Option<crate::shell::Holder>,
    highlight: Option<String>,
    history: History,
    opening: u64,
    pointer: Option<(f32, f32)>,
    snoozing: Option<Snoozing>,
    moving: Option<Moving>,
    routing: Option<Routing>,
    asking: Option<asking::Asking>,
    /// Whether the palette was open at the last poll, so that the poll after it closes ends its search.
    was_open: bool,
}

#[derive(Default)]
enum History {
    #[default]
    Loading,
    Ready(Vec<CommandUsage>),
}

struct Snoozing {
    session: attn_protocol::SessionID,
    opened_ms: i64,
    query: TextEdit,
}

struct Moving {
    desktop: String,
    leaf: String,
    from_commands: Option<TextEdit>,
}

struct Routing {
    session: attn_protocol::SessionID,
    from_commands: TextEdit,
}

pub(crate) struct Row {
    pub(crate) key: String,
    pub(crate) label: String,
    pub(crate) look: Look,
    pick: Option<Pick>,
}

impl Row {
    pub(crate) fn selectable(&self) -> bool {
        self.pick.is_some()
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Icon {
    Context,
    Attention,
    Keys,
    Desktops,
    Notebook,
    Notifications,
    Garden,
    Delegation,
    Automations,
    Editor,
    ChiefSetup,
    ChiefStart,
    ChiefClose,
    OfModule(&'static rune::Icon),
}

impl Icon {
    /// A module's icon has no word: the row's title says what the command does.
    pub(crate) fn word(self) -> Option<&'static str> {
        Some(match self {
            Icon::OfModule(_) => return None,
            Icon::Context => "Context",
            Icon::Attention => "Attention",
            Icon::Keys => "Keys",
            Icon::Desktops => "Desktops",
            Icon::Notebook => "Notebook",
            Icon::Notifications => "Notifications",
            Icon::Garden => "Garden",
            Icon::Delegation => "Delegation",
            Icon::Automations => "Automations",
            Icon::Editor => "Editor",
            Icon::ChiefSetup | Icon::ChiefStart | Icon::ChiefClose => "Chief",
        })
    }

    /// The icon a module names for its command, or the one of a row that names none.
    fn declared(name: Option<&str>) -> Icon {
        name.and_then(attn_ui::icon::named)
            .map_or(Icon::Context, Icon::OfModule)
    }

    pub(crate) fn glyph(self) -> attn_ui::Glyph {
        use attn_ui::{glyph, icon};
        match self {
            Icon::Context => (&icon::CONTEXT).into(),
            Icon::Attention => (&icon::ATTENTION).into(),
            Icon::Notifications => (&icon::BELL).into(),
            Icon::Keys => (&icon::KEYBOARD).into(),
            Icon::Desktops => (&icon::BOARD).into(),
            Icon::Notebook => (&icon::NOTEBOOK).into(),
            Icon::Garden => (&icon::GARDEN).into(),
            Icon::Delegation => glyph::SITEMAP.into(),
            Icon::Automations => (&icon::AUTOMATIONS).into(),
            Icon::Editor => (&icon::EDITOR).into(),
            Icon::ChiefSetup => (&icon::CHIEF).into(),
            Icon::ChiefStart => glyph::SUNRISE.into(),
            Icon::ChiefClose => (&icon::MOON).into(),
            Icon::OfModule(icon) => icon.into(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    Unreachable,
    Chief,
    Snoozed,
    Approval,
    Waiting,
    Working,
    Idle,
}

impl Status {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Status::Unreachable => "unreachable",
            Status::Chief => "chief",
            Status::Snoozed => "snoozed",
            Status::Approval => "approval",
            Status::Waiting => "waiting",
            Status::Working => "working",
            Status::Idle => "idle",
        }
    }
}

pub(crate) enum Look {
    Command {
        icon: Option<Icon>,
        description: Option<String>,
        aside: Option<String>,
        shortcut: Option<Vec<String>>,
    },
    Agent {
        agent: Box<AgentRow>,
        role: Option<SessionDelegationRole>,
        crew: bool,
        status: Status,
        bot: Option<attn_ui::blocks::BotFace>,
        slot: String,
        age: String,
        tag: Option<String>,
    },
    Tile {
        icon: &'static rune::Icon,
        word: &'static str,
        /// What else tells a browser's tab apart, such as its page's title beside its own name.
        detail: Option<String>,
        slot: String,
    },
    Member {
        chief: bool,
        unconfigured: bool,
        desk: Option<String>,
    },
    /// An open ask with no agent left, and what the queue says under it.
    Ask {
        left: String,
        age: String,
        tag: Option<String>,
    },
    Choice {
        detail: String,
        chosen: Option<bool>,
    },
    Conversation(Rc<Conversation>),
    /// The way to Sessions with the same search.
    AllConversations,
    Divider,
}

enum Pick {
    Command {
        id: String,
        action: Action,
    },
    Open(Action),
    /// A tab of a browser tile, by its id and its place in the tile.
    Tab {
        page: attn_client::TileKey,
        id: String,
        index: usize,
    },
    Snooze(Choice),
    MoveToDesktop(Option<String>),
    Route(Option<String>),
    Answer(asking::Answer),
}

pub(crate) enum Mode {
    Agents,
    Commands,
    Snooze { name: String },
    MoveToDesktop { name: String, from_commands: bool },
    Route { name: String },
    Ask(asking::Question),
}

pub(crate) struct Listing {
    pub(crate) mode: Mode,
    pub(crate) rows: Vec<Row>,
    pub(crate) count: Option<String>,
    pub(crate) loading: bool,
}

fn blocked_by_modal(state: &State) -> bool {
    matches!(
        state.window.layer(),
        Some(
            Layer::Settings
                | Layer::Shortcuts
                | Layer::ShortcutEditor
                | Layer::WhatsNew
                | Layer::DiagnosticReport
        )
    )
}

pub(crate) fn open(state: &mut State, wanted: Face, tx: &mut Tx) {
    if blocked_by_modal(state) {
        return;
    }
    if is_open(state) {
        let asking = state.window.search.asking.take();
        if state.window.search.routing.take().is_some() || asking.is_some() {
            let search = &mut state.window.search;
            search.query = at_end(match wanted {
                Face::Commands => ">".to_owned(),
                Face::Agents => String::new(),
            });
            search.highlight = None;
            if wanted == Face::Commands && asking.is_some_and(|a| !a.is_from_commands()) {
                search.opening += 1;
                ask_history(state, tx);
            }
            return;
        }
        if let Some(moving) = state.window.search.moving.take() {
            let search = &mut state.window.search;
            search.query = at_end(match wanted {
                Face::Commands => ">".to_owned(),
                Face::Agents => String::new(),
            });
            search.highlight = None;
            if wanted == Face::Commands && moving.from_commands.is_none() {
                search.opening += 1;
                ask_history(state, tx);
            }
            return;
        }
        let snoozing = state.window.search.snoozing.is_some();
        leave_snooze(state);
        let search = &mut state.window.search;
        let text = search.query.text.clone();
        if face(&text) == wanted {
            if !snoozing {
                close(state, tx);
            }
            return;
        }
        let turned = match wanted {
            Face::Commands => format!("{COMMANDS}{text}"),
            Face::Agents => text[COMMANDS.len_utf8()..].to_owned(),
        };
        search.query = at_end(turned);
        search.highlight = None;
        hold_resting(state);
        return;
    }
    let pointed = crate::sidebar::bar_peek::pointed(state).filter(|_| wanted == Face::Agents);
    state.window.open_layer(Layer::Palette(Palette::Search));
    state.tick(tx);
    state.window.search.tile = state.window.acting_override().cloned();
    let search = &mut state.window.search;
    search.query = at_end(match wanted {
        Face::Commands => ">".to_owned(),
        Face::Agents => String::new(),
    });
    search.highlight = pointed.clone();
    search.pointer = None;
    search.snoozing = None;
    search.moving = None;
    search.routing = None;
    search.asking = None;
    search.opening += 1;
    hold_resting(state);
    if let Some(pointed) = pointed {
        let row = Some(view::row_key_of(&pointed));
        attn_ui::finder::reveal(tx, view::LIST, row);
    }
    ask_history(state, tx);
    tx.focus_and_reveal(FIELD, false);
}

pub(crate) fn open_move_to_desktop(state: &mut State, desktop: String, leaf: String, tx: &mut Tx) {
    if state.window.tile.is_some() {
        return crate::desktop::open_main_then(state, move |state, tx| {
            open_move_to_desktop(state, desktop, leaf, tx);
        });
    }
    choose_destination(
        state,
        Moving {
            desktop,
            leaf,
            from_commands: None,
        },
        tx,
    );
}

fn choose_destination(state: &mut State, moving: Moving, tx: &mut Tx) {
    if blocked_by_modal(state) || leaf_label(state, &moving.desktop, &moving.leaf).is_none() {
        return;
    }
    let fresh = !is_open(state);
    state.window.open_layer(Layer::Palette(Palette::Search));
    if fresh {
        state.window.search.tile = state.window.acting_override().cloned();
    }
    let search = &mut state.window.search;
    search.query = TextEdit::default();
    search.highlight = None;
    if fresh {
        search.pointer = None;
    }
    search.snoozing = None;
    search.routing = None;
    search.asking = None;
    search.moving = Some(moving);
    attn_ui::finder::reveal(tx, view::LIST, None);
    tx.focus_and_reveal(FIELD, false);
}

fn choose_routing(state: &mut State, session: attn_protocol::SessionID, tx: &mut Tx) {
    if !is_open(state) || routed_agent_of(state, session.as_str()).is_none() {
        return;
    }
    let search = &mut state.window.search;
    let from_commands = std::mem::take(&mut search.query);
    search.highlight = None;
    search.snoozing = None;
    search.moving = None;
    search.routing = Some(Routing {
        session,
        from_commands,
    });
    attn_ui::finder::reveal(tx, view::LIST, None);
    tx.focus_and_reveal(FIELD, false);
}

fn routed_agent_of<'a>(state: &'a State, id: &str) -> Option<&'a Session> {
    session(state, id).filter(|s| crate::routing::shown(&state.facts) && s.agent != "shell")
}

fn routed_agent(state: &State) -> Option<&Session> {
    let routing = state.window.search.routing.as_ref()?;
    routed_agent_of(state, routing.session.as_str())
}

fn route_rows(state: &State, agent: &Session, query: &str) -> Vec<Row> {
    let facts = &state.facts;
    let own = agent
        .delegates_to
        .as_ref()
        .filter(|to| to.set_on == agent.id)
        .map(|to| to.routing.as_str());
    let choices = crate::routing::choices(facts);
    let own_choice = own.and_then(|own| crate::routing::choice_of(&choices, own));
    let (above, source) = crate::routing::without_own(agent, facts);
    let follow = match source {
        crate::routing::Source::Inherited(from) => format!("follow {from}: {above}"),
        _ => format!("follow the global choice: {above}"),
    };
    let terms: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let matches = |said: &str| {
        let said = said.to_lowercase();
        terms.iter().all(|term| said.contains(term.as_str()))
    };
    let mut rows: Vec<Row> = choices
        .iter()
        .filter(|c| matches(&format!("{} {}", c.routing, c.detail)))
        .map(|c| Row {
            key: format!("route:{}", c.routing.to_lowercase()),
            label: c.routing.clone(),
            look: Look::Choice {
                detail: c.detail.clone(),
                chosen: Some(own_choice == Some(c)),
            },
            pick: Some(Pick::Route(Some(c.routing.clone()))),
        })
        .collect();
    if matches(&format!("clear {follow}")) {
        rows.push(Row {
            key: "route:clear".into(),
            label: "Clear".into(),
            look: Look::Choice {
                detail: follow,
                chosen: Some(false),
            },
            pick: Some(Pick::Route(None)),
        });
    }
    rows
}

fn route(
    state: &mut State,
    session: attn_protocol::SessionID,
    routing: Option<String>,
    tx: &mut Tx,
) {
    state.act(
        move |request_id| SetSessionRoutingMessage {
            request_id,
            session_id: session,
            routing,
            ..SetSessionRoutingMessage::new()
        },
        Refused::Prefixed("Could not route delegations"),
        |_, _, _| {},
        tx,
    );
}

pub(crate) fn open_commands_matching(state: &mut State, query: &str, tx: &mut Tx) {
    open(state, Face::Commands, tx);
    state.window.search.query = at_end(format!("{COMMANDS}{query}"));
}

fn at_end(text: String) -> TextEdit {
    let mut edit = TextEdit::new(text);
    edit.set_caret(edit.text.len());
    edit
}

pub(crate) fn close(state: &mut State, tx: &mut Tx) {
    clear_search_modes(state);
    crate::focus::close_layer(state, Layer::Palette(Palette::Search), tx);
}

fn leave_for_action(state: &mut State) {
    clear_search_modes(state);
    state.window.leave_layer(Layer::Palette(Palette::Search));
}

fn clear_search_modes(state: &mut State) {
    state.window.search.tile = None;
    state.window.search.snoozing = None;
    state.window.search.moving = None;
    state.window.search.routing = None;
    state.window.search.asking = None;
}

fn is_open(state: &State) -> bool {
    state.window.layer() == Some(Layer::Palette(Palette::Search))
}

fn ask_history(state: &mut State, tx: &mut Tx) {
    let profile = state.facts.profiles.selected.clone();
    let search = &mut state.window.search;
    if profile.is_empty() {
        search.history = History::Ready(Vec::new());
        return;
    }
    search.history = History::Loading;
    let opening = search.opening;
    state.ask(
        |id| GetCommandUsageMessage {
            request_id: id,
            profile_id: ProfileID::new(profile),
            ..GetCommandUsageMessage::new()
        },
        move |state, answer, tx| {
            let open = is_open(state);
            let search = &mut state.window.search;
            if !open || search.opening != opening {
                return;
            }
            let result: Option<GetCommandUsageResultMessage> = answer.parse();
            match result {
                Some(r) if r.success => search.history = History::Ready(r.entries),
                other => {
                    search.history = History::Ready(Vec::new());
                    let error = other
                        .and_then(|r| r.error)
                        .filter(|e| !e.is_empty())
                        .unwrap_or_else(|| "History unavailable".into());
                    state.window.notify(format!("Command history: {error}"), tx);
                }
            }
        },
        tx,
    );
}

fn session<'a>(state: &'a State, id: &str) -> Option<&'a Session> {
    state.facts.sessions.iter().find(|s| s.id.as_str() == id)
}

fn allowed(state: &State, session: &Session) -> QueueActions {
    queue::actions(&state.facts, session, state.window.now_ms)
}

fn snoozed_agent(state: &State) -> Option<&Session> {
    let snoozing = state.window.search.snoozing.as_ref()?;
    session(state, snoozing.session.as_str()).filter(|s| allowed(state, s).snooze)
}

fn leaf_label(state: &State, desktop: &str, leaf: &str) -> Option<String> {
    let desk = state.facts.desktops.iter().find(|d| d.id == desktop)?;
    let tree = desk.tree()?;
    tree.find_leaf(leaf)?;
    Some(crate::desktop::leaf_title(
        desk,
        &state.facts,
        (
            Some(&state.window.profile.garden),
            Some(&state.notebook),
            Some(&state.shared),
        ),
        tree,
        leaf,
    ))
}

fn move_rows(state: &State, source_desktop: &str, query: &str) -> Vec<Row> {
    let profile = &state.facts.profiles.selected;
    let desktops: Vec<_> = state
        .facts
        .desktops
        .iter()
        .filter(|d| d.profile_id.as_str() == profile)
        .cloned()
        .collect();
    let terms: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let mut rows = Vec::new();
    for desktop in model::ordered_desktops(&desktops)
        .into_iter()
        .filter(|d| d.id != source_desktop)
    {
        let title = model::desktop_title(desktop, &desktops);
        let number = model::desktop_number(desktop, &desktops);
        let searchable = format!("{} desktop {number}", title.to_lowercase());
        if !terms.iter().all(|term| searchable.contains(term.as_str())) {
            continue;
        }
        let detail = desktop
            .shortcut_slot
            .and_then(Action::desktop_select)
            .and_then(|a| label_of(state, &a))
            .unwrap_or_default();
        rows.push(Row {
            key: format!("move-desktop:{}", desktop.id),
            label: title,
            look: Look::Choice {
                detail,
                chosen: None,
            },
            pick: Some(Pick::MoveToDesktop(Some(desktop.id.clone()))),
        });
    }
    if terms
        .iter()
        .all(|term| "new desktop".contains(term.as_str()))
    {
        rows.push(Row {
            key: "move-desktop:new".into(),
            label: "+ New desktop".into(),
            look: Look::Choice {
                detail: String::new(),
                chosen: None,
            },
            pick: Some(Pick::MoveToDesktop(None)),
        });
    }
    rows
}

pub(crate) fn listing(state: &State) -> Listing {
    let search = &state.window.search;
    if let (Some(snoozing), Some(agent)) = (&search.snoozing, snoozed_agent(state)) {
        return Listing {
            mode: Mode::Snooze {
                name: display_name(agent, &state.facts.harnesses),
            },
            rows: CHOICES
                .iter()
                .map(|&choice| Row {
                    key: format!("snooze:{}", choice.id()),
                    label: choice.label().into(),
                    look: Look::Choice {
                        detail: choice.detail(snoozing.opened_ms, crate::calendar::hour_cycle()),
                        chosen: None,
                    },
                    pick: Some(Pick::Snooze(choice)),
                })
                .collect(),
            count: None,
            loading: false,
        };
    }
    if let Some(moving) = &search.moving
        && let Some(name) = leaf_label(state, &moving.desktop, &moving.leaf)
    {
        let rows = move_rows(state, &moving.desktop, &search.query.text);
        return Listing {
            mode: Mode::MoveToDesktop {
                name,
                from_commands: moving.from_commands.is_some(),
            },
            rows,
            count: None,
            loading: false,
        };
    }
    if let Some(agent) = routed_agent(state) {
        let (now, _) = crate::routing::effective(agent, &state.facts);
        return Listing {
            mode: Mode::Route {
                name: display_name(agent, &state.facts.harnesses),
            },
            rows: route_rows(state, agent, &search.query.text),
            count: Some(format!("now: {now}")),
            loading: false,
        };
    }
    if let Some(listing) = asking::listing(state) {
        return listing;
    }
    let query = &search.query.text;
    match face(query) {
        Face::Agents => {
            let searched = !query.trim().is_empty();
            let mut rows = agents::rows(state, query, searched);
            let selectable = |rows: &[Row]| rows.iter().filter(|r| r.selectable()).count();
            let shown = selectable(&rows);
            let all = if searched {
                selectable(&agents::rows(state, "", searched))
            } else {
                shown
            };
            let count = format!("{shown} of {all}");
            rows.extend(said::rows(state));
            Listing {
                mode: Mode::Agents,
                rows,
                count: Some(count),
                loading: false,
            }
        }
        Face::Commands => match &search.history {
            History::Loading => Listing {
                mode: Mode::Commands,
                rows: Vec::new(),
                count: None,
                loading: true,
            },
            History::Ready(history) => {
                let rows = commands::ranked(state, &query[COMMANDS.len_utf8()..], history);
                let count = format!("{} of {}", rows.len(), commands::catalog(state).len());
                Listing {
                    mode: Mode::Commands,
                    rows,
                    count: Some(count),
                    loading: false,
                }
            }
        },
    }
}

/// The row the keyboard acts on. In the one picker an agent that left the list while it was
/// highlighted leaves none, so that no key acts on the agent that took its place.
pub(crate) fn highlighted(state: &State, rows: &[Row]) -> Option<usize> {
    let held = state.window.search.highlight.as_deref();
    let listed = held.and_then(|key| row_at(rows, key));
    let left = one_picks_agents(state) && held.is_some_and(|key| !said::comes_and_goes(key));
    listed.or_else(|| (!left).then(|| said::resting(held, rows))?)
}

fn row_at(rows: &[Row], key: &str) -> Option<usize> {
    (rows.iter()).position(|row| row.key == key && row.selectable())
}

fn one_picks_agents(state: &State) -> bool {
    let search = &state.window.search;
    queue::one_picker(&state.facts)
        && face(&search.query.text) == Face::Agents
        && search.snoozing.is_none()
        && search.moving.is_none()
        && search.routing.is_none()
        && search.asking.is_none()
}

/// Holds the row the one picker rests on, so that it stays the same agent while the list changes.
fn hold_resting(state: &mut State) {
    if one_picks_agents(state) && state.window.search.highlight.is_none() {
        let rows = listing(state).rows;
        let at = highlighted(state, &rows);
        state.window.search.highlight = at.map(|at| rows[at].key.clone());
    }
}

pub(crate) fn edited(state: &mut State, tx: &mut Tx) {
    let search = &mut state.window.search;
    search.snoozing = None;
    search.highlight = None;
    hold_resting(state);
    attn_ui::finder::reveal(tx, view::LIST, None);
}

pub(crate) fn queue_action(state: &mut State, action: &Action, tx: &mut Tx) -> bool {
    if !is_open(state)
        || !matches!(
            action,
            Action::SessionSettle | Action::SessionPriority | Action::SessionSnooze
        )
    {
        return false;
    }
    let listing = listing(state);
    let at = highlighted(state, &listing.rows);
    if let (Mode::Agents, Some(Look::Agent { agent, .. })) =
        (&listing.mode, at.map(|i| &listing.rows[i].look))
    {
        act_on(state, action.clone(), &agent.id.clone(), tx);
    }
    true
}

pub(crate) fn on_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let listing = listing(state);
    let at = highlighted(state, &listing.rows);
    if ev.key == Key::Escape {
        match listing.mode {
            Mode::Snooze { .. } => {
                leave_snooze(state);
                return true;
            }
            Mode::MoveToDesktop {
                from_commands: true,
                ..
            } => {
                leave_move(state);
                return true;
            }
            Mode::Route { .. } => {
                leave_route(state);
                return true;
            }
            Mode::Ask(question) if question.from_commands => {
                asking::leave(state);
                return true;
            }
            _ => {}
        }
    }
    if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt {
        return false;
    }
    match ev.key {
        Key::Down | Key::Up => {
            let pickable = |i: &usize| listing.rows[*i].selectable();
            let to = match (at, &ev.key) {
                (Some(at), Key::Down) => (at + 1..listing.rows.len()).find(pickable),
                (Some(at), _) => (0..at).rev().find(pickable),
                (None, _) => (0..listing.rows.len()).find(pickable),
            };
            if let Some(to) = to {
                state.window.search.highlight = Some(listing.rows[to].key.clone());
                let first = !(0..to).any(|i| pickable(&i));
                let row = (!first).then(|| view::row_key(&listing.rows[to]));
                attn_ui::finder::reveal(tx, view::LIST, row);
            }
            true
        }
        Key::Enter => {
            if let Some(at) = at {
                let row = listing
                    .rows
                    .into_iter()
                    .nth(at)
                    .expect("the highlight is a listed row");
                pick(state, row, tx);
            }
            true
        }
        _ => false,
    }
}

fn act_on(state: &mut State, action: Action, agent: &attn_protocol::SessionID, tx: &mut Tx) {
    state.tick(tx);
    let Some(allowed) = session(state, agent.as_str()).map(|s| allowed(state, s)) else {
        return;
    };
    match action {
        Action::SessionSettle if allowed.settle => crate::sidebar::settle(state, agent, tx),
        Action::SessionPriority => crate::sidebar::toggle_priority(state, agent),
        Action::SessionSnooze if allowed.snooze => {
            let opened_ms = state.window.now_ms;
            let search = &mut state.window.search;
            let query = std::mem::take(&mut search.query);
            search.snoozing = Some(Snoozing {
                session: agent.clone(),
                opened_ms,
                query,
            });
            search.highlight = None;
        }
        _ => {}
    }
}

fn leave_snooze(state: &mut State) {
    let search = &mut state.window.search;
    if let Some(snoozing) = search.snoozing.take() {
        search.query = snoozing.query;
        search.highlight = Some(format!("agent:{}", snoozing.session));
    }
}

fn leave_move(state: &mut State) {
    let Some(moving) = state.window.search.moving.take() else {
        return;
    };
    if let Some(query) = moving.from_commands {
        state.window.search.query = query;
        state.window.search.highlight = Some("command:move-to-desktop".into());
    } else if is_open(state) {
        state.window.leave_layer(Layer::Palette(Palette::Search));
    }
}

fn leave_route(state: &mut State) {
    if let Some(routing) = state.window.search.routing.take() {
        state.window.search.query = routing.from_commands;
        state.window.search.highlight = Some(format!("command:{}", commands::ROUTE));
    }
}

pub(crate) fn follow(state: &mut State) {
    if state.window.search.routing.is_some() && routed_agent(state).is_none() {
        leave_route(state);
    }
    if state.window.search.snoozing.is_some() && snoozed_agent(state).is_none() {
        leave_snooze(state);
    }
    let move_gone = state
        .window
        .search
        .moving
        .as_ref()
        .is_some_and(|m| leaf_label(state, &m.desktop, &m.leaf).is_none());
    if move_gone {
        leave_move(state);
    }
    if state.window.search.asking.is_some() && asking::asked(state).is_none() {
        asking::leave(state);
    }
}

pub(crate) fn pointed(state: &mut State, key: &str, at: (f32, f32)) {
    let search = &mut state.window.search;
    if search.pointer == Some(at) {
        return;
    }
    search.pointer = Some(at);
    search.highlight = Some(key.to_owned());
}

pub(crate) fn pick_key(state: &mut State, key: &str, tx: &mut Tx) {
    if let Some(row) = listing(state).rows.into_iter().find(|r| r.key == key) {
        pick(state, row, tx);
    }
}

fn pick(state: &mut State, row: Row, tx: &mut Tx) {
    let action = match row.pick {
        None => return,
        Some(Pick::Snooze(choice)) => {
            let snoozing = state.window.search.snoozing.as_ref();
            if let Some((session, opened_ms)) = snoozing.map(|s| (s.session.clone(), s.opened_ms)) {
                snooze::snooze_turn(state, &session, choice, opened_ms);
            }
            leave_snooze(state);
            return;
        }
        Some(Pick::MoveToDesktop(target)) => {
            let Some(moving) = state.window.search.moving.take() else {
                return;
            };
            close(state, tx);
            crate::desktop::move_to_desktop(state, &moving.desktop, target, &moving.leaf, tx);
            return;
        }
        Some(Pick::Route(routing)) => {
            let Some(picked) = state.window.search.routing.take() else {
                return;
            };
            close(state, tx);
            route(state, picked.session, routing, tx);
            return;
        }
        Some(Pick::Answer(answer)) => return asking::answer(state, answer, tx),
        Some(Pick::Tab { page, id, index }) => {
            state.window.search.tile = None;
            leave_for_action(state);
            crate::browser::show_stored_tab(state, page, &id, index, tx);
            return;
        }
        Some(Pick::Command {
            id,
            action: Action::RouteDelegations { session },
        }) => {
            record(state, id, tx);
            choose_routing(state, session, tx);
            return;
        }
        Some(Pick::Command {
            id,
            action: Action::MoveToDesktop { desktop, leaf },
        }) => {
            record(state, id, tx);
            let from_commands = Some(state.window.search.query.clone());
            choose_destination(
                state,
                Moving {
                    desktop,
                    leaf,
                    from_commands,
                },
                tx,
            );
            return;
        }
        Some(Pick::Command {
            id,
            action: Action::RunModuleCommand {
                module, command, ..
            },
        }) if asking::asks(state, &module, &command) => {
            record(state, id, tx);
            asking::ask_from_commands(state, &module, &command, tx);
            return;
        }
        Some(Pick::Command { id, action }) => {
            record(state, id, tx);
            action
        }
        Some(Pick::Open(action)) => action,
    };
    let tile = state.window.search.tile.take();
    leave_for_action(state);
    match tile {
        Some(tile) => crate::desktop::run_from(state, &tile.desktop, &tile.pane, action, tx),
        None => {
            crate::dispatch(state, action, tx);
        }
    }
}

fn record(state: &mut State, command: String, tx: &mut Tx) {
    let profile = state.facts.profiles.selected.clone();
    if profile.is_empty() {
        return;
    }
    state.ask(
        |id| RecordCommandUsageMessage {
            request_id: id,
            profile_id: ProfileID::new(profile),
            command_id: command,
            ..RecordCommandUsageMessage::new()
        },
        |state, answer, tx| {
            let result: Option<RecordCommandUsageResultMessage> = answer.parse();
            if result.as_ref().is_some_and(|r| r.success) {
                return;
            }
            let error = result
                .and_then(|r| r.error)
                .filter(|e| !e.is_empty())
                .unwrap_or_else(|| "The command was not recorded".into());
            state.window.notify(format!("Command history: {error}"), tx);
        },
        tx,
    );
}

/// The most agent rows the queue bar's peek lists.
const PEEK_ROWS: usize = 16;

pub(crate) fn peek_rows(state: &State) -> (Vec<Row>, usize) {
    let run =
        |row: &Row| {
            row.key.strip_prefix("agent:").is_some_and(|id| {
                state.facts.sessions.iter().any(|s| {
                    s.id.as_str() == id && crate::sidebar::queue::runs_apart(&state.facts, s)
                })
            })
        };
    let rows: Vec<Row> = agents::rows(state, "", false)
        .into_iter()
        .filter(|row| !run(row))
        .collect();
    let total = rows
        .iter()
        .filter(|r| !matches!(r.look, Look::Divider))
        .count();
    let mut shown = Vec::new();
    let mut entries = 0;
    for row in rows {
        if !matches!(row.look, Look::Divider) {
            if entries == PEEK_ROWS {
                break;
            }
            entries += 1;
        }
        shown.push(row);
    }
    (shown, total - entries)
}

pub(crate) use agents::run_rows;

/// What the one picker lists before the person types, for the waiting count's peek.
fn all_rows(state: &State) -> Vec<Row> {
    agents::rows(state, "", false)
}

pub(crate) fn open_peeked(state: &mut State, key: &str, tx: &mut Tx) {
    let listed = match queue::one_picker(&state.facts) {
        true => all_rows(state),
        false => peek_rows(state).0,
    };
    let picked = (listed.into_iter())
        .chain(run_rows(state))
        .find(|r| r.key == key)
        .and_then(|r| r.pick);
    if let Some(Pick::Open(action)) = picked {
        crate::dispatch(state, action, tx);
    }
}

pub(crate) fn label_of(state: &State, action: &Action) -> Option<String> {
    state.keymap.binding(action).map(|b| state.keymap.label(b))
}

fn keycaps_of(state: &State, action: &Action) -> Option<Vec<String>> {
    state
        .keymap
        .binding(action)
        .map(|b| state.keymap.keycaps(b))
}

pub(crate) fn badge(state: &State, mode: &Mode) -> Option<String> {
    let action = match mode {
        Mode::Commands => Action::UiCommandPalette,
        Mode::Agents | Mode::Snooze { .. } => Action::UiActionMenu,
        Mode::MoveToDesktop { .. } | Mode::Route { .. } => return None,
        Mode::Ask(question) => return Some(question.title.clone()),
    };
    label_of(state, &action)
}

pub(crate) fn action_hint(state: &State, action: &Action, word: &str) -> Hint {
    match state.keymap.binding(action) {
        Some(binding @ Binding::Chord(_)) => {
            Hint::keys("", &state.keymap.label(binding), format!(" {word}"))
        }
        _ => Hint::plain(format!(
            "{word} needs a single-key shortcut (chords don't work here)"
        )),
    }
}

pub(crate) fn row_actions(state: &State, row: Option<&Row>) -> QueueActions {
    match row.map(|r| &r.look) {
        Some(Look::Agent { agent, .. }) => session(state, agent.id.as_str())
            .map(|s| allowed(state, s))
            .unwrap_or_default(),
        _ => QueueActions::default(),
    }
}

pub(crate) fn next_change(state: &State, now_ms: i64) -> Option<i64> {
    if !is_open(state) {
        return None;
    }
    state
        .facts
        .sessions
        .iter()
        .filter_map(|s| {
            let until = s.turn_snoozed_until.as_deref();
            if queue::is_snoozed(until, now_ms) {
                until.and_then(queue::epoch_ms)
            } else if s.turn_owed == Some(true) || queue::asks_since(&state.facts, s).is_some() {
                queue::next_age_change(queue::needs_since(&state.facts, s), now_ms)
            } else {
                None
            }
        })
        .chain((state.facts.asks.iter()).filter_map(|ask| {
            (ask.reply.is_none() && queue::holds_asks(&state.facts))
                .then(|| queue::next_age_change(Some(&ask.created_at), now_ms))?
        }))
        .min()
}

pub(crate) const fn field_key() -> &'static str {
    FIELD
}
