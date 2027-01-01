use std::collections::{HashMap, HashSet};

use attn_client::TileKey;
use attn_protocol::go_values::SESSION_SHORT_ID_PREFIX;
use attn_protocol::{Ask, Session, session_id};

use super::{Look, Pick, Row, Status};
use crate::browser::Tab;
use crate::desktop::agent_card::{Link, name_of};
use crate::sidebar::AgentState;
use crate::sidebar::family;
use crate::sidebar::model::{self, AgentRow, Line, TileRow};
use crate::sidebar::queue::{self, Bands, Entry, Place};
use crate::sidebar::queue_view::QueueAsk;
use crate::sidebar::tab_folds::TabFolds;
use crate::{Action, State};

/// Every agent and tile that `query` finds, with a row for each tab of a browser when `each_tab`.
pub(crate) fn rows(state: &State, query: &str, each_tab: bool) -> Vec<Row> {
    let facts = &state.facts;
    let now_ms = state.window.now_ms;
    let terms: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let bands = queue::bands(facts, now_ms);
    let head = terms.is_empty().then(|| bands.first()).flatten();
    let lines = model::desktop_lines(
        facts,
        Some(&state.window.profile.garden),
        Some(&state.notebook),
        Some(&state.shared),
        &[],
        &crate::sidebar::crew::desktop_entries(state),
        &TabFolds::default(),
    );
    let automations = model::desktop_automations(facts, &[], now_ms);
    let mut list = List {
        state,
        terms: &terms,
        each_tab,
        links: links_searched(state, &terms),
        head: head.as_ref(),
        seen: HashSet::new(),
        rows: Vec::new(),
    };

    anchored(state, &bands, &mut list);
    let anchored_rows = list.rows.len();

    let settled: HashSet<&str> = bands
        .settled
        .iter()
        .map(|r| r.session.id.as_str())
        .collect();
    let by_id: HashMap<&str, &Session> =
        facts.sessions.iter().map(|s| (s.id.as_str(), s)).collect();
    let on_desktops: Vec<&Session> = lines
        .iter()
        .filter_map(|line| match line {
            Line::Agent { row, .. } => by_id.get(row.id.as_str()).copied(),
            _ => None,
        })
        .filter(|s| settled.contains(s.id.as_str()) || queue::in_automations_queue(s))
        .collect();
    let automation_runs = automations
        .active
        .iter()
        .chain(&automations.finished)
        .filter_map(|run| by_id.get(run.row.id.as_str()).copied())
        .filter(|s| settled.contains(s.id.as_str()) || queue::in_automations_queue(s));
    let hidden = bands
        .settled
        .iter()
        .filter(|r| r.desktop.is_none())
        .map(|r| r.session);
    for place in bands.places() {
        match place {
            Place::Agent(row) => list.agent(row.session),
            Place::Ask(ask) => list.ask(ask),
        }
    }
    for session in on_desktops.into_iter().chain(automation_runs).chain(hidden) {
        list.agent(session);
    }
    for session in bands.snoozed.iter().map(|r| r.session) {
        list.agent(session);
    }
    for line in &lines {
        if let Line::Tile(tile) = line {
            list.tile(tile);
        }
    }

    let mut rows = list.rows;
    if anchored_rows > 0 && rows.len() > anchored_rows {
        rows.insert(
            anchored_rows,
            Row {
                key: "divider".into(),
                label: String::new(),
                look: Look::Divider,
                pick: None,
            },
        );
    }
    rows
}

fn anchored(state: &State, bands: &Bands<'_>, list: &mut List<'_>) {
    if crate::sidebar::bots::enabled(&state.facts) {
        for bot in state.facts.bots.iter() {
            if let Some(session) = state.facts.sessions.iter().find(|s| s.id == bot.session_id) {
                list.agent(session);
            }
        }
    }
    let chief = crate::chief::view(state);
    if let Some(row) = &bands.chief {
        list.agent(row.session);
    } else if let Some(chief) = &chief {
        list.member(&chief.key, &chief.name, Some(chief.agent.is_none()), None);
    }
    let roster = crate::crew::members(state);
    let mut members: Vec<String> = roster
        .iter()
        .map(|m| m.id.clone())
        .chain(
            bands
                .crew
                .iter()
                .map(|r| r.session.crew_member.clone().unwrap_or_default()),
        )
        .collect();
    members.sort();
    members.dedup();
    for member in members {
        if chief.as_ref().is_some_and(|c| c.key == member) {
            continue;
        }
        let live: Vec<&Session> = bands
            .crew
            .iter()
            .filter(|r| r.session.crew_member.as_deref().unwrap_or_default() == member)
            .map(|r| r.session)
            .collect();
        if live.is_empty() {
            let known = roster.iter().find(|m| m.id == member);
            let name = known.map_or_else(|| member.clone(), |m| m.name.clone());
            let desk = known
                .and_then(|m| m.launch_desktop.as_ref())
                .and_then(|d| d.label.clone());
            list.member(&member, &name, None, desk);
        }
        for session in live {
            list.agent(session);
        }
    }
}

pub(crate) fn run_rows(state: &State) -> Vec<Row> {
    let groups = crate::automations::runs::on_desktops(&state.facts, state.window.now_ms);
    let next = crate::automations::runs::oldest_owed(&state.facts, state.window.now_ms)
        .map(|run| run.id.clone());
    let mut list = List {
        state,
        terms: &[],
        each_tab: false,
        links: HashMap::new(),
        head: None,
        seen: HashSet::new(),
        rows: Vec::new(),
    };
    let plural = |n: usize, noun: &str| format!("{n} {noun}{}", if n == 1 { "" } else { "s" });
    for group in &groups {
        let asking = group.needing_you.len();
        let mut detail = String::new();
        if asking > 0 {
            detail.push_str(&format!("{asking} need you · "));
        }
        detail.push_str(&plural(group.runs.len(), "run"));
        list.rows.push(Row {
            key: format!("group:{}", group.id),
            label: group.name.clone(),
            look: Look::Choice {
                detail,
                chosen: None,
            },
            pick: None,
        });
        for run in &group.runs {
            list.agent(run);
            if next.as_ref() == Some(&run.id)
                && let Some(Row {
                    look: Look::Agent { tag, .. },
                    ..
                }) = list.rows.last_mut()
            {
                *tag = super::label_of(state, &Action::SessionNextRun);
            }
        }
    }
    list.rows
}

fn links_searched<'a>(state: &'a State, terms: &[String]) -> HashMap<&'a str, Link<'a>> {
    match !terms.is_empty() && queue::one_picker(&state.facts) {
        true => family::links(&state.facts),
        false => HashMap::new(),
    }
}

const SHORTEST_ID_QUERY: usize = 4;

struct List<'a> {
    state: &'a State,
    terms: &'a [String],
    each_tab: bool,
    /// The agents whose names find those under them.
    links: HashMap<&'a str, Link<'a>>,
    head: Option<&'a Entry>,
    seen: HashSet<attn_protocol::SessionID>,
    rows: Vec<Row>,
}

impl List<'_> {
    fn matches(&self, texts: &[&str]) -> bool {
        let haystack = texts.join(" ").to_lowercase();
        self.terms.iter().all(|t| haystack.contains(t.as_str()))
    }

    fn names(&self, id: &str) -> bool {
        let [word] = self.terms else { return false };
        let short = session_id::short(id);
        let body = short.strip_prefix(SESSION_SHORT_ID_PREFIX);
        word.len() >= SHORTEST_ID_QUERY
            && [Some(id), Some(&*short), body]
                .into_iter()
                .flatten()
                .any(|form| form.starts_with(word.as_str()))
    }

    fn agent(&mut self, session: &Session) {
        if !self.seen.insert(session.id.clone()) {
            return;
        }
        let name = model::display_name(session, &self.state.facts.harnesses);
        let automation = session
            .automation
            .as_ref()
            .map(|a| a.definition_name.as_str())
            .unwrap_or_default();
        let crew = session.crew_member.as_deref().unwrap_or_default();
        let chain = self.said_of_its_chain(session);
        if !self.names(session.id.as_str()) && !self.matches(&[&name, crew, automation, &chain]) {
            return;
        }
        let state = self.state;
        let now_ms = state.window.now_ms;
        let snoozed = queue::is_snoozed(session.turn_snoozed_until.as_deref(), now_ms);
        let waits = !snoozed
            && (session.turn_owed == Some(true)
                || queue::asks_since(&state.facts, session).is_some());
        let desktop = state
            .facts
            .desktops
            .iter()
            .find(|d| d.panes.iter().any(|p| p.session_id == session.id.as_str()));
        let tag = self.head_tag(&Entry::Agent(session.id.clone()));
        self.rows.push(Row {
            key: format!("agent:{}", session.id),
            label: name,
            look: Look::Agent {
                agent: Box::new(AgentRow::of(session, &state.facts, false)),
                role: session.delegation_role.clone(),
                crew: !crew.is_empty() && session.chief_of_staff != Some(true),
                status: status(
                    session,
                    crate::sidebar::bots::shown_state(&state.facts, session),
                    snoozed,
                    crate::outpost::offline(session, &state.facts),
                ),
                bot: crate::sidebar::bots::face(&state.facts, session),
                slot: desktop.map_or_else(|| "—".to_owned(), |d| slot(state, d.shortcut_slot)),
                age: if waits {
                    queue::turn_age(queue::needs_since(&state.facts, session), now_ms)
                } else {
                    String::new()
                },
                tag,
            },
            pick: Some(Pick::Open(Action::OpenAgent {
                session: session.id.clone(),
            })),
        });
    }

    fn said_of_its_chain(&self, session: &Session) -> String {
        let chain = family::chain(session.id.as_str(), &self.links);
        let role = chain.last().and_then(|own| own.role());
        (chain.iter().map(|link| name_of(*link, &self.state.facts)))
            .chain(role.map(|role| role.name.clone()))
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn head_tag(&self, entry: &Entry) -> Option<String> {
        (self.head == Some(entry))
            .then(|| super::label_of(self.state, &Action::SessionJumpToWaiting))
            .flatten()
    }

    fn ask(&mut self, ask: &Ask) {
        let row = QueueAsk::of(ask, self.state.window.now_ms);
        if !self.matches(&[&row.subject, &row.left]) {
            return;
        }
        self.rows.push(Row {
            key: format!("ask:{}", row.id),
            label: row.subject,
            look: Look::Ask {
                left: row.left,
                age: row.age,
                tag: self.head_tag(&Entry::Ask(row.id.clone())),
            },
            pick: Some(Pick::Open(Action::ShowAsks { ask: Some(row.id) })),
        });
    }

    fn member(&mut self, member: &str, name: &str, chief: Option<bool>, desk: Option<String>) {
        let words = if chief.is_some() { "chief" } else { "" };
        if !self.matches(&[member, name, words]) {
            return;
        }
        let unconfigured = chief == Some(true);
        let action = match chief {
            Some(true) => Action::OpenChiefSetup,
            Some(false) => Action::StartChief,
            None => Action::StartCrewMember {
                member: member.to_owned(),
            },
        };
        self.rows.push(Row {
            key: format!("member:{member}"),
            label: name.to_owned(),
            look: Look::Member {
                chief: chief.is_some(),
                unconfigured,
                desk,
            },
            pick: Some(Pick::Open(action)),
        });
    }

    fn tile(&mut self, tile: &TileRow) {
        if self.each_tab && tile.kind == crate::browser::KIND {
            let page = TileKey {
                desktop: tile.desktop.clone(),
                tile: tile.id.clone(),
            };
            let tabs = crate::browser::pages_in(self.state, &page);
            if !tabs.is_empty() {
                return self.tabs(tile, &page, &tabs);
            }
        }
        if !self.matches(&[&tile.title, tile.word()]) {
            return;
        }
        self.rows.push(Row {
            key: format!("tile:{}:{}", tile.desktop, tile.id),
            label: tile.title.clone(),
            look: self.tile_look(tile, None),
            pick: Some(Pick::Open(Action::OpenTile {
                desktop: tile.desktop.clone(),
                tile: tile.id.clone(),
            })),
        });
    }

    fn tabs(&mut self, tile: &TileRow, page: &TileKey, tabs: &[Tab]) {
        for (index, tab) in tabs.iter().enumerate() {
            if !self.matches(&[&tab.name, &tab.title, &tab.url, tile.word()]) {
                continue;
            }
            let site = model::web_site(&tab.url);
            let mut said = [&tab.name, tab.title.trim(), &site]
                .into_iter()
                .filter(|said| !said.is_empty())
                .map(str::to_owned);
            let row = format!("tile:{}:{}", tile.desktop, tile.id);
            self.rows.push(Row {
                key: match tabs.len() {
                    1 => row,
                    _ => format!("{row}:{}", tab.id),
                },
                label: said.next().unwrap_or_else(|| tab.url.clone()),
                look: self.tile_look(tile, said.next()),
                pick: Some(Pick::Tab {
                    page: page.clone(),
                    id: tab.id.clone(),
                    index,
                }),
            });
        }
    }

    fn tile_look(&self, tile: &TileRow, detail: Option<String>) -> Look {
        let desktop = (self.state.facts.desktops.iter()).find(|d| d.id == tile.desktop);
        Look::Tile {
            icon: tile.icon(),
            word: tile.word(),
            detail,
            slot: desktop.map_or_else(|| "—".to_owned(), |d| slot(self.state, d.shortcut_slot)),
        }
    }
}

fn status(session: &Session, shown: AgentState, snoozed: bool, offline: bool) -> Status {
    if offline {
        Status::Unreachable
    } else if session.chief_of_staff == Some(true) {
        Status::Chief
    } else if snoozed {
        Status::Snoozed
    } else if session.turn_owed == Some(true) {
        if session.state == attn_protocol::SessionState::PendingApproval {
            Status::Approval
        } else {
            Status::Waiting
        }
    } else if matches!(
        session.state,
        attn_protocol::SessionState::Working | attn_protocol::SessionState::Launching
    ) {
        Status::Working
    } else if session.state == attn_protocol::SessionState::Idle
        && shown == AgentState::WaitingInput
    {
        Status::Waiting
    } else {
        Status::Idle
    }
}

fn slot(state: &State, shortcut_slot: Option<i64>) -> String {
    shortcut_slot
        .and_then(Action::desktop_select)
        .and_then(|a| super::label_of(state, &a))
        .unwrap_or_else(|| "·".to_owned())
}
