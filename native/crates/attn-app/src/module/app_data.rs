use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use attn_client::{Facts, Notifications};
use attn_protocol::{PR, Seed, SeedWaitView, Session};
use attn_tile::Data;

use crate::desktop::agent_card::{Link, name_of};
use crate::sidebar::family::{self, Member};
use crate::sidebar::queue::{self, Place};
use crate::sidebar::queue_view::QueueAsk;
use crate::{Action, Keymap, State};

fn map<const N: usize>(fields: [(&str, Data); N]) -> Data {
    Data::Map(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

/// The agents in the current desktop's tiles on screen, and the one the person acts on.
pub(super) fn shown(on_screen: Option<&str>, tiles: &[String]) -> BTreeMap<String, Data> {
    let mut shown: BTreeMap<String, Data> = (tiles.iter())
        .map(|id| {
            (
                id.clone(),
                map([("active", Data::Bool(Some(id.as_str()) == on_screen))]),
            )
        })
        .collect();
    if let Some(id) = on_screen {
        shown
            .entry(id.to_owned())
            .or_insert_with(|| map([("active", Data::Bool(true))]));
    }
    shown
}

pub(super) fn app(facts: &Facts, home_open: bool) -> BTreeMap<String, Data> {
    let release = attn_protocol::go_values::WHATS_NEW_RELEASE;
    let dismissed = facts
        .settings
        .get("whats_new.dismissed")
        .map(String::as_str)
        == Some(release);
    BTreeMap::from([
        ("name".to_owned(), Data::from("attn")),
        ("tagline".to_owned(), Data::from("attention hub")),
        ("whats_new_release".to_owned(), Data::from(release)),
        (
            "whats_new_banner".to_owned(),
            Data::from(attn_protocol::go_values::WHATS_NEW_BANNER),
        ),
        ("whats_new_dismissed".to_owned(), Data::Bool(dismissed)),
        ("home_open".to_owned(), Data::Bool(home_open)),
    ])
}

fn active_prs<'a>(facts: &'a Facts, merged: &HashSet<String>) -> Vec<&'a PR> {
    if facts.github.polling_off_reason.is_some() {
        return Vec::new();
    }
    let pulls = &facts.pull_requests;
    pulls
        .prs
        .iter()
        .filter(|p| !p.muted && !merged.contains(&p.id))
        .filter(|p| !pulls.repos.iter().any(|r| r.repo == p.repo && r.muted))
        .filter(|p| {
            !pulls
                .authors
                .iter()
                .any(|a| a.author == p.author && a.muted)
        })
        .collect()
}

pub(super) fn pull_requests(facts: &Facts, merged: &HashSet<String>) -> BTreeMap<String, Data> {
    let active = active_prs(facts, merged);
    let mut hosts: HashMap<&str, HashSet<&str>> = HashMap::new();
    for pr in active.iter().filter(|p| !p.host.is_empty()) {
        hosts.entry(&pr.repo).or_default().insert(&pr.host);
    }
    active
        .into_iter()
        .enumerate()
        .map(|(index, pr)| {
            let role = crate::home::pull_requests::Role::of(pr);
            let role_name = match role {
                crate::home::pull_requests::Role::Author => "author",
                crate::home::pull_requests::Role::BotReviewer => "bot-reviewer",
                crate::home::pull_requests::Role::Reviewer => "reviewer",
            };
            let repo_name = crate::home::pull_requests::repo_name(&pr.repo);
            let yours = pr.role == attn_protocol::PRRole::Author;
            let heading = if yours {
                format!("{repo_name} #{}", pr.number)
            } else {
                format!("#{}", pr.number)
            };
            let settled = pr.approved_by_me && !pr.has_new_changes;
            let mut fields = BTreeMap::from([
                ("id".to_owned(), Data::from(pr.id.as_str())),
                ("repo".to_owned(), Data::from(pr.repo.as_str())),
                ("repo_name".to_owned(), Data::from(repo_name)),
                ("number".to_owned(), Data::Integer(pr.number)),
                ("title".to_owned(), Data::from(pr.title.as_str())),
                ("url".to_owned(), Data::from(pr.url.as_str())),
                ("author".to_owned(), Data::from(pr.author.as_str())),
                ("heading".to_owned(), Data::from(heading.as_str())),
                ("role".to_owned(), Data::from(role_name)),
                ("role_said".to_owned(), Data::from(role.said())),
                ("role_mark".to_owned(), Data::from(role.emoji())),
                ("updated".to_owned(), Data::Bool(pr.has_new_changes)),
                ("approved".to_owned(), Data::Bool(pr.approved_by_me)),
                ("settled".to_owned(), Data::Bool(settled)),
                ("index".to_owned(), Data::Integer(index as i64)),
            ]);
            if hosts.get(pr.repo.as_str()).map_or(0, HashSet::len) > 1 && !pr.host.is_empty() {
                fields.insert("host".to_owned(), Data::from(pr.host.as_str()));
            }
            if let Some(state) = pr.merge_queue_state.as_deref().filter(|s| !s.is_empty()) {
                let said = match pr.merge_queue_position {
                    Some(n) if n > 0 => format!("Queue #{n}"),
                    _ => "Queue".to_owned(),
                };
                fields.insert("queue_said".to_owned(), Data::from(said.as_str()));
                fields.insert("queue_state".to_owned(), Data::from(state));
            }
            if let Some(ci) = pr
                .ci_status
                .as_deref()
                .filter(|s| !s.is_empty() && *s != "none")
            {
                fields.insert("ci".to_owned(), Data::from(ci));
            }
            if yours && !pr.reason.is_empty() {
                let reason = pr.reason.replace('_', " ");
                fields.insert("reason".to_owned(), Data::from(reason.as_str()));
            }
            (pr.id.clone(), Data::Map(fields))
        })
        .collect()
}

pub(super) fn pull_requests_meta(facts: &Facts) -> BTreeMap<String, Data> {
    let mut fed = BTreeMap::new();
    if let Some(reason) = facts
        .github
        .polling_off_reason
        .as_deref()
        .filter(|s| !s.is_empty())
    {
        fed.insert("polling_off".to_owned(), Data::from(reason));
    }
    if let Some(until) = facts
        .pull_requests
        .rate_limited_until
        .as_deref()
        .and_then(crate::sidebar::queue::epoch_ms)
    {
        let normalized = crate::calendar::iso(until);
        fed.insert(
            "rate_limited_until".to_owned(),
            Data::from(normalized.as_str()),
        );
    }
    fed
}

pub(super) fn notifications(n: &Notifications) -> BTreeMap<String, Data> {
    let mut fed = BTreeMap::from([
        ("unread".to_owned(), Data::Integer(i64::from(n.unread))),
        (
            "critical".to_owned(),
            Data::Integer(i64::from(n.unread_critical)),
        ),
    ]);
    if let Some(title) = &n.critical_title {
        fed.insert("critical_title".to_owned(), Data::from(title.as_str()));
    }
    fed
}

pub(super) fn window(following: bool) -> BTreeMap<String, Data> {
    BTreeMap::from([("following".to_owned(), Data::Bool(following))])
}

/// The agent chain mark of each of `sessions` that shows one in attn's sidebar, by session.
pub(super) fn chains(facts: &Facts, sessions: &[&Session]) -> BTreeMap<String, Data> {
    crate::desktop::chain::triggers(sessions, facts)
        .map(|(session, trigger)| {
            let (kind, name) = trigger.marked();
            let mark = BTreeMap::from([(kind.to_owned(), Data::from(name.as_str()))]);
            let fields = BTreeMap::from([
                ("label".to_owned(), Data::from(trigger.label())),
                ("mark".to_owned(), Data::Map(mark)),
            ]);
            (session.id.as_str().to_owned(), Data::Map(fields))
        })
        .collect()
}

/// Each agent and each ask with no agent left in the queue, by its id, where the queue holds asks.
pub(super) fn queue(facts: &Facts, now_ms: i64) -> BTreeMap<String, Data> {
    if !queue::holds_asks(facts) {
        return BTreeMap::new();
    }
    let bands = queue::bands(facts, now_ms);
    (bands.places().into_iter().enumerate())
        .map(|(at, place)| {
            let (id, mut fields, since) = match place {
                Place::Agent(row) => {
                    let id = row.session.id.as_str();
                    let fields = BTreeMap::from([("session".to_owned(), Data::from(id))]);
                    (id, fields, row.since)
                }
                Place::Ask(ask) => {
                    let line = QueueAsk::of(ask, now_ms);
                    let fields = BTreeMap::from([
                        ("title".to_owned(), Data::from(line.subject.as_str())),
                        ("subtitle".to_owned(), Data::from(line.left.as_str())),
                    ]);
                    (ask.id.as_str(), fields, Some(ask.created_at.as_str()))
                }
            };
            fields.insert("place".to_owned(), Data::Integer(at as i64 + 1));
            fields.extend(since.map(|since| ("since".to_owned(), Data::from(since))));
            (id.to_owned(), Data::Map(fields))
        })
        .collect()
}

/// The queue as a tree, by the id of each row's agent or ask: what waits, and the agents above it.
/// An agent in a closed run has an entry without a row, which names the row that stands for it.
pub(super) fn queue_tree(
    facts: &Facts,
    opened: &BTreeSet<String>,
    now_ms: i64,
) -> BTreeMap<String, Data> {
    if !queue::holds_asks(facts) {
        return BTreeMap::new();
    }
    let bands = queue::bands(facts, now_ms);
    let mut entries = BTreeMap::new();
    let tree = family::tree(&bands.places(), opened, facts);
    for (at, branch) in tree.into_iter().enumerate() {
        let (id, link) = match &branch.member {
            Member::Rests(resting) => (resting.agent.id(), Some(resting.agent)),
            Member::Waits(Place::Agent(row)) => {
                (row.session.id.as_str(), Some(Link::Live(row.session)))
            }
            Member::Waits(Place::Ask(ask)) => (ask.id.as_str(), None),
        };
        let below = branch.below.iter().map(|id| Data::from(*id)).collect();
        let mut fields = BTreeMap::from([
            ("at".to_owned(), Data::Integer(at as i64 + 1)),
            ("level".to_owned(), Data::Integer(branch.level as i64 + 1)),
            ("depth".to_owned(), Data::Integer(branch.depth as i64)),
            (
                "waits".to_owned(),
                Data::Bool(matches!(branch.member, Member::Waits(_))),
            ),
            ("below".to_owned(), Data::List(below)),
        ]);
        if let Some(link) = link {
            fields.insert("name".to_owned(), Data::from(name_of(link, facts).as_str()));
            let role = link.role().map(|role| Data::from(role.name.as_str()));
            fields.extend(role.map(|role| ("role".to_owned(), role)));
        }
        let from = branch.from.as_deref().map(Data::from);
        fields.extend(from.map(|from| ("from".to_owned(), from)));
        if let Member::Rests(resting) = &branch.member {
            let said = resting.said(facts, now_ms);
            fields.insert("said".to_owned(), Data::from(said.as_str()));
            if let Some(first) = resting.opens() {
                fields.insert("run".to_owned(), Data::from(first));
                let others = resting.run.len() as i64 - 1;
                fields.insert("more".to_owned(), Data::Integer(others));
                fields.insert("open".to_owned(), Data::Bool(resting.open));
                let line = resting.run.last().map(|last| Data::from(*last));
                fields.extend(line.map(|line| ("line".to_owned(), line)));
            }
            if !resting.open {
                for inside in resting.run.iter().filter(|inside| **inside != id) {
                    entries.insert((*inside).to_owned(), Data::Map(fields.clone()));
                }
            }
        }
        entries.insert(id.to_owned(), Data::Map(fields));
    }
    entries
}

/// Every ask that waits for an answer, by ask id.
pub(super) fn asks(facts: &Facts) -> BTreeMap<String, Data> {
    let open = facts.asks.iter().filter(|ask| ask.reply.is_none());
    (crate::asks::items(open, facts).into_iter())
        .map(|item| {
            let ask = item.ask;
            let mut fields = BTreeMap::from([
                ("from".to_owned(), Data::from(item.from.as_str())),
                ("subject".to_owned(), Data::from(ask.subject.as_str())),
                ("to_chief".to_owned(), Data::Bool(item.to_chief)),
                ("questions".to_owned(), Data::Integer(item.questions as i64)),
                ("created_at".to_owned(), Data::from(ask.created_at.as_str())),
            ]);
            if let Some(holder) = item.holder {
                fields.insert("session".to_owned(), Data::from(holder.id.as_str()));
                if let Some(until) = holder.turn_snoozed_until.as_deref() {
                    fields.insert("snoozed_until".to_owned(), Data::from(until));
                }
            }
            (ask.id.clone(), Data::Map(fields))
        })
        .collect()
}

/// Who a growing seed's open wait wakes, as the home names them (`waiter_name` in
/// rust/attnd/phones/src/module_facts.rs).
pub(super) fn waiter_name(facts: &Facts, seed: &Seed, wait: &SeedWaitView) -> String {
    if let Some(tender) = &wait.tender {
        return crate::desktop::agent_card::dormant_name(tender, &facts.harnesses);
    }
    let Some(tender) = &seed.tender else {
        return seed.id.clone();
    };
    (tender.session_id.as_ref())
        .and_then(|id| facts.sessions.iter().find(|s| &s.id == id))
        .map(|s| crate::sidebar::display_name(s, &facts.harnesses))
        .unwrap_or_else(|| tender.name.clone())
}

pub(super) fn growing_wait(seed: &Seed) -> Option<&SeedWaitView> {
    crate::garden::model::open_wait(seed).filter(|_| seed.status == "growing")
}

fn conditions(wait: &SeedWaitView) -> String {
    let pull_requests = (wait.pull_requests.iter())
        .map(|pr| format!("PR {}", crate::garden::model::pull_request_ref(&pr.pr_id).1));
    let closes = (wait.conditions.iter())
        .filter(|c| c.kind == attn_protocol::SeedWaitConditionKind::SeedCloses)
        .map(|c| format!("{} closes", c.target));
    pull_requests.chain(closes).collect::<Vec<_>>().join(" · ")
}

/// Every open wait of a growing seed, by seed id.
pub(super) fn waits(facts: &Facts) -> BTreeMap<String, Data> {
    (facts.garden.of(&facts.profiles.selected).iter())
        .filter_map(|seed| Some((seed.id.clone(), wait_of(facts, seed)?)))
        .collect()
}

/// The open wait of a growing seed.
pub(super) fn wait_of(facts: &Facts, seed: &Seed) -> Option<Data> {
    let wait = growing_wait(seed)?;
    let tender = waiter_name(facts, seed, wait);
    let next = wait.note.trim().lines().next();
    let mut fields = BTreeMap::from([
        ("title".to_owned(), Data::from(seed.title.as_str())),
        ("step_slug".to_owned(), Data::from(seed.step_slug.as_str())),
        ("tender".to_owned(), Data::from(tender.as_str())),
        ("note".to_owned(), Data::from(wait.note.as_str())),
        ("next".to_owned(), Data::from(next.unwrap_or_default())),
        ("deadline".to_owned(), Data::from(wait.deadline.as_str())),
        ("wakes".to_owned(), Data::from(wait.wakes.as_str())),
    ]);
    let mut said = |name: &str, value: Option<&str>| {
        if let Some(value) = value.filter(|v| !v.is_empty()) {
            fields.insert(name.to_owned(), Data::from(value));
        }
    };
    said("conditions", Some(&conditions(wait)));
    said("check", wait.check.as_ref().map(|c| c.state.as_str()));
    said(
        "check_reason",
        wait.check.as_ref().and_then(|c| c.reason.as_deref()),
    );
    said("resume_blocked", wait.resume_blocked.as_deref());
    Some(Data::Map(fields))
}

pub(super) fn drag(drag: Option<&(String, Option<String>)>) -> BTreeMap<String, Data> {
    let Some((from, to)) = drag else {
        return BTreeMap::new();
    };
    let mut fed = BTreeMap::from([("from".to_owned(), Data::from(from.as_str()))]);
    if let Some(to) = to {
        fed.insert("to".to_owned(), Data::from(to.as_str()));
    }
    fed
}

/// The phones paired with this profile, by device id.
pub(super) fn phones(facts: &Facts) -> BTreeMap<String, Data> {
    let Some(phones) = facts.phones.as_ref().as_ref() else {
        return BTreeMap::new();
    };
    (phones.pairings.iter())
        .filter(|p| super::in_profile(facts, p.profile_id.as_str()))
        .map(|p| {
            let fields = map([
                ("name", Data::from(p.name.as_str())),
                ("connected", Data::Bool(p.connected)),
            ]);
            (p.device_id.clone(), fields)
        })
        .collect()
}

pub(super) fn crew(facts: &Facts, chief: Option<&crate::chief::View>) -> BTreeMap<String, Data> {
    (facts.crew.iter())
        .filter(|m| super::in_profile(facts, m.profile_id.as_str()))
        .map(|m| {
            let mut fields = BTreeMap::from([
                ("id".to_owned(), Data::from(m.id.as_str())),
                ("name".to_owned(), Data::from(m.name.as_str())),
                ("chief".to_owned(), Data::Bool(m.chief == Some(true))),
            ]);
            if let Some(harness) = m.agent.as_deref().filter(|a| !a.is_empty()) {
                fields.insert("harness".to_owned(), Data::from(harness));
            }
            if let Some(desktop) = (m.launch_desktop.as_ref()).and_then(|d| d.label.as_deref()) {
                fields.insert("launch_desktop".to_owned(), Data::from(desktop));
            }
            if let Some(session) = m
                .binding_session
                .as_ref()
                .map(attn_protocol::SessionID::as_str)
                .filter(|s| !s.is_empty())
            {
                fields.insert("session".to_owned(), Data::from(session));
            }
            if let Some(chief) = chief.filter(|chief| chief.key == m.id) {
                fields.insert("phase".to_owned(), Data::from(chief.phase.wire()));
                fields.insert("busy".to_owned(), Data::Bool(chief.busy));
            }
            (m.id.clone(), Data::Map(fields))
        })
        .collect()
}

/// The name card that attn opens to make a bot, whose field is the screen's own.
pub(super) fn bot_maker(making: Option<&crate::sidebar::bots::MakeBox>) -> BTreeMap<String, Data> {
    let mut maker = BTreeMap::from([
        ("open".to_owned(), Data::Bool(making.is_some())),
        (
            "busy".to_owned(),
            Data::Bool(making.is_some_and(|make| make.submitting)),
        ),
    ]);
    if let Some(why) = making.and_then(|make| make.error.as_deref()) {
        maker.insert("error".to_owned(), Data::from(why));
    }
    maker
}

pub(super) fn bots(facts: &Facts) -> BTreeMap<String, Data> {
    if !crate::sidebar::bots::enabled(facts) {
        return BTreeMap::new();
    }
    (facts.bots.iter().enumerate())
        .filter(|(_, b)| super::in_profile(facts, b.profile_id.as_str()))
        .map(|(index, b)| {
            let mut fields = BTreeMap::from([
                ("id".to_owned(), Data::from(b.id.as_str())),
                ("profile_id".to_owned(), Data::from(b.profile_id.as_str())),
                ("name".to_owned(), Data::from(b.name.as_str())),
                (
                    "instructions".to_owned(),
                    Data::from(b.instructions.as_str()),
                ),
                (
                    "instructions_version".to_owned(),
                    Data::Integer(b.instructions_version),
                ),
                (
                    "description_version".to_owned(),
                    Data::Integer(b.description_version),
                ),
                ("skills_version".to_owned(), Data::Integer(b.skills_version)),
                ("memory_version".to_owned(), Data::Integer(b.memory_version)),
                ("folder".to_owned(), Data::from(b.folder.as_str())),
                ("session_id".to_owned(), Data::from(b.session_id.as_str())),
                ("index".to_owned(), Data::Integer(index as i64)),
                (
                    "running".to_owned(),
                    Data::Integer(crate::sidebar::bots::running_for(facts, b) as i64),
                ),
                (
                    "open_asks".to_owned(),
                    Data::Integer(crate::sidebar::bots::asks_brought(facts, b).len() as i64),
                ),
            ]);
            if let Some(description) = b.description.as_deref().filter(|d| !d.is_empty()) {
                fields.insert("description".to_owned(), Data::from(description));
            }
            if let Some(last_line) = b.last_line.as_deref().filter(|l| !l.is_empty()) {
                fields.insert("last_line".to_owned(), Data::from(last_line));
            }
            if let Some(at) = b.last_line_at.as_deref() {
                fields.insert("last_line_at".to_owned(), Data::from(at));
            }
            if let Some(unread) = b.unread {
                fields.insert("unread".to_owned(), Data::Integer(unread));
            }
            if let Some(versions) = facts.bot_versions.get(&b.id) {
                let versions = serde_json::json!(versions);
                fields.insert("versions".to_owned(), crate::scripts::data_of(&versions));
            }
            if let Some(memory) = facts.bot_memory.get(&b.id) {
                let memory = serde_json::json!(memory);
                fields.insert("memory".to_owned(), crate::scripts::data_of(&memory));
            }
            if let Some(skills) = facts.bot_skills.shown.get(&b.id) {
                let skills = serde_json::json!(skills);
                fields.insert("skills".to_owned(), crate::scripts::data_of(&skills));
            }
            let changes: BTreeMap<String, Data> = (facts.bot_skills.changes.iter())
                .filter(|(change, _)| change.bot == b.id)
                .filter_map(|(of, change)| {
                    let change = crate::scripts::data_of(&serde_json::json!(change.as_ref()?));
                    Some((format!("{}/{}", of.skill, of.version), change))
                })
                .collect();
            if !changes.is_empty() {
                fields.insert("skill_changes".to_owned(), Data::Map(changes));
            }
            (b.id.clone(), Data::Map(fields))
        })
        .collect()
}

/// The exchanges between bots that the app read. An ask that is answered here leaves its exchange before the home says so.
pub(super) fn bot_exchanges(facts: &Facts) -> BTreeMap<String, Data> {
    if !crate::sidebar::bots::enabled(facts) {
        return BTreeMap::new();
    }
    let is_open = |id: &str| (facts.asks.iter()).any(|ask| ask.id == id && ask.reply.is_none());
    (facts.bot_exchanges.iter())
        .map(|(id, exchange)| {
            let mut fields = serde_json::json!(exchange);
            if !exchange.ask.as_deref().is_some_and(is_open)
                && let Some(fields) = fields.as_object_mut()
            {
                fields.remove("ask");
            }
            (id.clone(), crate::scripts::data_of(&fields))
        })
        .collect()
}

pub(super) fn automations(facts: &Facts) -> BTreeMap<String, Data> {
    (facts.automations.iter())
        .map(|(id, automation)| {
            let mut fields = serde_json::json!(automation);
            if let Some(versions) = facts.automation_versions.get(id) {
                fields["versions"] = serde_json::json!(versions);
            }
            (id.to_string(), crate::scripts::data_of(&fields))
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ChatInput {
    pub(super) agent: String,
    pub(super) host: String,
    pub(super) on_desktop: bool,
    pub(super) state_revision: u64,
}

pub(super) fn chat_inputs(facts: &Facts) -> BTreeMap<String, ChatInput> {
    let placed: std::collections::HashSet<&str> = (facts.desktops.iter())
        .filter(|d| super::in_profile(facts, d.profile_id.as_str()))
        .flat_map(|d| d.panes.iter())
        .filter(|p| p.is_chat())
        .map(|p| p.session_id.as_str())
        .collect();
    (facts.sessions.iter())
        .filter(|s| {
            super::in_profile(facts, s.profile_id.as_str())
                && (s.kind == attn_protocol::SessionKind::Chat
                    || facts.chats.contains_key(s.id.as_str()))
        })
        .map(|s| {
            let state_revision = facts
                .chats
                .get(s.id.as_str())
                .map_or(0, |chat| chat.state_revision());
            (
                s.id.as_str().to_owned(),
                ChatInput {
                    agent: s.agent.clone(),
                    host: s.host.clone().unwrap_or_default(),
                    on_desktop: placed.contains(s.id.as_str()),
                    state_revision,
                },
            )
        })
        .collect()
}

pub(super) fn chat_entry(state: &State, s: &Session) -> Data {
    let chat_state = state
        .facts
        .chats
        .get(s.id.as_str())
        .and_then(|chat| chat.state());
    let model = chat_state.and_then(|st| st.get("model"));
    let harness = model
        .and_then(|m| m.get("harness"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or(&s.agent);
    let mut fields = BTreeMap::from([("harness".to_owned(), Data::from(harness))]);
    if let Some(named) = model
        .and_then(|m| m.get("model"))
        .and_then(serde_json::Value::as_str)
        .filter(|v| !v.is_empty())
    {
        fields.insert("model".to_owned(), Data::from(named));
    }
    if let Some(effort) = model
        .and_then(|m| m.get("effort"))
        .and_then(serde_json::Value::as_str)
        .filter(|v| !v.is_empty())
    {
        fields.insert("effort".to_owned(), Data::from(effort));
    }
    let chip =
        crate::settings::route::chip_words_of(state, &crate::chat::model_target(s.id.as_str()));
    let label = chip
        .and_then(|c| c.said().model_and_effort())
        .or_else(|| chat_state.and_then(crate::chat::model_id));
    if let Some(label) = label.filter(|l| !l.is_empty()) {
        fields.insert("label".to_owned(), Data::from(label.as_str()));
    }
    if let Some(chat) = state.facts.chats.get(s.id.as_str())
        && let Some(permission) = crate::chat::permission::of(chat)
    {
        let shown = map([
            (
                "name",
                Data::from(crate::chat::permission::label(&permission.mode)),
            ),
            (
                "can_change",
                Data::from(crate::chat::permission::has_a_choice(chat)),
            ),
        ]);
        fields.insert("permission".to_owned(), shown);
    }
    Data::Map(fields)
}

/// Each chat session's current harness, model, effort and composer display label, from the same
/// source the chat's own composer reads.
pub(super) fn chats(state: &State) -> BTreeMap<String, Data> {
    let facts = &state.facts;
    (facts.sessions.iter())
        .filter(|s| {
            super::in_profile(facts, s.profile_id.as_str())
                && (s.kind == attn_protocol::SessionKind::Chat
                    || facts.chats.contains_key(s.id.as_str()))
        })
        .map(|s| (s.id.as_str().to_owned(), chat_entry(state, s)))
        .collect()
}

pub(super) fn programs(facts: &Facts) -> BTreeMap<String, Data> {
    (facts.module_programs.iter())
        .flat_map(|(module, programs)| {
            programs.iter().map(move |(program, state)| {
                (
                    format!("{module}/{program}"),
                    map([
                        ("module", Data::from(module.as_str())),
                        ("program", Data::from(program.as_str())),
                        ("state", Data::from(state.as_str())),
                    ]),
                )
            })
        })
        .collect()
}

pub(super) fn harnesses(facts: &Facts) -> BTreeMap<String, Data> {
    (facts.harnesses.iter())
        .map(|h| (h.id.clone(), map([("name", Data::from(h.name.as_str()))])))
        .collect()
}

/// Each bound action's keys as attn's menus write them, by action id.
pub(super) fn keys(keymap: &Keymap) -> BTreeMap<String, Data> {
    (Action::ALL.iter())
        .filter_map(|action| {
            let binding = keymap.binding(action)?;
            Some((
                action.id().to_owned(),
                Data::from(keymap.label(binding).as_str()),
            ))
        })
        .collect()
}

/// The automation that started each agent, itself or through the agents that delegated to it.
pub(super) fn runs(facts: &Facts, mine: &[&Session]) -> BTreeMap<String, Data> {
    let by_id: HashMap<&str, &Session> =
        facts.sessions.iter().map(|s| (s.id.as_str(), s)).collect();
    (mine.iter())
        .filter_map(|s| {
            let automation = crate::automations::runs::started_by(s, &by_id)?;
            Some((
                s.id.as_str().to_owned(),
                map([
                    (
                        "automation",
                        Data::from(automation.definition_name.as_str()),
                    ),
                    ("definition", Data::Integer(automation.definition_id)),
                    (
                        "superseded",
                        Data::Bool(automation.superseded == Some(true)),
                    ),
                ]),
            ))
        })
        .collect()
}
