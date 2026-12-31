//! Reloading folder-sourced modules and updating Git-sourced modules from the palette.

use attn_client::Facts;
use attn_protocol::{ModuleOrigin, ModuleRefreshMessage, ModuleRefreshResultEvent};
use rune::Tx;

use crate::State;

#[derive(Clone, Copy)]
enum Kind {
    Reload,
    Update,
}

impl Kind {
    fn verb(self) -> &'static str {
        match self {
            Kind::Reload => "reload",
            Kind::Update => "update",
        }
    }

    fn past(self) -> &'static str {
        match self {
            Kind::Reload => "Reloaded",
            Kind::Update => "Updated",
        }
    }
}

pub(crate) fn reload(state: &mut State, module: &str, tx: &mut Tx) {
    refresh(state, module, Kind::Reload, tx);
}

pub(crate) fn update(state: &mut State, module: &str, tx: &mut Tx) {
    refresh(state, module, Kind::Update, tx);
}

pub(crate) fn description(facts: &Facts, origin: &ModuleOrigin) -> Option<String> {
    match origin.kind {
        attn_protocol::ModuleOriginKind::Folder => {
            let machine = origin.machine.as_deref().unwrap_or_default();
            let raw_path = origin.path.as_deref().unwrap_or_default();
            let path = if is_local_machine(facts, machine) {
                crate::diagnostic_report::shortened(raw_path)
            } else {
                raw_path.to_owned()
            };
            let target = if machine.is_empty() {
                path
            } else {
                format!("{machine}:{path}")
            };
            Some(format!("Re-read from {target}"))
        }
        attn_protocol::ModuleOriginKind::Git => {
            let url = origin.url.as_deref().unwrap_or_default();
            let git_ref = origin.r#ref.as_deref().filter(|r| !r.is_empty());
            Some(match git_ref {
                Some(r) => format!("Fetch latest from {url} ({r})"),
                None => format!("Fetch latest from {url}"),
            })
        }
        _ => None,
    }
}

fn is_local_machine(facts: &Facts, machine: &str) -> bool {
    if facts.machine.home.is_some() {
        facts
            .outposts
            .iter()
            .find(|o| o.id == facts.machine.id)
            .is_some_and(|o| o.name == machine)
    } else {
        crate::routing::home_name(facts) == machine
    }
}

fn refresh(state: &mut State, module: &str, kind: Kind, tx: &mut Tx) {
    let profile = state.facts.profiles.selected.clone();
    let title = state
        .facts
        .modules
        .get(module)
        .map(|source| source.title.clone())
        .unwrap_or_else(|| module.to_owned());
    let asked = module.to_owned();
    state.ask(
        |request_id| ModuleRefreshMessage {
            module: asked,
            action: kind.verb().to_owned(),
            request_id: Some(request_id),
            ..ModuleRefreshMessage::new()
        },
        move |state, answer, tx| {
            if state.facts.profiles.selected != profile {
                return;
            }
            let (text, went_well) = match answer.parse::<ModuleRefreshResultEvent>() {
                Some(ModuleRefreshResultEvent {
                    success: true,
                    changed: Some(true),
                    version: Some(version),
                    ..
                }) => (format!("{} {title} (version {version})", kind.past()), true),
                Some(ModuleRefreshResultEvent { success: true, .. }) => {
                    (format!("{title} is already up to date"), true)
                }
                Some(ModuleRefreshResultEvent {
                    success: false,
                    error,
                    ..
                }) => (
                    refused_text(kind, &title, error.as_deref().unwrap_or_default()),
                    false,
                ),
                None => (
                    refused_text(kind, &title, &answer.outcome().err().unwrap_or_default()),
                    false,
                ),
            };
            state.window.notify_ended(profile, text, went_well, tx);
        },
        tx,
    );
}

fn refused_text(kind: Kind, title: &str, error: &str) -> String {
    if error.is_empty() {
        format!("Could not {} {title}", kind.verb())
    } else {
        format!("Could not {} {title}: {error}", kind.verb())
    }
}
