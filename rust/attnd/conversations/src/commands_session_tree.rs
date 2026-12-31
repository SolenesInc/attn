use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fmt;
use std::sync::Arc;
use std::time::SystemTime;

use attn_asks::automation::zone;
use attn_asks::automation::zone::Zone;
use attn_foundation::command::{Caller, HandlerError};
use attn_protocol::{
    ClosedDispatcher, ProfileID, ProfileRef, SeedRow, SeedWaitConditionKind, SeedWaitView, Session,
    SessionID, SessionListResult, SessionTreeProfile, SessionTreeRow, WaitTender, session_id,
};
use attn_rt::golang::parse_rfc3339;

use crate::prelude::*;
use crate::session_ledger::{LedgerProfile, LedgerRefusal};
use attnd_base::garden::error as garden;
use attnd_base::garden::listing::ListAsked;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

const LAST_BRANCH: &str = "└─ ";

const BRANCH: &str = "├─ ";

struct Node {
    session: Session,
    seed_slug: String,
    /// Whether the sessions that it dispatched go under it: one that waits on two seeds has two nodes.
    holds_children: bool,
}

/// What could not be read, and why.
#[derive(Debug)]
struct Unread {
    what: String,
    err: HandlerError,
}

impl fmt::Display for Unread {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(to, "{}: {}", self.what, self.err)
    }
}

impl Error for Unread {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&*self.err)
    }
}

fn unread(what: String) -> impl FnOnce(garden::Error) -> Unread {
    |err| Unread {
        what,
        err: err.into(),
    }
}

fn text<T: AsRef<str>>(value: &Option<T>) -> &str {
    value.as_ref().map_or("", AsRef::as_ref)
}

fn of_profile(profile: &str) -> Caller {
    Caller {
        profile: profile.into(),
        ..Caller::default()
    }
}

#[methods]
impl Daemon {
    pub(super) async fn session_tree(
        self: &Arc<Self>,
        caller: &Caller,
        profile: &ProfileRef,
    ) -> Result<SessionListResult, HandlerError> {
        let resolved = match self
            .resolve_ledger_profile(&caller.profile, profile, true)
            .await
            .map_err(LedgerRefusal::into_handler_error)?
        {
            LedgerProfile::Only(id) => id,
            LedgerProfile::All => ProfileID::default(),
            LedgerProfile::Empty => return Ok(SessionListResult::default()),
        };
        let in_view =
            |of: &str| caller.sees(of) && (resolved.is_empty() || of == resolved.as_str());
        let profiles = self.live_protocol_profiles().await?;
        let mut nodes = Vec::new();
        let mut slugs = HashMap::new();
        let sessions = self
            .sessions_for_caller(&of_profile(resolved.as_str()))
            .await;
        for session in self.sessions_for_broadcast(sessions).await {
            if !in_view(session.profile_id.as_str()) {
                continue;
            }
            let seed_slug = match text(&session.seed_id) {
                "" => String::new(),
                seed => {
                    self.tree_seed_slug(&mut slugs, session.profile_id.as_str(), seed)
                        .await?
                }
            };
            nodes.push(Node {
                session,
                seed_slug,
                holds_children: false,
            });
        }
        let (zone, now) = (Zone::local(), self.clock.wall());
        for profile in profiles
            .iter()
            .filter(|profile| in_view(profile.id.as_str()))
        {
            let id = &profile.id;
            let waiting = ListAsked {
                profile: id.to_string(),
                waiting: true,
                ..ListAsked::default()
            };
            let waiting = self.seed_list(&waiting).await;
            let waiting =
                waiting.map_err(unread(format!("read the waiting seeds in profile {id}")))?;
            for mut seed in waiting.seeds {
                if let Some(wait) = seed.wait.take()
                    && let Some(tender) = &wait.tender
                {
                    let waits_for = waits_for(&wait, &zone, now);
                    nodes.push(dormant_node(id.as_str(), &seed, tender, &waits_for));
                }
            }
        }
        let mut known: HashSet<SessionID> =
            nodes.iter().map(|node| node.session.id.clone()).collect();
        let mut closed_nodes = Vec::new();
        for node in &nodes {
            for closed in node.session.closed_dispatchers.iter().flatten() {
                let entry = &closed.entry;
                if in_view(entry.profile_id.as_str()) && known.insert(entry.id.clone()) {
                    closed_nodes.push(closed_node(closed));
                }
            }
        }
        nodes.append(&mut closed_nodes);
        let mut held: HashSet<SessionID> = HashSet::new();
        for node in nodes.iter_mut().rev() {
            node.holds_children = held.insert(node.session.id.clone());
        }

        let names: HashMap<&str, &str> = profiles
            .iter()
            .map(|profile| (profile.id.as_str(), &*profile.name))
            .collect();
        let name_of = |profile: &str| names.get(profile).copied().unwrap_or_default();
        nodes.sort_by(|a, b| {
            let key = |node: &Node| {
                let session = &node.session;
                let profile = session.profile_id.clone();
                let name = name_of(profile.as_str()).to_string();
                (name, profile, session.label.clone(), session.id.clone())
            };
            key(a).cmp(&key(b))
        });
        let mut children: HashMap<&str, Vec<&Node>> = HashMap::new();
        let mut roots = Vec::new();
        for node in &nodes {
            match text(&node.session.dispatcher_session_id) {
                parent if known.contains(parent) => {
                    children.entry(parent).or_default().push(node);
                }
                _ => roots.push(node),
            }
        }
        let mut tree: Vec<SessionTreeProfile> = Vec::new();
        for root in roots {
            let profile = &root.session.profile_id;
            if tree.last().is_none_or(|group| group.profile_id != *profile) {
                tree.push(SessionTreeProfile {
                    profile_id: profile.clone(),
                    profile_name: name_of(profile.as_str()).into(),
                    rows: Vec::new(),
                });
            }
            if let Some(group) = tree.last_mut() {
                append_rows(&mut group.rows, &children, root, "", "");
            }
        }
        Ok(SessionListResult {
            tree: Some(tree).filter(|tree| !tree.is_empty()),
            ..SessionListResult::default()
        })
    }

    async fn tree_seed_slug(
        self: &Arc<Self>,
        by_profile: &mut HashMap<String, HashMap<String, String>>,
        profile: &str,
        seed: &str,
    ) -> Result<String, HandlerError> {
        if !by_profile.contains_key(profile) {
            let all = ListAsked {
                profile: profile.into(),
                ..ListAsked::default()
            };
            let listed = self.seed_list(&all).await;
            let listed = listed.map_err(unread(format!("read seeds in profile {profile}")))?;
            let slugs = listed
                .seeds
                .into_iter()
                .map(|seed| (seed.id, seed.step_slug));
            by_profile.insert(profile.into(), slugs.collect());
        }
        let slugs = by_profile.entry(profile.into()).or_default();
        if let Some(slug) = slugs.get(seed) {
            return Ok(slug.clone());
        }
        let shown = self
            .show_for(self.life.ctx(), &of_profile(profile), seed, None)
            .await;
        let shown = shown.map_err(unread(format!("read seed {seed} in profile {profile}")))?;
        let slug = shown.seed.step_slug;
        slugs.insert(seed.into(), slug.clone());
        Ok(slug)
    }
}

fn dormant_node(profile: &str, seed: &SeedRow, tender: &WaitTender, waits_for: &str) -> Node {
    Node {
        session: Session {
            id: tender.session_id.clone(),
            label: tender.label.clone(),
            agent: tender.agent.clone(),
            profile_id: ProfileID::new(profile),
            state: attn_protocol::SessionState::from_wire("waiting"),
            seed_id: Some(seed.id.clone()),
            dispatcher_session_id: tender.dispatcher_session_id.clone(),
            dispatcher: tender.dispatcher.clone(),
            closed_dispatchers: tender.closed_dispatchers.clone(),
            ..Session::default()
        },
        seed_slug: format!("{} · {waits_for}", seed.step_slug),
        holds_children: false,
    }
}

fn closed_node(closed: &ClosedDispatcher) -> Node {
    let entry = &closed.entry;
    Node {
        session: Session {
            id: entry.id.clone(),
            label: entry.label.clone(),
            agent: entry.agent.clone(),
            profile_id: entry.profile_id.clone(),
            state: attn_protocol::SessionState::from_wire("closed"),
            dispatcher_session_id: closed.dispatcher_session_id.clone(),
            dispatcher: closed.dispatcher.clone(),
            ..Session::default()
        },
        seed_slug: String::new(),
        holds_children: false,
    }
}

fn waits_for(wait: &SeedWaitView, zone: &Zone, now: SystemTime) -> String {
    if !text(&wait.resume_blocked).is_empty() {
        return "resume blocked".into();
    }
    if wait
        .check
        .as_ref()
        .is_some_and(|check| check.state == attn_protocol::WakeCheckState::AtRisk)
    {
        return "wake at risk".into();
    }
    let until = match parse_rfc3339(&wait.deadline) {
        Some(at) => short_clock(zone, at, now),
        None => wait.deadline.clone(),
    };
    let requests = wait.pull_requests.iter().map(|request| {
        let id = &request.pr_id;
        format!("PR {}", &id[id.rfind('#').unwrap_or_default()..])
    });
    let closing = wait
        .conditions
        .iter()
        .filter(|c| c.kind == SeedWaitConditionKind::SeedCloses);
    let mut awaited: Vec<String> = requests.collect();
    awaited.extend(closing.map(|condition| condition.target.clone()));
    match awaited.is_empty() {
        true => format!("until {until}"),
        false => format!("{}, until {until}", awaited.join(", ")),
    }
}

fn short_clock(zone: &Zone, at: SystemTime, now: SystemTime) -> String {
    let (at, now) = (zone.civil(zone::unix(at)), zone.civil(zone::unix(now)));
    let clock = format!("{:02}:{:02}", at.hour, at.minute);
    if (at.year, at.month, at.day) == (now.year, now.month, now.day) {
        return clock;
    }
    format!("{} {} {clock}", MONTHS[at.month as usize - 1], at.day)
}

fn append_rows(
    rows: &mut Vec<SessionTreeRow>,
    children: &HashMap<&str, Vec<&Node>>,
    node: &Node,
    prefix: &str,
    branch: &str,
) {
    let session = &node.session;
    let dispatched = !text(&session.seed_id).is_empty()
        || !text(&session.dispatcher_session_id).is_empty()
        || session.dispatcher.is_some();
    let mut label = session.label.clone();
    if branch.is_empty() && dispatched {
        let named = session.dispatcher.as_ref();
        let named = named.filter(|actor| !actor.r#ref.as_str().starts_with("session:"));
        let name = named.map_or(String::new(), |actor| format!(" {}", actor.name));
        label += &format!(" (dispatcher{name} closed or absent)");
    }
    match text(&session.parent_session_id) {
        "" => {}
        parent => label += &format!(" (shell split from {})", session_id::short(parent)),
    }
    let turn = match (text(&session.turn_snoozed_until), session.turn_owed) {
        ("", Some(true)) => "owed".into(),
        ("", _) => "-".into(),
        (until, _) => format!("snoozed until {until}"),
    };
    rows.push(SessionTreeRow {
        prefix: format!("{prefix}{branch}"),
        session_id: session.id.clone(),
        label,
        agent: session.agent.clone(),
        state: session.state.as_str().to_owned(),
        turn,
        seed: Some(node.seed_slug.clone()).filter(|slug| !slug.is_empty()),
    });
    let below = match branch {
        "" => prefix.to_string(),
        LAST_BRANCH => format!("{prefix}   "),
        _ => format!("{prefix}│  "),
    };
    let of_node = children
        .get(session.id.as_str())
        .filter(|_| node.holds_children);
    let mut of_node = of_node.into_iter().flatten().peekable();
    while let Some(child) = of_node.next() {
        let branch = match of_node.peek() {
            Some(_) => BRANCH,
            None => LAST_BRANCH,
        };
        append_rows(rows, children, child, &below, branch);
    }
}
