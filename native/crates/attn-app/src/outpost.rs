use attn_client::{Connection, Facts};
use attn_protocol::{OutpostInfo, Session};
use rune::Tx;

use crate::State;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reach {
    Reachable,
    Stalled,
    Connecting,
    Unreachable,
}

impl Reach {
    pub(crate) fn streams(self) -> bool {
        matches!(self, Reach::Reachable | Reach::Stalled)
    }

    pub(crate) fn offline(self) -> bool {
        self == Reach::Unreachable
    }
}

pub(crate) fn reach(host: Option<&str>, facts: &Facts) -> Reach {
    if facts.machine.runs(host) && facts.machine.connected {
        return Reach::Reachable;
    }
    home_reach(host, &facts.outposts)
}

pub(crate) fn home_reach(host: Option<&str>, outposts: &[OutpostInfo]) -> Reach {
    let Some(host) = host.filter(|h| !h.is_empty()) else {
        return Reach::Reachable;
    };
    let Some(outpost) = outposts.iter().find(|o| o.id == host) else {
        return Reach::Unreachable;
    };
    match outpost.reach.as_str() {
        "reachable" if outpost.state == "stalled" => Reach::Stalled,
        "reachable" => Reach::Reachable,
        "connecting" => Reach::Connecting,
        _ => Reach::Unreachable,
    }
}

pub(crate) fn of(session: &Session, facts: &Facts) -> Reach {
    reach(session.host.as_deref(), facts)
}

pub(crate) fn offline(session: &Session, facts: &Facts) -> bool {
    of(session, facts).offline()
}

pub(crate) fn notice(session: &Session, facts: &Facts) -> Option<String> {
    let name = crate::desktop::host::outpost_of(session, &facts.outposts)?;
    let reach = of(session, facts);
    let said = link_words(&name, reach)?;
    Some(match reach.streams() {
        true => said,
        false => format!("{said} · typing is not sent"),
    })
}

/// What a tile says of the outpost `id`, for which the home does the work, while its link is away.
pub(crate) fn link_notice(id: &str, outposts: &[OutpostInfo]) -> Option<String> {
    let name = &outposts.iter().find(|o| o.id == id)?.name;
    link_words(name, home_reach(Some(id), outposts))
}

fn link_words(name: &str, reach: Reach) -> Option<String> {
    match reach {
        Reach::Unreachable => Some(format!("{name} unreachable")),
        Reach::Connecting => Some(format!("Connecting to {name}")),
        Reach::Stalled => Some(format!("{name} not responding")),
        Reach::Reachable => None,
    }
}

pub(crate) fn tile_notice(session: &Session, facts: &Facts) -> Option<String> {
    if facts.machine.runs(session.host.as_deref()) {
        return None;
    }
    if let Connection::HomeUnreachable(away) = &facts.connection {
        return Some(format!("Lost {} · typing is not sent", away.home));
    }
    notice(session, facts)
}

pub(crate) fn unreachable(state: &State, session: &str) -> Option<String> {
    let session = state.facts.sessions.iter().find(|s| s.id == session)?;
    if !offline(session, &state.facts) {
        return None;
    }
    let name = crate::desktop::host::outpost_of(session, &state.facts.outposts)?;
    Some(format!("{name} is unreachable; this needs it now"))
}

pub(crate) fn refuse_unless_recoverable(state: &mut State, session: &str, tx: &mut Tx) -> bool {
    let recoverable = state
        .facts
        .sessions
        .iter()
        .any(|s| s.id == session && s.state == "recoverable");
    let Some(why) = unreachable(state, session).filter(|_| !recoverable) else {
        return false;
    };
    state.window.notify(why, tx);
    true
}

pub(crate) fn needs_update(row: &OutpostInfo, home_build: &str) -> bool {
    !home_build.is_empty()
        && (row.host_missing == Some(true)
            || match row.build.as_deref().filter(|b| !b.is_empty()) {
                Some(build) => build != home_build,
                None => row.state == "refused",
            })
}

pub(crate) fn updating(row: &OutpostInfo) -> bool {
    row.update
        .as_ref()
        .is_some_and(|u| u.phase != "done" && u.phase != "failed")
}

pub(crate) fn update_text(row: &OutpostInfo) -> Option<String> {
    let update = row.update.as_ref()?;
    if let Some(outcome) = update.outcome.as_ref().filter(|o| !o.is_empty()) {
        return Some(outcome.clone());
    }
    Some(
        match update.phase.as_str() {
            "connecting" => "Connecting.",
            "building" => "Building attn for Linux. The first build takes about a minute.",
            "downloading" => "Downloading attn for Linux.",
            "sending" => "Copying it over.",
            "verifying" => "Checking it runs.",
            "restarting" => "Restarting.",
            "done" => "Up to date.",
            "failed" => "Update failed.",
            other => other,
        }
        .to_owned(),
    )
}

pub(crate) fn update_cause(row: &OutpostInfo) -> Option<&str> {
    let update = row.update.as_ref().filter(|u| u.phase == "failed")?;
    update.cause.as_deref().filter(|c| !c.is_empty())
}

pub(crate) fn names(names: &[&str]) -> String {
    match names {
        [a, b] => format!("{a} and {b}"),
        [_, _, _, ..] => format!("{} outposts", names.len()),
        _ => names.concat(),
    }
}
