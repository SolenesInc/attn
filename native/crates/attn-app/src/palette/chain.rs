//! Who started the agent that the picker highlights, and who started them, under its list.

use attn_ui::blocks::{ChainLine, agent_chain, agent_chain_height};
use attn_ui::{Glyph, Tokens};
use rune::{Color, El};

use super::{Look, Row};
use crate::State;
use crate::desktop::agent_card::{Link, name_of, role_ink};
use crate::desktop::role_icon::{Mark, MemberIcon};
use crate::sidebar::family;

const KEY: &str = "palette.chain";

/// How tall the longest chain among `rows` draws: nothing while nobody started any of them.
pub(super) fn longest(state: &State, rows: &[Row]) -> f32 {
    let links = family::links(&state.facts);
    let lines = (rows.iter())
        .filter_map(|row| match &row.look {
            Look::Agent { agent, .. } => Some(family::chain(agent.id.as_str(), &links).len()),
            _ => None,
        })
        .max()
        .unwrap_or_default();
    match lines {
        0 | 1 => 0.0,
        lines => agent_chain_height(lines),
    }
}

/// The chain of the agent in `row`, when someone started it.
pub(super) fn of(state: &State, row: &Row, width: f32, t: &Tokens) -> Option<El> {
    let Look::Agent { agent, .. } = &row.look else {
        return None;
    };
    let facts = &state.facts;
    let chain = family::chain(agent.id.as_str(), &family::links(facts));
    if chain.len() < 2 {
        return None;
    }
    let lines = (chain.iter()).map(|link| {
        let own = link.id() == agent.id.as_str();
        let closed = matches!(link, Link::Closed(..));
        let (mark, ink) = mark(state, *link, t);
        ChainLine {
            name: name_of(*link, facts),
            mark,
            ink: if closed { t.text_tertiary } else { ink },
            state: (own || closed).then(|| {
                let said = match &row.look {
                    Look::Agent { status, .. } if own => status.word(),
                    _ => family::state_said(*link, facts, state.window.now_ms),
                };
                capitalized(said)
            }),
            role: link.role().map(|role| role.name.clone()),
            own,
            closed,
        }
    });
    let key = format!("{KEY}.{}", agent.id);
    Some(agent_chain(&key, lines.collect(), width, t))
}

fn capitalized(said: &str) -> String {
    let mut chars = said.chars();
    (chars.next().into_iter())
        .flat_map(char::to_uppercase)
        .chain(chars)
        .collect()
}

/// What an agent is, by its icon: a crew member's own, its role's, or an agent's.
pub(super) fn mark(state: &State, link: Link<'_>, t: &Tokens) -> (Glyph, Color) {
    if let Link::Live(session) = link
        && let Some(icon) = member_icon(state, session)
    {
        return (icon.glyph(&state.pictures), t.text_secondary);
    }
    match link.role() {
        Some(role) => (Mark::of(Some(role)).glyph(), role_ink(role, t)),
        None => (family::mark_or_agent(None), t.text_tertiary),
    }
}

fn member_icon(state: &State, session: &attn_protocol::Session) -> Option<MemberIcon> {
    let crew = session.crew_member.as_deref().filter(|id| !id.is_empty());
    let member = match session.chief_of_staff == Some(true) {
        true => crate::chief::member(state),
        false => state
            .facts
            .crew
            .iter()
            .find(|m| Some(m.id.as_str()) == crew),
    };
    (crew.is_some() || session.chief_of_staff == Some(true))
        .then(|| member.map(MemberIcon::of).unwrap_or_default())
}
