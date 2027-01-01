use attn_client::{Facts, TileKey};
use attn_tile::{CardShown, PartAt, PartCall};
use attn_ui::Tokens;
use attn_ui::blocks::Actions;
use attn_ui::system::keys_hint;
use rune::{El, Key, KeyEvent, Tx, el};

use crate::State;
use crate::action::Action;
use crate::files::place::{self, From, Thing};
use crate::references::{Mark, Subject};
use crate::shell::Layer;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum What {
    Usage,
    /// The usage limits in a chat's line.
    Limits,
    Details,
    Chain,
    Ask,
    Seed,
    SeedCard,
}

impl What {
    fn part(self) -> &'static str {
        match self {
            What::Usage => "usage",
            What::Limits => "limits",
            What::Details => "details",
            What::Chain => "role",
            What::Ask => "ask",
            What::Seed => "seed",
            What::SeedCard => "seed-card",
        }
    }

    fn shown_for(self, session: &attn_protocol::Session, facts: &Facts) -> bool {
        match self {
            What::Usage => super::usage::shown(session).is_some(),
            What::Details => super::provenance::pull_request(session).is_some(),
            What::Chain => super::chain::shown(session, facts),
            What::Ask => !crate::asks::in_header(facts, session).is_empty(),
            What::Seed => super::seed_chip::shown(session, facts),
            What::Limits | What::SeedCard => false,
        }
    }

    fn first_pick(self, session: &str, facts: &Facts) -> usize {
        match self {
            What::Chain => super::chain::current_row(session, facts),
            What::Seed => super::seed_chip::first_pick(session, facts),
            What::Usage | What::Limits | What::Details | What::Ask | What::SeedCard => 0,
        }
    }

    fn reveal(self, pop: &Pop, picked: usize, tx: &mut Tx) {
        if self == What::Chain {
            super::chain::reveal(pop, picked, tx);
        }
    }
}

fn has(what: What, session: &str, facts: &Facts) -> bool {
    facts
        .sessions
        .iter()
        .find(|s| s.id.as_str() == session)
        .is_some_and(|s| what.shown_for(s, facts))
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Host {
    Tile(String),
    Row(String),
    Screen { place: TileKey, at: PartAt },
    Mark(Marking),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Place {
    Terminal { runtime: String, reader: String },
    Words(Front),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Front {
    layer: Option<Layer>,
    desktop: Option<String>,
}

impl Front {
    pub(crate) fn of(state: &State) -> Front {
        Front {
            layer: state.window.layer(),
            desktop: (state.window.acting(&state.facts)).map(|(desktop, _)| desktop.id.clone()),
        }
    }
}

impl Place {
    pub(crate) fn words(state: &State) -> Place {
        Place::Words(Front::of(state))
    }

    pub(crate) fn in_words(&self) -> bool {
        matches!(self, Place::Words(_))
    }

    fn key(&self) -> String {
        match self {
            Place::Terminal { runtime, .. } => format!("terminal.{runtime}"),
            Place::Words(_) => "words".to_owned(),
        }
    }

    pub(crate) fn runtime(&self) -> Option<&str> {
        match self {
            Place::Terminal { runtime, .. } => Some(runtime),
            Place::Words(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Marking {
    place: Place,
    mark: Mark,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Pop {
    pub(crate) host: Host,
    pub(crate) session: String,
    pub(crate) what: What,
    pub(crate) pinned: bool,
}

impl Pop {
    fn of_mark(marking: Marking, pinned: bool) -> Pop {
        let (what, session) = match (&marking.mark.target, &marking.place) {
            (Subject::Seed(_), Place::Terminal { reader, .. }) => (What::SeedCard, reader.clone()),
            (Subject::Seed(_), Place::Words(_)) => (What::SeedCard, String::new()),
            (Subject::Session(id), _) => (What::Chain, id.clone()),
        };
        Pop {
            host: Host::Mark(marking),
            session,
            what,
            pinned,
        }
    }

    pub(crate) fn anchor(&self) -> String {
        match &self.host {
            Host::Tile(leaf) => anchor(leaf, self.what),
            Host::Row(row) => row_anchor(row),
            Host::Screen { at, .. } => row_anchor(&at.key),
            Host::Mark(on) => mark_anchor(&on.place),
        }
    }

    pub(crate) fn beside(&self) -> Option<&str> {
        match &self.host {
            Host::Tile(_) | Host::Row(_) | Host::Screen { .. } => Some(&self.session),
            Host::Mark(on) => match &on.place {
                Place::Terminal { reader, .. } => Some(reader),
                Place::Words(_) => None,
            },
        }
    }

    pub(crate) fn marking(&self) -> Option<&Marking> {
        match &self.host {
            Host::Mark(on) => Some(on),
            Host::Tile(_) | Host::Row(_) | Host::Screen { .. } => None,
        }
    }

    fn delays(&self) -> (f64, f64) {
        match (&self.host, self.what) {
            (Host::Mark(_), _) => (0.16, 0.24),
            (_, What::Details | What::Chain) => (0.0, 0.12),
            (_, What::Usage | What::Limits | What::Ask | What::Seed | What::SeedCard) => {
                (0.16, 0.24)
            }
        }
    }

    pub(crate) fn on(&self, host: &Host, what: What) -> bool {
        self.host == *host && self.what == what
    }

    pub(crate) fn surface(&self) -> String {
        match (&self.host, self.what) {
            (Host::Mark(on), What::SeedCard) => format!("{}.seed-card", on.place.key()),
            (Host::Mark(on), _) => format!("{}.agent-card", on.place.key()),
            _ => format!("{}.popover", self.anchor()),
        }
    }

    pub(crate) fn other(&self, facts: &Facts) -> Option<What> {
        let other = match (&self.host, self.what) {
            (Host::Tile(_), What::Chain) => What::Details,
            (Host::Tile(_), What::Details) => What::Chain,
            _ => return None,
        };
        has(other, &self.session, facts).then_some(other)
    }
}

pub(crate) fn anchor(leaf: &str, what: What) -> String {
    format!("tile.{leaf}.{}", what.part())
}

pub(crate) fn mark_anchor(place: &Place) -> String {
    format!("{}.mark", place.key())
}

pub(crate) fn row_anchor(row: &str) -> String {
    format!("{row}.chain")
}

enum Timer {
    Open(Pop, usize, f64),
    Close(f64),
}

#[derive(Default)]
pub(crate) struct HeaderPop {
    pub(crate) open: Option<Pop>,
    timer: Option<Timer>,
    pub(crate) picked: usize,
    under_pointer: Option<(Host, What)>,
    unless_pressed: Option<crate::focus::FocusReturn>,
}

pub(crate) fn hovers(piece: El, leaf: &str, session: &str, what: What) -> El {
    hovers_on(piece, Host::Tile(leaf.to_owned()), session, what)
}

pub(crate) fn hovers_on(piece: El, host: Host, session: &str, what: What) -> El {
    let session = session.to_owned();
    let left = host.clone();
    piece
        .on_pointer_move_local(move |state: &mut State, _, tx: &mut Tx| {
            rest(state, &host, &session, what, tx)
        })
        .on_hover_change(move |state: &mut State, inside, tx: &mut Tx| {
            if !inside {
                leave(&mut state.window.desk.header_pop, &left, what, tx);
            }
        })
}

/// Carries out what the pointer did to a row of a module's screen, as on a row of attn's sidebar.
pub(crate) fn on_module_row(
    state: &mut State,
    place: &TileKey,
    at: &PartAt,
    agent: &str,
    call: PartCall,
    tx: &mut Tx,
) {
    let host = Host::Screen {
        place: place.clone(),
        at: at.clone(),
    };
    match call {
        PartCall::Over => rest(state, &host, agent, What::Chain, tx),
        PartCall::Left => leave(&mut state.window.desk.header_pop, &host, What::Chain, tx),
        PartCall::Pressed => press_on(state, host, agent, What::Chain, tx),
        PartCall::PressedForScript => {}
    }
}

fn leave(pop: &mut HeaderPop, host: &Host, what: What, tx: &mut Tx) {
    let here = |p: &Pop| p.on(host, what);
    if pop.open.as_ref().is_some_and(here) {
        close_soon(pop, tx);
    } else if matches!(&pop.timer, Some(Timer::Open(p, ..)) if here(p)) {
        pop.timer = None;
    }
}

fn rest(state: &mut State, host: &Host, session: &str, what: What, tx: &mut Tx) {
    let opening = Pop {
        host: host.clone(),
        session: session.to_owned(),
        what,
        pinned: false,
    };
    if !rests(state, opening, tx) {
        tx.live_only();
    }
}

fn rests(state: &mut State, opening: Pop, tx: &mut Tx) -> bool {
    if state.window.ephemeral.hints.on() {
        return false;
    }
    let what = opening.what;
    let first = what.first_pick(&opening.session, &state.facts);
    let pop = &mut state.window.desk.header_pop;
    let here = |p: &Pop| p.on(&opening.host, what);
    if pop.open.as_ref().is_some_and(here) {
        return pop.timer.take().is_some();
    }
    if pop.open.as_ref().is_some_and(|p| p.pinned)
        || matches!(&pop.timer, Some(Timer::Open(p, ..)) if here(p))
    {
        return false;
    }
    match opening.delays().0 {
        0.0 => {
            pop.timer = None;
            pop.picked = first;
            what.reveal(&opening, first, tx);
            pop.open = Some(opening);
            sync_overlay(state);
        }
        delay => {
            let at = tx.clock() + delay;
            pop.timer = Some(Timer::Open(opening, first, at));
            tx.wake_at(at);
        }
    }
    true
}

pub(super) fn pointer(state: &mut State, runtime: &str, reader: &str, inside: bool, tx: &mut Tx) {
    if inside && state.window.desk.header_pop.covers_pointer() {
        return;
    }
    let mark = inside
        .then(|| state.terminals.mark_under_pointer(runtime))
        .flatten();
    let place = Place::Terminal {
        runtime: runtime.to_owned(),
        reader: reader.to_owned(),
    };
    point(state, place, mark, tx);
}

pub(crate) fn point_at_words(state: &mut State, mark: Option<Mark>, tx: &mut Tx) -> bool {
    !state.window.desk.header_pop.covers_pointer() && point(state, Place::words(state), mark, tx)
}

fn point(state: &mut State, place: Place, mark: Option<Mark>, tx: &mut Tx) -> bool {
    if let Some(mark) = mark {
        return rests(state, Pop::of_mark(Marking { place, mark }, false), tx);
    }
    let pop = &mut state.window.desk.header_pop;
    let here = |p: &Pop| p.marking().is_some_and(|on| on.place == place);
    match &pop.timer {
        Some(Timer::Close(_)) => return false,
        _ if pop.open.as_ref().is_some_and(here) => close_soon(pop, tx),
        Some(Timer::Open(opening, ..)) if here(opening) => pop.timer = None,
        _ => return false,
    }
    true
}

pub(crate) fn open_mark(state: &mut State, place: Place, mark: Mark, from: From, tx: &mut Tx) {
    match &mark.target {
        Subject::Seed(id) if from.in_ask() => place::show(state, Thing::Seed(id.clone()), from, tx),
        Subject::Seed(id) => {
            let id = id.clone();
            let pop = Pop::of_mark(Marking { place, mark }, true);
            super::agent_card::open_seed(state, &id, pop.beside(), tx)
        }
        Subject::Session(id)
            if !from.in_ask() && state.terminals.references().closed_session(id).is_none() =>
        {
            super::agent_card::select(state, &attn_protocol::SessionID::new(id), tx)
        }
        Subject::Session(_) => pin_mark(state, place, mark, tx),
    }
}

pub(crate) fn pin_mark(state: &mut State, place: Place, mark: Mark, tx: &mut Tx) {
    let pop = Pop::of_mark(Marking { place, mark }, true);
    let first = pop.what.first_pick(&pop.session, &state.facts);
    hold(state, pop, first, tx);
}

pub(crate) fn hover_popover(state: &mut State, inside: bool, tx: &mut Tx) {
    let pop = &mut state.window.desk.header_pop;
    pop.under_pointer = None;
    if inside {
        pop.timer = None;
        pop.under_pointer = pop.open.as_ref().map(|p| (p.host.clone(), p.what));
    } else if let Some(Place::Terminal { runtime, reader }) =
        pop.marking().map(|on| on.place.clone())
    {
        pointer(state, &runtime, &reader, true, tx);
    } else {
        close_soon(pop, tx);
    }
}

fn close_soon(pop: &mut HeaderPop, tx: &mut Tx) {
    pop.timer = None;
    let Some(open) = pop.open.as_ref().filter(|p| !p.pinned) else {
        return;
    };
    let at = tx.clock() + open.delays().1;
    pop.timer = Some(Timer::Close(at));
    tx.wake_at(at);
}

pub(crate) fn press(state: &mut State, leaf: &str, session: &str, what: What, tx: &mut Tx) {
    press_on(state, Host::Tile(leaf.to_owned()), session, what, tx);
}

pub(crate) fn press_on(state: &mut State, host: Host, session: &str, what: What, tx: &mut Tx) {
    if pinned_on(state, &host, what) {
        close(state);
    } else {
        pinned(state, host, session, what, tx);
    }
}

pub(crate) fn pinned_on(state: &State, host: &Host, what: What) -> bool {
    state
        .window
        .desk
        .header_pop
        .open
        .as_ref()
        .is_some_and(|p| p.pinned && p.on(host, what))
}

fn pinned(state: &mut State, host: Host, session: &str, what: What, tx: &mut Tx) {
    let first = what.first_pick(session, &state.facts);
    let open = Pop {
        host,
        session: session.to_owned(),
        what,
        pinned: true,
    };
    hold(state, open, first, tx);
}

fn hold(state: &mut State, open: Pop, picked: usize, tx: &mut Tx) {
    let surface = open.surface();
    let ret = crate::focus::FocusReturn::from_tx(tx);
    let pop = &mut state.window.desk.header_pop;
    pop.timer = None;
    pop.picked = picked;
    open.what.reveal(&open, picked, tx);
    pop.open = Some(open);
    let overlay = overlay_kind(state);
    state
        .window
        .open_overlay_focus(overlay, surface, true, ret, tx);
    crate::garden::follow(state, tx);
}

fn overlay_kind(state: &State) -> crate::focus::Overlay {
    if is_in_sheet(state) {
        crate::focus::Overlay::HeaderPopInSheet
    } else {
        crate::focus::Overlay::HeaderPop
    }
}

fn clear_overlay(state: &mut State) {
    state.window.leave_overlay(crate::focus::Overlay::HeaderPop);
    state
        .window
        .leave_overlay(crate::focus::Overlay::HeaderPopInSheet);
}

pub(crate) fn sync_overlay(state: &mut State) {
    if state.window.desk.header_pop.open.is_some() {
        let kind = overlay_kind(state);
        clear_overlay(state);
        state
            .window
            .push_overlay(kind, crate::focus::FocusReturn::None);
    } else {
        clear_overlay(state);
    }
}

pub(crate) fn take_keyboard(state: &mut State, tx: &mut Tx) {
    let pop = &state.window.desk.header_pop;
    let open = pop
        .open
        .as_ref()
        .filter(|open| matches!(open.what, What::Chain | What::Details | What::SeedCard))
        .cloned();
    match open {
        Some(open) if open.pinned => close(state),
        Some(open) => {
            let picked = pop.picked;
            hold(
                state,
                Pop {
                    pinned: true,
                    ..open
                },
                picked,
                tx,
            );
        }
        None => {
            let Some(session) = state.window.on_screen(&state.facts) else {
                return;
            };
            let what = [What::Chain, What::Details]
                .into_iter()
                .find(|what| has(*what, session.as_str(), &state.facts));
            if let Some(what) = what {
                pin(state, &session, what, tx);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Shown {
    pub(crate) opened: bool,
    pub(crate) picked: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Marked {
    opened: Option<String>,
    picked: Option<String>,
}

impl Marked {
    pub(crate) fn of(state: &State) -> Marked {
        let pop = &state.window.desk.header_pop;
        match &pop.open {
            Some(open) if open.what == What::Chain => Marked {
                opened: Some(open.session.clone()),
                picked: super::chain::agent_at(&open.session, pop.picked, &state.facts),
            },
            Some(open) if open.what == What::Details => Marked {
                opened: Some(open.session.clone()),
                picked: None,
            },
            _ => Marked::default(),
        }
    }

    /// What the rows of modules' screens show of the card, by the rule attn's own rows follow.
    pub(crate) fn on_module_rows(self) -> CardShown {
        CardShown {
            opened: self.opened,
            picked: self.picked,
        }
    }

    pub(crate) fn shown(&self, session: &str) -> Shown {
        Shown {
            opened: self.opened.as_deref() == Some(session),
            picked: self.picked.as_deref() == Some(session),
        }
    }
}

pub(crate) fn switch_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let m = ev.mods;
    if ev.key != Key::Tab || m.cmd || m.ctrl || m.alt {
        return false;
    }
    let Some(open) = state.window.desk.header_pop.open.clone() else {
        return false;
    };
    let Some(other) = open.other(&state.facts) else {
        return false;
    };
    pinned(state, open.host, &open.session, other, tx);
    true
}

pub(crate) fn foot(
    state: &State,
    pop: &Pop,
    pinned: impl IntoIterator<Item = El>,
    end: Option<El>,
    t: &Tokens,
) -> Option<Actions> {
    let (keys, end) = if pop.pinned {
        let other = pop.other(&state.facts).map(|other| {
            let said = match other {
                What::Details => "pull requests",
                _ => "chain",
            };
            keys_hint(["⇥"], said, t)
        });
        (pinned.into_iter().collect::<Vec<_>>(), other.or(end))
    } else {
        let take = state
            .keymap
            .binding(&Action::SessionDetails)
            .map(|keys| keys_hint(state.keymap.keycaps(keys), "use the keyboard", t));
        (take.into_iter().collect(), end)
    };
    if keys.is_empty() && end.is_none() {
        return None;
    }
    let line = keys.into_iter().fold(Actions::new("keys"), Actions::push);
    Some(match end {
        Some(end) => line.then_end().push(end),
        None => line,
    })
}

pub(crate) fn pin(state: &mut State, session: &attn_protocol::SessionID, what: What, tx: &mut Tx) {
    let leaf = state
        .facts
        .current_desktop()
        .and_then(|d| d.panes.iter().find(|p| p.session_id == session.as_str()))
        .map(|p| p.pane_id.clone());
    if let Some(leaf) = leaf {
        pinned(state, Host::Tile(leaf), session.as_str(), what, tx);
    }
}

pub(crate) fn close(state: &mut State) {
    let pop = &mut state.window.desk.header_pop;
    pop.timer = None;
    pop.open = None;
    clear_overlay(state);
}

pub(crate) fn close_returning_focus(state: &mut State, tx: &mut Tx) -> bool {
    let pinned = state
        .window
        .desk
        .header_pop
        .open
        .as_ref()
        .is_some_and(|open| open.pinned);
    close_and_return(state, tx);
    pinned
}

/// Closes the card on a press outside it, which goes on to what is under it: the keyboard goes back
/// to where Escape returns it, unless the press gives it to a tile or a control.
pub(crate) fn close_pressed_outside(state: &mut State, tx: &mut Tx) {
    state.window.desk.header_pop.unless_pressed = close_and_return(state, tx);
}

pub(crate) fn pressed_a_tile(state: &mut State) {
    state.window.desk.header_pop.unless_pressed = None;
}

fn close_and_return(state: &mut State, tx: &mut Tx) -> Option<crate::focus::FocusReturn> {
    let pop = &mut state.window.desk.header_pop;
    pop.timer = None;
    pop.open = None;
    let popped = state
        .window
        .pop_overlay(crate::focus::Overlay::HeaderPop, tx)
        .or_else(|| {
            state
                .window
                .pop_overlay(crate::focus::Overlay::HeaderPopInSheet, tx)
        });
    if popped.is_none() {
        clear_overlay(state);
    }
    popped
}

pub(crate) fn is_on(state: &State, session: &str) -> bool {
    let open = &state.window.desk.header_pop.open;
    open.as_ref().is_some_and(|p| p.session == session)
}

pub(crate) fn close_of(state: &mut State, session: &str) {
    if is_on(state, session) {
        close(state);
    }
}

impl Marking {
    pub(crate) fn target(&self) -> &Subject {
        &self.mark.target
    }
}

pub(crate) type Anchor = (Place, [u32; 4]);

pub(crate) fn words_anchor(state: &State) -> Option<El> {
    let (place, at) = state.window.desk.header_pop.mark_anchor()?;
    let [x, y, w, h] = at.map(f32::from_bits);
    let anchor = || el().key(mark_anchor(&place)).absolute(x, y).w(w).h(h);
    place.in_words().then(anchor)
}

pub(crate) fn is_in_sheet(state: &State) -> bool {
    let modal = matches!(state.window.layer(), Some(Layer::Asks | Layer::Crew))
        || crate::garden::mode(state) == crate::garden::Mode::Full;
    let marking = state.window.desk.header_pop.marking();
    modal && marking.is_some_and(|on| on.place.in_words())
}

pub(crate) fn in_sheet(state: &State, t: &Tokens) -> Option<El> {
    is_in_sheet(state)
        .then(|| super::header_popover(state, t))
        .flatten()
}

pub(crate) fn hovers_words(state: &State) -> bool {
    let open = state.window.desk.header_pop.open.as_ref();
    open.is_some_and(|pop| !pop.pinned && pop.marking().is_some_and(|on| on.place.in_words()))
}

pub(crate) fn words_drawn(state: &mut State, shown: impl Fn(&Mark) -> bool) -> bool {
    let gone = hovers_words(state)
        && !(state.window.desk.header_pop.marking()).is_some_and(|on| shown(&on.mark));
    if gone {
        close(state);
    }
    gone
}

impl HeaderPop {
    fn covers_pointer(&self) -> bool {
        let under = self.under_pointer.as_ref();
        let open = self.open.as_ref();
        open.zip(under)
            .is_some_and(|(open, (host, what))| open.on(host, *what))
    }

    pub(crate) fn marking(&self) -> Option<&Marking> {
        self.open.as_ref()?.marking()
    }

    pub(crate) fn mark_anchor(&self) -> Option<Anchor> {
        self.marking().map(|on| (on.place.clone(), on.mark.at))
    }
}

fn stands(state: &State, pop: &Pop) -> bool {
    let facts = &state.facts;
    let hosted = match &pop.host {
        Host::Mark(on) => {
            let shows = match &on.place {
                Place::Terminal { runtime, .. } => state.terminals.draws(runtime),
                Place::Words(front) => *front == Front::of(state),
            };
            return shows && state.terminals.references().knows(&on.mark.target);
        }
        Host::Tile(leaf) => {
            facts
                .current_desktop()
                .is_some_and(|d| d.panes.iter().any(|p| &p.pane_id == leaf))
                || (state.window.tile.as_ref()).is_some_and(|tile| tile.leaf == *leaf)
        }
        Host::Row(row) => crate::sidebar::draws_row(state, row),
        Host::Screen { place, at } => crate::module::draws_part(state, place, at),
    };
    hosted
        && match pop.what {
            What::Limits => crate::chat::limits::shown(state, &pop.session),
            what => has(what, &pop.session, facts),
        }
}

/// Whether a menu, a popover that holds the keyboard or the asks screen is over the agent's card.
fn is_covered(state: &State, pop: &Pop) -> bool {
    pop.what == What::Chain
        && (state.window.ephemeral.focus.has_menu()
            || crate::module::has_modal(state)
            || (pop.marking().is_none() && state.window.layer() == Some(Layer::Asks)))
}

pub(crate) fn follow_hosts(state: &mut State, tx: &mut Tx) -> bool {
    if let Some(returns) = state.window.desk.header_pop.unless_pressed.take()
        && tx.focused().is_none()
    {
        state.window.apply_focus_return(returns, tx);
    }
    let pop = &state.window.desk.header_pop;
    let gone = |pop: &Pop| !stands(state, pop) || is_covered(state, pop);
    let timer_gone = matches!(&pop.timer, Some(Timer::Open(opening, ..)) if gone(opening));
    let open_gone = pop.open.as_ref().filter(|open| gone(open));
    let holds_keyboard = open_gone.is_some_and(|open| tx.focus_within(&open.surface()));
    let open_gone = open_gone.is_some();
    if timer_gone {
        state.window.desk.header_pop.timer = None;
    }
    if holds_keyboard {
        close_returning_focus(state, tx);
    } else if open_gone {
        close(state);
    }
    open_gone || timer_gone
}

pub(crate) fn preview_marks(state: &mut State) {
    let card = state.window.desk.header_pop.marking();
    let card = card.and_then(|on| Some((on.place.runtime()?, &on.mark.target)));
    state.terminals.preview(card);
}

pub(crate) fn expire(state: &mut State, now: f64) -> bool {
    let pop = &mut state.window.desk.header_pop;
    let due = match &pop.timer {
        Some(Timer::Open(.., at) | Timer::Close(at)) => *at <= now,
        None => false,
    };
    if !due {
        return false;
    }
    pop.open = match pop.timer.take() {
        Some(Timer::Open(open, first, _)) => {
            pop.picked = first;
            Some(open)
        }
        _ => None,
    };
    sync_overlay(state);
    true
}
