pub(crate) mod setup;

use attn_protocol::{
    CrewCloseMessage, CrewMember, CrewSetMessage, CrewSetResultMessage, CrewStartMessage,
    CrewStartResultMessage, SessionID,
};
use rune::Tx;

use crate::crew::member_ref;
use crate::requests::Answer;
use crate::settings::Route;
use crate::{Action, State};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Phase {
    Unconfigured,
    Configuring,
    Starting,
    InSession,
    Closing,
    BetweenSessions,
}

impl Phase {
    pub(crate) fn wire(self) -> &'static str {
        match self {
            Phase::Unconfigured => "unconfigured",
            Phase::Configuring => "configuring",
            Phase::Starting => "starting",
            Phase::InSession => "in_session",
            Phase::Closing => "closing",
            Phase::BetweenSessions => "between_sessions",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pending {
    Configuring,
    Starting,
    Closing,
}

#[derive(Default)]
pub(crate) struct Chief {
    pending: Option<(String, Pending)>,
    error: Option<(String, String)>,
    editor: Option<(String, bool)>,
    automatic: Option<String>,
    pub(crate) draft: Option<setup::Draft>,
    seen: Option<(String, Phase)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct View {
    pub(crate) key: String,
    pub(crate) name: String,
    pub(crate) agent: Option<String>,
    pub(crate) phase: Phase,
    pub(crate) busy: bool,
    pub(crate) session: Option<SessionID>,
}

pub(crate) fn member(state: &State) -> Option<&CrewMember> {
    of(&state.facts)
}

pub(crate) fn of(facts: &attn_client::Facts) -> Option<&CrewMember> {
    let profile = &facts.profiles.selected;
    facts
        .crew
        .iter()
        .find(|m| m.chief == Some(true) && m.profile_id.as_str() == profile)
}

fn configured(member: &CrewMember) -> bool {
    member.agent.as_deref().is_some_and(|a| !a.is_empty())
}

fn pending(state: &State, key: &str) -> Option<Pending> {
    state
        .window
        .chief
        .pending
        .as_ref()
        .filter(|(k, _)| k == key)
        .map(|(_, p)| *p)
}

pub(crate) fn view(state: &State) -> Option<View> {
    let member = member(state)?;
    let pending = pending(state, &member.id);
    let session = member.binding_session.clone().filter(|s| !s.is_empty());
    let phase = match (pending, &session) {
        (Some(Pending::Configuring), _) => Phase::Configuring,
        (Some(Pending::Starting), _) => Phase::Starting,
        (Some(Pending::Closing), _) => Phase::Closing,
        _ if !configured(member) => Phase::Unconfigured,
        (None, None) => Phase::BetweenSessions,
        (None, Some(id)) if state.facts.sessions.iter().any(|s| &s.id == id) => Phase::InSession,
        (None, Some(_)) => Phase::Starting,
    };
    Some(View {
        key: member.id.clone(),
        name: member.name.clone(),
        agent: member.agent.clone().filter(|a| !a.is_empty()),
        phase,
        busy: pending.is_some(),
        session,
    })
}

fn is_current(state: &State, key: &str) -> bool {
    member(state).is_some_and(|m| m.id == key)
}

fn settle(state: &mut State, key: &str) {
    if state
        .window
        .chief
        .pending
        .as_ref()
        .is_some_and(|(k, _)| k == key)
    {
        state.window.chief.pending = None;
    }
}

fn setup_wanted(state: &State) -> Option<(String, bool)> {
    let member = member(state)?;
    let chief = &state.window.chief;
    let by_user = chief
        .editor
        .as_ref()
        .is_some_and(|(k, open)| *k == member.id && *open);
    let wanted = match &chief.editor {
        Some((k, open)) if *k == member.id => *open,
        _ => !configured(member),
    };
    wanted.then(|| (member.id.clone(), by_user))
}

pub(crate) fn setup_shows(state: &State) -> bool {
    setup_wanted(state).is_some_and(|(key, by_user)| {
        by_user || state.window.chief.automatic.as_deref() == Some(key.as_str())
    })
}

pub(crate) fn setup_error(state: &State) -> Option<&str> {
    let member = member(state)?;
    state
        .window
        .chief
        .error
        .as_ref()
        .filter(|(k, _)| *k == member.id)
        .map(|(_, e)| e.as_str())
}

pub(crate) fn on_layer_opened(chief: &mut Chief, focus: &mut crate::focus::FocusStack) {
    if let Some(draft) = chief.draft.take() {
        chief.editor = Some((draft.key, false));
        focus.leave_overlay(crate::focus::Overlay::ChiefSetup);
    }
}

pub(crate) fn edit(state: &mut State, tx: &mut Tx) {
    let Some(key) = member(state).map(|m| m.id.clone()) else {
        return;
    };
    crate::shell::uncover_tiles(state, tx);
    state.window.close_overview();
    state.window.chief.error = None;
    state.window.chief.editor = Some((key, true));
    setup::open_draft(state, tx);
}

pub(crate) fn open_setup(state: &mut State, tx: &mut Tx) {
    if state.window.sidebar_hidden {
        crate::dispatch(state, Action::SessionToggleSidebar, tx);
    }
    edit(state, tx);
}

pub(crate) fn dismiss(state: &mut State, return_focus: bool, tx: &mut Tx) {
    let Some((key, by_user)) = setup_wanted(state) else {
        state.window.chief.draft = None;
        state
            .window
            .leave_overlay(crate::focus::Overlay::ChiefSetup);
        return;
    };
    state.window.chief.editor = Some((key, false));
    state.window.chief.draft = None;
    if !return_focus {
        state
            .window
            .leave_overlay(crate::focus::Overlay::ChiefSetup);
        return;
    }
    state
        .window
        .leave_overlay(crate::focus::Overlay::ChiefSetup);
    if by_user {
        focus_row(state, tx);
    } else {
        tx.blur();
        state.window.focus_inline_if_empty(tx);
        crate::focus::sync_tile_keyboard(state, tx);
    }
}

fn focus_row(state: &mut State, tx: &mut Tx) {
    let Some(row) = row_key(state) else { return };
    let Some(view) = view(state) else { return };
    let setting_up = matches!(
        view.phase,
        Phase::Unconfigured | Phase::Configuring | Phase::Starting
    );
    match view.session {
        _ if row == SLOT && !setting_up => tx.focus_and_reveal(format!("{SLOT}.start"), true),
        _ => tx.focus_and_reveal(row, true),
    }
}

pub(crate) fn row_key(state: &State) -> Option<String> {
    let view = view(state)?;
    Some(match (&view.phase, &view.session) {
        (Phase::InSession | Phase::Closing, Some(session))
            if state.facts.sessions.iter().any(|s| &s.id == session) =>
        {
            format!("{}.{}", crate::sidebar::crew::CLASSIC_ROW, view.key)
        }
        _ => SLOT.to_owned(),
    })
}

/// The slot's row while its Chief has no session to open.
pub(crate) const SLOT: &str = "chief-slot";

pub(crate) fn start(state: &mut State, tx: &mut Tx) {
    let Some(member) = member(state) else { return };
    if !configured(member) || pending(state, &member.id).is_some() {
        return;
    }
    let key = member.id.clone();
    start_chief(state, key, tx);
}

fn start_chief(state: &mut State, key: String, tx: &mut Tx) {
    state.window.chief.pending = Some((key.clone(), Pending::Starting));
    let command_member = member_ref(&key);
    state.ask(
        |request_id| CrewStartMessage {
            member: command_member,
            request_id: Some(request_id),
            ..CrewStartMessage::new()
        },
        move |state, answer, tx| {
            settle(state, &key);
            if !is_current(state, &key) {
                return;
            }
            match answer.parse::<CrewStartResultMessage>() {
                Some(CrewStartResultMessage {
                    success: true,
                    session_id: Some(session),
                    ..
                }) => {
                    crate::dispatch(state, Action::OpenAgent { session }, tx);
                }
                other => {
                    let why = other
                        .and_then(|r| r.error)
                        .filter(|e| !e.is_empty())
                        .unwrap_or_else(|| refusal(&answer, "Starting the Chief failed"));
                    state.window.notify(why, tx);
                }
            }
        },
        tx,
    );
}

fn refusal(answer: &Answer, failed: &str) -> String {
    match answer {
        Answer::Reply(_) => failed.to_owned(),
        Answer::NotSent => "not connected to the daemon".to_owned(),
        Answer::Dropped => "the daemon did not answer".to_owned(),
    }
}

pub(crate) fn close(state: &mut State, tx: &mut Tx) {
    let Some(member) = member(state) else { return };
    if member
        .binding_session
        .as_ref()
        .is_none_or(SessionID::is_empty)
        || pending(state, &member.id).is_some()
    {
        return;
    }
    let key = member.id.clone();
    state.window.chief.pending = Some((key.clone(), Pending::Closing));
    let command_member = member_ref(&key);
    state.ask(
        |request_id| CrewCloseMessage {
            member: command_member,
            request_id: Some(request_id),
            ..CrewCloseMessage::new()
        },
        move |state, answer, tx| {
            settle(state, &key);
            if let Err(why) = answer.outcome()
                && is_current(state, &key)
            {
                state.window.notify(why, tx);
            }
        },
        tx,
    );
}

pub(crate) fn set_up(
    state: &mut State,
    route: Route,
    notebook_root: Option<String>,
    return_focus: bool,
    tx: &mut Tx,
) {
    let Some(member) = member(state) else { return };
    if pending(state, &member.id).is_some() {
        return;
    }
    let key = member.id.clone();
    let first_run = !configured(member);
    let revision = member.revision;
    let profile_id = Some(member.profile_id.clone()).filter(|p| !p.is_empty());
    let chief = &mut state.window.chief;
    chief.error = None;
    chief.editor = Some((key.clone(), true));
    chief.pending = Some((key.clone(), Pending::Configuring));
    let command_member = member_ref(&key);
    state.ask(
        |request_id| CrewSetMessage {
            member: command_member,
            expected_revision: Some(revision),
            agent: Some(route.harness.clone()),
            model: Some(route.model.clone()),
            effort: Some(route.effort.clone()),
            notebook_root,
            profile_id: profile_id.map(|id| attn_protocol::ProfileRef::new(id.into_inner())),
            request_id: Some(request_id),
            ..CrewSetMessage::new()
        },
        move |state, answer, tx| {
            let refused = match answer.parse::<CrewSetResultMessage>() {
                Some(r) if r.success => None,
                Some(r) => Some(
                    r.error
                        .filter(|e| !e.is_empty())
                        .unwrap_or_else(|| "The launch settings were not saved.".into()),
                ),
                None => Some(refusal(&answer, "The launch settings were not saved.")),
            };
            if let Some(why) = refused {
                if is_current(state, &key) {
                    state.window.chief.error = Some((key.clone(), why));
                    let at = tx.focused().map(str::to_owned);
                    attn_ui::blocks::show_refusal(
                        tx,
                        &format!("{}.body", setup::POP),
                        format!("{}.alert", setup::POP),
                        at.as_deref(),
                    );
                }
                settle(state, &key);
                return;
            }
            let chief = &mut state.window.chief;
            if chief.editor.as_ref().is_some_and(|(k, _)| *k == key) {
                chief.editor = Some((key.clone(), false));
                chief.draft = None;
                state
                    .window
                    .leave_overlay(crate::focus::Overlay::ChiefSetup);
            }
            if first_run && is_current(state, &key) {
                start_chief(state, key, tx);
                return;
            }
            settle(state, &key);
            let still_here = tx
                .focused()
                .is_none_or(|f| f == setup::POP || f.starts_with(&format!("{}.", setup::POP)));
            if return_focus && still_here && is_current(state, &key) {
                focus_row(state, tx);
            }
        },
        tx,
    );
}

pub(crate) fn follow(state: &mut State, tx: &mut Tx) {
    if state.window.tile.is_some() {
        return;
    }
    let seen = view(state).map(|v| (v.key, v.phase));
    if seen != state.window.chief.seen {
        if seen
            .as_ref()
            .is_some_and(|(_, p)| *p == Phase::Unconfigured)
            && state.window.sidebar_hidden
        {
            crate::dispatch(state, Action::SessionToggleSidebar, tx);
        }
        state.window.chief.seen = seen;
    }
    if state.window.layer().is_some() && setup_shows(state) {
        dismiss(state, false, tx);
    }
    if let Some((key, by_user)) = setup_wanted(state)
        && !by_user
        && state.window.chief.automatic.as_deref() != Some(key.as_str())
    {
        let quiet = state.facts.desktops.iter().all(|d| d.panes.is_empty())
            && state.window.layer().is_none()
            && tx
                .focused()
                .is_none_or(|f| crate::picker::rests_on_inline(state, f));
        if quiet {
            state.window.chief.automatic = Some(key);
        } else {
            state.window.chief.editor = Some((key, false));
        }
    }
    setup::follow_store(state, tx);
}
