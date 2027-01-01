use attn_protocol::{
    CancelCountdownMessage, Session, SessionID, SetSessionPriorityMessage, SetSettingMessage,
    SettleTurnMessage, WakeTurnMessage,
};
use rune::Tx;

use super::queue::{self, Entry, QUEUE_MODE, Turn};
use super::queue_view::Opens;
use super::{keyboard_to_screen, open_agent, show_agent};
use crate::State;
use crate::setting;

pub(crate) fn queue_flow(state: &State) -> bool {
    setting::on(&state.facts.settings, QUEUE_MODE)
}

pub(crate) fn toggle_flow(state: &mut State, _: &mut Tx) {
    let value = if queue_flow(state) { "false" } else { "true" };
    let _ = state.daemon.send(&SetSettingMessage {
        key: QUEUE_MODE.into(),
        value: value.into(),
        ..SetSettingMessage::new()
    });
}

pub(crate) fn jump_to_waiting(state: &mut State, tx: &mut Tx) {
    if crate::desktop::show_unseen(state, tx) {
        return;
    }
    if let Some(entry) = queue::wanted(&state.facts, None, state.window.now_ms) {
        open_entry(state, entry, tx);
    }
}

pub(crate) fn open_entry(state: &mut State, entry: Entry, tx: &mut Tx) {
    match entry {
        Entry::Agent(id) if crate::desktop::chain::open_record(state, &id, tx) => {}
        Entry::Agent(id) => match crate::asks::card_of_a_bot(state, &id) {
            Some(ask) => crate::asks::show(state, Some(&ask), tx),
            None => open_agent(state, &id, tx),
        },
        Entry::Ask(ask) => crate::asks::show(state, Some(&ask), tx),
    }
}

pub(super) fn open_line(state: &mut State, opens: Opens, tx: &mut Tx) {
    match opens {
        Opens::Entry(entry) => open_entry(state, entry, tx),
        Opens::Run(run) => super::queue::toggle_run(state, run[0].as_str()),
    }
}

fn focus_filter(state: &mut State, tx: &mut Tx) {
    state.window.queue_cursor = None;
    state.window.agent_filter.focused = true;
    tx.scroll_into_view_in("sidebar.scroll", "queue.filter");
    tx.focus_and_reveal(super::queue_view::FILTER_FIELD, false);
}

pub(crate) fn toggle_agent_list(state: &mut State, tx: &mut Tx) {
    let window = &mut state.window;
    window.agent_list_open = !window.agent_list_open;
    if window.agent_list_open {
        focus_filter(state, tx);
    } else {
        window.agent_filter = rune::TextEdit::default();
    }
}

pub(crate) fn filter_key(state: &mut State, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    match ev.key {
        rune::Key::Down | rune::Key::Up | rune::Key::Tab if plain(ev) && !ev.mods.shift => {
            state.window.queue_cursor = None;
            walk(state, ev.key != rune::Key::Up, tx)
        }
        rune::Key::Escape => step_back(state, tx),
        _ => false,
    }
}

pub(crate) fn list_key(state: &mut State, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if ev.key == rune::Key::Escape && super::crew::disarm(state) {
        return true;
    }
    if !plain(ev) {
        return false;
    }
    match &ev.key {
        rune::Key::Down | rune::Key::Up => walk(state, ev.key == rune::Key::Down, tx),
        rune::Key::Enter => match cursor_row(state) {
            Some(row) => {
                open_line(state, row.opens, tx);
                true
            }
            None => false,
        },
        rune::Key::Escape if state.window.agent_list_open => step_back(state, tx),
        rune::Key::Escape => {
            keyboard_to_screen(state, tx);
            true
        }
        rune::Key::Text(typed) if state.window.agent_list_open && is_word_char(typed) => {
            let filter = format!("{}{typed}", state.window.agent_filter.text);
            state.window.agent_filter = rune::TextEdit::new(filter);
            focus_filter(state, tx);
            true
        }
        _ => false,
    }
}

fn plain(ev: &rune::KeyEvent) -> bool {
    !(ev.mods.cmd || ev.mods.ctrl || ev.mods.alt)
}

fn is_word_char(typed: &str) -> bool {
    let mut chars = typed.chars();
    chars.next().is_some_and(char::is_alphanumeric) && chars.next().is_none()
}

fn step_back(state: &mut State, tx: &mut Tx) -> bool {
    state.window.queue_cursor = None;
    if state.window.agent_filter.text.is_empty() {
        toggle_agent_list(state, tx);
    } else {
        state.window.agent_filter.clear();
        focus_filter(state, tx);
    }
    true
}

fn cursor_row(state: &State) -> Option<super::queue_view::QueueLine> {
    let cursor = state.window.queue_cursor.as_ref()?;
    let mut rows = super::queue_view::rows(state);
    let at = super::queue_view::reached(&rows, cursor)?;
    Some(rows.swap_remove(at))
}

fn walk(state: &mut State, down: bool, tx: &mut Tx) -> bool {
    let rows = super::queue_view::rows(state);
    if rows.is_empty() {
        return false;
    }
    let last = rows.len() - 1;
    let at = state
        .window
        .queue_cursor
        .as_ref()
        .and_then(|cursor| super::queue_view::reached(&rows, cursor));
    let next = match (at, down) {
        (None, true) => 0,
        (None, false) => last,
        (Some(at), true) if at == last => 0,
        (Some(at), true) => at + 1,
        (Some(0), false) => last,
        (Some(at), false) => at - 1,
    };
    let row = rows[next].clone();
    state.window.agent_filter.focused = false;
    tx.scroll_into_view_in("sidebar.scroll", row.key.clone());
    tx.focus(super::queue_view::LIST, true);
    state.window.queue_cursor = Some(row);
    true
}

struct Target {
    session: SessionID,
    row: Option<String>,
}

fn target(state: &State, tx: &Tx) -> Option<Target> {
    let row = (tx.focused() == Some(super::queue_view::LIST))
        .then(|| cursor_row(state))
        .flatten();
    match row {
        Some(row) => match row.opens {
            Opens::Entry(Entry::Agent(session)) => Some(Target {
                session,
                row: Some(row.key),
            }),
            Opens::Entry(Entry::Ask(_)) | Opens::Run(_) => None,
        },
        None => state
            .window
            .on_screen(&state.facts)
            .map(|session| Target { session, row: None }),
    }
}

pub(crate) fn step(state: &mut State, by: isize, tx: &mut Tx) {
    let on_screen = state.window.on_screen(&state.facts);
    let next = queue::bands(&state.facts, state.window.now_ms)
        .step(on_screen.as_ref(), by)
        .map(|s| s.id.clone());
    if let Some(id) = next {
        open_agent(state, &id, tx);
    }
}

fn session<'a>(state: &'a State, id: &SessionID) -> Option<&'a Session> {
    state.facts.sessions.iter().find(|s| &s.id == id)
}

pub(crate) fn turn_ends(state: &mut State, session: &SessionID, seen: bool) {
    let unseen = &mut state.window.turns_ended_unseen;
    unseen.retain(|id| id != session);
    if !seen {
        unseen.push(session.clone());
    }
}

/// Settles the turn of `session`. Where the queue holds asks, a question still open comes first,
/// and a notice still open keeps the agent in the queue and shows next on screen.
pub(crate) fn settle(state: &mut State, session: &SessionID, tx: &mut Tx) {
    let open = crate::asks::tile::first_open(state, session);
    if let Some((ask, true)) = &open {
        crate::asks::show(state, Some(ask), tx);
        state.window.notify(ANSWER_FIRST.to_owned(), tx);
        return;
    }
    send_settle(state, session);
    let on_screen = state.window.on_screen(&state.facts);
    if let Some((ask, false)) = &open
        && on_screen.as_ref() == Some(session)
    {
        crate::asks::show(state, Some(ask), tx);
    }
}

pub(crate) const ANSWER_FIRST: &str = "Answer open questions before settling";

fn send_settle(state: &mut State, session: &SessionID) {
    turn_ends(state, session, true);
    let _ = state.daemon.send(&SettleTurnMessage {
        session_id: session.clone(),
        ..SettleTurnMessage::new()
    });
}

pub(crate) fn wake(state: &State, session: &SessionID) {
    let _ = state.daemon.send(&WakeTurnMessage {
        session_id: session.clone(),
        ..WakeTurnMessage::new()
    });
}

pub(crate) fn settle_key(state: &mut State, tx: &mut Tx) {
    let Some(Target { session: id, .. }) = target(state, tx) else {
        return;
    };
    state.tick(tx);
    let now_ms = state.window.now_ms;
    let Some(agent) = session(state, &id) else {
        return;
    };
    if queue::actions(&state.facts, agent, now_ms).settle {
        return settle(state, &id, tx);
    }
    if !queue_flow(state) {
        return;
    }
    let bands = queue::bands(&state.facts, now_ms);
    let runs = queue::automation_bands(&state.facts, now_ms);
    let settled = |b: &queue::Bands<'_>| b.settled.iter().any(|row| row.session.id == id);
    let to = if settled(&bands) {
        bands.first()
    } else if settled(&runs) {
        back_to_the_queue(runs.first(), &bands)
    } else {
        return;
    };
    open_or_go_home(state, to, tx);
}

/// Goes to the place after `left` in the queue, which held `turns` while it was there, or Home
/// when nothing waits.
pub(crate) fn go_on_from(state: &mut State, left: &Entry, turns: &[Turn], tx: &mut Tx) {
    let next = queue::bands(&state.facts, state.window.now_ms).next_after(turns, left);
    open_or_go_home(state, next, tx);
}

fn back_to_the_queue(next_run: Option<Entry>, bands: &queue::Bands<'_>) -> Option<Entry> {
    next_run.or_else(|| bands.first())
}

fn open_or_go_home(state: &mut State, to: Option<Entry>, tx: &mut Tx) {
    match to {
        Some(entry) => open_entry(state, entry, tx),
        None => crate::home::go(state, true, tx),
    }
}

pub(crate) fn snooze_key(state: &mut State, tx: &mut Tx) {
    let Some(Target { session: id, row }) = target(state, tx) else {
        return;
    };
    state.tick(tx);
    let now_ms = state.window.now_ms;
    let Some(agent) = session(state, &id) else {
        return;
    };
    if queue::actions(&state.facts, agent, now_ms).snooze {
        let name = super::model::display_name(agent, &state.facts.harnesses);
        let under = row.map(|row| format!("{row}.snooze"));
        super::snooze::open(state, &id, name, under, tx);
    }
}

pub(crate) fn cancel_countdown(state: &State) {
    let on_screen = crate::desktop::on_screen_sessions(state);
    let reachable = |id: &SessionID| {
        session(state, id).is_some_and(|s| !crate::outpost::offline(s, &state.facts))
    };
    let counting: Vec<&SessionID> = on_screen
        .iter()
        .filter(|id| reachable(id))
        .filter(|id| {
            session(state, id)
                .is_some_and(|s| super::model::Settling::of(s) != super::model::Settling::Off)
        })
        .collect();
    let shown = state
        .window
        .on_screen(&state.facts)
        .filter(|id| on_screen.contains(id) && reachable(id));
    let targets: Vec<SessionID> = if counting.is_empty() {
        shown.into_iter().collect()
    } else {
        counting.into_iter().cloned().collect()
    };
    for session_id in targets {
        let _ = state.daemon.send(&CancelCountdownMessage {
            session_id,
            ..CancelCountdownMessage::new()
        });
    }
}

pub(crate) fn priority_key(state: &mut State, tx: &Tx) {
    if let Some(target) = target(state, tx) {
        toggle_priority(state, &target.session);
    }
}

pub(crate) fn toggle_priority(state: &State, id: &SessionID) {
    let Some(priority) = session(state, id).map(|s| s.priority == Some(true)) else {
        return;
    };
    set_priority(state, id, !priority);
}

pub(crate) fn set_priority(state: &State, session: &SessionID, priority: bool) {
    let _ = state.daemon.send(&SetSessionPriorityMessage {
        session_id: session.clone(),
        priority,
        ..SetSessionPriorityMessage::new()
    });
}

pub(crate) fn closing(state: &mut State, session: &SessionID, tx: &mut Tx) {
    if let Some(advance) = CloseAdvance::from_screen(state, session)
        && let Some(to) = advance.destination(state)
    {
        open_or_go_home(state, to, tx);
    }
}

pub(crate) struct CloseAdvance {
    session: SessionID,
    automation_turns: Option<Vec<Turn>>,
}

impl CloseAdvance {
    pub(crate) fn from_screen(state: &State, leaving: &SessionID) -> Option<Self> {
        if !queue_flow(state) || state.window.on_screen(&state.facts).as_ref() != Some(leaving) {
            return None;
        }
        let agent = session(state, leaving).filter(|agent| agent.agent != "shell")?;
        let automation_turns = queue::runs_apart(&state.facts, agent)
            .then(|| queue::automation_bands(&state.facts, state.window.now_ms).seen(&[]));
        Some(Self {
            session: leaving.clone(),
            automation_turns,
        })
    }

    pub(crate) fn after_tile_close(
        self,
        state: &mut State,
        closed_session: &SessionID,
        tx: &mut Tx,
    ) {
        if *closed_session != self.session || !queue_flow(state) {
            return;
        }
        if let Some(to) = self.destination(state) {
            match to {
                Some(Entry::Agent(id)) if tx.focused().is_some() => show_agent(state, &id, tx),
                to => open_or_go_home(state, to, tx),
            }
        }
    }

    fn destination(self, state: &State) -> Option<Option<Entry>> {
        if let Some(previous_turns) = self.automation_turns {
            let now_ms = state.window.now_ms;
            let runs = queue::automation_bands(&state.facts, now_ms);
            let next_run = runs.next_after(&previous_turns, &Entry::Agent(self.session.clone()));
            return Some(back_to_the_queue(
                next_run,
                &queue::bands(&state.facts, now_ms),
            ));
        }
        queue::wanted(&state.facts, Some(&self.session), state.window.now_ms).map(Some)
    }
}

pub(crate) fn advance(state: &mut State, tx: &mut Tx) {
    if !queue_flow(state) {
        state.window.queue_turns.clear();
        state.window.automation_turns.clear();
        state.window.turns_ended_unseen.clear();
        return;
    }
    let on_screen = state.window.on_screen(&state.facts);
    let bands = queue::bands(&state.facts, state.window.now_ms);
    let runs = queue::automation_bands(&state.facts, state.window.now_ms);
    let seen = bands.seen(&state.window.queue_turns);
    let previous = std::mem::replace(&mut state.window.queue_turns, seen);
    let seen_runs = runs.seen(&state.window.automation_turns);
    let previous_runs = std::mem::replace(&mut state.window.automation_turns, seen_runs);
    let following =
        state.window.follow_next_turn && crate::home::shows_sessions(state.facts.current_desktop());
    let head = || bands.head().map(|h| Entry::Agent(h.id.clone()));
    let unseen = &mut state.window.turns_ended_unseen;
    let stays = on_screen.as_ref().is_some_and(|id| unseen.contains(id));
    unseen.retain(|id| {
        let owed = |turns: &[Turn]| {
            let agent = Entry::Agent(id.clone());
            turns.iter().any(|turn| turn.entry == agent)
        };
        owed(&state.window.queue_turns) || owed(&state.window.automation_turns)
    });
    let (reason, to) = if following {
        ("follow", head().map(Some))
    } else if !stays {
        (
            "turn_closed",
            bands
                .advance_after_turn_closed(&previous, on_screen.as_ref())
                .or_else(|| {
                    runs.advance_after_turn_closed(&previous_runs, on_screen.as_ref())
                        .map(|next| back_to_the_queue(next, &bands))
                }),
        )
    } else {
        ("", None)
    };
    if let Some(to) = &to {
        record_advance(state, reason, to.as_ref(), state.wall_ms());
    }
    match to {
        Some(Some(Entry::Agent(id))) if tx.focused().is_some() => show_agent(state, &id, tx),
        Some(Some(entry)) => open_entry(state, entry, tx),
        Some(None) => crate::home::go(state, true, tx),
        None => {}
    }
}

fn record_advance(state: &State, reason: &str, to: Option<&Entry>, now_ms: i64) {
    let facts = &state.facts;
    let (to, since) = match to {
        None => ("dashboard", None),
        Some(Entry::Agent(id)) => (
            "session",
            session(state, id).and_then(|s| queue::needs_since(facts, s)),
        ),
        Some(Entry::Ask(id)) => (
            "ask",
            (facts.asks.iter())
                .find(|ask| &ask.id == id)
                .map(|ask| ask.created_at.as_str()),
        ),
    };
    let opened_at = since.and_then(queue::epoch_ms);
    let mut props = vec![("reason", reason.into()), ("to", to.into())];
    if let Some(opened_at) = opened_at {
        props.push(("wait_ms", (now_ms - opened_at).max(0).into()));
    }
    crate::app_actions::record(state, "queue_advance", &props);
}
