use std::collections::HashSet;

use attn_client::{REFRESH_PRS_ID, TileKey, pr_action_id};
use attn_protocol::{
    ApprovePRMessage, BotNewMessage, BotRevertMessage, BotSetMessage, CancelCountdownMessage,
    ChatModelMessage, CommandOutcomeEvent, CrewCloseMessage, CrewStartMessage, PR,
    RefreshPRsMessage, ReloadSessionMessage, RenameSessionMessage, RoutineNewMessage,
    RoutineRemoveMessage, RoutineRevertMessage, RoutineRunMessage, RoutineSetMessage,
    SeedWaitEndMessage, Session, SessionPushBellClearMessage, SessionPushBellSetMessage,
    SetSessionPriorityMessage, SetSettingMessage, SettleTurnMessage, SnoozeTurnMessage,
    UnregisterMessage, WaitSessionMessage, WakeTurnMessage,
};
use attn_tile::{Data, Outcome};
use attn_ui::blocks::Actions;
use attn_ui::system::{Button, Look};
use attn_ui::{Dialog, Tokens};
use rune::{El, Tx};
use rune_kit::Placement;
use serde::Serialize;
use serde_json::Value;

use super::in_profile;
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
    Routine,
    PullRequest,
    Desktop,
    Seed,
    Ask,
    Follow,
    Link,
    File,
    WhatsNew,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Confirm {
    None,
    UnlessBuiltIn,
    InItsOwnDialog,
}

struct CommandSpec {
    name: &'static str,
    target: Target,
    confirm: Confirm,
}

const fn cmd(name: &'static str, target: Target) -> CommandSpec {
    CommandSpec {
        name,
        target,
        confirm: Confirm::None,
    }
}

const fn cmd_that_confirms(name: &'static str, target: Target, confirm: Confirm) -> CommandSpec {
    CommandSpec {
        name,
        target,
        confirm,
    }
}

const COMMANDS: &[CommandSpec] = &[
    cmd("pr.refresh", Target::PullRequest),
    cmd("pr.open", Target::PullRequest),
    cmd("pr.newSession", Target::PullRequest),
    cmd("pr.chooseHarness", Target::PullRequest),
    cmd_that_confirms("pr.approve", Target::PullRequest, Confirm::UnlessBuiltIn),
    cmd_that_confirms("pr.merge", Target::PullRequest, Confirm::InItsOwnDialog),
    cmd("pr.mute", Target::PullRequest),
    cmd("pr.muteAuthor", Target::PullRequest),
    cmd("pr.muteRepo", Target::PullRequest),
    cmd("desktop.goTo", Target::Desktop),
    cmd("seed.open", Target::Seed),
    cmd("seed.wakeNow", Target::Seed),
    cmd_that_confirms("seed.cancelWait", Target::Seed, Confirm::InItsOwnDialog),
    cmd("seed.resumeHere", Target::Seed),
    cmd("seed.handOver", Target::Seed),
    cmd("asks.show", Target::Ask),
    cmd("session.follow", Target::Follow),
    cmd("link.open", Target::Link),
    cmd("file.open", Target::File),
    cmd("whatsNew.dismiss", Target::WhatsNew),
    cmd("agent.open", Target::Agent),
    cmd("chat.model", Target::Agent),
    cmd("session.settle", Target::Agent),
    cmd("session.snooze", Target::Agent),
    cmd("session.unsnooze", Target::Agent),
    cmd("session.priority", Target::Agent),
    cmd("session.rename", Target::Agent),
    cmd("session.reload", Target::Agent),
    cmd("session.close", Target::Agent),
    cmd("session.cancelCountdown", Target::Agent),
    cmd("session.wait", Target::Agent),
    cmd("session.phoneNotifications", Target::Agent),
    cmd("desktop.moveTo", Target::Agent),
    cmd("crew.start", Target::Member),
    cmd("crew.close", Target::Member),
    cmd("crew.details", Target::Member),
    cmd("bot.new", Target::Bot),
    cmd("bot.cancel", Target::Bot),
    cmd("bot.set", Target::Bot),
    cmd("bot.revert", Target::Bot),
    cmd_that_confirms("bot.remove", Target::Bot, Confirm::InItsOwnDialog),
    cmd("bot.page", Target::Bot),
    cmd("routine.new", Target::Routine),
    cmd("routine.set", Target::Routine),
    cmd("routine.remove", Target::Routine),
    cmd("routine.run", Target::Routine),
    cmd("routine.revert", Target::Routine),
];

const LINK_OPEN: &str = "link.open";
const FILE_OPEN: &str = "file.open";
const CANCELLED: &str = "Cancelled";
const CONFIRMS_OUT_OF_VIEW: &str =
    "The person does not see this screen, so it cannot ask them to confirm. Ask them to go to it.";
const MENU_OUT_OF_VIEW: &str =
    "The person does not see this screen, so it cannot open a menu for them. Ask them to go to it.";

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
const AS_KEYS: [Action; 14] = [
    Action::SessionNew,
    Action::OpenCrew,
    Action::OpenChiefSetup,
    Action::ToggleNotifications,
    Action::ToggleAutomations,
    Action::SessionGoToDashboard,
    Action::SessionJumpToWaiting,
    Action::SessionNextRun,
    Action::SidebarAgentList,
    Action::DesktopOverview,
    Action::UiActionMenu,
    Action::UiOpenSettings,
    Action::OpenWhatsNew,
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

    fn whole(&self, name: &str) -> Option<i64> {
        match self.get(name)? {
            Data::Integer(whole) => Some(*whole),
            Data::Number(number) if number.fract() == 0.0 => Some(*number as i64),
            _ => None,
        }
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
pub(super) fn run(
    state: &mut State,
    tile: &TileKey,
    command: &str,
    args: &Data,
    outcome: Outcome,
    tx: &mut Tx,
) {
    if let Some(spec) = COMMANDS.iter().find(|c| c.name == command) {
        let confirm = match spec.confirm {
            Confirm::UnlessBuiltIn if super::is_shipped_builtin(&state.facts, tile) => {
                Confirm::None
            }
            confirm => confirm,
        };
        if confirm != Confirm::None && !super::seen(state).contains(tile) {
            return outcome.refused(CONFIRMS_OUT_OF_VIEW);
        }
        return match confirm {
            Confirm::UnlessBuiltIn => ask_confirm(state, tile, spec, args, outcome),
            Confirm::None | Confirm::InItsOwnDialog => {
                execute(state, tile, spec, args, outcome, tx);
            }
        };
    }
    match (AS_KEYS.iter()).find(|action| action.id() == command) {
        Some(action) if crate::dispatch(state, action.clone(), tx) => outcome.ok(),
        Some(_) => outcome.refused(format!("attn cannot run {command} here")),
        None => outcome.refused(format!("a screen cannot run {command}")),
    }
}

fn execute(
    state: &mut State,
    tile: &TileKey,
    spec: &CommandSpec,
    args: &Data,
    outcome: Outcome,
    tx: &mut Tx,
) {
    let command = spec.name;
    let args = Args(args);
    match spec.target {
        Target::PullRequest => on_pull_request(state, tile, command, &args, outcome, tx),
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
            let ran = on_seed(state, tile, command, &id, tx);
            ask_home(state, ran, outcome, tx);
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
        Target::Link => match open_link(state, &args, tx) {
            Ok(()) => outcome.ok(),
            Err(why) => outcome.refused(why),
        },
        Target::File => match open_file(state, tile, &args, tx) {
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
            ask_home(state, ran, outcome, tx);
        }
        Target::Agent => {
            let Some(id) = args.text("id") else {
                return outcome
                    .refused(format!("attn.run(\"{command}\") needs id, the agent's id"));
            };
            let ran = agent(state, &id)
                .and_then(|session| on_agent(state, tile, command, &session, &args, tx));
            ask_home(state, ran, outcome, tx);
        }
        Target::Member => {
            let Some(member) = args.text("member") else {
                return outcome.refused(format!(
                    "attn.run(\"{command}\") needs member, the crew member's id"
                ));
            };
            let ran = on_member(state, tile, command, &member, tx);
            ask_home(state, ran, outcome, tx);
        }
        Target::Bot => {
            if let Some(name) = names_the_bot_being_made(state, command, &args) {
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
            ask_home(state, ran, outcome, tx);
        }
        Target::Routine => {
            let ran = on_routine(state, command, &args);
            ask_home(state, ran, outcome, tx);
        }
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

fn drawing_name(tile: &TileKey) -> String {
    if tile.desktop == super::SIDEBAR {
        "sidebar".to_owned()
    } else if tile.desktop == super::TITLE_BAR {
        format!("titlebar.{}", tile.tile)
    } else {
        tile.tile.clone()
    }
}

/// Where one of attn's own menus opens for a command run from `tile`: under the part that its
/// `anchor` names, else over the middle of the screen. Refused where the person does not see the
/// tile, because the menu would hold their keyboard beside a part that is gone.
fn menu_anchor(state: &State, tile: &TileKey, args: &Args) -> Result<(String, Placement), String> {
    let screen = screen_anchor(state, tile)?;
    Ok(match args.text("anchor").filter(|key| !key.is_empty()) {
        Some(key) => {
            let part = attn_tile::part_key(&drawing_name(tile), &key);
            (part, Placement::BottomStart)
        }
        None => (screen, Placement::Center),
    })
}

fn screen_anchor(state: &State, tile: &TileKey) -> Result<String, String> {
    if !super::seen(state).contains(tile) {
        return Err(MENU_OUT_OF_VIEW.into());
    }
    Ok(format!("tile.{}.render", drawing_name(tile)))
}

fn keyboard_of(tile: &TileKey) -> Option<String> {
    (tile.desktop != super::SIDEBAR && tile.desktop != super::TITLE_BAR)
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
    execute(state, &tile, spec, &args, outcome, tx);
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
                            .on_press_tx(cancel)
                            .build(t)
                            .key("module.confirm.cancel"),
                    )
                    .autofocus(),
                )
                .push(
                    Button::new(prompt.yes)
                        .look(Look::Primary)
                        .on_press_tx(confirm)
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
fn open_link(state: &mut State, args: &Args, tx: &mut Tx) -> Result<(), String> {
    let Some(url) = args.text("url") else {
        return Err(format!(
            "attn.run(\"{LINK_OPEN}\") needs url, an http or https address"
        ));
    };
    if let Some(mention) = crate::markdown::ids::mention(&url) {
        crate::markdown::ids::open(state, &url, mention, tx);
        return Ok(());
    }
    let url = crate::browser::validate_web_url(&url).map_err(|why| format!("{why}: {url}"))?;
    let in_tile = match args.text("where").as_deref() {
        None => crate::markdown::links::wants_browser_tile(tx),
        Some("tile") => true,
        Some("system") => false,
        Some(other) => return Err(format!("where is tile or system, not {other}")),
    };
    crate::markdown::links::hand_over(state, &url, in_tile, tx)
}

fn open_file(state: &mut State, tile: &TileKey, args: &Args, tx: &mut Tx) -> Result<(), String> {
    if !crate::setting::on(&state.facts.settings, crate::file_openers::ENABLED) {
        return Err(format!(
            "attn.run(\"{FILE_OPEN}\") needs the setting {} on",
            crate::file_openers::ENABLED
        ));
    }
    let Some(path) = args.text("path").filter(|path| path.starts_with('/')) else {
        return Err(format!(
            "attn.run(\"{FILE_OPEN}\") needs path, a file's absolute path"
        ));
    };
    let on_a_desktop = (state.facts.desktops.iter()).any(|d| d.id == tile.desktop);
    crate::markdown::links::open_path(state, &path, on_a_desktop.then_some(tile), tx);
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
    tile: &TileKey,
    command: &str,
    args: &Args,
    outcome: Outcome,
    tx: &mut Tx,
) {
    match command {
        "pr.refresh" => {
            let ran = at_home(REFRESH_PRS_ID.to_owned(), RefreshPRsMessage::new());
            ask_home(state, ran, outcome, tx);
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
            let beside = |state: &State| menu_anchor(state, tile, args);
            match crate::home::pull_requests::start_session(state, &id, beside, choose, tx) {
                Ok(()) => outcome.ok(),
                Err(why) => outcome.refused(why),
            }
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
            ask_home(state, ran, outcome, tx);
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
                        format!("tile.{}.render", tile.tile),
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
    tile: &TileKey,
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
                    action: "wake_now".to_owned(),
                    ..SeedWaitEndMessage::new()
                },
            )
        }
        "seed.cancelWait" => {
            let tender = waiting(state)?;
            crate::garden::ask_cancel_wait(state, id, &tender, keyboard_of(tile), tx);
            Ok(Ran::Here)
        }
        "seed.resumeHere" => {
            waiting(state)?;
            crate::garden::resume_here(state, id, tx);
            Ok(Ran::Here)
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
                catch_up,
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
                catch_up,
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
    let open = command == "bot.new" && state.window.bots.make.is_some();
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
                    what,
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
            crate::sidebar::bots::open_page(state, &bot, tx)?;
            Ok(Ran::Here)
        }
        _ => Err(format!("a screen cannot run {command}")),
    }
}

fn on_member(
    state: &mut State,
    tile: &TileKey,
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
            screen_anchor(state, tile)?;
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
        .find(|s| s.id == id && in_profile(&state.facts, &s.profile_id))
        .cloned()
        .ok_or_else(|| format!("No agent {id} in this profile"))
}

fn on_agent(
    state: &mut State,
    tile: &TileKey,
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
            let beside = match args.text("beside") {
                Some(beside) => Some(agent(state, &beside)?.id),
                None => None,
            };
            crate::sidebar::open_agent_beside(state, &id, beside.as_deref(), tx);
            Ok(Ran::Here)
        }
        "chat.model" => {
            if session.kind != "chat" {
                return Err(format!("{name} is not a chat"));
            }
            let harness = args.text("harness").filter(|v| !v.is_empty());
            let model = args.text("model").filter(|v| !v.is_empty());
            let effort = args.text("effort").filter(|v| !v.is_empty());
            if harness.is_none() && model.is_none() && effort.is_none() {
                let target = crate::chat::model_target(&id);
                if (target.read)(state, &target.id).is_none() {
                    return Err(format!("open {name}'s chat before changing its model"));
                }
                let (part, _) = menu_anchor(state, tile, args)?;
                let anchor = match args.text("anchor").is_some_and(|key| !key.is_empty()) {
                    true => Some(part),
                    false => crate::chat::chip_mounted(state, &id).then(|| target.chip_key()),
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
                screen_anchor(state, tile)?;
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
                let screen = screen_anchor(state, tile)?;
                let under = match crate::desktop::on_screen_tile(state, &id) {
                    Some(agent) => rename::Opener::Tile(format!("{agent}.header")),
                    None => rename::Opener::Screen(screen),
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
            match args.text("level").as_deref() {
                Some("default") => at_home(
                    request_id.clone(),
                    SessionPushBellClearMessage {
                        session_id: id,
                        request_id,
                        ..SessionPushBellClearMessage::new()
                    },
                ),
                Some(level @ ("all" | "attention" | "none")) => at_home(
                    request_id.clone(),
                    SessionPushBellSetMessage {
                        session_id: id,
                        level: level.to_owned(),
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
                screen_anchor(state, tile)?;
                crate::palette::open_move_to_desktop(state, desktop, leaf, tx);
                Ok(Ran::Here)
            }
        },
        _ => Err(format!("a screen cannot run {command}")),
    }
}

fn ask_home(state: &mut State, ran: Result<Ran, String>, outcome: Outcome, tx: &mut Tx) {
    match ran {
        Ok(Ran::Here) => outcome.ok(),
        Ok(Ran::AtHome {
            request_id,
            message,
            opens,
            opens_bot,
        }) => {
            state.ask_as(
                request_id,
                &message,
                move |state, answer, tx| {
                    let started = match &answer {
                        Answer::Reply(reply) if opens => {
                            reply.body["session_id"].as_str().map(str::to_owned)
                        }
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
        return if said.outcome == "ok" {
            Ok(())
        } else {
            Err(said.reason.unwrap_or_default())
        };
    }
    answer.outcome().map(|_| ())
}
