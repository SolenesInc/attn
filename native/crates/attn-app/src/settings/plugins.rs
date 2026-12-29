use std::collections::BTreeMap;

use attn_client::{LIST_PLUGINS, plugin_action};
use attn_protocol::{
    InstallPluginMessage, ListPluginsMessage, PluginInfo, PluginsUpdatedMessage,
    ReloadPluginMessage, RemovePluginMessage, SetPluginEnabledMessage, SetPluginPriorityMessage,
    UpdatePluginMessage,
};
use attn_ui::Tokens;
use attn_ui::blocks::{
    Block, Facts, Field, Inline, Notice, Prose, SettingGroup, SettingItem, Status,
};
use rune::{El, TextEdit, Tx};

use attn_ui::system::{
    Button, FieldState, Look, Said, Size, TextInput, Tone, Type, line_box, number_box, tag, words,
};

use super::autosave::Cause;
use crate::State;
use crate::requests::Answer;

const SAVED_MARK_SECONDS: f64 = 1.6;
const INSTALL: &str = "install";
const SET_PRIORITY: &str = "set_priority";
const REMOVE: &str = "remove";
const RELOAD: &str = "reload";
const UPDATE: &str = "update";
const ENABLE: &str = "enable";
const DISABLE: &str = "disable";
const INSTALL_BUTTON: &str = "settings.plugins.install";
const PRIORITY_PREFIX: &str = "settings.plugin.";
const PRIORITY_SUFFIX: &str = ".priority";

#[derive(Default)]
pub(crate) struct Plugins {
    source: TextEdit,
    priorities: BTreeMap<String, TextEdit>,
    loading: bool,
    refused: Option<Refused>,
    busy: Option<String>,
    finishing: Option<Option<String>>,
    saved: BTreeMap<String, f64>,
}

enum Refused {
    Page(String),
    Row { plugin: String, why: String },
    Priority { plugin: String, why: String },
}

fn panel(state: &mut State) -> &mut Plugins {
    &mut state.window.settings.plugins
}

pub(super) fn open(state: &mut State, tx: &mut Tx) {
    panel(state).source = TextEdit::default();
    refresh(state, tx);
}

fn refresh(state: &mut State, tx: &mut Tx) {
    let plugins = panel(state);
    plugins.loading = true;
    plugins.refused = None;
    if state
        .requests
        .waits_for(|command| command["cmd"] == LIST_PLUGINS)
    {
        return;
    }
    state.ask_as(LIST_PLUGINS.into(), &ListPluginsMessage::new(), listed, tx);
}

fn listed(state: &mut State, answer: Answer, tx: &mut Tx) {
    let list = match &answer {
        Answer::Reply(reply) if reply.event == "plugins_updated" => {
            reply.parse::<PluginsUpdatedMessage>()
        }
        _ => None,
    };
    let now = tx.clock();
    let plugins = panel(state);
    plugins.loading = false;
    match list {
        Some(list) => {
            plugins.priorities = list
                .plugins
                .iter()
                .map(|p| (p.name.clone(), TextEdit::new(p.priority.to_string())))
                .collect();
        }
        None => {
            plugins.refused = Some(Refused::Page(
                answer
                    .outcome()
                    .err()
                    .unwrap_or_else(|| "Failed to load plugins".into()),
            ));
        }
    }
    if let Some(saved) = plugins.finishing.take() {
        plugins.busy = None;
        if let Some(name) = saved {
            plugins.saved.insert(name, now + SAVED_MARK_SECONDS);
            tx.wake_at(now + SAVED_MARK_SECONDS);
        }
    }
}

fn run<M: serde::Serialize>(
    state: &mut State,
    busy: String,
    action: &str,
    command: M,
    saved: Option<String>,
    cause: Cause,
    tx: &mut Tx,
) {
    let installing = action == INSTALL;
    let (action_of, plugin) = (action.to_owned(), busy.clone());
    let plugins = panel(state);
    plugins.refused = None;
    plugins.busy = Some(busy);
    state.ask_as(
        plugin_action(action),
        &command,
        move |state, answer, tx| match answer.outcome() {
            Ok(_) => {
                let plugins = panel(state);
                if installing {
                    plugins.source = TextEdit::default();
                }
                plugins.finishing = Some(saved);
                refresh(state, tx);
            }
            Err(why) => {
                panel(state).busy = None;
                let refused = match action_of.as_str() {
                    INSTALL => Refused::Page(why),
                    SET_PRIORITY => Refused::Priority { plugin, why },
                    _ => Refused::Row { plugin, why },
                };
                refuse(state, refused, cause, tx);
            }
        },
        tx,
    );
}

fn install(state: &mut State, tx: &mut Tx) {
    let source = panel(state).source.text.trim().to_owned();
    if source.is_empty() {
        let refused = Refused::Page("Plugin source is required".into());
        refuse(state, refused, Cause::at(INSTALL_BUTTON, tx), tx);
        return;
    }
    let command = InstallPluginMessage {
        source,
        ..InstallPluginMessage::new()
    };
    run(
        state,
        INSTALL.into(),
        INSTALL,
        command,
        None,
        Cause::at(INSTALL_BUTTON, tx),
        tx,
    );
}

fn refuse(state: &mut State, refused: Refused, cause: Cause, tx: &mut Tx) {
    let shown = match &refused {
        Refused::Page(_) => "settings.plugins.error".to_owned(),
        Refused::Row { plugin, .. } => format!("{PRIORITY_PREFIX}{plugin}.error"),
        Refused::Priority { plugin, .. } => format!("{}.error", priority_key(plugin)),
    };
    panel(state).refused = Some(refused);
    cause.show(shown, tx);
}

fn remove(state: &mut State, name: &str, tx: &mut Tx) {
    let command = RemovePluginMessage {
        name: name.to_owned(),
        ..RemovePluginMessage::new()
    };
    run(
        state,
        name.to_owned(),
        REMOVE,
        command,
        None,
        Cause::at(format!("{PRIORITY_PREFIX}{name}.remove"), tx),
        tx,
    );
}

fn reload(state: &mut State, name: &str, tx: &mut Tx) {
    let command = ReloadPluginMessage {
        name: name.to_owned(),
        ..ReloadPluginMessage::new()
    };
    run(
        state,
        name.to_owned(),
        RELOAD,
        command,
        None,
        Cause::at(format!("{PRIORITY_PREFIX}{name}.reload"), tx),
        tx,
    );
}

fn update(state: &mut State, name: &str, tx: &mut Tx) {
    let command = UpdatePluginMessage {
        name: name.to_owned(),
        ..UpdatePluginMessage::new()
    };
    run(
        state,
        name.to_owned(),
        UPDATE,
        command,
        None,
        Cause::at(format!("{PRIORITY_PREFIX}{name}.update"), tx),
        tx,
    );
}

fn set_enabled(state: &mut State, name: &str, enabled: bool, tx: &mut Tx) {
    let action = if enabled { ENABLE } else { DISABLE };
    let command = SetPluginEnabledMessage {
        name: name.to_owned(),
        enabled,
        ..SetPluginEnabledMessage::new()
    };
    run(
        state,
        name.to_owned(),
        action,
        command,
        None,
        Cause::at(format!("{PRIORITY_PREFIX}{name}.{action}"), tx),
        tx,
    );
}

fn parse_priority(raw: &str) -> Option<i64> {
    if raw.is_empty() {
        return Some(0);
    }
    raw.parse::<f64>()
        .ok()
        .filter(|n| n.is_finite() && n.fract() == 0.0)
        .map(|n| n as i64)
}

fn commit_priority(state: &mut State, name: &str, cause: Cause, tx: &mut Tx) {
    let Some(current) = state
        .facts
        .plugins
        .plugins
        .iter()
        .find(|p| p.name == name)
        .map(|p| p.priority)
    else {
        return;
    };
    let plugins = panel(state);
    let raw = plugins
        .priorities
        .get(name)
        .map_or_else(|| current.to_string(), |d| d.text.trim().to_owned());
    if raw == current.to_string() {
        if matches!(&plugins.refused, Some(Refused::Priority { plugin, .. }) if plugin == name) {
            plugins.refused = None;
        }
        return;
    }
    let Some(priority) = parse_priority(&raw) else {
        let refused = Refused::Priority {
            plugin: name.to_owned(),
            why: "Plugin priority must be an integer".into(),
        };
        refuse(state, refused, cause, tx);
        return;
    };
    let command = SetPluginPriorityMessage {
        name: name.to_owned(),
        priority,
        ..SetPluginPriorityMessage::new()
    };
    run(
        state,
        name.to_owned(),
        SET_PRIORITY,
        command,
        Some(name.to_owned()),
        cause,
        tx,
    );
}

pub(crate) fn source_chosen(state: &mut State, folder: String) {
    panel(state).source = TextEdit::new(folder);
}

fn priority_key(name: &str) -> String {
    format!("{PRIORITY_PREFIX}{name}{PRIORITY_SUFFIX}")
}

pub(super) fn poll(state: &mut State, now: f64) -> bool {
    let plugins = panel(state);
    let marks = plugins.saved.len();
    plugins.saved.retain(|_, until| now < *until);
    plugins.saved.len() != marks
}

fn runtime(plugin: &PluginInfo) -> &str {
    if !plugin.runtime_state.is_empty() {
        return &plugin.runtime_state;
    }
    match plugin.runtime_phase.as_deref() {
        Some(phase) if !phase.is_empty() => phase,
        _ if plugin.connected => "connected",
        _ if plugin.running => "starting",
        _ => "stopped",
    }
}

fn runtime_tone(phase: &str) -> Tone {
    match phase {
        "connected" | "loaded" => Tone::Good,
        "starting" | "backoff" => Tone::Warn,
        "parked" => Tone::Bad,
        _ => Tone::Neutral,
    }
}

fn health_tone(health: &str) -> Tone {
    match health {
        "healthy" => Tone::Good,
        "unhealthy" => Tone::Bad,
        _ => Tone::Neutral,
    }
}

fn card(state: &State, plugin: &PluginInfo, t: &Tokens) -> SettingItem {
    let plugins = &state.window.settings.plugins;
    let name = plugin.name.clone();
    let busy = plugins.busy.is_some();
    let id = |part: &str| format!("settings.plugin.{name}.{part}");
    let phase = runtime(plugin).to_owned();
    let health = plugin
        .health_status
        .clone()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "unknown".into());
    let fallback = plugin.priority.to_string();
    let typed = plugins.priorities.get(&name);
    let shown = TextEdit::new(fallback.clone());
    let editing = name.clone();
    let priority = TextInput::new(typed.unwrap_or(&shown))
        .key(priority_key(&name))
        .label(format!("{name} priority"))
        .on_edit(move |state: &mut State| {
            panel(state)
                .priorities
                .entry(editing.clone())
                .or_insert_with(|| TextEdit::new(fallback.clone()))
        })
        .on_submit({
            let name = name.clone();
            move |state: &mut State, tx: &mut Tx| {
                commit_priority(state, &name, Cause::at(priority_key(&name), tx), tx)
            }
        })
        .on_blur({
            let name = name.clone();
            move |state: &mut State, tx: &mut Tx| commit_priority(state, &name, Cause::Left, tx)
        });
    let why = match &plugins.refused {
        Some(Refused::Priority { plugin, why }) if *plugin == name => Some(why.clone()),
        _ => None,
    };
    let field_state = if busy {
        FieldState::Disabled
    } else {
        FieldState::failed_if(why.is_some())
    };
    let priority = number_box(priority, field_state, t);
    let saved = plugins.saved.contains_key(&name).then(|| {
        words("Saved", Type::Small, t.success)
            .key(id("saved"))
            .role("status")
            .label("Saved")
    });
    let mut under: Vec<Block> = Vec::new();
    if let Some(Refused::Row { plugin, why }) = &plugins.refused
        && *plugin == name
    {
        under.push(Notice::error(id("error"), why.clone()).build(t));
    }
    if let Some(description) = plugin.description.as_ref().filter(|d| !d.is_empty()) {
        under.push(Prose::hint(id("description"), description.clone()).build(t));
    }
    if let Some(message) = plugin.health_message.as_ref().filter(|m| !m.is_empty()) {
        under.push(Notice::warn(id("healthcheck"), format!("Healthcheck: {message}")).build(t));
    }
    if let Some(exit) = plugin.last_exit.as_ref().filter(|e| !e.is_empty()) {
        under.push(Notice::warn(id("last-exit"), format!("Last exit: {exit}")).build(t));
    }
    let linked_to = plugin.link_target.as_ref().filter(|l| !l.is_empty());
    let source = plugin.source.as_ref().filter(|s| !s.is_empty());
    let mut facts = Facts::new(id("details")).code(id("path"), "Path", plugin.dir.clone());
    if let Some(target) = linked_to {
        facts = facts.code(id("linked-to"), "Linked to", target.clone());
    } else if let Some(source) = source {
        facts = facts.code(id("source"), "Source", source.clone());
    }
    if let Some(surfaces) = plugin.surfaces.as_ref().filter(|s| !s.is_empty()) {
        facts = facts.code(id("surfaces"), "Surfaces", surfaces.join(", "));
    }
    if let Some(attempt) = plugin.restart_attempt {
        facts = facts.code(
            id("restart-attempt"),
            "Restart attempt",
            attempt.to_string(),
        );
    }
    if let Some(next) = plugin.next_restart_at.as_ref().filter(|n| !n.is_empty()) {
        facts = facts.code(id("next-restart"), "Next restart", next.clone());
    }
    under.push(facts.build(t));
    under.push(
        Field::new(priority_key(&name), "Priority")
            .control(priority)
            .error(why)
            .mark(saved)
            .build(t),
    );
    if plugins.busy.as_deref() == Some(name.as_str()) {
        under.push(Status::new(id("busy"), format!("Updating {name}..."), true).build(t));
    }
    type Act = fn(&mut State, &str, &mut Tx);
    let refresher: Option<(&str, &str, Act)> = match (linked_to, source) {
        (Some(_), _) => Some(("Reload", RELOAD, reload)),
        (None, Some(_)) => Some(("Update", UPDATE, update)),
        (None, None) => None,
    };
    let tagged =
        |key: String, said: Said, tone: Tone| El::from(tag(key, said, tone, t)).role("status");
    let tags = Inline::tight()
        .child(tagged(
            id("version"),
            format!("v{}", plugin.version).into(),
            Tone::Neutral,
        ))
        .children(linked_to.map(|_| tagged(id("linked"), "Linked".into(), Tone::Neutral)))
        .child(tagged(
            id("runtime"),
            phase.clone().into(),
            runtime_tone(&phase),
        ))
        .child(tagged(
            id("health"),
            health.clone().into(),
            health_tone(&health),
        ));
    let disabled = plugin.disabled == Some(true);
    SettingItem::item(format!("settings.plugin.{name}"), name.clone())
        .subtitle_el(tags)
        .actions(
            refresher
                .map(|(label, part, act)| {
                    let refreshing = name.clone();
                    Button::new(label)
                        .size(Size::Compact)
                        .disabled(busy)
                        .on_press(move |state: &mut State, tx: &mut Tx| act(state, &refreshing, tx))
                        .build(t)
                        .key(id(part))
                        .into()
                })
                .into_iter()
                .chain([
                    {
                        let toggling = name.clone();
                        let (label, part, next) = if disabled {
                            ("Enable", ENABLE, true)
                        } else {
                            ("Disable", DISABLE, false)
                        };
                        Button::new(label)
                            .size(Size::Compact)
                            .disabled(busy || (!next && !plugin.can_uninstall))
                            .on_press(move |state: &mut State, tx: &mut Tx| {
                                set_enabled(state, &toggling, next, tx)
                            })
                            .build(t)
                            .key(id(part))
                            .into()
                    },
                    {
                        let removing = name.clone();
                        Button::new("Remove")
                            .look(Look::Danger)
                            .size(Size::Compact)
                            .disabled(busy || !plugin.can_uninstall)
                            .on_press(move |state: &mut State, tx: &mut Tx| {
                                remove(state, &removing, tx)
                            })
                            .build(t)
                            .key(id("remove"))
                            .into()
                    },
                ]),
        )
        .under_blocks(under)
}

pub(super) fn page(state: &State, t: &Tokens) -> Vec<Block> {
    let plugins = &state.window.settings.plugins;
    let listed = &state.facts.plugins;
    let busy = plugins.busy.is_some();
    let source_line = Inline::loose()
        .child(
            El::from(line_box(
                TextInput::new(&plugins.source)
                    .key("settings.plugins.source")
                    .label("Plugin source")
                    .placeholder(
                        "git@host:team/my-attn-plugin.git or /Users/you/src/my-attn-plugin",
                    )
                    .on_edit(|state: &mut State| &mut panel(state).source),
                FieldState::disabled_if(busy),
                t,
            ))
            .grow(1.0)
            .min_w(160.0)
            .max_w_frac(1.0),
        )
        .child(
            Button::new("Browse")
                .disabled(busy)
                .on_press(|state: &mut State, tx: &mut Tx| {
                    crate::folders::choose(state, crate::folders::FolderFor::PluginSource, None, tx)
                })
                .build(t)
                .key("settings.plugins.browse")
                .into(),
        )
        .child(
            Button::new("Install Plugin")
                .look(Look::Primary)
                .disabled(busy)
                .on_press(install)
                .build(t)
                .key(INSTALL_BUTTON)
                .into(),
        );
    let mut install_group = SettingGroup::new("settings.block.plugins.install", "Install")
        .description("Installing can run the plugin's code.")
        .row(SettingItem::stacked(
            "settings.plugins.source.row",
            "Plugin source",
            Block::custom("settings.plugins.source.controls", source_line),
        ));
    if let Some(Refused::Page(why)) = &plugins.refused {
        install_group = install_group.row(SettingItem::block(
            "settings.plugins.error.row",
            Notice::error("settings.plugins.error", why.clone()).build(t),
        ));
    }
    let mut installed_group = SettingGroup::new("settings.block.plugins.installed", "Installed");
    for issue in &listed.issues {
        installed_group = installed_group.row(SettingItem::block(
            format!("settings.plugins.issue.{}.row", issue.path),
            Notice::warn(
                format!("settings.plugins.issue.{}", issue.path),
                format!("{}: {}", issue.path, issue.error),
            )
            .build(t),
        ));
    }
    if plugins.loading {
        installed_group = installed_group.row(SettingItem::block(
            "settings.plugins.empty.row",
            Status::new("settings.plugins.empty", "Loading plugins...", true).build(t),
        ));
    } else if listed.plugins.is_empty() {
        installed_group = installed_group.row(SettingItem::empty(
            "settings.plugins.empty",
            "No plugins installed.",
        ));
    } else {
        installed_group = installed_group
            .list_keyed("settings.plugins.list", "Plugins")
            .rows(listed.plugins.iter().map(|plugin| card(state, plugin, t)));
    }
    vec![install_group.build(t), installed_group.build(t)]
}

pub(super) fn pills(state: &State, t: &Tokens) -> Vec<El> {
    let listed = &state.facts.plugins;
    let problems = listed.issues.len()
        + listed
            .plugins
            .iter()
            .filter(|p| p.health_status.as_deref() == Some("unhealthy"))
            .count();
    let running = listed
        .plugins
        .iter()
        .filter(|p| p.connected || p.running || p.runtime_state == "loaded")
        .count();
    let health = match problems {
        0 => El::from(tag(
            "settings.pill.plugins.health",
            "healthy",
            Tone::Good,
            t,
        ))
        .role("status"),
        n => El::from(tag(
            "settings.pill.plugins.health",
            format!("{n} issue{}", if n == 1 { "" } else { "s" }),
            Tone::Bad,
            t,
        ))
        .role("status"),
    };
    vec![
        health,
        El::from(tag(
            "settings.pill.plugins.running",
            format!("{running}/{} running", listed.plugins.len()),
            Tone::Neutral,
            t,
        ))
        .role("status"),
    ]
}
