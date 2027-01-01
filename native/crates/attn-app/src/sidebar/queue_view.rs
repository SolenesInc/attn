use std::collections::HashSet;

use attn_ui::Tokens;
use attn_ui::blocks::{self, AgentLead, Inline};
use attn_ui::system::{
    self, GroupHead, IconSize, ListRow, PillFace, PillLook, PillWears, TextInput, TreeLines, Type,
    words,
};
use rune::{El, ScrollSpec, Tx, col, memo, row};
use rune_kit::ScrollBar;

use super::family::{self, Member, Resting};
use super::model::{AgentRow, AgentState, display_name, ordered_desktops};
use super::queue::{self, Bands, Entry, Place, QueueRow};
use super::roles::{self, Section, Sections};
use super::{ROWS_BUILT, home_row, lead, open_agent};
use crate::State;
use crate::action::Action;
use crate::asks::OpenAsks;
use crate::desktop::chain::Dispatchers;
use crate::desktop::header_pop::{Marked, Shown};
use crate::desktop::role_icon::Mark;

pub(crate) const FILTER_FIELD: &str = "queue.filter.field";
pub(crate) const LIST: &str = "sidebar.queue";
const RUNS: &str = "queue.runs";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Band {
    Turn,
    Working,
    Snoozed,
    Run,
}

impl Band {
    fn prefix(self) -> &'static str {
        match self {
            Band::Turn => "queue-turn",
            Band::Working => "queue-settled",
            Band::Snoozed => "queue-snoozed",
            Band::Run => "queue-run",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct QueueAgent {
    pub band: Band,
    pub agent: AgentRow,
    pub slot: String,
    pub desktop_title: String,
    pub age: String,
    pub snoozed_until: String,
    pub settle: bool,
    pub snooze: bool,
    pub unsnooze: bool,
    pub strong: bool,
    pub subtitle: String,
    pub stands: Option<Stands>,
}

/// Where a row stands in the queue's tree.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Stands {
    level: usize,
    depth: u8,
    lines: TreeLines,
}

impl QueueAgent {
    pub(crate) fn key(&self) -> String {
        format!("{}.{}", self.band.prefix(), self.agent.id)
    }
}

/// A thin line of the queue's tree, for agents that wait for nothing and have one below them that
/// does.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Above {
    agent: String,
    name: String,
    said: String,
    run: Vec<attn_protocol::SessionID>,
    open: bool,
}

impl Above {
    fn of(resting: &Resting<'_>, facts: &attn_client::Facts, now_ms: i64) -> Above {
        Above {
            agent: resting.agent.id().to_owned(),
            name: crate::desktop::agent_card::name_of(resting.agent, facts),
            said: resting.said(facts, now_ms),
            run: (resting.run.iter())
                .map(|id| attn_protocol::SessionID::new(*id))
                .collect(),
            open: resting.open,
        }
    }

    fn opens(&self) -> Opens {
        match self.run.len() {
            1 => Opens::Entry(Entry::Agent(self.run[0].clone())),
            _ => Opens::Run(self.run.clone()),
        }
    }

    fn holds(&self, agent: &attn_protocol::SessionID) -> bool {
        match self.open {
            true => self.agent == agent.as_str(),
            false => self.run.contains(agent),
        }
    }
}

/// An ask with no agent left, in the queue's list.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct QueueAsk {
    pub id: String,
    pub subject: String,
    pub left: String,
    pub age: String,
}

impl QueueAsk {
    pub(crate) fn of(ask: &attn_protocol::Ask, now_ms: i64) -> QueueAsk {
        QueueAsk {
            id: ask.id.clone(),
            subject: crate::asks::inline::Line::plain(&ask.subject),
            left: crate::asks::left_line(ask),
            age: queue::turn_age(Some(&ask.created_at), now_ms),
        }
    }
}

#[derive(Clone, Debug)]
enum QueueTurn {
    Agent(Box<QueueAgent>),
    Ask(QueueAsk),
    Above(Above, Stands),
}

impl QueueTurn {
    fn key(&self) -> String {
        match self {
            QueueTurn::Agent(agent) => agent.key(),
            QueueTurn::Ask(ask) => format!("queue-ask.{}", ask.id),
            QueueTurn::Above(above, _) => format!("queue-above.{}", above.agent),
        }
    }

    fn entry(&self) -> Option<Entry> {
        match self.opens() {
            Opens::Entry(entry) => Some(entry),
            Opens::Run(_) => None,
        }
    }

    fn opens(&self) -> Opens {
        match self {
            QueueTurn::Agent(agent) => Opens::Entry(Entry::Agent(agent.agent.id.clone())),
            QueueTurn::Ask(ask) => Opens::Entry(Entry::Ask(ask.id.clone())),
            QueueTurn::Above(above, _) => above.opens(),
        }
    }

    fn waits(&self) -> bool {
        !matches!(self, QueueTurn::Above(..))
    }

    fn reachable(&self) -> bool {
        match self {
            QueueTurn::Above(..) => false,
            QueueTurn::Agent(agent) => !agent.agent.offline,
            QueueTurn::Ask(_) => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct QueueLine {
    pub key: String,
    pub opens: Opens,
}

/// What a press of a line of the list opens.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Opens {
    Entry(Entry),
    /// A run of agents that wait for nothing, the first one first, which opens in place.
    Run(Vec<attn_protocol::SessionID>),
}

impl Opens {
    pub(crate) fn holds(&self, agent: &attn_protocol::SessionID) -> bool {
        match self {
            Opens::Entry(Entry::Agent(own)) => own == agent,
            Opens::Entry(Entry::Ask(_)) => false,
            Opens::Run(run) => run.contains(agent),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct QueueAutomations {
    pub active: Vec<QueueAgent>,
    pub finished: Vec<QueueAgent>,
    pub needing: usize,
}

impl QueueAutomations {
    fn is_empty(&self) -> bool {
        self.active.is_empty() && self.finished.is_empty() && self.needing == 0
    }
}

pub(crate) fn automations(state: &State) -> QueueAutomations {
    let on_screen = crate::desktop::on_screen_sessions(state);
    queue_automations(state, &on_screen, state.window.now_ms)
}

fn queue_automations(
    state: &State,
    on_screen: &[attn_protocol::SessionID],
    now_ms: i64,
) -> QueueAutomations {
    let groups = crate::automations::runs::on_desktops(&state.facts, now_ms);
    if groups.is_empty() {
        return QueueAutomations::default();
    }
    let places = queue::Places::of(&state.facts);
    let needing: usize = groups.iter().map(|g| g.needing_you.len()).sum();
    let mut seen: HashSet<&str> = HashSet::new();
    let open_asks = OpenAsks::of(&state.facts);
    let dispatchers = Dispatchers::of(&state.facts);
    let mut active: Vec<(u8, Option<&str>, QueueAgent)> = Vec::new();
    let mut finished: Vec<(&str, QueueAgent)> = Vec::new();

    for group in &groups {
        for run in &group.runs {
            if !seen.insert(run.id.as_str()) {
                continue;
            }
            let desktop = places.desktop_of.get(run.id.as_str()).copied();
            let qrow = QueueRow {
                session: run,
                desktop,
                desktop_title: String::new(),
                offline: crate::outpost::offline(run, &state.facts),
                since: run.turn_opened_at.as_deref(),
            };
            let qa = *agent(
                state,
                &open_asks,
                &dispatchers,
                on_screen,
                Band::Run,
                &qrow,
                now_ms,
            );
            let needs = crate::automations::runs::needs_you(run, &state.facts, now_ms);
            let snoozed = queue::is_snoozed(run.turn_snoozed_until.as_deref(), now_ms);
            let wants_attention = needs || (!snoozed && qa.agent.asks > 0);
            let live = matches!(
                qa.agent.state,
                AgentState::Launching
                    | AgentState::Working
                    | AgentState::Scheduled
                    | AgentState::Recoverable
            );
            let keep_offline_row = qa.agent.offline && qa.agent.owed;
            if wants_attention {
                active.push((0, run.turn_opened_at.as_deref(), qa));
            } else if live || keep_offline_row {
                active.push((1, None, qa));
            } else if qa.agent.selected || on_screen.contains(&run.id) {
                active.push((2, None, qa));
            } else {
                finished.push((run.state_since.as_str(), qa));
            }
        }
    }

    active.sort_by_key(|(phase, opened_at, _)| {
        (
            *phase,
            crate::automations::runs::turn_opened_order(*opened_at),
        )
    });
    finished.sort_by(|a, b| b.0.cmp(a.0).then_with(|| a.1.agent.id.cmp(&b.1.agent.id)));

    QueueAutomations {
        active: active.into_iter().map(|(_, _, qa)| qa).collect(),
        finished: finished.into_iter().map(|(_, qa)| qa).collect(),
        needing,
    }
}

struct RoleGroup {
    section: Section,
    folded: bool,
    agents: Vec<QueueAgent>,
}

impl RoleGroup {
    fn shown(&self) -> &[QueueAgent] {
        if self.folded { &[] } else { &self.agents }
    }
}

struct RoleChips {
    total: usize,
    roles: Vec<(Section, usize)>,
    chosen: Sections,
}

impl RoleChips {
    fn of<'r>(
        profile: &str,
        rows: impl Iterator<Item = &'r QueueRow<'r>>,
        asks: usize,
    ) -> RoleChips {
        let held: Vec<Section> = rows.map(|row| Section::of(row.session)).collect();
        let roles: Vec<(Section, usize)> = Section::ALL
            .into_iter()
            .map(|section| (section, held.iter().filter(|s| **s == section).count()))
            .filter(|(_, n)| *n > 0)
            .collect();
        let present = Sections::from_iter(roles.iter().map(|(s, _)| *s));
        let chosen = roles::chosen(profile).normalized(present);
        RoleChips {
            total: held.len() + asks,
            roles,
            chosen,
        }
    }

    fn present(&self) -> Sections {
        Sections::from_iter(self.roles.iter().map(|(s, _)| *s))
    }

    fn shown(&self) -> bool {
        self.roles.len() > 1
    }

    fn keeps(&self, row: &QueueRow<'_>) -> bool {
        self.chosen.is_empty() || self.chosen.has(Section::of(row.session))
    }
}

struct QueueSections {
    chips: RoleChips,
    waiting: usize,
    unreachable: usize,
    turns: Vec<QueueTurn>,
    folds: Option<bool>,
    more: usize,
    counts_summary: String,
    groups: Vec<RoleGroup>,
    automations: QueueAutomations,
}

fn sections(state: &State, bands: &Bands<'_>) -> QueueSections {
    let now_ms = state.window.now_ms;
    let window = &state.window;
    let on_screen = crate::desktop::on_screen_sessions(state);
    let listed: HashSet<&str> = bands
        .turns
        .iter()
        .chain(&bands.settled)
        .chain(&bands.snoozed)
        .map(|r| r.session.id.as_str())
        .collect();
    let (crew_snoozed, crew_working): (Vec<&QueueRow<'_>>, Vec<&QueueRow<'_>>) = bands
        .crew
        .iter()
        .filter(|r| !listed.contains(r.session.id.as_str()))
        .partition(|r| queue::is_snoozed(r.session.turn_snoozed_until.as_deref(), now_ms));
    let all_working: Vec<&QueueRow<'_>> = bands.settled.iter().chain(crew_working).collect();
    let all_snoozed: Vec<&QueueRow<'_>> = bands.snoozed.iter().chain(crew_snoozed).collect();
    let chips = RoleChips::of(
        &state.facts.profiles.selected,
        bands
            .turns
            .iter()
            .chain(all_working.iter().copied())
            .chain(all_snoozed.iter().copied()),
        bands.asks.len(),
    );
    let in_role = |r: &&QueueRow<'_>| chips.keeps(r);
    let mut shown_turns = bands.places();
    shown_turns.retain(|place| match place {
        Place::Agent(row) => in_role(row),
        Place::Ask(_) => chips.chosen.is_empty(),
    });
    let open_asks = OpenAsks::of(&state.facts);
    let dispatchers = Dispatchers::of(&state.facts);
    let tree = match queue::holds_asks(&state.facts) {
        true => family::tree(&shown_turns, &window.open_runs, &state.facts),
        false => Vec::new(),
    };
    let folds = (tree.iter().any(|branch| branch.level > 0)).then(|| queue::folded(&state.facts));
    let turn = |place: Place<'_, '_>| match place {
        Place::Agent(row) => QueueTurn::Agent(agent(
            state,
            &open_asks,
            &dispatchers,
            &on_screen,
            Band::Turn,
            row,
            now_ms,
        )),
        Place::Ask(ask) => QueueTurn::Ask(QueueAsk::of(ask, now_ms)),
    };
    let turns: Vec<QueueTurn> = if !tree.is_empty() && !queue::folded(&state.facts) {
        (tree.into_iter())
            .map(|branch| {
                let stands = Stands {
                    level: branch.level,
                    depth: u8::try_from(branch.depth).unwrap_or(u8::MAX),
                    lines: branch.lines,
                };
                match branch.member {
                    Member::Rests(resting) => {
                        QueueTurn::Above(Above::of(&resting, &state.facts, now_ms), stands)
                    }
                    Member::Waits(place) => match turn(place) {
                        QueueTurn::Agent(mut agent) => {
                            agent.subtitle = (branch.from.as_deref())
                                .map_or_else(String::new, |from| format!("from {from}"));
                            agent.stands = Some(stands);
                            QueueTurn::Agent(agent)
                        }
                        ask => ask,
                    },
                }
            })
            .collect()
    } else {
        shown_turns.into_iter().map(turn).collect()
    };
    let above: HashSet<&str> = (turns.iter())
        .filter_map(|turn| match turn {
            QueueTurn::Above(above, _) => Some(above.run.iter().map(|id| id.as_str())),
            QueueTurn::Agent(_) | QueueTurn::Ask(_) => None,
        })
        .flatten()
        .collect();
    let elsewhere = |row: &&QueueRow<'_>| !above.contains(row.session.id.as_str());
    let waiting = turns.iter().filter(|turn| turn.reachable()).count();
    let unreachable = turns.iter().filter(|turn| turn.waits()).count() - waiting;
    let all_working: Vec<&QueueRow<'_>> =
        (all_working.into_iter().filter(in_role).filter(elsewhere)).collect();
    let all_snoozed: Vec<&QueueRow<'_>> =
        (all_snoozed.into_iter().filter(in_role).filter(elsewhere)).collect();
    let more = all_working.len() + all_snoozed.len();
    let counts_summary = [
        (all_working.len(), "working"),
        (all_snoozed.len(), "snoozed"),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, label)| format!("{n} {label}"))
    .collect::<Vec<_>>()
    .join(" · ");

    let groups = if window.agent_list_open {
        let filter = window.agent_filter.text.to_lowercase();
        let holds_filter = |text: &str| text.to_lowercase().contains(&filter);
        let seeds_by_slug: HashSet<&str> = crate::garden::seeds(state)
            .iter()
            .filter(|seed| !filter.is_empty() && holds_filter(&seed.step_slug))
            .map(|seed| seed.id.as_str())
            .collect();
        let matches = |r: &&QueueRow<'_>| {
            filter.is_empty()
                || holds_filter(&display_name(r.session, &state.facts.harnesses))
                || (r.session.seed_id.as_deref())
                    .is_some_and(|id| holds_filter(id) || seeds_by_slug.contains(id))
        };
        let working = all_working
            .into_iter()
            .filter(matches)
            .map(|row| (row, Band::Working));
        let snoozed = all_snoozed
            .into_iter()
            .filter(matches)
            .map(|row| (row, Band::Snoozed));
        let folded = roles::folded();
        Section::ALL
            .into_iter()
            .map(|section| RoleGroup {
                section,
                folded: folded.has(section),
                agents: working
                    .clone()
                    .chain(snoozed.clone())
                    .filter(|(row, _)| Section::of(row.session) == section)
                    .map(|(row, band)| {
                        *agent(
                            state,
                            &open_asks,
                            &dispatchers,
                            &on_screen,
                            band,
                            row,
                            now_ms,
                        )
                    })
                    .collect(),
            })
            .filter(|group| !group.agents.is_empty())
            .collect()
    } else {
        Vec::new()
    };

    let automations = queue_automations(state, &on_screen, now_ms);
    QueueSections {
        chips,
        waiting,
        unreachable,
        turns,
        folds,
        more,
        counts_summary,
        groups,
        automations,
    }
}

fn section_lines(sections: &QueueSections, finished_open: bool) -> Vec<QueueLine> {
    let to_line = |a: &QueueAgent| QueueLine {
        key: a.key(),
        opens: Opens::Entry(Entry::Agent(a.agent.id.clone())),
    };
    let turns = sections.turns.iter().map(|turn| QueueLine {
        key: turn.key(),
        opens: turn.opens(),
    });
    let agents = (sections.groups.iter().flat_map(RoleGroup::shown))
        .chain(&sections.automations.active)
        .chain(
            finished_open
                .then_some(sections.automations.finished.iter())
                .into_iter()
                .flatten(),
        );
    turns.chain(agents.map(to_line)).collect()
}

pub(crate) fn rows(state: &State) -> Vec<QueueLine> {
    let bands = queue::bands(&state.facts, state.window.now_ms);
    let data = sections(state, &bands);
    section_lines(&data, state.window.automations_finished_open)
}

pub(crate) fn reached(rows: &[QueueLine], cursor: &QueueLine) -> Option<usize> {
    rows.iter()
        .position(|row| row.key == cursor.key)
        .or_else(|| rows.iter().position(|row| row.opens == cursor.opens))
}

fn slot_of(state: &State, desktop: Option<&str>) -> String {
    let Some(desktop) = desktop else {
        return String::new();
    };
    ordered_desktops(&state.facts.desktops)
        .into_iter()
        .find(|d| d.id == desktop)
        .and_then(|d| d.shortcut_slot.filter(|s| *s > 0))
        .map_or_else(|| "·".to_owned(), |slot| slot.to_string())
}

fn agent(
    state: &State,
    open_asks: &OpenAsks,
    dispatchers: &Dispatchers,
    on_screen: &[attn_protocol::SessionID],
    band: Band,
    row: &QueueRow<'_>,
    now_ms: i64,
) -> Box<QueueAgent> {
    let session = row.session;
    let actions = queue::actions(&state.facts, session, now_ms);
    Box::new(QueueAgent {
        band,
        agent: {
            let row = AgentRow::of(
                session,
                &state.facts,
                state.window.on_screen(&state.facts).as_ref() == Some(&session.id),
            )
            .asking(open_asks, session)
            .chained(dispatchers, session);
            if on_screen.contains(&session.id) {
                row
            } else {
                row.off_screen(session)
            }
        },
        slot: slot_of(state, row.desktop),
        desktop_title: row.desktop_title.clone(),
        age: if band == Band::Turn {
            queue::turn_age(row.since, now_ms)
        } else {
            String::new()
        },
        snoozed_until: if band == Band::Snoozed {
            queue::wake_time_short(session.turn_snoozed_until.as_deref(), now_ms)
        } else {
            String::new()
        },
        settle: matches!(band, Band::Turn | Band::Run) && actions.settle,
        snooze: matches!(band, Band::Turn | Band::Working) && actions.snooze,
        unsnooze: band == Band::Snoozed && !row.offline,
        strong: band == Band::Turn && queue::holds_asks(&state.facts),
        subtitle: String::new(),
        stands: None,
    })
}

pub(crate) fn view(state: &State, t: &Tokens) -> El {
    let facts = &state.facts;
    let window = &state.window;
    let marked = Marked::of(state);
    let logos_on = super::logos(state);
    let mut countdowns: Vec<(attn_protocol::SessionID, String)> = window
        .countdowns
        .iter()
        .map(|(id, c)| (id.clone(), c.fires_at.clone()))
        .collect();
    countdowns.sort();
    let reads = (
        (
            std::sync::Arc::as_ptr(&facts.sessions) as usize,
            std::sync::Arc::as_ptr(&facts.desktops) as usize,
            std::sync::Arc::as_ptr(&facts.profiles) as usize,
            std::sync::Arc::as_ptr(&facts.settings) as usize,
            std::sync::Arc::as_ptr(&facts.asks) as usize,
            std::sync::Arc::as_ptr(&facts.automations) as usize,
            std::sync::Arc::as_ptr(&facts.queue_order) as usize,
        ),
        (
            std::sync::Arc::as_ptr(&facts.garden) as usize,
            std::sync::Arc::as_ptr(&facts.outposts) as usize,
            std::sync::Arc::as_ptr(&facts.crew) as usize,
            std::sync::Arc::as_ptr(&facts.bots) as usize,
            super::bots::enabled(facts),
            window.profile.bots.reads(window.profile.generation),
            std::sync::Arc::as_ptr(&facts.harnesses) as usize,
            std::sync::Arc::as_ptr(&state.keymap) as usize,
            logos_on,
            state.logos.revision(),
            window.crew_rows.armed(),
            crate::chief::view(state),
        ),
        (
            crate::home::shown(state),
            window.agent_list_open,
            window.automations_finished_open,
            window.open_runs.clone(),
            roles::folded(),
            roles::chosen(&facts.profiles.selected),
        ),
        (
            &window.agent_filter,
            window.queue_cursor.clone(),
            countdowns,
        ),
        window.now_ms,
        (crate::desktop::on_screen_sessions(state), marked.clone()),
        super::width::of(state).to_bits(),
        window.desk.drag.as_ref().and_then(|d| d.desktop_marks()),
        (
            *t,
            facts.notifications.unread_critical,
            facts.notifications.critical_title.clone(),
        ),
    );
    let islands = crate::desktop::shows_islands(state);
    memo("sidebar", (reads, islands), || {
        let active_session = state.window.on_screen(facts);
        let bots_section = super::bots::section(state, active_session.as_ref(), t);
        let has_bots = bots_section.is_some();
        let crew_entries = super::crew::desktop_entries(state);
        let has_crew = !crew_entries.is_empty();
        let bands = queue::bands(facts, window.now_ms);
        let data = sections(state, &bands);
        let rows = section_lines(&data, window.automations_finished_open);
        let cursor: Option<String> = window
            .queue_cursor
            .as_ref()
            .and_then(|cursor| reached(&rows, cursor))
            .map(|at| rows[at].key.clone());
        let jump_keys = keys_of(state, &Action::SessionJumpToWaiting);
        let list_keys = keys_of(state, &Action::SidebarAgentList);
        let next_run_keys = keys_of(state, &Action::SessionNextRun);
        let logo_rev = if logos_on { state.logos.revision() } else { 0 };
        let t = *t;

        let row_el = |qa: &QueueAgent, in_well: bool| {
            memo_queue_row(
                state,
                qa,
                in_well,
                cursor.as_deref() == Some(qa.key().as_str()),
                marked.shown(qa.agent.id.as_str()),
                logos_on,
                logo_rev,
                &t,
            )
        };

        let head_of_role = (!data.chips.chosen.is_empty())
            .then(|| data.turns.iter().find(|turn| turn.reachable()))
            .flatten()
            .and_then(QueueTurn::entry);
        let has_owed = data.waiting > 0 || data.unreachable > 0;
        let waiting_block = if has_owed {
            ListRow::well("queue.waiting-well", true, &t)
                .child(waiting_head(
                    "queue.waiting-head".into(),
                    (data.waiting, data.unreachable),
                    jump_keys,
                    head_of_role.clone(),
                    data.folds,
                    true,
                    &t,
                ))
                .children(data.turns.iter().map(|turn| match turn {
                    QueueTurn::Agent(qa) => row_el(qa, true),
                    QueueTurn::Ask(ask) => {
                        let key = turn.key();
                        ask_row(&key, ask, cursor.as_ref() == Some(&key), &t)
                    }
                    QueueTurn::Above(above, stands) => {
                        let key = turn.key();
                        let on_screen = (active_session.as_ref()).is_some_and(|id| above.holds(id));
                        let at_cursor = cursor.as_ref() == Some(&key);
                        above_row(&key, above, stands, on_screen, at_cursor, &t)
                    }
                }))
        } else {
            waiting_head(
                "queue.waiting-head".into(),
                (0, 0),
                jump_keys,
                None,
                None,
                false,
                &t,
            )
        };

        let mut queue_children: Vec<El> = Vec::new();
        if data.chips.shown() {
            queue_children.push(role_chips(&facts.profiles.selected, &data.chips, &t));
            queue_children.push(gap("queue.chips.gap"));
        }
        queue_children.push(waiting_block);
        queue_children.push(gap("queue.agents-toggle.gap"));
        queue_children.push(agents_toggle(
            "queue.agents-toggle".into(),
            window.agent_list_open,
            data.more,
            &data.counts_summary,
            list_keys,
            &t,
        ));
        if window.agent_list_open {
            queue_children.push(
                rune::el()
                    .key("queue.filter.gap")
                    .w_full()
                    .h(ListRow::well_pad_y())
                    .a11y_hidden(),
            );
            queue_children.push(filter(state, "queue.filter".into(), &t));
            if data.groups.is_empty() {
                queue_children.push(gap("queue.empty.gap"));
                queue_children.push(ListRow::note(
                    "queue.empty.working",
                    "Nobody else.",
                    Type::Small,
                    t.text_muted,
                    None,
                    &t,
                ));
            }
            for group in &data.groups {
                queue_children.push(gap(&format!("queue.role.{}.gap", group.section.key())));
                queue_children.push(role_head(group, &t));
                queue_children.extend(group.shown().iter().map(|qa| row_el(qa, false)));
            }
        }
        if !data.automations.is_empty() {
            let finished_count = data.automations.finished.len();
            let finished_open = window.automations_finished_open;
            queue_children.push(gap("queue.runs.gap"));
            queue_children.push(runs_head(
                RUNS.into(),
                data.automations.needing,
                next_run_keys,
                &t,
            ));
            queue_children.extend(data.automations.active.iter().map(|qa| row_el(qa, false)));
            if finished_count > 0 {
                queue_children.push(super::finished_runs_toggle(
                    finished_count,
                    finished_open,
                    &t,
                ));
            }
            if finished_open {
                queue_children.extend(data.automations.finished.iter().map(|qa| row_el(qa, false)));
            }
        }

        let list = col()
            .key(LIST)
            .role("list")
            .label("Queue")
            .w_full()
            .focusable(true)
            .on_key(super::actions::list_key)
            .children(queue_children);
        let list = match cursor {
            Some(key) => list.active_descendant(key),
            None => list,
        };
        col()
            .key("sidebar")
            .role("navigation")
            .label("Sidebar")
            .w(super::width::of(state))
            .h_full()
            .fill(t.bg_panel)
            .border_sides(
                [0.0, super::line_against_tiles(islands), 0.0, 0.0],
                t.border,
            )
            .children(crate::notifications::critical_strip(
                &facts.notifications,
                &t,
            ))
            .child(home_row(
                crate::home::shown(state),
                keys_of(state, &Action::SessionGoToDashboard),
                &t,
            ))
            .child(
                ListRow::column()
                    .key("sidebar.scroll")
                    .grow(1.0)
                    .min_h(0.0)
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .children(bots_section)
                    .children(has_bots.then(|| gap("sidebar.rule.bots.gap")))
                    .children(has_crew.then(|| {
                        col()
                            .key("sidebar.crew.section")
                            .w_full()
                            .child(crew_rule("sidebar.rule.crew".into(), &t))
                            .child(super::crew::pill_bar(state, &crew_entries, logos_on, &t))
                    }))
                    .children(has_crew.then(|| gap("sidebar.rule.queue.gap")))
                    .child(list)
                    .scroll_bar_styled(attn_ui::scroll_bar(&t)),
            )
            .child(super::chips::desktop_strip(state, &bands, &t))
    })
}

fn gap(key: &str) -> El {
    rune::el()
        .key(key)
        .w_full()
        .h(ListRow::section_gap())
        .a11y_hidden()
}

fn memo_queue_row(
    state: &State,
    a: &QueueAgent,
    in_well: bool,
    cursor: bool,
    shown: Shown,
    logos: bool,
    logo_rev: u64,
    t: &Tokens,
) -> El {
    let key = a.key();
    let draining = state.window.countdowns.contains_key(&a.agent.id);
    memo(
        key.clone(),
        (a, in_well, draining, cursor, shown, logos, logo_rev, *t),
        || {
            ROWS_BUILT.with(|n| n.set(n.get() + 1));
            queue_row(state, &key, a, in_well, cursor, shown, logos, t)
        },
    )
}

pub(super) fn crew_rule(key: String, t: &Tokens) -> El {
    let manage = format!("{key}.manage");
    GroupHead::new(key, "Crew")
        .heading()
        .section("Crew")
        .action(
            manage,
            "manage",
            "Manage crew",
            |state: &mut State, tx: &mut Tx| crate::crew::open(state, None, tx),
        )
        .build(t)
}

fn role_chips(profile: &str, chips: &RoleChips, t: &Tokens) -> El {
    let present = chips.present();
    let all = role_chip(
        profile,
        "queue.chip.all",
        "All",
        chips.total,
        chips.chosen.is_empty(),
        None,
        Sections::default(),
        t,
    );
    let roles = chips.roles.iter().map(|(section, n)| {
        role_chip(
            profile,
            &format!("queue.chip.{}", section.key()),
            section.label(),
            *n,
            chips.chosen.has(*section),
            Some(*section),
            chips.chosen.toggled(*section).normalized(present),
            t,
        )
    });
    ListRow::pill_strip("queue.chips")
        .role("list")
        .label("Filter by role")
        .child(all)
        .children(roles)
}

fn role_chip(
    profile: &str,
    key: &str,
    label: &str,
    count: usize,
    lit: bool,
    section: Option<Section>,
    pressed: Sections,
    t: &Tokens,
) -> El {
    let look = if lit {
        PillLook::Current
    } else {
        PillLook::Quiet
    };
    let said = format!("{label} {count}");
    let face = PillFace {
        icon: section.map(chip_glyph),
        text: section.is_none().then(|| "All".to_owned()),
        ..PillFace::default()
    };
    let profile = profile.to_owned();
    system::face_pill(key, said.clone(), PillWears::Look(look), face, t)
        .help(said)
        .on_press(move |_: &mut State, _: &mut Tx| roles::choose(&profile, pressed))
}

fn chip_glyph(section: Section) -> attn_ui::Glyph {
    let role = |icon| Mark::Icon(icon).glyph();
    match section {
        Section::Crew => (&attn_ui::icon::CREW_SUN).into(),
        Section::Orchestrators => role("spark"),
        Section::Builders => role("code"),
        Section::Pathfinders => role("search"),
        Section::Prototypers => role("layers"),
        Section::OtherRoles => role("list"),
        Section::Sessions => (&attn_ui::icon::AGENT).into(),
    }
}

fn role_head(group: &RoleGroup, t: &Tokens) -> El {
    let label = format!("{} {}", group.section.label(), group.agents.len());
    let section = group.section;
    GroupHead::new(format!("queue.role.{}", section.key()), label.clone())
        .open(!group.folded)
        .section(label)
        .build(t)
        .on_press(move |_: &mut State, _: &mut Tx| roles::toggle_folded(section))
}

fn keys_of(state: &State, action: &Action) -> Option<String> {
    state
        .keymap
        .binding(action)
        .map(|binding| state.keymap.label(binding))
}

fn says(does: &str, keys: Option<&String>) -> String {
    match keys {
        Some(keys) => format!("{does} ({keys})"),
        None => does.to_owned(),
    }
}

fn waiting_head(
    key: String,
    (waiting, unreachable): (usize, usize),
    keys: Option<String>,
    head_of_role: Option<Entry>,
    folds: Option<bool>,
    in_well: bool,
    t: &Tokens,
) -> El {
    let label =
        attn_ui::blocks::owed_words(waiting, unreachable).unwrap_or_else(|| "Nothing owed".into());
    let (keys, does) = match head_of_role {
        Some(_) => (None, "Open the oldest turn listed"),
        None => (keys, "Open the oldest turn"),
    };
    let description = says(does, keys.as_ref());
    let surface = if in_well {
        ListRow::well_surface(t)
    } else {
        t.bg_panel
    };
    let head = GroupHead::new(key, label)
        .on(surface)
        .name_el(owed_words((waiting, unreachable), t))
        .keys(keys)
        .disabled(waiting == 0);
    let head = match folds {
        Some(folded) => {
            let (word, does) = fold_words(folded);
            head.action("queue.fold", word, does, move |state: &mut State, _| {
                queue::set_folded(state, !folded);
            })
        }
        None => head,
    };
    head.build(t)
        .description(description)
        .on_press(move |state: &mut State, tx: &mut Tx| match &head_of_role {
            Some(entry) => super::actions::open_entry(state, entry.clone(), tx),
            None => super::actions::jump_to_waiting(state, tx),
        })
}

/// The button that folds or opens the queue's tree, and what it does.
pub(crate) fn fold_words(folded: bool) -> (&'static str, &'static str) {
    match folded {
        true => ("Expand", "Show waiting agents as a tree"),
        false => ("Fold", "Show only waiting agents"),
    }
}

fn owed_words((waiting, unreachable): (usize, usize), t: &Tokens) -> El {
    if waiting == 0 && unreachable == 0 {
        return words("Nothing owed", Type::Body, t.text_tertiary);
    }
    let mut parts = Vec::new();
    if waiting > 0 {
        parts.push(words(waiting.to_string(), Type::Heading, t.warning));
        parts.push(words("waiting", Type::Name, t.text_primary));
    }
    if unreachable > 0 {
        if waiting > 0 {
            parts.push(words("·", Type::Name, t.text_tertiary));
        }
        parts.push(words(
            format!("{unreachable} unreachable"),
            Type::Name,
            t.text_tertiary,
        ));
    }
    Inline::joined().children(parts)
}

fn agents_toggle(
    key: String,
    open: bool,
    more: usize,
    counts_summary: &str,
    keys: Option<String>,
    t: &Tokens,
) -> El {
    let label = match more {
        0 => "No more agents".to_owned(),
        more => more_agents(more),
    };
    let section = if more == 0 {
        "No more agents".to_owned()
    } else {
        format!("{more} more")
    };
    let description = says("Show every agent in this profile", keys.as_ref());
    let mut head = GroupHead::new(key, label)
        .open(open)
        .section(section)
        .keys(keys);
    if !open && !counts_summary.is_empty() {
        head = head.aside(
            words(counts_summary.to_owned(), Type::Small, t.text_tertiary)
                .key("queue.agents-counts")
                .single_line()
                .truncate()
                .shrink()
                .min_w(0.0),
        );
    }
    head.build(t)
        .description(description)
        .on_press(|state: &mut State, tx: &mut Tx| super::actions::toggle_agent_list(state, tx))
}

fn runs_head(key: String, needing: usize, keys: Option<String>, t: &Tokens) -> El {
    let mut head = GroupHead::new(key, "Automations")
        .heading()
        .section("Automations")
        .action(
            format!("{RUNS}.all"),
            "all",
            "Open Automations",
            |state: &mut State, tx: &mut Tx| crate::automations::open(state, tx),
        );
    if needing > 0 {
        head = head.aside(super::automations_needing_pill(
            format!("{RUNS}.needing"),
            needing,
            keys,
            crate::automations::runs::open_oldest,
            t,
        ));
    }
    head.build(t)
        .help("Runs of automations that stay out of the queue, and the agents they delegate to")
}

fn filter(state: &State, key: String, t: &Tokens) -> El {
    let input = TextInput::new(&state.window.agent_filter)
        .key(FILTER_FIELD)
        .label("Filter agents")
        .placeholder("filter agents")
        .on_edit(|state: &mut State| &mut state.window.agent_filter)
        .on_key(super::actions::filter_key);
    row()
        .key(key)
        .w_full()
        .h(ListRow::height())
        .items_center()
        .child(El::from(system::search_field(input, t)))
}

fn ask_row(key: &str, ask: &QueueAsk, cursor: bool, t: &Tokens) -> El {
    let id = ask.id.clone();
    ListRow::new(key, format!("Open {}", ask.subject))
        .role("listitem")
        .unfocusable()
        .on(ListRow::well_surface(t))
        .cursor(cursor)
        .lead(system::glyph("?", IconSize::Regular, t.accent))
        .title(ask.subject.clone())
        .strong(true)
        .aside(words(ask.age.clone(), Type::Mono, t.text_dimmed).key(format!("{key}.age")))
        .build(t)
        .on_press(move |state: &mut State, tx: &mut Tx| crate::asks::show(state, Some(&id), tx))
}

fn above_row(
    key: &str,
    above: &Above,
    stands: &Stands,
    on_screen: bool,
    at_cursor: bool,
    t: &Tokens,
) -> El {
    let opens = above.opens();
    let label = match &opens {
        Opens::Run(run) => format!("{}, {}", above.name, more_agents(run.len() - 1)),
        Opens::Entry(_) => format!("Open {}", above.name),
    };
    let row = ListRow::new(key, label)
        .unfocusable()
        .thin(t)
        .on(ListRow::well_surface(t))
        .cursor(at_cursor)
        .in_view(on_screen)
        .depth(stands.depth)
        .tree_lines(stands.lines.clone())
        .title(above.name.clone())
        .aside(
            words(above.said.clone(), Type::Small, t.text_dimmed)
                .key(format!("{key}.said"))
                .single_line(),
        );
    let row = match &opens {
        Opens::Run(_) => row.expanded(above.open),
        Opens::Entry(_) => row.role("listitem"),
    };
    row.build(t)
        .level(stands.level as u32 + 1)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            super::actions::open_line(state, opens.clone(), tx);
        })
}

fn more_agents(more: usize) -> String {
    match more {
        1 => "1 more agent".to_owned(),
        more => format!("{more} more agents"),
    }
}

fn queue_row(
    state: &State,
    key: &str,
    a: &QueueAgent,
    in_well: bool,
    cursor: bool,
    shown: Shown,
    logos: bool,
    t: &Tokens,
) -> El {
    let agent = &a.agent;
    let trailing = if a.age.is_empty() {
        &a.snoozed_until
    } else {
        &a.age
    };
    let lead = AgentLead {
        slot: (!a.slot.is_empty() && a.band != Band::Run).then_some(&a.slot),
        ..lead(state, key, agent, logos, None)
    };
    let mut row = blocks::AgentRow::new(key, agent.name.clone(), lead)
        .in_well(in_well)
        .in_view(agent.selected)
        .at_cursor(cursor)
        .ringed(shown.opened)
        .priority(agent.priority)
        .strong(a.strong)
        .asks(agent.asks)
        .trailing(Some(trailing.clone()))
        .tint(blocks::agent_tint(shown.picked, agent.offline, t))
        .help(agent.hover())
        .settling(super::settling(state, agent))
        .subtitle(Some(a.subtitle.clone()))
        .tree((a.stands.as_ref()).map(|stands| (stands.depth, stands.lines.clone())))
        .on_ask({
            let id = agent.id.clone();
            move |state: &mut State, tx: &mut Tx| crate::asks::show_oldest(state, &id, tx)
        })
        .on_actions(super::opens_actions(key, agent, None));
    if a.settle {
        let id = agent.id.clone();
        row = row.on_settle(move |state: &mut State, tx| super::actions::settle(state, &id, tx));
    }
    if a.unsnooze {
        let id = agent.id.clone();
        row = row.on_unsnooze(move |state: &mut State, _| super::actions::wake(state, &id));
    }
    if a.snooze {
        let (id, name, under) = (
            agent.id.clone(),
            agent.name.clone(),
            format!("{key}.snooze"),
        );
        row = row.on_snooze(move |state: &mut State, tx: &mut Tx| {
            super::snooze::open(state, &id, name.clone(), Some(under.clone()), tx)
        });
    }
    if let Some(chain) = &agent.chain {
        row = row.chain(Some(crate::desktop::chain::chip(
            key,
            agent.id.as_str(),
            chain,
            t,
        )));
    }
    if a.band == Band::Run
        && let Some(run) = &agent.run
    {
        row = row.run(Some(crate::desktop::provenance::run_view(key, run, t)));
    }
    let id = agent.id.clone();
    let row = row
        .build(t)
        .on_press(move |state: &mut State, tx: &mut Tx| open_agent(state, &id, tx));
    let row = match &a.stands {
        Some(stands) => row.level(stands.level as u32 + 1),
        None => row,
    };
    match &agent.chain {
        Some(_) => crate::desktop::chain::row_hovers(row, key, agent.id.as_str()),
        None => row,
    }
}
