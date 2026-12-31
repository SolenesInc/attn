use attn_client::Connection;
use attn_protocol::{OutpostInfo, OutpostUpdatePhase};
use attn_ui::Tokens;
use attn_ui::blocks::{self, BannerTone};
use attn_ui::system::Button;
use rune::{Cx, El, Tx};

use crate::State;
use crate::closing::{Closing, Tick};
use crate::outpost::{offers_update, update_cause, update_text, updating};

/// The Tauri app's key, so a dismissal carries over from it.
const CLOSED_PREF: &str = "attn.outpost_updates.dismissed_home_build";

#[derive(Default)]
pub(crate) struct Banner {
    closed: Option<Option<String>>,
    closing: Closing,
}

struct Updates<'a> {
    different: Vec<&'a OutpostInfo>,
    updated: Vec<&'a OutpostInfo>,
    done: bool,
    key: String,
}

impl Updates<'_> {
    fn pending(&self) -> bool {
        !self.different.is_empty() || (!self.updated.is_empty() && !self.done)
    }

    fn busy(&self) -> bool {
        self.updated.iter().any(|o| updating(o))
    }
}

fn updates(state: &State) -> Option<Updates<'_>> {
    let facts = &state.facts;
    let home = facts.home_build.as_str();
    if home.is_empty() {
        return None;
    }
    let different: Vec<_> = facts
        .outposts
        .iter()
        .filter(|o| offers_update(o, facts) && !crate::update_run::asks_for(state, &o.id))
        .collect();
    let updated: Vec<_> = facts
        .outposts
        .iter()
        .filter(|o| o.update.is_some())
        .filter(|o| updating(o) || !crate::update_run::brings(facts, &o.id))
        .collect();
    let done = different.is_empty()
        && !updated.is_empty()
        && updated.iter().all(|o| {
            o.update
                .as_ref()
                .is_some_and(|u| u.phase == OutpostUpdatePhase::Done)
        });
    let key = if done {
        std::iter::once(home)
            .chain(updated.iter().map(|o| o.id.as_str()))
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        home.to_owned()
    };
    Some(Updates {
        different,
        updated,
        done,
        key,
    })
}

fn closed(state: &State) -> Option<String> {
    match &state.window.outpost_updates.closed {
        Some(closed) => closed.clone(),
        None => crate::frame::pref_string(CLOSED_PREF).filter(|c| !c.is_empty()),
    }
}

fn set_closed(state: &mut State, closed: Option<String>) {
    crate::frame::set_pref_string(CLOSED_PREF, closed.as_deref().unwrap_or_default());
    state.window.outpost_updates.closed = Some(closed);
}

fn shown(state: &State) -> Option<Updates<'_>> {
    let updates = updates(state)?;
    let closed = closed(state);
    let home = state.facts.home_build.as_str();
    let dismissed = closed
        .as_deref()
        .is_some_and(|c| c == home || c == updates.key);
    (!dismissed && (updates.done || updates.pending())).then_some(updates)
}

pub(crate) fn follow(state: &mut State, tx: &mut Tx) {
    let pending = updates(state).is_some_and(|u| u.pending());
    let home = state.facts.home_build.clone();
    if pending && closed(state).is_some_and(|c| c != home) {
        set_closed(state, None);
    }
    let due = shown(state).filter(|u| u.done).map(|u| u.key);
    state.window.outpost_updates.closing.follow(due, tx);
}

pub(crate) fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    match state.window.outpost_updates.closing.poll(now, tx) {
        Tick::Same => false,
        Tick::Changed => true,
        Tick::RanOut => {
            close(state);
            true
        }
    }
}

fn close(state: &mut State) {
    let Some(key) = updates(state).map(|u| u.key) else {
        return;
    };
    state.window.outpost_updates.closing.stop();
    set_closed(state, Some(key));
}

fn update_all(state: &mut State, _: &mut Tx) {
    let ids: Vec<String> = updates(state)
        .into_iter()
        .flat_map(|u| u.different)
        .map(|o| o.id.clone())
        .collect();
    for id in ids {
        crate::settings::machines::update(state, &id);
    }
}

fn headline(updates: &Updates) -> String {
    if updates.busy() {
        return "Updating outposts.".into();
    }
    let failed: Vec<&str> = updates
        .updated
        .iter()
        .filter(|o| {
            o.update
                .as_ref()
                .is_some_and(|u| u.phase == OutpostUpdatePhase::Failed)
        })
        .map(|o| o.name.as_str())
        .collect();
    if !failed.is_empty() {
        return format!("Couldn’t update {}.", crate::outpost::names(&failed));
    }
    if !updates.different.is_empty() {
        let (missing, other): (Vec<&OutpostInfo>, Vec<&OutpostInfo>) = updates
            .different
            .iter()
            .partition(|o| o.host_missing == Some(true));
        let names = |rows: &[&OutpostInfo]| {
            crate::outpost::names(&rows.iter().map(|o| o.name.as_str()).collect::<Vec<_>>())
        };
        let other = (!other.is_empty()).then(|| {
            let verb = if other.len() == 1 { "runs" } else { "run" };
            format!("{} {verb} a different build than home.", names(&other))
        });
        let missing = (!missing.is_empty()).then(|| {
            let verb = if missing.len() == 1 { "is" } else { "are" };
            format!(
                "{} {verb} missing the shared terminal host.",
                names(&missing)
            )
        });
        return [other, missing]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
    }
    let updated: Vec<&str> = updates.updated.iter().map(|o| o.name.as_str()).collect();
    format!("Updated {}.", crate::outpost::names(&updated))
}

#[derive(PartialEq)]
struct Said {
    gist: Option<String>,
    whole: String,
}

fn notes(updates: &Updates) -> Vec<(String, Said)> {
    let mut groups: Vec<(Said, Vec<&OutpostInfo>)> = Vec::new();
    let unfinished = updates.updated.iter().filter(|o| {
        o.update
            .as_ref()
            .is_some_and(|u| u.phase != OutpostUpdatePhase::Done)
    });
    for outpost in unfinished {
        let said = Said {
            gist: update_cause(outpost).map(str::to_owned),
            whole: update_text(outpost).unwrap_or_default(),
        };
        match groups.iter_mut().find(|(s, _)| *s == said) {
            Some((_, group)) => group.push(outpost),
            None => groups.push((said, vec![outpost])),
        }
    }
    groups
        .into_iter()
        .map(|(said, group)| {
            let names: Vec<&str> = group.iter().map(|o| o.name.as_str()).collect();
            let names = crate::outpost::names(&names);
            let named = Said {
                gist: said.gist.map(|gist| format!("{names}: {gist}")),
                whole: format!("{names}: {}", said.whole),
            };
            (group[0].id.clone(), named)
        })
        .collect()
}

fn tone(updates: &Updates) -> BannerTone {
    let failed = updates.updated.iter().any(|o| {
        o.update
            .as_ref()
            .is_some_and(|u| u.phase == OutpostUpdatePhase::Failed)
    });
    if updates.busy() {
        BannerTone::Calm
    } else if failed {
        BannerTone::Bad
    } else if !updates.different.is_empty() {
        BannerTone::Warn
    } else {
        BannerTone::Good
    }
}

pub(crate) fn banner(state: &State, t: &Tokens, cx: &Cx<State>) -> Option<El> {
    let banner = said(state)?.details(crate::shell::opens_details(
        crate::shell::Band::OutpostUpdates,
    ));
    Some(banner.build(t, cx))
}

pub(crate) fn identity(state: &State) -> Option<String> {
    shown(state).map(|updates| headline(&updates))
}

pub(crate) fn said(state: &State) -> Option<blocks::Banner> {
    let updates = shown(state)?;
    let connected = state.facts.connection == Connection::Connected;
    let mut banner = blocks::Banner::new("outpost-updates", "Outpost updates", tone(&updates))
        .says("outpost-updates.text", headline(&updates))
        .on_hover(|state: &mut State, inside, tx: &mut Tx| {
            state.window.outpost_updates.closing.hold(inside, tx);
        });
    if !updates.done {
        for (id, said) in notes(&updates) {
            let key = format!("outpost-updates.note.{id}");
            banner = match said.gist {
                Some(gist) => banner.item().gist(key, gist, said.whole),
                None => banner.item().note(key, said.whole),
            };
        }
    }
    if let Some(error) = crate::settings::machines::command_error(state) {
        banner = banner
            .item()
            .note("outpost-updates.error", error.to_owned());
    }
    if !updates.different.is_empty() {
        let busy = updates.busy();
        let shown = if busy {
            "Updating…"
        } else {
            "Update outposts"
        };
        banner = banner.action(
            "outpost-updates.update",
            Button::new(shown).disabled(!connected || busy),
            update_all,
        );
    }
    let countdown = state
        .window
        .outpost_updates
        .closing
        .seconds(&updates.key)
        .filter(|_| updates.done);
    if let Some(seconds) = countdown {
        banner = banner.countdown("outpost-updates.countdown", seconds);
    }
    Some(banner.dismiss("outpost-updates.dismiss", "Dismiss outpost updates", close))
}
