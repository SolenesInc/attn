use attn_client::{Connection, Facts};
use attn_protocol::{OutpostInfo, OutpostUpdatePhase, Session};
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
    match outpost.reach {
        attn_protocol::OutpostReach::Reachable
            if outpost.state == attn_protocol::OutpostState::Stalled =>
        {
            Reach::Stalled
        }
        attn_protocol::OutpostReach::Reachable => Reach::Reachable,
        attn_protocol::OutpostReach::Connecting => Reach::Connecting,
        attn_protocol::OutpostReach::Unreachable | attn_protocol::OutpostReach::Unrecognized(_) => {
            Reach::Unreachable
        }
    }
}

pub(crate) fn of(session: &Session, facts: &Facts) -> Reach {
    reach(session.host.as_deref(), facts)
}

pub(crate) fn offline(session: &Session, facts: &Facts) -> bool {
    of(session, facts).offline()
}

/// What a tile says while the link to its machine is away.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct LinkNotice {
    pub(crate) said: String,
    /// Nothing that a person does in the tile arrives, so its content is dimmed and its strip is
    /// filled.
    pub(crate) is_cut: bool,
}

impl LinkNotice {
    fn of_typing(self) -> LinkNotice {
        match self.is_cut {
            true => LinkNotice {
                said: format!("{} · typing is not sent", self.said),
                ..self
            },
            false => self,
        }
    }
}

pub(crate) fn notice(session: &Session, facts: &Facts) -> Option<LinkNotice> {
    let name = crate::desktop::host::outpost_of(session, &facts.outposts)?;
    link(&name, of(session, facts)).map(LinkNotice::of_typing)
}

/// What a tile says of the outpost `id`, for which the home does the work, while its link is away.
pub(crate) fn link_notice(id: &str, outposts: &[OutpostInfo]) -> Option<LinkNotice> {
    let name = &outposts.iter().find(|o| o.id == id)?.name;
    link(name, home_reach(Some(id), outposts))
}

fn link(name: &str, reach: Reach) -> Option<LinkNotice> {
    let said = match reach {
        Reach::Unreachable => format!("{name} unreachable"),
        Reach::Connecting => format!("Connecting to {name}"),
        Reach::Stalled => format!("{name} not responding"),
        Reach::Reachable => return None,
    };
    let is_cut = !reach.streams();
    Some(LinkNotice { said, is_cut })
}

pub(crate) fn tile_notice(session: &Session, facts: &Facts) -> Option<LinkNotice> {
    if facts.machine.runs(session.host.as_deref()) {
        return None;
    }
    if let Connection::HomeUnreachable(away) = &facts.connection {
        let lost = LinkNotice {
            said: format!("Lost {}", away.home),
            is_cut: true,
        };
        return Some(lost.of_typing());
    }
    notice(session, facts)
}

pub(crate) fn unreachable(state: &State, session: &str) -> Option<String> {
    let session = state
        .facts
        .sessions
        .iter()
        .find(|s| s.id.as_str() == session)?;
    if !offline(session, &state.facts) {
        return None;
    }
    let name = crate::desktop::host::outpost_of(session, &state.facts.outposts)?;
    Some(format!("{name} is unreachable; this needs it now"))
}

pub(crate) fn refuse_unless_recoverable(state: &mut State, session: &str, tx: &mut Tx) -> bool {
    let recoverable =
        state.facts.sessions.iter().any(|s| {
            s.id.as_str() == session && s.state == attn_protocol::SessionState::Recoverable
        });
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
                None => row.state == attn_protocol::OutpostState::Refused,
            })
}

/// Whether a person has to update it: no update under way does.
pub(crate) fn offers_update(row: &OutpostInfo, facts: &Facts) -> bool {
    needs_update(row, &facts.home_build) && !crate::update_run::brings(facts, &row.id)
}

pub(crate) fn updating(row: &OutpostInfo) -> bool {
    row.update.as_ref().is_some_and(|u| {
        !matches!(
            u.phase,
            OutpostUpdatePhase::Done | OutpostUpdatePhase::Failed
        )
    })
}

pub(crate) fn update_text(row: &OutpostInfo) -> Option<String> {
    let update = row.update.as_ref()?;
    if let Some(outcome) = update.outcome.as_ref().filter(|o| !o.is_empty()) {
        return Some(outcome.clone());
    }
    Some(
        match &update.phase {
            OutpostUpdatePhase::Connecting => "Connecting.",
            OutpostUpdatePhase::Building => {
                "Building attn for Linux. The first build takes about a minute."
            }
            OutpostUpdatePhase::Downloading => "Downloading attn for Linux.",
            OutpostUpdatePhase::Sending => "Copying it over.",
            OutpostUpdatePhase::Verifying => "Checking it runs.",
            OutpostUpdatePhase::Restarting => "Restarting.",
            OutpostUpdatePhase::Done => "Up to date.",
            OutpostUpdatePhase::Failed => "Update failed.",
            OutpostUpdatePhase::Unrecognized(other) => other.as_str(),
        }
        .to_owned(),
    )
}

pub(crate) fn update_cause(row: &OutpostInfo) -> Option<&str> {
    let update = row
        .update
        .as_ref()
        .filter(|u| u.phase == OutpostUpdatePhase::Failed)?;
    update.cause.as_deref().filter(|c| !c.is_empty())
}

pub(crate) fn names(names: &[&str]) -> String {
    match names {
        [a, b] => format!("{a} and {b}"),
        [_, _, _, ..] => format!("{} outposts", names.len()),
        _ => names.concat(),
    }
}
