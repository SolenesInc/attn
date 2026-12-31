use attn_protocol::{
    CancelCountdownMessage, Session, SessionID, SetSessionPriorityMessage, SetSettingMessage,
    SettleTurnMessage, WakeTurnMessage,
};
use rune::Tx;

use super::queue::{self, QUEUE_MODE};
use super::{keyboard_to_screen, open_agent, show_agent};
use crate::State;
use crate::setting;
use crate::shell::View;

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
    let head = queue::oldest_wanted(&state.facts, None).map(|s| s.id.clone());
    if let Some(id) = head {
        open_agent(state, &id, tx);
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
                open_agent(state, &row.session, tx);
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

fn cursor_row(state: &State) -> Option<super::queue_view::AgentLine> {
    let cursor = state.window.queue_cursor.as_ref()?;
    let mut rows = super::queue_view::agent_rows(state);
    let at = super::queue_view::reached(&rows, cursor)?;
    Some(rows.swap_remove(at))
}

fn walk(state: &mut State, down: bool, tx: &mut Tx) -> bool {
    let rows = super::queue_view::agent_rows(state);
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
        Some(row) => Some(Target {
            session: row.session,
            row: Some(row.key),
        }),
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

pub(crate) fn settle(state: &mut State, session: &SessionID) {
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
        return settle(state, &id);
    }
    if !queue_flow(state) {
        return;
    }
    let bands = queue::bands(&state.facts, now_ms);
    let runs = queue::automation_bands(&state.facts, now_ms);
    let settled = |b: &queue::Bands<'_>| b.settled.iter().any(|row| row.session.id == id);
    let head = |b: &queue::Bands<'_>| b.head().map(|head| head.id.clone());
    let to = if settled(&bands) {
        head(&bands)
    } else if settled(&runs) {
        back_to_the_queue(head(&runs), &bands)
    } else {
        return;
    };
    open_or_go_home(state, to, tx);
}

fn back_to_the_queue(next_run: Option<SessionID>, bands: &queue::Bands<'_>) -> Option<SessionID> {
    next_run.or_else(|| bands.head().map(|head| head.id.clone()))
}

fn open_or_go_home(state: &mut State, to: Option<SessionID>, tx: &mut Tx) {
    match to {
        Some(id) => open_agent(state, &id, tx),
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
    let on_screen = match state.window.view {
        View::Desktop => crate::desktop::on_screen_sessions(state),
        _ => Vec::new(),
    };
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
    automation_turns: Option<Vec<SessionID>>,
}

impl CloseAdvance {
    pub(crate) fn from_screen(state: &State, leaving: &SessionID) -> Option<Self> {
        if !queue_flow(state) || state.window.on_screen(&state.facts).as_ref() != Some(leaving) {
            return None;
        }
        let agent = session(state, leaving).filter(|agent| agent.agent != "shell")?;
        let automation_turns = queue::in_automations_queue(agent)
            .then(|| queue::automation_bands(&state.facts, state.window.now_ms).turn_ids());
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
                Some(id) if tx.focused().is_some() => show_agent(state, &id, tx),
                to => open_or_go_home(state, to, tx),
            }
        }
    }

    fn destination(self, state: &State) -> Option<Option<SessionID>> {
        if let Some(previous_turns) = self.automation_turns {
            let now_ms = state.window.now_ms;
            let runs = queue::automation_bands(&state.facts, now_ms);
            let next_run = runs.next_turn_after(&previous_turns, &self.session);
            return Some(back_to_the_queue(
                next_run,
                &queue::bands(&state.facts, now_ms),
            ));
        }
        queue::oldest_wanted(&state.facts, Some(self.session.as_str()))
            .map(|agent| Some(agent.id.clone()))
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
    let previous = std::mem::replace(&mut state.window.queue_turns, bands.turn_ids());
    let previous_runs = std::mem::replace(&mut state.window.automation_turns, runs.turn_ids());
    let following = state.window.follow_next_turn
        && (state.window.view == View::Home
            || crate::home::shows_sessions(state.facts.current_desktop()));
    let head = || bands.head().map(|h| h.id.clone());
    let unseen = &mut state.window.turns_ended_unseen;
    let stays = on_screen.as_ref().is_some_and(|id| unseen.contains(id));
    unseen.retain(|id| {
        let owed = |turns: &[SessionID]| turns.contains(id);
        owed(&state.window.queue_turns) || owed(&state.window.automation_turns)
    });
    let (reason, to) = match state.window.view {
        _ if following => ("follow", head().map(Some)),
        View::Desktop if !stays => (
            "turn_closed",
            bands
                .advance_after_turn_closed(&previous, on_screen.as_ref())
                .or_else(|| {
                    runs.advance_after_turn_closed(&previous_runs, on_screen.as_ref())
                        .map(|next| back_to_the_queue(next, &bands))
                }),
        ),
        _ => ("", None),
    };
    if let Some(to) = &to {
        record_advance(state, reason, to.as_ref(), state.wall_ms());
    }
    match to {
        Some(Some(id)) if tx.focused().is_none() => open_agent(state, &id, tx),
        Some(Some(id)) => show_agent(state, &id, tx),
        Some(None) => crate::home::go(state, true, tx),
        None => {}
    }
}

fn record_advance(state: &State, reason: &str, to: Option<&SessionID>, now_ms: i64) {
    let Some(id) = to else {
        let props = [("reason", reason.into()), ("to", "dashboard".into())];
        return crate::app_actions::record(state, "queue_advance", &props);
    };
    let opened_at = state
        .facts
        .sessions
        .iter()
        .find(|s| &s.id == id)
        .and_then(|s| s.turn_opened_at.as_deref())
        .and_then(queue::epoch_ms);
    let mut props = vec![("reason", reason.into()), ("to", "session".into())];
    if let Some(opened_at) = opened_at {
        props.push(("wait_ms", (now_ms - opened_at).max(0).into()));
    }
    crate::app_actions::record(state, "queue_advance", &props);
}
