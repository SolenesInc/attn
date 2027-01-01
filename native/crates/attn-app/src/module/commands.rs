use std::collections::HashSet;

use attn_client::{REFRESH_PRS_ID, TileKey, pr_action_id};
use attn_protocol::{
    ApprovePRMessage, BotMemoryKeepMessage, BotMemoryRemoveMessage, BotMemoryRevertMessage,
    BotMemorySetMessage, BotNewMessage, BotRevertMessage, BotSetMessage, BotSkillFileText,
    BotSkillNewMessage, BotSkillRemoveMessage, BotSkillRevertMessage, BotSkillSetMessage,
    CancelCountdownMessage, ChatModelMessage, CommandOutcomeEvent, CrewCloseMessage,
    CrewStartMessage, PR, RefreshPRsMessage, ReloadSessionMessage, RenameSessionMessage,
    RoutineNewMessage, RoutineRemoveMessage, RoutineRevertMessage, RoutineRunMessage,
    RoutineSetMessage, SeedResumeMessage, SeedWaitEndMessage, Session, SessionPushBellClearMessage,
    SessionPushBellSetMessage, SetSessionPriorityMessage, SetSettingMessage, SettleTurnMessage,
    SnoozeTurnMessage, UnregisterMessage, WaitSessionMessage, WakeTurnMessage,
};
use attn_tile::{Data, Outcome};
use attn_ui::blocks::Actions;
use attn_ui::system::{Button, Look, Spot};
use attn_ui::{Dialog, Tokens};
use rune::{El, Tx};
use rune_kit::Placement;
use serde::Serialize;
use serde_json::Value;

use super::in_profile;
use crate::files::place::{self, From, Thing};
use crate::requests::Answer;
use crate::sidebar::{actions, queue, rename, session_menu, snooze};
use crate::{Action, State};

/// attn's own commands are its actions, named by action id; a module's own command names hold no dot.
pub(super) fn is_attns(command: &str) -> bool {
    command.contains('.')
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Agent,
    Member,
    Bot,
    Memory,
    Skill,
    Routine,
    PullRequest,
    Desktop,
    Seed,
    Ask,
    Follow,
    Fold,
    Run,
    Link,
    File,
    WhatsNew,
    Screen,
}

/// What a command acts on, which says whether a screen that the person does not see may run it.
#[derive(Clone, Copy)]
enum On {
    /// attn alone. What the command opens after its change, it opens only for a screen in view.
    Attn,
    /// The person's window, where it opens or moves something.
    Window,
    /// The person's window for the arguments that this picks, and attn alone for others.
    WindowWhen(fn(&Args) -> bool),
}

impl On {
    fn window(self, args: &Args) -> bool {
        match self {
            On::Attn => false,
            On::Window => true,
            On::WindowWhen(picks) => picks(args),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Confirm {
    None,
    UnlessBuiltIn,
}

struct CommandSpec {
    name: &'static str,
    target: Target,
    on: On,
    confirm: Confirm,
}

const fn cmd(name: &'static str, target: Target, on: On) -> CommandSpec {
    CommandSpec {
        name,
        target,
        on,
        confirm: Confirm::None,
    }
}

const COMMANDS: &[CommandSpec] = &[
    cmd("pr.refresh", Target::PullRequest, On::Attn),
    cmd("pr.open", Target::PullRequest, On::Window),
    cmd("pr.newSession", Target::PullRequest, On::Window),
    cmd("pr.chooseHarness", Target::PullRequest, On::Window),
    CommandSpec {
        confirm: Confirm::UnlessBuiltIn,
        ..cmd("pr.approve", Target::PullRequest, On::Attn)
    },
    cmd("pr.merge", Target::PullRequest, On::Window),
    cmd("pr.mute", Target::PullRequest, On::Attn),
    cmd("pr.muteAuthor", Target::PullRequest, On::Attn),
    cmd("pr.muteRepo", Target::PullRequest, On::Attn),
    cmd("desktop.goTo", Target::Desktop, On::Window),
    cmd("seed.open", Target::Seed, On::Window),
    cmd("seed.wakeNow", Target::Seed, On::Attn),
    cmd("seed.cancelWait", Target::Seed, On::Window),
    cmd("seed.resumeHere", Target::Seed, On::Attn),
    cmd("seed.handOver", Target::Seed, On::Window),
    cmd("asks.show", Target::Ask, On::Window),
    cmd("session.follow", Target::Follow, On::Window),
    cmd("queue.fold", Target::Fold, On::Attn),
    cmd("queue.run", Target::Run, On::Window),
    cmd("link.open", Target::Link, On::Window),
    cmd("file.open", Target::File, On::Window),
    cmd("whatsNew.dismiss", Target::WhatsNew, On::Attn),
    cmd("agent.open", Target::Agent, On::Window),
    cmd("chat.model", Target::Agent, On::WindowWhen(names_no_model)),
    cmd("chat.permission", Target::Agent, On::Window),
    cmd("session.settle", Target::Agent, On::Attn),
    cmd(
        "session.snooze",
        Target::Agent,
        On::WindowWhen(|args| args.text("until").is_none()),
    ),
    cmd("session.unsnooze", Target::Agent, On::Attn),
    cmd("session.priority", Target::Agent, On::Attn),
    cmd(
        "session.rename",
        Target::Agent,
        On::WindowWhen(names_nothing),
    ),
    cmd("session.reload", Target::Agent, On::Attn),
    cmd("session.close", Target::Agent, On::Attn),
    cmd("session.cancelCountdown", Target::Agent, On::Attn),
    cmd("session.wait", Target::Agent, On::Attn),
    cmd("session.phoneNotifications", Target::Agent, On::Attn),
    cmd("desktop.moveTo", Target::Agent, On::Window),
    cmd("crew.start", Target::Member, On::Attn),
    cmd("crew.close", Target::Member, On::Attn),
    cmd("crew.details", Target::Member, On::Window),
    cmd("bot.new", Target::Bot, On::WindowWhen(names_nothing)),
    cmd("bot.cancel", Target::Bot, On::Window),
    cmd("bot.set", Target::Bot, On::Attn),
    cmd("bot.revert", Target::Bot, On::Attn),
    cmd("bot.remove", Target::Bot, On::Window),
    cmd("bot.page", Target::Bot, On::Window),
    cmd("memory.set", Target::Memory, On::Attn),
    cmd("memory.keep", Target::Memory, On::Attn),
    cmd("memory.remove", Target::Memory, On::Attn),
    cmd("memory.revert", Target::Memory, On::Attn),
    cmd("skill.new", Target::Skill, On::Attn),
    cmd("skill.set", Target::Skill, On::Attn),
    cmd("skill.remove", Target::Skill, On::Attn),
    cmd("skill.revert", Target::Skill, On::Attn),
    cmd("routine.new", Target::Routine, On::Attn),
    cmd("routine.set", Target::Routine, On::Attn),
    cmd("routine.remove", Target::Routine, On::Attn),
    cmd("routine.run", Target::Routine, On::Attn),
    cmd("routine.revert", Target::Routine, On::Attn),
    cmd("module.showScreen", Target::Screen, On::Window),
];

/// What ends the turn of the agent it names, now or once that agent works.
const ENDS_A_TURN: [&str; 3] = ["session.settle", "session.snooze", "session.wait"];

fn names_nothing(args: &Args) -> bool {
    args.text("name").is_none()
}

fn names_no_model(args: &Args) -> bool {
    let named = |field| args.text(field).is_some_and(|value| !value.is_empty());
    !["harness", "model", "effort"].into_iter().any(named)
}

pub(super) use attn_tile::AGENT_MESSAGE;
const LINK_OPEN: &str = "link.open";
const FILE_OPEN: &str = "file.open";
const CANCELLED: &str = "Cancelled";
const OUT_OF_VIEW: &str = "The person does not see this screen, so it cannot open or move anything in their window. Ask them to go to it.";

struct Prompt {
    title: String,
    lead: String,
    yes: &'static str,
}

pub(crate) struct Confirming {
    tile: TileKey,
    spec: &'static CommandSpec,
    args: Data,
    prompt: Prompt,
    outcome: Outcome,
}

/// The actions without a target a screen runs as their keys would: those attn's built-in screens offer.
const AS_KEYS: [(Action, On); 14] = [
    (Action::SessionNew, On::Window),
    (Action::OpenCrew, On::Window),
    (Action::OpenChiefSetup, On::Window),
    (Action::ToggleNotifications, On::Window),
    (Action::ToggleAutomations, On::Window),
    (Action::SessionGoToDashboard, On::Window),
    (Action::SessionJumpToWaiting, On::Window),
    (Action::SessionNextRun, On::Window),
    (Action::SidebarAgentList, On::Window),
    (Action::DesktopOverview, On::Window),
    (Action::UiActionMenu, On::Window),
    (Action::UiOpenSettings, On::Window),
    (Action::OpenWhatsNew, On::Window),
    (Action::SessionToggleSidebar, On::Window),
];

/// A press in the screen `tile`, which the person either saw then or did not.
struct Press<'a> {
    tile: &'a TileKey,
    seen: bool,
}

pub(super) struct Args<'a>(&'a Data);

impl Args<'_> {
    pub(super) fn get(&self, name: &str) -> Option<&Data> {
        match self.0 {
            Data::Map(fields) => fields.get(name),
            _ => None,
        }
    }

    pub(super) fn text(&self, name: &str) -> Option<String> {
        self.get(name).and_then(Data::as_str).map(str::to_owned)
    }

    fn whole(&self, name: &str) -> Option<i64> {
        match self.get(name)? {
            Data::Integer(whole) => Some(*whole),
            Data::Number(number) if number.fract() == 0.0 => Some(*number as i64),
            _ => None,
        }
    }

    pub(super) fn flag(&self, name: &str) -> Option<bool> {
        match self.get(name) {
            Some(Data::Bool(on)) => Some(*on),
            _ => None,
        }
    }
}

/// Runs attn's action `command` for a screen. An action that changes the home gives its outcome
/// once the home answers; one that only moves the app gives ok once done.
pub(super) fn run(
    state: &mut State,
    tile: &TileKey,
    command: &str,
    args: &Data,
    pressed: bool,
    outcome: Outcome,
    tx: &mut Tx,
) {
    let press = Press {
        tile,
        seen: super::seen(state).contains(tile),
    };
    if command == AGENT_MESSAGE {
        let by_the_person = (pressed, press.seen);
        return super::messages::send(state, tile, by_the_person, &Args(args), outcome, tx);
    }
    if let Some(spec) = COMMANDS.iter().find(|c| c.name == command) {
        let confirms =
            spec.confirm == Confirm::UnlessBuiltIn && !super::is_shipped_builtin(state, tile);
        if !press.seen && (confirms || spec.on.window(&Args(args))) {
            return outcome.refused(OUT_OF_VIEW);
        }
        return if confirms {
            ask_confirm(state, tile, spec, args, outcome)
        } else {
            execute(state, &press, spec, args, outcome, tx)
        };
    }
    match AS_KEYS.iter().find(|(action, _)| action.id() == command) {
        Some((_, on)) if !press.seen && on.window(&Args(args)) => outcome.refused(OUT_OF_VIEW),
        Some((action, _)) if crate::dispatch(state, action.clone(), tx) => outcome.ok(),
        Some(_) => outcome.refused(format!("attn cannot run {command} here")),
        None => outcome.refused(format!("a screen cannot run {command}")),
    }
}

fn execute(
    state: &mut State,
    press: &Press,
    spec: &CommandSpec,
    args: &Data,
    outcome: Outcome,
    tx: &mut Tx,
) {
    let command = spec.name;
    let args = Args(args);
    match spec.target {
        Target::PullRequest => on_pull_request(state, press, command, &args, outcome, tx),
        Target::Desktop => {
            let Some(id) = args.text("id") else {
                return outcome.refused(format!(
                    "attn.run(\"{command}\") needs id, the desktop's id"
                ));
            };
            match super::show_desktop(state, &id, tx) {
                Ok(()) => outcome.ok(),
                Err(why) => outcome.refused(why),
            }
        }
        Target::Seed => {
            let Some(id) = args.text("id") else {
                return outcome.refused(format!("attn.run(\"{command}\") needs id, the seed's id"));
            };
            let ran = on_seed(state, press, command, &id, tx);
            ask_home(state, press, ran, outcome, tx);
        }
        Target::Ask => {
            let id = args.text("id");
            if let Some(id) = &id
                && !state.facts.asks.iter().any(|ask| ask.id == *id)
            {
                return outcome.refused(format!("No ask {id} in this profile"));
            }
            crate::asks::show(state, id.as_deref(), tx);
            outcome.ok();
        }
        Target::Follow => {
            let on = args.flag("on");
            state.window.follow_next_turn = on.unwrap_or(!state.window.follow_next_turn);
            outcome.ok();
        }
        Target::Fold => {
            let on = args.flag("on");
            let folded = on.unwrap_or(!crate::sidebar::queue::folded(&state.facts));
            crate::sidebar::queue::set_folded(state, folded);
            outcome.ok();
        }
        Target::Run => {
            let Some(run) = args.text("id") else {
                return outcome.refused("queue.run needs id, the run of a row in queue_tree");
            };
            crate::sidebar::queue::toggle_run(state, &run);
            outcome.ok();
        }
        Target::Link => match open_link(state, press.tile, &args, tx) {
            Ok(()) => outcome.ok(),
            Err(why) => outcome.refused(why),
        },
        Target::File => match open_file(state, press.tile, &args, tx) {
            Ok(()) => outcome.ok(),
            Err(why) => outcome.refused(why),
        },
        Target::WhatsNew => {
            let request_id = state.next_request_id();
            let ran = at_home(
                request_id.clone(),
                SetSettingMessage {
                    request_id: Some(request_id),
                    key: "whats_new.dismissed".to_owned(),
                    value: attn_protocol::go_values::WHATS_NEW_RELEASE.to_owned(),
                    ..SetSettingMessage::new()
                },
            );
            ask_home(state, press, ran, outcome, tx);
        }
        Target::Agent => {
            let Some(id) = args.text("id") else {
                return outcome
                    .refused(format!("attn.run(\"{command}\") needs id, the agent's id"));
            };
            let named = attn_protocol::SessionID::new(&id);
            let ran = if command == "agent.open"
                && crate::desktop::chain::open_record(state, &named, tx)
            {
                Ok(Ran::Here)
            } else {
                agent(state, &id)
                    .and_then(|session| on_agent(state, press, command, &session, &args, tx))
            };
            if ENDS_A_TURN.contains(&command) && matches!(ran, Ok(Ran::AtHome { .. })) {
                actions::turn_ends(state, &named, press.seen);
            }
            ask_home(state, press, ran, outcome, tx);
        }
        Target::Member => {
            let Some(member) = args.text("member") else {
                return outcome.refused(format!(
                    "attn.run(\"{command}\") needs member, the crew member's id"
                ));
            };
            let ran = on_member(state, press, command, &member, tx);
            ask_home(state, press, ran, outcome, tx);
        }
        Target::Bot => {
            let being_made = names_the_bot_being_made(state, command, &args);
            if let Some(name) = being_made.filter(|_| press.seen) {
                return crate::sidebar::bots::submit_make(
                    state,
                    &name,
                    move |made| match made {
                        Ok(()) => outcome.ok(),
                        Err(why) => outcome.refused(why),
                    },
                    tx,
                );
            }
            let ran = on_bot(state, command, &args, tx);
            ask_home(state, press, ran, outcome, tx);
        }
        Target::Memory => {
            let ran = on_memory(state, command, &args);
            ask_home(state, press, ran, outcome, tx);
        }
        Target::Skill => {
            let ran = on_skill(state, command, &args);
            ask_home(state, press, ran, outcome, tx);
        }
        Target::Routine => {
            let ran = on_routine(state, command, &args);
            ask_home(state, press, ran, outcome, tx);
        }
        Target::Screen => super::show_screen(state, press.tile, &args, outcome, tx),
    }
}

fn ask_confirm(
    state: &mut State,
    tile: &TileKey,
    spec: &'static CommandSpec,
    args: &Data,
    outcome: Outcome,
) {
    let prompt = match prompt_for(state, spec.name, &Args(args)) {
        Ok(prompt) => prompt,
        Err(why) => return outcome.refused(why),
    };
    if let Some(previous) = state.module_confirm.take() {
        previous.outcome.refused(CANCELLED);
    }
    let ret = keyboard_of(tile).map_or(crate::focus::FocusReturn::None, |key| {
        crate::focus::FocusReturn::Control { key, ring: true }
    });
    state
        .window
        .push_overlay(crate::focus::Overlay::ModuleConfirm, ret);
    state.module_confirm = Some(Confirming {
        tile: tile.clone(),
        spec,
        args: args.clone(),
        prompt,
        outcome,
    });
}

fn prompt_for(state: &State, command: &str, args: &Args) -> Result<Prompt, String> {
    match command {
        "pr.approve" => {
            let Some(id) = args.text("id") else {
                return Err(format!(
                    "attn.run(\"{command}\") needs id, the pull request's id"
                ));
            };
            let pr = find_pr(state, &id)?;
            Ok(approve_pr_prompt(&pr))
        }
        _ => Err(format!("a screen cannot confirm {command}")),
    }
}

fn approve_pr_prompt(pr: &PR) -> Prompt {
    let title = pr.title.trim();
    let target = if title.is_empty() {
        format!("the pull request in {}", pr.repo)
    } else {
        format!("“{title}” in {}", pr.repo)
    };
    let host = pr.host.trim();
    let where_shown = if host.is_empty() || host.eq_ignore_ascii_case("github.com") {
        "GitHub".to_owned()
    } else {
        format!("GitHub ({})", host.to_lowercase())
    };
    Prompt {
        title: format!("Approve PR #{}?", pr.number),
        lead: format!("This will approve {target}. Your approval will show on {where_shown}."),
        yes: "Approve",
    }
}

pub(super) fn drawing_name(tile: &TileKey) -> String {
    if tile.desktop == super::SIDEBAR {
        "sidebar".to_owned()
    } else if tile.desktop == super::TITLE_BAR {
        format!("titlebar.{}", tile.tile)
    } else if tile.desktop == super::SHELF {
        format!("shelf.{}", tile.tile)
    } else {
        tile.tile.clone()
    }
}

/// Where one of attn's own menus opens for a command run from `tile`: under the part that its
/// `anchor` names, else over the middle of the screen.
fn menu_anchor(state: &State, tile: &TileKey, args: &Args) -> Spot {
    match args.text("anchor").filter(|key| !key.is_empty()) {
        Some(key) => {
            let part = attn_tile::part_key(&drawing_name(tile), &key);
            let drawn = state.scripts.part_drawn_as(tile, part);
            Spot::Beside(drawn, Placement::BottomStart)
        }
        None => Spot::Over(screen_part(tile)),
    }
}

fn screen_part(tile: &TileKey) -> String {
    format!("tile.{}.render", drawing_name(tile))
}

fn keyboard_of(tile: &TileKey) -> Option<String> {
    (tile.desktop != super::SIDEBAR && !super::in_title_bar(tile))
        .then(|| format!("tile.{}.render", tile.tile))
}

fn confirm(state: &mut State, tx: &mut Tx) {
    let Some(Confirming {
        tile,
        spec,
        args,
        outcome,
        ..
    }) = state.module_confirm.take()
    else {
        return;
    };
    state
        .window
        .pop_overlay(crate::focus::Overlay::ModuleConfirm, tx);
    let press = Press {
        tile: &tile,
        seen: true,
    };
    execute(state, &press, spec, &args, outcome, tx);
}

fn cancel(state: &mut State, tx: &mut Tx) {
    let Some(Confirming { outcome, .. }) = state.module_confirm.take() else {
        return;
    };
    state
        .window
        .pop_overlay(crate::focus::Overlay::ModuleConfirm, tx);
    outcome.refused(CANCELLED);
}

pub(crate) fn clear(state: &mut State) {
    if let Some(confirming) = state.module_confirm.take() {
        confirming.outcome.refused(CANCELLED);
    }
    state
        .window
        .leave_overlay(crate::focus::Overlay::ModuleConfirm);
}

pub(crate) fn keep_only(state: &mut State, kept: &HashSet<TileKey>) {
    if state
        .module_confirm
        .as_ref()
        .is_some_and(|c| !kept.contains(&c.tile))
    {
        clear(state);
    }
}

pub(crate) fn confirmation(state: &State, t: &Tokens) -> Vec<El> {
    let Some(Confirming { prompt, .. }) = &state.module_confirm else {
        return Vec::new();
    };
    let mut layer = Vec::new();
    Dialog::new("module.confirm", prompt.title.clone())
        .lead(prompt.lead.clone())
        .on_close_tx(cancel)
        .actions(
            Actions::new("module.confirm.actions")
                .then_end()
                .push(
                    El::from(
                        Button::new("Cancel")
                            .on_press(cancel)
                            .build(t)
                            .key("module.confirm.cancel"),
                    )
                    .autofocus(),
                )
                .push(
                    Button::new(prompt.yes)
                        .look(Look::Primary)
                        .on_press(confirm)
                        .build(t)
                        .key("module.confirm.confirm"),
                ),
        )
        .build(t, &mut layer);
    layer
}

/// Opens what `args.url` names: the seed, agent or bot of an `attn://` address, or an http or
/// https address in attn's browser tile with `args.where` tile, in the system browser with system,
/// and without it as a link in a document opens for the keys held.
fn open_link(state: &mut State, tile: &TileKey, args: &Args, tx: &mut Tx) -> Result<(), String> {
    let Some(url) = args.text("url") else {
        return Err(format!(
            "attn.run(\"{LINK_OPEN}\") needs url, an http or https address"
        ));
    };
    let from = From::screen(state, tile);
    if let Some(mention) = crate::markdown::ids::mention(&url) {
        crate::markdown::ids::open(state, &url, mention, from, tx);
        return Ok(());
    }
    let url = crate::browser::validate_web_url(&url).map_err(|why| format!("{why}: {url}"))?;
    if from.in_ask() && args.text("where").is_none() && !tx.mods().cmd {
        place::show(state, Thing::Web(url), from, tx);
        return Ok(());
    }
    let in_tile = match args.text("where").as_deref() {
        None => crate::markdown::links::wants_browser_tile(tx.mods()),
        Some("tile") => true,
        Some("system") => false,
        Some(other) => return Err(format!("where is tile or system, not {other}")),
    };
    crate::markdown::links::hand_over(state, &url, in_tile, tx)
}

fn open_file(state: &mut State, tile: &TileKey, args: &Args, tx: &mut Tx) -> Result<(), String> {
    let bad = format!(
        "attn.run(\"{FILE_OPEN}\") needs file: a File from attn (such as attn.subject()) or a full path on the home"
    );
    let file = attn_tile::read_file_prop(args.get("file"), &bad)?;
    let machine = state.facts.remote_host(file.machine.as_deref());
    let from = From::screen(state, tile);
    crate::markdown::links::open_path(state, machine, &file.path, from, tx);
    Ok(())
}

enum Ran {
    Here,
    AtHome {
        request_id: String,
        message: Value,
        opens: bool,
        opens_bot: Option<String>,
    },
}

fn at_home(request_id: String, message: impl Serialize) -> Result<Ran, String> {
    Ok(Ran::AtHome {
        request_id,
        message: serde_json::to_value(message).unwrap_or_default(),
        opens: false,
        opens_bot: None,
    })
}

fn find_pr(state: &State, id: &str) -> Result<PR, String> {
    state
        .facts
        .pull_requests
        .prs
        .iter()
        .find(|pr| pr.id == id)
        .cloned()
        .ok_or_else(|| format!("No pull request {id}"))
}

fn on_pull_request(
    state: &mut State,
    press: &Press,
    command: &str,
    args: &Args,
    outcome: Outcome,
    tx: &mut Tx,
) {
    match command {
        "pr.refresh" => {
            let ran = at_home(REFRESH_PRS_ID.to_owned(), RefreshPRsMessage::new());
            ask_home(state, press, ran, outcome, tx);
        }
        "pr.open" => {
            let Some(id) = args.text("id") else {
                return outcome.refused(format!(
                    "attn.run(\"{command}\") needs id, the pull request's id"
                ));
            };
            match find_pr(state, &id) {
                Ok(pr) => {
                    crate::home::pull_requests::open(state, &pr.id, &pr.url, tx);
                    outcome.ok();
                }
                Err(why) => outcome.refused(why),
            }
        }
        "pr.newSession" | "pr.chooseHarness" => {
            let Some(id) = args.text("id") else {
                return outcome.refused(format!(
                    "attn.run(\"{command}\") needs id, the pull request's id"
                ));
            };
            if let Err(why) = find_pr(state, &id) {
                return outcome.refused(why);
            }
            let choose = command == "pr.chooseHarness";
            let spot = menu_anchor(state, press.tile, args);
            crate::home::pull_requests::start_session(state, &id, spot, choose, tx);
            outcome.ok();
        }
        "pr.approve" => {
            let Some(id) = args.text("id") else {
                return outcome.refused(format!(
                    "attn.run(\"{command}\") needs id, the pull request's id"
                ));
            };
            if let Err(why) = find_pr(state, &id) {
                return outcome.refused(why);
            }
            let ran = at_home(
                pr_action_id("approve", &id),
                ApprovePRMessage {
                    id,
                    ..ApprovePRMessage::new()
                },
            );
            ask_home(state, press, ran, outcome, tx);
        }
        "pr.merge" => {
            let Some(id) = args.text("id") else {
                return outcome.refused(format!(
                    "attn.run(\"{command}\") needs id, the pull request's id"
                ));
            };
            match find_pr(state, &id) {
                Ok(pr) => {
                    crate::home::pull_requests::ask_merge(
                        state,
                        &pr.id,
                        pr.number,
                        format!("tile.{}.render", press.tile.tile),
                    );
                    outcome.ok();
                }
                Err(why) => outcome.refused(why),
            }
        }
        "pr.mute" => {
            let Some(id) = args.text("id") else {
                return outcome.refused(format!(
                    "attn.run(\"{command}\") needs id, the pull request's id"
                ));
            };
            if let Err(why) = find_pr(state, &id) {
                return outcome.refused(why);
            }
            crate::home::pull_requests::mute(state, &id);
            outcome.ok();
        }
        "pr.muteAuthor" => {
            let Some(author) = args.text("author").filter(|a| !a.is_empty()) else {
                return outcome.refused(format!(
                    "attn.run(\"{command}\") needs author, the GitHub login"
                ));
            };
            crate::home::pull_requests::mute_author(state, &author);
            outcome.ok();
        }
        "pr.muteRepo" => {
            let Some(repo) = args.text("repo").filter(|r| !r.is_empty()) else {
                return outcome.refused(format!("attn.run(\"{command}\") needs repo, owner/name"));
            };
            crate::home::pull_requests::mute_repo(state, &repo);
            outcome.ok();
        }
        _ => outcome.refused(format!("a screen cannot run {command}")),
    }
}

fn on_seed(
    state: &mut State,
    press: &Press,
    command: &str,
    id: &str,
    tx: &mut Tx,
) -> Result<Ran, String> {
    let waiting = |state: &State| {
        (state.facts.garden.of(&state.facts.profiles.selected).iter())
            .find(|seed| seed.id == id)
            .and_then(|seed| Some((seed, super::app_data::growing_wait(seed)?)))
            .map(|(seed, wait)| super::app_data::waiter_name(&state.facts, seed, wait))
            .ok_or_else(|| format!("{id} is not a growing seed that waits"))
    };
    match command {
        "seed.open" => {
            crate::garden::open_seed(state, id, tx);
            Ok(Ran::Here)
        }
        "seed.wakeNow" => {
            waiting(state)?;
            let request_id = state.next_request_id();
            at_home(
                request_id.clone(),
                SeedWaitEndMessage {
                    request_id,
                    seed_id: id.to_owned(),
                    action: attn_protocol::SeedWaitEndAction::WakeNow,
                    ..SeedWaitEndMessage::new()
                },
            )
        }
        "seed.cancelWait" => {
            let tender = waiting(state)?;
            crate::garden::ask_cancel_wait(state, id, &tender, keyboard_of(press.tile), tx);
            Ok(Ran::Here)
        }
        "seed.resumeHere" => {
            waiting(state)?;
            if press.seen {
                crate::garden::resume_here(state, id, tx);
                return Ok(Ran::Here);
            }
            let request_id = state.next_request_id();
            at_home(
                request_id.clone(),
                SeedResumeMessage {
                    seed_id: id.to_owned(),
                    request_id: Some(request_id),
                    ..SeedResumeMessage::new()
                },
            )
        }
        "seed.handOver" => {
            waiting(state)?;
            crate::garden::hand_over(state, id, tx);
            Ok(Ran::Here)
        }
        _ => Err(format!("a screen cannot run {command}")),
    }
}

fn bots_on(state: &State) -> Result<(), String> {
    if crate::sidebar::bots::enabled(&state.facts) {
        return Ok(());
    }
    Err("Bots is off. Turn it on in Settings → Experimental → Bots (bots_enabled)".into())
}

fn on_memory(state: &mut State, command: &str, args: &Args) -> Result<Ran, String> {
    bots_on(state)?;
    let request_id = state.next_request_id();
    let asked = request_id.clone();
    let needs = |name: &str, what: &str| {
        let missing = || format!("attn.run(\"{command}\") needs {name}, {what}");
        args.text(name).ok_or_else(missing)
    };
    let bot = needs("bot", "the bot's id or name")?;
    let (fact, version) = (args.whole("fact"), args.whole("version"));
    if command == "memory.set" {
        return at_home(
            asked,
            BotMemorySetMessage {
                bot,
                fact,
                version,
                text: needs("text", "what the bot is to remember")?,
                request_id,
                ..BotMemorySetMessage::new()
            },
        );
    }
    let missing = || format!("attn.run(\"{command}\") needs fact, the number of the fact");
    let fact = fact.ok_or_else(missing)?;
    match command {
        "memory.keep" => at_home(
            asked,
            BotMemoryKeepMessage {
                bot,
                fact,
                version,
                request_id,
                ..BotMemoryKeepMessage::new()
            },
        ),
        "memory.remove" => at_home(
            asked,
            BotMemoryRemoveMessage {
                bot,
                fact,
                version,
                request_id,
                ..BotMemoryRemoveMessage::new()
            },
        ),
        "memory.revert" => at_home(
            asked,
            BotMemoryRevertMessage {
                bot,
                fact,
                version,
                request_id,
                ..BotMemoryRevertMessage::new()
            },
        ),
        _ => Err(format!("a screen cannot run {command}")),
    }
}

fn on_skill(state: &mut State, command: &str, args: &Args) -> Result<Ran, String> {
    bots_on(state)?;
    let request_id = state.next_request_id();
    let asked = request_id.clone();
    let needs = |name: &str, what: &str| {
        let missing = || format!("attn.run(\"{command}\") needs {name}, {what}");
        args.text(name).ok_or_else(missing)
    };
    let bot = needs("bot", "the bot's id or name")?;
    if command == "skill.new" {
        return at_home(
            asked,
            BotSkillNewMessage {
                bot,
                title: needs("title", "the skill's name")?,
                description: needs("description", "when to use the skill")?,
                steps: args.text("steps").unwrap_or_default(),
                request_id,
                ..BotSkillNewMessage::new()
            },
        );
    }
    let skill = needs("skill", "the skill's folder name")?;
    let version = args.whole("version");
    match command {
        "skill.set" => at_home(
            asked,
            BotSkillSetMessage {
                bot,
                skill,
                version,
                title: args.text("title"),
                description: args.text("description"),
                steps: args.text("steps"),
                file: args.text("file").map(|path| BotSkillFileText {
                    path,
                    text: args.text("text").unwrap_or_default(),
                }),
                request_id,
                ..BotSkillSetMessage::new()
            },
        ),
        "skill.remove" => at_home(
            asked,
            BotSkillRemoveMessage {
                bot,
                skill,
                version,
                file: args.text("file"),
                request_id,
                ..BotSkillRemoveMessage::new()
            },
        ),
        "skill.revert" => at_home(
            asked,
            BotSkillRevertMessage {
                bot,
                skill,
                version,
                request_id,
                ..BotSkillRevertMessage::new()
            },
        ),
        _ => Err(format!("a screen cannot run {command}")),
    }
}

fn on_routine(state: &mut State, command: &str, args: &Args) -> Result<Ran, String> {
    bots_on(state)?;
    let request_id = state.next_request_id();
    let asked = request_id.clone();
    let (cron, at) = (args.text("cron"), args.text("at"));
    let (time_zone, catch_up) = (args.text("time_zone"), args.text("catch_up"));
    if command == "routine.new" {
        let (Some(bot), Some(name), Some(prompt)) =
            (args.text("bot"), args.text("name"), args.text("prompt"))
        else {
            return Err(
                "attn.run(\"routine.new\") needs bot, the bot's id or name, name and prompt".into(),
            );
        };
        return at_home(
            asked,
            RoutineNewMessage {
                bot,
                name,
                cron,
                at,
                time_zone,
                catch_up: catch_up.map(attn_protocol::RoutineCatchUp::from_wire),
                prompt,
                request_id,
                ..RoutineNewMessage::new()
            },
        );
    }
    let Some(routine) = args.whole("routine") else {
        return Err(format!(
            "attn.run(\"{command}\") needs routine, the routine's id in automations"
        ));
    };
    let revision = args.whole("revision");
    match command {
        "routine.set" => at_home(
            asked,
            RoutineSetMessage {
                routine,
                revision,
                name: args.text("name"),
                cron,
                at,
                time_zone,
                catch_up: catch_up.map(attn_protocol::RoutineCatchUp::from_wire),
                prompt: args.text("prompt"),
                enabled: args.flag("enabled"),
                request_id,
                ..RoutineSetMessage::new()
            },
        ),
        "routine.remove" => at_home(
            asked,
            RoutineRemoveMessage {
                routine,
                revision,
                request_id,
                ..RoutineRemoveMessage::new()
            },
        ),
        "routine.run" => at_home(
            asked,
            RoutineRunMessage {
                routine,
                request_id,
                ..RoutineRunMessage::new()
            },
        ),
        "routine.revert" => at_home(
            asked,
            RoutineRevertMessage {
                routine,
                revision,
                request_id,
                ..RoutineRevertMessage::new()
            },
        ),
        _ => Err(format!("a screen cannot run {command}")),
    }
}

/// The name `bot.new` gives the bot that the open name card makes, or none while no card is open.
fn names_the_bot_being_made(state: &State, command: &str, args: &Args) -> Option<String> {
    let open = command == "bot.new" && state.window.profile.bots.make.is_some();
    open.then(|| args.text("name")).flatten()
}

fn on_bot(state: &mut State, command: &str, args: &Args, tx: &mut Tx) -> Result<Ran, String> {
    bots_on(state)?;
    let request_id = state.next_request_id();
    match command {
        "bot.new" => match args.text("name") {
            None => {
                crate::sidebar::bots::open_make(state, tx);
                Ok(Ran::Here)
            }
            Some(name) => Ok(Ran::AtHome {
                request_id: request_id.clone(),
                message: serde_json::to_value(BotNewMessage {
                    name: name.clone(),
                    request_id,
                    ..BotNewMessage::new()
                })
                .unwrap_or_default(),
                opens: false,
                opens_bot: Some(name),
            }),
        },
        "bot.cancel" => {
            crate::sidebar::bots::close_make(state, tx);
            Ok(Ran::Here)
        }
        "bot.set" => {
            let Some(bot) = args.text("bot") else {
                return Err("attn.run(\"bot.set\") needs bot, the bot's id or name".into());
            };
            let name = args.text("name");
            let description = args.text("description");
            let instructions = args.text("instructions");
            if name.is_none() && description.is_none() && instructions.is_none() {
                return Err("pass at least one of name, description or instructions".into());
            }
            at_home(
                request_id.clone(),
                BotSetMessage {
                    bot,
                    name,
                    description,
                    instructions,
                    request_id,
                    ..BotSetMessage::new()
                },
            )
        }
        "bot.revert" => {
            let (Some(bot), Some(what)) = (args.text("bot"), args.text("what")) else {
                return Err("attn.run(\"bot.revert\") needs bot, the bot's id or name, and what, instructions or description".into());
            };
            at_home(
                request_id.clone(),
                BotRevertMessage {
                    bot,
                    what: attn_protocol::BotText::from_wire(what),
                    version: args.whole("version"),
                    request_id,
                    ..BotRevertMessage::new()
                },
            )
        }
        "bot.remove" => {
            let Some(bot) = args.text("bot") else {
                return Err("attn.run(\"bot.remove\") needs bot, the bot's id or name".into());
            };
            crate::sidebar::bots::request_remove(state, &bot, tx)?;
            Ok(Ran::Here)
        }
        "bot.page" => {
            let Some(bot) = args.text("bot") else {
                return Err("attn.run(\"bot.page\") needs bot, the bot's id or name".into());
            };
            crate::sidebar::bots::open_page(state, &bot, args.text("tab").as_deref(), tx)?;
            Ok(Ran::Here)
        }
        _ => Err(format!("a screen cannot run {command}")),
    }
}

fn on_member(
    state: &mut State,
    press: &Press,
    command: &str,
    member: &str,
    tx: &mut Tx,
) -> Result<Ran, String> {
    let chief = crate::chief::view(state).filter(|c| c.key == member);
    let known = chief.is_some() || crate::crew::members(state).iter().any(|m| m.id == member);
    if !known {
        return Err(format!("No crew member {member} in this profile"));
    }
    let request_id = state.next_request_id();
    let asked = Some(request_id.clone());
    let member_ref = crate::crew::member_ref(member);
    match command {
        "crew.start" => Ok(Ran::AtHome {
            request_id,
            message: serde_json::to_value(CrewStartMessage {
                member: member_ref,
                request_id: asked,
                no_focus: (!press.seen).then_some(true),
                ..CrewStartMessage::new()
            })
            .unwrap_or_default(),
            opens: true,
            opens_bot: None,
        }),
        "crew.close" => at_home(
            request_id,
            CrewCloseMessage {
                member: member_ref,
                request_id: asked,
                ..CrewCloseMessage::new()
            },
        ),
        _ => {
            if chief.is_some() {
                crate::sidebar::crew::charter(state, member, None, tx);
            } else {
                crate::sidebar::crew::details(state, member, None, tx);
            }
            Ok(Ran::Here)
        }
    }
}

fn agent(state: &State, id: &str) -> Result<Session, String> {
    (state.facts.sessions.iter())
        .find(|s| s.id.as_str() == id && in_profile(&state.facts, s.profile_id.as_str()))
        .cloned()
        .ok_or_else(|| format!("No agent {id} in this profile"))
}

pub(super) fn reachable_agent(state: &State, id: &str) -> Result<Session, String> {
    let session = agent(state, id)?;
    match crate::outpost::offline(&session, &state.facts) {
        true => Err(out_of_reach(state, &session)),
        false => Ok(session),
    }
}

fn out_of_reach(state: &State, session: &Session) -> String {
    let name = crate::sidebar::display_name(session, &state.facts.harnesses);
    format!("{name} is on a machine attn cannot reach")
}

fn on_agent(
    state: &mut State,
    press: &Press,
    command: &str,
    session: &Session,
    args: &Args,
    tx: &mut Tx,
) -> Result<Ran, String> {
    let id = session.id.clone();
    let name = crate::sidebar::display_name(session, &state.facts.harnesses);
    let now_ms = state.wall_ms();
    let can = queue::actions(&state.facts, session, now_ms);
    let recovers =
        command == "session.close" && session.state == attn_protocol::SessionState::Recoverable;
    let away =
        (command != "agent.open" && !recovers && crate::outpost::offline(session, &state.facts))
            .then(|| out_of_reach(state, session));
    if let Some(away) = away {
        return Err(away);
    }
    let request_id = state.next_request_id();
    let asked = Some(request_id.clone());
    match command {
        "agent.open" => {
            let beside = match args.text("beside") {
                Some(beside) => Some(agent(state, &beside)?.id),
                None => None,
            };
            crate::sidebar::open_agent_beside(state, &id, beside.as_ref(), tx);
            Ok(Ran::Here)
        }
        "chat.model" => {
            if session.kind != attn_protocol::SessionKind::Chat {
                return Err(format!("{name} is not a chat"));
            }
            let harness = args.text("harness").filter(|v| !v.is_empty());
            let model = args.text("model").filter(|v| !v.is_empty());
            let effort = args.text("effort").filter(|v| !v.is_empty());
            if names_no_model(args) {
                let target = crate::chat::model_target(id.as_str());
                if (target.read)(state, &target.id).is_none() {
                    return Err(format!("open {name}'s chat before changing its model"));
                }
                let anchor = match menu_anchor(state, press.tile, args) {
                    Spot::Beside(part, _) => Some(part),
                    Spot::Over(_) => {
                        let chip_shows = crate::chat::shows_its_model(state, id.as_str())
                            && crate::chat::composer_mounted(state, id.as_str());
                        chip_shows.then(|| target.chip_key())
                    }
                };
                crate::settings::open_route_picker_at(state, target, anchor, None, tx);
                return Ok(Ran::Here);
            }
            at_home(
                request_id.clone(),
                ChatModelMessage {
                    request_id,
                    session_id: id,
                    harness,
                    model: model.unwrap_or_default(),
                    effort,
                    ..ChatModelMessage::new()
                },
            )
        }
        "chat.permission" => {
            let chat = state.facts.chats.get(id.as_str());
            if !chat.is_some_and(|chat| crate::chat::permission::has_a_choice(chat)) {
                return Err(format!("{name} has no other permission mode to pick"));
            }
            let (Spot::Beside(anchor, _) | Spot::Over(anchor)) =
                menu_anchor(state, press.tile, args);
            crate::chat::permission::open_beside(state, id.as_str(), anchor, tx);
            Ok(Ran::Here)
        }
        "session.settle" if !can.settle => Err(format!("{name} owes no turn to settle")),
        "session.settle" if let Some((ask, true)) = crate::asks::tile::first_open(state, &id) => {
            crate::asks::show(state, Some(&ask), tx);
            Err(crate::sidebar::actions::ANSWER_FIRST.to_owned())
        }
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
                let under = match crate::desktop::on_screen_tile(state, id.as_str()) {
                    Some(agent) => rename::Opener::Tile(format!("{agent}.header")),
                    None => rename::Opener::Screen(screen_part(press.tile)),
                };
                rename::session(state, &id, under, tx);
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
        "session.close" => match session_menu::protected(&state.facts, session) {
            Some(why) => Err(why),
            None if state.facts.connection != attn_client::Connection::Connected => {
                Err("attn is not connected to the daemon".into())
            }
            None => {
                if press.seen {
                    actions::closing(state, &id, tx);
                }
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
        "session.wait" => match args
            .text("until")
            .map(|until| (super::until_of(&until, now_ms), until))
        {
            None => Err(format!(
                "attn.run(\"{command}\") needs until, when {name} is next looked at"
            )),
            Some((None, until)) => Err(format!(
                "until is an RFC 3339 instant or one of 30m, 1h, 2h, 4h, 8h, tomorrow, saturday or monday, not {until}"
            )),
            Some((Some(until), _)) => at_home(
                request_id,
                WaitSessionMessage {
                    session_id: id,
                    until,
                    request_id: asked,
                    ..WaitSessionMessage::new()
                },
            ),
        },
        "session.phoneNotifications" => {
            let until = match args.text("until") {
                None => None,
                Some(until) => Some(super::until_of(&until, now_ms).ok_or_else(|| {
                    format!("until is an RFC 3339 instant or one of 30m, 1h, 2h, 4h, 8h, tomorrow, saturday or monday, not {until}")
                })?),
            };
            match args
                .text("level")
                .as_deref()
                .map(|level| (level, attn_protocol::PhonePushLevel::parse_known(level)))
            {
                Some(("default", _)) => at_home(
                    request_id.clone(),
                    SessionPushBellClearMessage {
                        session_id: id,
                        request_id,
                        ..SessionPushBellClearMessage::new()
                    },
                ),
                Some((_, Some(level))) => at_home(
                    request_id.clone(),
                    SessionPushBellSetMessage {
                        session_id: id,
                        level,
                        until,
                        request_id,
                        ..SessionPushBellSetMessage::new()
                    },
                ),
                _ => Err("level is all, attention, none or default".into()),
            }
        }
        "desktop.moveTo" => match crate::sidebar::pane_of(state, &id) {
            None => Err(format!("{name} is not in a tile")),
            Some((desktop, leaf)) => {
                crate::palette::open_move_to_desktop(state, desktop, leaf, tx);
                Ok(Ran::Here)
            }
        },
        _ => Err(format!("a screen cannot run {command}")),
    }
}

fn ask_home(
    state: &mut State,
    press: &Press,
    ran: Result<Ran, String>,
    outcome: Outcome,
    tx: &mut Tx,
) {
    match ran {
        Ok(Ran::Here) => outcome.ok(),
        Ok(Ran::AtHome {
            request_id,
            message,
            opens,
            opens_bot,
        }) => {
            let opens = opens && press.seen;
            let opens_bot = opens_bot.filter(|_| press.seen);
            state.ask_as(
                request_id,
                &message,
                move |state, answer, tx| {
                    let started = match &answer {
                        Answer::Reply(reply) if opens => reply.body["session_id"]
                            .as_str()
                            .map(attn_protocol::SessionID::new),
                        _ => None,
                    };
                    let ok = outcome_of(answer);
                    let open_bot = ok.is_ok().then_some(opens_bot).flatten();
                    match ok {
                        Ok(()) => outcome.ok(),
                        Err(why) => outcome.refused(why),
                    }
                    if let Some(session) = started {
                        crate::dispatch(state, Action::OpenAgent { session }, tx);
                    } else if let Some(bot_name) = open_bot {
                        crate::sidebar::bots::expect_open(state, &bot_name, tx);
                    }
                },
                tx,
            );
        }
        Err(why) => outcome.refused(why),
    }
}

pub(crate) fn outcome_of(answer: Answer) -> Result<(), String> {
    if matches!(&answer, Answer::Reply(reply) if reply.event == "command_outcome")
        && let Some(said) = answer.parse::<CommandOutcomeEvent>()
    {
        return if said.outcome == attn_protocol::CommandOutcome::Ok {
            Ok(())
        } else {
            Err(said.reason.unwrap_or_default())
        };
    }
    answer.outcome().map(|_| ())
}
