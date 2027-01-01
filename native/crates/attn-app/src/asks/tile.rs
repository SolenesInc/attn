//! An agent's asks inside its tile, where the queue holds asks. The track in the tile's header
//! holds each of them with the agent at its end, and the tile shows one of them through
//! [`super::view`], or the agent. A window shows an ask in one tile at a time.

use attn_client::Facts;
use attn_protocol::{Ask, Session, SessionID};
use attn_ui::Tokens;
use attn_ui::blocks::{AskTrack, TrackMark, TrackNode};
use rune::{El, Tx};

use super::{Asked, SHEET, inline, panel, questions, turning};
use crate::State;
use crate::sidebar::AgentState;
use crate::sidebar::queue::{self, Entry, Turn};

/// The ask that the tile of `session` shows, and whether it was closed when it came up.
pub(crate) struct Shown {
    session: SessionID,
    ask: String,
    closed: bool,
}

/// What an agent's tile can show: its asks, the oldest first, and the agent.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Track {
    pub asks: Vec<Stop>,
    pub agent: TrackMark,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Stop {
    pub ask: String,
    pub subject: String,
    pub mark: TrackMark,
}

impl Stop {
    fn of(ask: &Ask) -> Stop {
        let mark = if ask.reply.is_some() {
            TrackMark::Closed
        } else if questions(ask).next().is_some() {
            TrackMark::Question
        } else {
            TrackMark::Notice
        };
        Stop {
            ask: ask.id.clone(),
            subject: inline::Line::plain(&ask.subject),
            mark,
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.mark != TrackMark::Closed
    }
}

impl Track {
    /// The open asks of `session` and those that closed since it began to wait for the user.
    /// None without any, and for a bot, whose questions are cards in its chat.
    pub(crate) fn of(facts: &Facts, session: &Session) -> Option<Track> {
        if !queue::holds_asks(facts)
            || crate::sidebar::bots::bot_for_session(facts, session).is_some()
        {
            return None;
        }
        let since = (session.needs_you.as_ref()).and_then(|needs| queue::epoch_ms(&needs.since));
        let stands = |ask: &&Ask| match &ask.reply {
            None => true,
            Some(reply) => since.is_some_and(|since| {
                queue::epoch_ms(&reply.answered_at).is_some_and(|answered| answered >= since)
            }),
        };
        let mut asks: Vec<&Ask> = Asked::all(facts.asks.iter().filter(stands), facts)
            .into_iter()
            .filter(|asked| asked.belongs_to(session))
            .map(|asked| asked.ask)
            .collect();
        asks.sort_by(|a, b| (&a.created_at, &a.id).cmp(&(&b.created_at, &b.id)));
        let approval = waits_for_approval(session);
        (!asks.is_empty()).then(|| Track {
            asks: asks.into_iter().map(Stop::of).collect(),
            agent: match session.kind == attn_protocol::SessionKind::Chat {
                true => TrackMark::Chat { approval },
                false => TrackMark::Terminal { approval },
            },
        })
    }

    fn of_id(facts: &Facts, session: &SessionID) -> Option<Track> {
        Track::of(facts, facts.sessions.iter().find(|s| &s.id == session)?)
    }

    pub(crate) fn widths(&self) -> crate::desktop::Widths {
        let (full, tight) = AskTrack::widths(self.asks.len() + 1);
        crate::desktop::Widths {
            full,
            short: None,
            icon: Some(tight),
        }
    }

    fn first_open(&self) -> Option<&Stop> {
        self.asks.iter().find(|stop| stop.is_open())
    }

    /// The open ask after `closed`, or else the first one.
    fn open_after(&self, closed: &str) -> Option<&Stop> {
        let at = self.asks.iter().position(|stop| stop.ask == closed);
        let after = at.map_or(0, |at| at + 1);
        let (before, after) = self.asks.split_at(after.min(self.asks.len()));
        (after.iter().chain(before)).find(|stop| stop.is_open() && stop.ask != closed)
    }

    fn open_besides(&self, ask: &str) -> usize {
        let others = self.asks.iter().filter(|stop| stop.ask != ask);
        others.filter(|stop| stop.is_open()).count()
    }
}

/// How many asks besides `ask` still wait on the agent whose tile shows it.
pub(super) fn waiting_besides(state: &State, ask: &str) -> usize {
    session(state)
        .and_then(|session| Track::of_id(&state.facts, session))
        .map_or(0, |track| track.open_besides(ask))
}

fn waits_for_approval(session: &Session) -> bool {
    crate::sidebar::model::agent_state(session) == AgentState::PendingApproval
}

/// The track of `session` in the headline of its tile `leaf`, and the ask that the tile shows.
pub(crate) fn track(
    leaf: &str,
    session: &str,
    (track, shows): (&Track, Option<&str>),
    tight: bool,
    t: &Tokens,
) -> El {
    let key = format!("tile.{leaf}.track");
    let asks = track.asks.iter().map(|stop| {
        let ask = stop.ask.clone();
        TrackNode::new(format!("{key}.{ask}"), stop.subject.clone(), stop.mark)
            .current(shows == Some(ask.as_str()))
            .build(t, move |state: &mut State, tx: &mut Tx| {
                super::show(state, Some(&ask), tx)
            })
    });
    let id = SessionID::new(session);
    let agent = TrackNode::new(
        format!("{key}.agent"),
        agent_label(track.agent),
        track.agent,
    )
    .current(shows.is_none())
    .build(t, move |state: &mut State, tx: &mut Tx| {
        show_agent(state, &id, tx)
    });
    AskTrack::view(key.clone(), asks.chain([agent]).collect(), tight, t)
}

fn agent_label(agent: TrackMark) -> &'static str {
    match agent {
        TrackMark::Terminal { approval: true } => "Terminal, approval waiting",
        TrackMark::Chat { approval: true } => "Chat, approval waiting",
        TrackMark::Chat { approval: false } => "Chat",
        _ => "Terminal",
    }
}

/// The agent whose tile shows an ask, on screen or not.
pub(crate) fn session(state: &State) -> Option<&SessionID> {
    state
        .window
        .asks
        .in_tile
        .as_ref()
        .map(|shown| &shown.session)
}

impl super::Asks {
    /// Whether the tile of `session` shows one of its asks instead of the agent.
    pub(crate) fn stands_over(&self, session: &str) -> bool {
        (self.in_tile.as_ref()).is_some_and(|shown| shown.session.as_str() == session)
    }
}

/// The ask that the tile of `session` shows instead of the agent.
pub(crate) fn ask_of<'a>(state: &'a State, session: &str) -> Option<&'a str> {
    (state.window.asks.in_tile.as_ref())
        .filter(|shown| shown.session.as_str() == session)
        .map(|shown| shown.ask.as_str())
}

/// The open ask of `session` that settling it meets first, and whether it has a question.
pub(crate) fn first_open(state: &State, session: &SessionID) -> Option<(String, bool)> {
    let track = Track::of_id(&state.facts, session)?;
    let question = |stop: &&Stop| stop.mark == TrackMark::Question;
    let stop = (track.asks.iter().find(question)).or_else(|| track.first_open())?;
    Some((stop.ask.clone(), stop.mark == TrackMark::Question))
}

/// The ask on screen in a tile, and the tile.
pub(crate) fn on_screen(state: &State) -> Option<(&Ask, String)> {
    if super::is_open(state) {
        return None;
    }
    let shown = state.window.asks.in_tile.as_ref()?;
    let leaf = crate::visibility::SurfaceVisibility::layout(state).ask_leaf?;
    let ask = state.facts.asks.iter().find(|ask| ask.id == shown.ask)?;
    Some((ask, leaf))
}

fn hold(state: &mut State, session: &SessionID, ask: &str, tx: &mut Tx) {
    let closed = (state.facts.asks.iter()).any(|a| a.id == ask && a.reply.is_some());
    let asks = &mut state.window.asks;
    asks.focused_on = None;
    asks.quotable = None;
    asks.error.take_if(|(wrong, _)| wrong != ask);
    asks.in_tile = Some(Shown {
        session: session.clone(),
        ask: ask.to_owned(),
        closed,
    });
    turning::plays(tx);
}

/// Turns the tile of `session` to its oldest open ask before the user gets there, unless it
/// shows an open one already.
pub(crate) fn land(state: &mut State, session: &SessionID, tx: &mut Tx) {
    if state.window.tile.is_some() || is_popped(state, session) {
        return;
    }
    let track = Track::of_id(&state.facts, session);
    let shown = ask_of(state, session.as_str());
    let shows_an_open_one = (track.iter().flat_map(|track| &track.asks))
        .any(|stop| stop.is_open() && Some(stop.ask.as_str()) == shown);
    if shows_an_open_one {
        return;
    }
    match track.as_ref().and_then(Track::first_open) {
        Some(stop) => hold(state, session, &stop.ask, tx),
        None if shown.is_some() => {
            state.window.asks.in_tile = None;
            turning::plays(tx);
        }
        None => {}
    }
}

fn is_popped(state: &State, session: &SessionID) -> bool {
    crate::sidebar::pane_of(state, session)
        .is_some_and(|(desktop, leaf)| crate::desktop::is_popped(state, &desktop, &leaf))
}

/// The agent whose tile in this window `ask` opens in.
pub(super) fn host(state: &State, ask: &str) -> Option<SessionID> {
    let ask = state.facts.asks.iter().find(|a| a.id == ask)?;
    let holder = super::Item::of(ask, &state.facts).holder?;
    let track = Track::of(&state.facts, holder)?;
    let holds = track.asks.iter().any(|stop| stop.ask == ask.id);
    (holds && !is_popped(state, &holder.id)).then(|| holder.id.clone())
}

/// Goes to the tile of `session` and shows `ask` there.
pub(super) fn show(state: &mut State, session: &SessionID, ask: &str, tx: &mut Tx) {
    if state.window.tile.is_some() {
        let (session, ask) = (session.clone(), ask.to_owned());
        return crate::desktop::open_main_then(state, move |state, tx| {
            show(state, &session, &ask, tx)
        });
    }
    crate::shell::uncover_tiles(state, tx);
    hold(state, session, ask, tx);
    crate::sidebar::reach_agent(state, session, None, tx);
    super::follow(state, tx);
}

/// Goes to the tile of `session` and shows the agent there.
pub(crate) fn show_agent(state: &mut State, session: &SessionID, tx: &mut Tx) {
    if ask_of(state, session.as_str()).is_some() {
        let_go(state, tx);
    }
    crate::sidebar::reach_agent(state, session, None, tx);
}

/// Shows the agent in the tile that shows its ask.
pub(super) fn leave(state: &mut State, tx: &mut Tx) {
    if let Some(session) = session(state).cloned() {
        show_agent(state, &session, tx);
    }
}

fn let_go(state: &mut State, tx: &mut Tx) {
    panel::let_keys_go(state);
    let asks = &mut state.window.asks;
    asks.in_tile = None;
    asks.focused_on = None;
    asks.quotable = None;
    turning::plays(tx);
    if tx.focus_within(SHEET) {
        tx.blur();
    }
    panel::follow_drawn(state, tx);
    crate::garden::follow(state, tx);
}

/// Keeps what the tile shows in step with the agent's asks: an ask that closed elsewhere gives
/// way to the next open one, or to the agent. One whose answer is on its way stays until the
/// answer lands.
pub(super) fn follow(state: &mut State, tx: &mut Tx) {
    let asks = &state.window.asks;
    let Some(shown) = &asks.in_tile else {
        return;
    };
    if (asks.sending.as_ref()).is_some_and(|sending| sending.ask == shown.ask) {
        return;
    }
    let track = Track::of_id(&state.facts, &shown.session);
    let stays = (track.iter().flat_map(|track| &track.asks))
        .any(|stop| stop.ask == shown.ask && (stop.is_open() || shown.closed));
    if stays {
        return;
    }
    let session = shown.session.clone();
    match track.as_ref().and_then(Track::first_open) {
        Some(next) => hold(state, &session, &next.ask, tx),
        None => let_go(state, tx),
    }
}

/// Steps along the track of `session`, whose last stop is the agent.
pub(super) fn step(state: &mut State, session: &SessionID, by: isize, tx: &mut Tx) {
    let Some(track) = Track::of_id(&state.facts, session) else {
        return;
    };
    let agent = track.asks.len();
    let at = ask_of(state, session.as_str())
        .and_then(|shown| track.asks.iter().position(|stop| stop.ask == shown))
        .unwrap_or(agent);
    let Some(to) = at.checked_add_signed(by).filter(|to| *to <= agent) else {
        return;
    };
    match track.asks.get(to) {
        Some(stop) => super::show(state, Some(&stop.ask), tx),
        None => show_agent(state, session, tx),
    }
}

/// Steps along the track of the agent on screen.
pub(crate) fn step_on_screen(state: &mut State, by: isize, tx: &mut Tx) {
    if let Some(session) = state.window.on_screen(&state.facts) {
        step(state, &session, by, tx);
    }
}

/// Goes on once `closed` is answered or dismissed in the tile of `session`: to the agent's next
/// open ask, to the agent while it owes a turn or waits for an approval, else to the place after
/// it in the queue, which held `turns` when the answer went out.
pub(super) fn go_on(
    state: &mut State,
    session: &SessionID,
    closed: &str,
    turns: &[Turn],
    tx: &mut Tx,
) {
    let next = Track::of_id(&state.facts, session)
        .and_then(|track| track.open_after(closed).map(|stop| stop.ask.clone()));
    if let Some(next) = next {
        return show(state, session, &next, tx);
    }
    let agent = state.facts.sessions.iter().find(|s| &s.id == session);
    if agent.is_some_and(|s| s.turn_owed == Some(true) || waits_for_approval(s)) {
        return show_agent(state, session, tx);
    }
    let_go(state, tx);
    crate::sidebar::go_on_from(state, &Entry::Agent(session.clone()), turns, tx);
}

/// Whether the keyboard is at the tile that shows an ask.
pub(super) fn has_keyboard(state: &State) -> bool {
    is_keyboard_tile(state) && state.window.tiles_in_front()
}

/// Whether the tile that shows an ask gets the keys once nothing is in front of the tiles.
fn is_keyboard_tile(state: &State) -> bool {
    let pane = state.window.keyboard_pane(&state.facts);
    (session(state).zip(pane)).is_some_and(|(session, pane)| pane.session_id == session.as_str())
}

/// Whether an ask on screen in a tile hears the keys, and not what its tile shows otherwise.
pub(crate) fn hears_keys(state: &State) -> bool {
    has_keyboard(state) && on_screen(state).is_some()
}

/// Gives the ask in the tile the keys once the keyboard is at the tile and nothing else has them.
pub(crate) fn take_keyboard(state: &mut State, tx: &mut Tx) -> bool {
    if session(state).is_none() {
        return false;
    }
    if !is_keyboard_tile(state) && !super::is_open(state) && panel::let_keys_go(state) {
        if tx.focused() == Some(panel::TERMINAL) {
            tx.blur();
        }
        crate::follow_terminals(state, tx);
    }
    if !has_keyboard(state) {
        state.window.asks.focused_on = None;
        return false;
    }
    let Some((ask, _)) = on_screen(state) else {
        return false;
    };
    let shown = Some((ask.id.clone(), ask.reply.is_some()));
    if crate::visibility::covered(state, tx).tiles {
        return false;
    }
    let came_up = state.window.asks.focused_on != shown;
    if came_up && (tx.focused().is_none() || tx.focus_within(SHEET)) {
        super::focus_active(state, tx);
        return true;
    }
    let free = tx.focused().is_none()
        && matches!(
            crate::focus::active(state, tx),
            crate::focus::ActiveFocus::Tile(_)
        );
    if free {
        tx.focus_when_shown_and_reveal(SHEET, false);
    }
    free
}

/// A press in the tile `leaf` leaves what the ask there shows where it is.
pub(crate) fn pressed(state: &mut State, leaf: &str) {
    if on_screen(state).is_some_and(|(_, on)| on == leaf) {
        state.window.asks.focused_on = state.shown_ask();
    }
}
