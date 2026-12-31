use std::path::{Path, PathBuf};
use std::sync::Arc;

use attn_client::{Desktop, Facts};
use attn_protocol::{DesktopPane, Profile};
use parking_lot::Mutex;

/// The id the row goes by, which no desktop of the home has.
pub(crate) const ROW: &str = "";

const LAST_PROFILE: &str = "last-profile.json";

#[derive(Clone, Default)]
pub struct LastProfile(Option<Arc<Mutex<Kept>>>);

struct Kept {
    path: PathBuf,
    id: Option<String>,
}

impl LastProfile {
    pub fn in_dir(data_dir: &Path) -> LastProfile {
        let path = data_dir.join(LAST_PROFILE);
        let id = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<String>(&bytes).ok())
            .filter(|id| !id.is_empty());
        LastProfile(Some(Arc::new(Mutex::new(Kept { path, id }))))
    }

    fn follow(&self, facts: &Facts) -> Option<String> {
        let mut kept = self.0.as_ref()?.lock();
        let selected = &facts.profiles.selected;
        let scoped = facts.connection == attn_client::Connection::Connected && !selected.is_empty();
        if scoped && kept.id.as_ref() != Some(selected) {
            let written = serde_json::to_vec(selected)
                .map_err(|e| e.to_string())
                .and_then(|bytes| crate::durable::commit(&kept.path, &bytes));
            if let Err(why) = written {
                eprintln!(
                    "attn-app: the profile this app shows was not kept for its next launch: {why}"
                );
            }
            kept.id = Some(selected.clone());
        }
        kept.id.clone()
    }
}

pub(crate) fn shows(facts: &Facts) -> bool {
    awaits_home(facts) && facts.desktops.len() == 1 && facts.desktops[0].id == ROW
}

fn awaits_home(facts: &Facts) -> bool {
    matches!(
        facts.connection,
        attn_client::Connection::HomeUnreachable(_)
    ) && facts.daemon_instance.is_empty()
        && facts.machine.home.is_some()
        && facts.machine.connected
}

pub(crate) fn view(mut facts: Facts, last: &LastProfile) -> Facts {
    let profile = last.follow(&facts);
    let Some(profile) = profile.filter(|_| awaits_home(&facts)) else {
        return facts;
    };
    let machine = facts.machine.clone();
    let here = Some(machine.id.clone());
    let sessions: Vec<_> = machine
        .sessions
        .iter()
        .filter(|session| session.profile_id.as_str() == profile)
        .cloned()
        .map(|mut session| {
            session.host.clone_from(&here);
            session
        })
        .collect();
    let panes: Vec<DesktopPane> = sessions
        .iter()
        .filter_map(|session| {
            let binding = machine.terminals.iter().find(|b| {
                b.session_id == session.id
                    && b.ask_id.is_none()
                    && b.move_check.is_none()
                    && b.chat_sign_in.is_none()
            })?;
            Some(DesktopPane {
                desktop_id: ROW.to_owned(),
                kind: if session.agent == "shell" {
                    attn_protocol::LayoutPaneKind::from_wire("shell")
                } else {
                    attn_protocol::LayoutPaneKind::Agent
                },
                pane_id: binding.terminal_id.as_str().to_owned(),
                runtime_id: binding.terminal_id.clone(),
                session_id: session.id.clone(),
                title: session.label.clone(),
            })
        })
        .collect();
    if panes.is_empty() {
        return facts;
    }
    let tree = row(panes.iter().map(|p| p.pane_id.as_str()));
    let desktop = attn_protocol::Desktop {
        id: ROW.to_owned(),
        name: crate::machine::this_machine_title().into(),
        active_pane_id: panes.first().map(|p| p.pane_id.clone()).unwrap_or_default(),
        panes,
        tree_json: tree,
        ..attn_protocol::Desktop::default()
    };
    facts.sessions = Arc::new(sessions);
    facts.desktops = Arc::new(vec![Desktop::from(desktop)]);
    facts.profiles = Arc::new(attn_client::Profiles {
        all: vec![Profile {
            current_desktop_id: ROW.to_owned(),
            ..Profile::default()
        }],
        selected: String::new(),
    });
    facts
}

pub(crate) fn waiting(facts: &Facts) -> Option<String> {
    if !shows(facts) {
        return None;
    }
    let home = match &facts.connection {
        attn_client::Connection::HomeUnreachable(away) => away.home.as_str(),
        _ => "the home",
    };
    Some(format!("Waiting for {home}: desktops, queue, garden"))
}

fn row<'a>(panes: impl DoubleEndedIterator<Item = &'a str>) -> String {
    let mut columns = panes
        .rev()
        .map(|id| serde_json::json!({"type": "pane", "pane_id": id}));
    let Some(mut tree) = columns.next() else {
        return String::new();
    };
    for column in columns {
        let id = format!(
            "vertical:{}",
            column["pane_id"].as_str().unwrap_or_default()
        );
        tree = serde_json::json!({"type": "split", "split_id": id, "direction": "vertical",
            "ratio": 0.5, "children": [column, tree]});
    }
    tree.to_string()
}
