use std::collections::BTreeMap;

use attn_protocol::{
    StartUpdateMessage, UpdateFailureReason, UpdateMachineRole, UpdateOutpostState, UpdatePhase,
    UpdateRun,
};
use attn_ui::Tokens;
use attn_ui::blocks::{Actions, Block, Notice, SettingGroup, SettingItem};
use attn_ui::system::{Button, Look, Said};
use rune::Tx;

use super::autosave;
use super::controls::segmented;
use crate::State;
use crate::update_run;

const UPDATABLE_KINDS: &[&str] = &["release_app", "release_binary", "source", "named_instance"];

const UPDATE_CHANNEL: &str = "update_channel";
const CHANNELS: &[(&str, &str)] = &[("release", "Releases"), ("nightly", "Nightly")];

#[derive(Default)]
pub(crate) struct Updates {
    error: Option<String>,
}

pub(super) fn arrive(state: &mut State) {
    if super::is_open(state) && state.window.settings.section == super::Section::Updates {
        state.window.settings.updates.error = None;
    }
}

fn is_nightly(version: &str) -> bool {
    version.contains("-nightly.")
}

fn install_label(kind: &str, version: &str) -> Said {
    match kind {
        "release_app" if is_nightly(version) => "Nightly app".into(),
        "release_binary" if is_nightly(version) => "Nightly binary".into(),
        "release_app" => "Release app".into(),
        "release_binary" => "Release binary".into(),
        "source" => "Built from source".into(),
        "named_instance" => "Named instance".into(),
        "outpost" => "Outpost".into(),
        "unknown" => "Unknown".into(),
        other => other.to_owned().into(),
    }
}

fn availability(settings: &BTreeMap<String, String>) -> String {
    let set = |key: &str| settings.get(key).filter(|v| !v.is_empty());
    if let Some(version) = set("update_available_version") {
        return version.clone();
    }
    if let Some(why) = set("update_check_error") {
        return format!("Unknown. The last check failed: {why}");
    }
    if set("update_checked_at").is_some() {
        return "Up to date".into();
    }
    if set("update_install_kind").map(String::as_str) == Some("source") {
        "Source installs do not check for releases".into()
    } else {
        "Not checked".into()
    }
}

pub(crate) fn updatable(settings: &BTreeMap<String, String>) -> bool {
    settings
        .get("update_install_kind")
        .is_some_and(|kind| UPDATABLE_KINDS.contains(&kind.as_str()))
}

fn running(state: &State) -> bool {
    update_run::current(state).is_some_and(update_run::is_open)
}

fn start(state: &mut State, tx: &mut Tx) {
    state.window.settings.updates.error = None;
    state.ask(
        |request_id| StartUpdateMessage {
            request_id: Some(request_id),
            ..StartUpdateMessage::new()
        },
        |state, answer, _tx: &mut Tx| {
            state.window.settings.updates.error = answer.outcome().err();
        },
        tx,
    );
}

fn machines(run: &UpdateRun, state: &State, t: &Tokens) -> Option<Block> {
    let viewer = state.facts.machine.id.as_str();
    update_run::home_says(run)?;
    let ended = matches!(run.phase, UpdatePhase::Done | UpdatePhase::Failed);
    let mut group = SettingGroup::new("settings.updates.machines", "Machines");
    let mut actions = Actions::new("settings.updates.machine-actions");
    let mut any_action = false;
    let home_name = run
        .outposts
        .iter()
        .find(|row| row.role == Some(UpdateMachineRole::Home))
        .map_or("the home", |row| row.name.as_str());
    for row in &run.outposts {
        let name = if !viewer.is_empty() && row.id == viewer {
            crate::machine::this_machine_title()
        } else {
            row.name.as_str()
        };
        let label = match row.role {
            Some(UpdateMachineRole::Home) => format!("{name} · home"),
            _ => name.to_owned(),
        };
        let build = row.build.as_deref().unwrap_or_default();
        let version = build.split(" (").next().unwrap_or(build);
        let why = match (&row.reason, row.detail.as_deref().filter(|d| !d.is_empty())) {
            (Some(reason), Some(detail)) => {
                Some(format!("{}: {detail}", reason.as_str().replace('_', " ")))
            }
            (Some(reason), None) => Some(reason.as_str().replace('_', " ")),
            (None, Some(detail)) if row.state != UpdateOutpostState::Done => {
                Some(detail.to_owned())
            }
            _ => None,
        };
        let status = match why {
            Some(why) if version.is_empty() => why,
            Some(why) if row.reason == Some(UpdateFailureReason::NotBack) => {
                format!("{why} · switched to {version}, not confirmed")
            }
            Some(why) => format!("{why} · on {version}"),
            None => version.to_owned(),
        };
        if let Some(action) =
            update_run::RowAction::of(row).filter(|action| ended && !action.under_way(&state.facts))
        {
            any_action = true;
            let key = format!("settings.updates.machine-action.{}", row.id);
            actions = actions.push(
                Button::new(format!(
                    "{} {}",
                    update_run::action_text(&action),
                    match action {
                        update_run::RowAction::Update => home_name,
                        _ => label.as_str(),
                    }
                ))
                .on_press(move |state: &mut State, tx: &mut Tx| {
                    update_run::run_action(&action, state, tx)
                })
                .build(t)
                .key(key),
            );
        }
        group = group.row(SettingItem::fact(
            format!("settings.updates.machine.{}", row.id),
            label,
            status,
        ));
    }
    if any_action {
        group = group.row(SettingItem::block(
            "settings.updates.machine-actions.row",
            actions.build(),
        ));
    }
    Some(group.build(t))
}

pub(super) fn page(state: &State, t: &Tokens) -> Vec<Block> {
    let settings = &state.facts.settings;
    let get = |key: &str| settings.get(key).map(String::as_str).unwrap_or_default();
    let kind = get("update_install_kind");
    let commit: String = get("update_current_commit").chars().take(9).collect();
    let mut this_machine = SettingGroup::new("settings.updates", "This machine")
        .row(SettingItem::fact(
            "settings.updates.install",
            "Installed as",
            install_label(kind, get("update_current_version")),
        ))
        .row(SettingItem::code(
            "settings.updates.build",
            "Build",
            format!("{} ({commit})", get("update_current_version")),
        ))
        .row(SettingItem::fact(
            "settings.updates.available",
            "Available",
            availability(settings),
        ));
    if kind.starts_with("release_") {
        let nightly_build = is_nightly(get("update_current_version"));
        let chosen = match get(UPDATE_CHANNEL) {
            "" if nightly_build => "nightly",
            "" => "release",
            chosen => chosen,
        };
        let says = match (chosen, nightly_build) {
            ("nightly", _) => {
                "A new version every night, from the newest reviewed code. Expect more bugs than in a release."
            }
            (_, true) => {
                "You keep this nightly until the next release comes out. attn then offers you that release."
            }
            _ => "A new version when a release comes out.",
        };
        this_machine = this_machine.row(
            SettingItem::new(
                "settings.updates.channel",
                "Get",
                segmented(
                    UPDATE_CHANNEL,
                    "Get",
                    CHANNELS,
                    chosen,
                    t,
                    |state, value, tx| autosave::apply(state, UPDATE_CHANNEL, value, tx),
                ),
            )
            .copy(says),
        );
    }
    if updatable(settings) {
        let running = running(state);
        let label = match settings.get("update_available_version") {
            _ if running => "Updating…".to_owned(),
            Some(version) if !version.is_empty() => format!("Update to {version}"),
            _ => "Update attn".to_owned(),
        };
        this_machine = this_machine.control(
            Button::new(label)
                .look(Look::Primary)
                .disabled(running)
                .on_press(start)
                .build(t)
                .key("settings.updates.start"),
        );
    }
    let mut page = vec![this_machine.build(t)];
    if updatable(settings)
        && let Some(why) = &state.window.settings.updates.error
    {
        page.push(Notice::error("settings.updates.error", why.clone()).build(t));
    }
    if let Some(run) = update_run::current(state)
        && let Some(block) = machines(run, state, t)
    {
        page.push(block);
    }
    page
}
