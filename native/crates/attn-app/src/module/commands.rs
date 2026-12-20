use attn_protocol::{
    CancelCountdownMessage, CommandOutcomeEvent, ReloadSessionMessage, RenameSessionMessage,
    Session, SetSessionPriorityMessage, SettleTurnMessage, SnoozeTurnMessage, UnregisterMessage,
    WakeTurnMessage,
};
use attn_tile::{Data, Outcome};
use rune::Tx;
use serde::Serialize;
use serde_json::Value;

use super::in_profile;
use crate::requests::Answer;
use crate::sidebar::{actions, queue, session_menu, snooze};
use crate::{Action, State};

/// attn's own commands are its actions, named by action id; a module's own command names hold no dot.
pub(super) fn is_attns(command: &str) -> bool {
    command.contains('.')
}

/// The actions a screen runs on one agent, named by `args.id`.
const ON_AN_AGENT: [&str; 9] = [
    "agent.open",
    "session.settle",
    "session.snooze",
    "session.unsnooze",
    "session.priority",
    "session.rename",
    "session.reload",
    "session.close",
    "session.cancelCountdown",
];

const DESKTOP_GO_TO: &str = "desktop.goTo";

/// The actions without a target a screen runs as their keys would: those attn's sidebar offers.
const AS_KEYS: [Action; 7] = [
    Action::SessionGoToDashboard,
    Action::SessionJumpToWaiting,
    Action::SessionNextRun,
    Action::SidebarAgentList,
    Action::DesktopOverview,
    Action::UiActionMenu,
    Action::SessionToggleSidebar,
];

struct Args<'a>(&'a Data);

impl Args<'_> {
    fn get(&self, name: &str) -> Option<&Data> {
        match self.0 {
            Data::Map(fields) => fields.get(name),
            _ => None,
        }
    }

    fn text(&self, name: &str) -> Option<String> {
        self.get(name).and_then(Data::as_str).map(str::to_owned)
    }

    fn flag(&self, name: &str) -> Option<bool> {
        match self.get(name) {
            Some(Data::Bool(on)) => Some(*on),
            _ => None,
        }
    }
}

/// Runs attn's action `command` for a screen. An action that changes the home gives its outcome
/// once the home answers; one that only moves the app gives ok once done.
pub(super) fn run(state: &mut State, command: &str, args: &Data, outcome: Outcome, tx: &mut Tx) {
    let args = Args(args);
    let id = args.text("id");
    if command == DESKTOP_GO_TO {
        let Some(id) = id else {
            return outcome.refused(format!(
                "attn.run(\"{command}\") needs id, the desktop's id"
            ));
        };
        return match super::show_desktop(state, &id, tx) {
            Ok(()) => outcome.ok(),
            Err(why) => outcome.refused(why),
        };
    }
    if ON_AN_AGENT.contains(&command) {
        let Some(id) = id else {
            return outcome.refused(format!("attn.run(\"{command}\") needs id, the agent's id"));
        };
        let ran =
            agent(state, &id).and_then(|session| on_agent(state, command, &session, &args, tx));
        return ask_home(state, ran, outcome, tx);
    }
    match (AS_KEYS.iter()).find(|action| action.id() == command) {
        Some(action) if crate::dispatch(state, action.clone(), tx) => outcome.ok(),
        Some(_) => outcome.refused(format!("attn cannot run {command} here")),
        None => outcome.refused(format!("a screen cannot run {command}")),
    }
}

enum Ran {
    Here,
    AtHome { request_id: String, message: Value },
}

fn at_home(request_id: String, message: impl Serialize) -> Result<Ran, String> {
    Ok(Ran::AtHome {
        request_id,
        message: serde_json::to_value(message).unwrap_or_default(),
    })
}

/// Runs `command` on agent `id` for a view, which hears only a refusal the app makes itself.
pub(crate) fn act(state: &mut State, command: &str, id: &str, tx: &mut Tx) -> Result<(), String> {
    let session = agent(state, id)?;
    match on_agent(
        state,
        command,
        &session,
        &Args(&Data::Map(Default::default())),
        tx,
    )? {
        Ran::Here => {}
        Ran::AtHome {
            request_id,
            message,
        } => {
            let refused = move |state: &mut State, answer: Answer, tx: &mut Tx| {
                if let Err(why) = outcome_of(answer) {
                    state.window.notify(why, tx);
                }
            };
            state.ask_as(request_id, &message, refused, tx);
        }
    }
    Ok(())
}

fn agent(state: &State, id: &str) -> Result<Session, String> {
    (state.facts.sessions.iter())
        .find(|s| s.id == id && in_profile(&state.facts, &s.profile_id))
        .cloned()
        .ok_or_else(|| format!("No agent {id} in this profile"))
}

fn on_agent(
    state: &mut State,
    command: &str,
    session: &Session,
    args: &Args,
    tx: &mut Tx,
) -> Result<Ran, String> {
    let id = session.id.clone();
    let name = crate::sidebar::display_name(session, &state.facts.harnesses);
    let now_ms = state.wall_ms();
    let can = queue::actions(&state.facts, session, now_ms);
    let recovers = command == "session.close" && session.state == "recoverable";
    let away =
        (command != "agent.open" && !recovers && crate::outpost::offline(session, &state.facts))
            .then(|| format!("{name} is on a machine attn cannot reach"));
    if let Some(away) = away {
        return Err(away);
    }
    let request_id = state.next_request_id();
    let asked = Some(request_id.clone());
    match command {
        "agent.open" => {
            crate::sidebar::open_agent(state, &id, tx);
            Ok(Ran::Here)
        }
        "session.settle" if !can.settle => Err(format!("{name} owes no turn to settle")),
        "session.settle" => at_home(
            request_id,
            SettleTurnMessage {
                session_id: id,
                request_id: asked,
                ..SettleTurnMessage::new()
            },
        ),
        "session.snooze" if !can.snooze => Err(format!(
            "Snoozing {name} needs the attention queue flow, and an agent that is not snoozed"
        )),
        "session.snooze" => match args.text("until") {
            None => {
                snooze::open(state, &id, name, None, tx);
                Ok(Ran::Here)
            }
            Some(until) => match super::until_of(&until, now_ms) {
                None => Err(format!(
                    "until is an RFC 3339 instant or one of 30m, 1h, 2h, 4h, 8h, tomorrow, saturday or monday, not {until}"
                )),
                Some(until) => at_home(
                    request_id,
                    SnoozeTurnMessage {
                        session_id: id,
                        until,
                        request_id: asked,
                        ..SnoozeTurnMessage::new()
                    },
                ),
            },
        },
        "session.unsnooze" if !queue::is_snoozed(session.turn_snoozed_until.as_deref(), now_ms) => {
            Err(format!("{name} is not snoozed"))
        }
        "session.unsnooze" => at_home(
            request_id,
            WakeTurnMessage {
                session_id: id,
                request_id: asked,
                ..WakeTurnMessage::new()
            },
        ),
        "session.priority" => at_home(
            request_id,
            SetSessionPriorityMessage {
                session_id: id,
                priority: (args.flag("on")).unwrap_or(session.priority != Some(true)),
                request_id: asked,
                ..SetSessionPriorityMessage::new()
            },
        ),
        "session.rename" => match args.text("name") {
            None => {
                crate::dispatch(state, Action::RenameSession { session: id }, tx);
                Ok(Ran::Here)
            }
            Some(label) => at_home(
                request_id,
                RenameSessionMessage {
                    session_id: id,
                    label,
                    request_id: asked,
                    ..RenameSessionMessage::new()
                },
            ),
        },
        "session.reload" => match session_menu::reload_message(state, &id) {
            Ok(reload) => at_home(
                request_id,
                ReloadSessionMessage {
                    request_id: asked,
                    ..reload
                },
            ),
            Err(why) => Err(why),
        },
        "session.close" => match session_menu::protected(session) {
            Some(why) => Err(why),
            None if state.facts.connection != attn_client::Connection::Connected => {
                Err("attn is not connected to the daemon".into())
            }
            None => {
                actions::closing(state, &id, tx);
                at_home(
                    request_id,
                    UnregisterMessage {
                        id,
                        request_id: asked,
                        ..UnregisterMessage::new()
                    },
                )
            }
        },
        "session.cancelCountdown" => at_home(
            request_id,
            CancelCountdownMessage {
                session_id: id,
                request_id: asked,
                ..CancelCountdownMessage::new()
            },
        ),
        _ => Err(format!("a screen cannot run {command}")),
    }
}

fn ask_home(state: &mut State, ran: Result<Ran, String>, outcome: Outcome, tx: &mut Tx) {
    match ran {
        Ok(Ran::Here) => outcome.ok(),
        Ok(Ran::AtHome {
            request_id,
            message,
        }) => {
            state.ask_as(
                request_id,
                &message,
                move |_, answer, _| answered(answer, outcome),
                tx,
            );
        }
        Err(why) => outcome.refused(why),
    }
}

fn outcome_of(answer: Answer) -> Result<(), String> {
    match answer.parse::<CommandOutcomeEvent>() {
        Some(said) if said.outcome == "ok" => Ok(()),
        Some(said) => Err(said.reason.unwrap_or_default()),
        None => answer.outcome().map(|_| ()),
    }
}

fn answered(answer: Answer, outcome: Outcome) {
    match outcome_of(answer) {
        Ok(()) => outcome.ok(),
        Err(why) => outcome.refused(why),
    }
}
