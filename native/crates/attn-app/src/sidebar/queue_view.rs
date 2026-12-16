use std::collections::HashSet;

use attn_ui::Tokens;
use attn_ui::blocks::Inline;
use attn_ui::system::{self, GroupHead, IconSize, ListRow, PillLook, Type, words};
use rune::{El, ScrollSpec, Tx, col, memo, row};
use rune_kit::ScrollBar;
use rune_kit::TextInput;

use super::model::{AgentRow, AgentState, display_name, ordered_desktops};
use super::queue::{self, Bands, QueueRow};
use super::roles::{self, Section, Sections};
use super::{ROWS_BUILT, home_row, lead, open_agent};
use crate::State;
use crate::action::Action;
use crate::desktop::header_pop::{Marked, Shown};
use crate::desktop::role_icon::Mark;

pub(crate) const FILTER_FIELD: &str = "queue.filter.field";
pub(crate) const LIST: &str = "sidebar.queue";
const RUNS: &str = "queue.runs";

/// Where an agent's row sits in the queue sidebar, which sets the buttons it carries.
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

/// One agent as a queue row shows it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct QueueAgent {
    pub band: Band,
    pub agent: AgentRow,
    /// The desktop's slot, or `·` for a desktop without one.
    pub slot: String,
    pub desktop_title: String,
    pub age: String,
    pub snoozed_until: String,
    pub settle: bool,
    pub snooze: bool,
    pub unsnooze: bool,
}

impl QueueAgent {
    pub(crate) fn key(&self) -> String {
        format!("{}.{}", self.band.prefix(), self.agent.id)
    }
}

/// A queue row's key and the agent it shows.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct AgentLine {
    pub key: String,
    pub session: String,
}

/// The flat Automations section in the queue sidebar: the automations queue across desktops,
/// split into active rows shown by default and finished off-screen runs folded behind a toggle.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct QueueAutomations {
    pub active: Vec<QueueAgent>,
    pub finished: Vec<QueueAgent>,
    /// Agents of the automations queue currently needing the user, including superseded runs.
    pub needing: usize,
}

impl QueueAutomations {
    fn is_empty(&self) -> bool {
        self.active.is_empty() && self.finished.is_empty() && self.needing == 0
    }
}

/// The automations queue of the selected profile, flattened into active and finished lists
/// matching desktop flow's Automations section.
pub(crate) fn automations(state: &State) -> QueueAutomations {
    let on_screen = crate::desktop::on_screen_sessions(state);
    queue_automations(state, &on_screen, state.window.now_ms)
}

fn queue_automations(state: &State, on_screen: &[String], now_ms: i64) -> QueueAutomations {
    let groups = crate::automations::runs::on_desktops(&state.facts, now_ms);
    if groups.is_empty() {
        return QueueAutomations::default();
    }
    let places = queue::Places::of(&state.facts);
    let needing: usize = groups.iter().map(|g| g.needing_you.len()).sum();
    let mut seen: HashSet<&str> = HashSet::new();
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
            };
            let qa = *agent(state, on_screen, Band::Run, &qrow, now_ms);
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

/// The agents of one role section in the open agent list: working agents first, then snoozed.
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

/// The role chips at the top of the sidebar: how many agents each role holds, and the roles the
/// whole sidebar is narrowed to.
struct RoleChips {
    total: usize,
    roles: Vec<(Section, usize)>,
    chosen: Sections,
}

impl RoleChips {
    fn of<'r>(rows: impl Iterator<Item = &'r QueueRow<'r>>) -> RoleChips {
        let held: Vec<Section> = rows.map(|row| Section::of(row.session)).collect();
        let roles: Vec<(Section, usize)> = Section::ALL
            .into_iter()
            .map(|section| (section, held.iter().filter(|s| **s == section).count()))
            .filter(|(_, n)| *n > 0)
            .collect();
        let chosen = if roles.len() > 1 {
            roles::chosen().only(|c| roles.iter().any(|(s, _)| *s == c))
        } else {
            Sections::default()
        };
        RoleChips {
            total: held.len(),
            roles,
            chosen,
        }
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
    turns: Vec<QueueAgent>,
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
        bands
            .turns
            .iter()
            .chain(all_working.iter().copied())
            .chain(all_snoozed.iter().copied()),
    );
    let in_role = |r: &&QueueRow<'_>| chips.keeps(r);
    let shown_turns: Vec<&QueueRow<'_>> = bands.turns.iter().filter(in_role).collect();
    let unreachable = shown_turns.iter().filter(|row| row.offline).count();
    let waiting = shown_turns.len() - unreachable;
    let turns = shown_turns
        .iter()
        .map(|row| *agent(state, &on_screen, Band::Turn, row, now_ms))
        .collect();
    let all_working: Vec<&QueueRow<'_>> = all_working.into_iter().filter(in_role).collect();
    let all_snoozed: Vec<&QueueRow<'_>> = all_snoozed.into_iter().filter(in_role).collect();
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
        let matches = |r: &&QueueRow<'_>| {
            filter.is_empty()
                || display_name(r.session, &state.facts.harnesses)
                    .to_lowercase()
                    .contains(&filter)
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
                    .map(|(row, band)| *agent(state, &on_screen, band, row, now_ms))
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
        more,
        counts_summary,
        groups,
        automations,
    }
}

fn section_agent_lines(sections: &QueueSections, finished_open: bool) -> Vec<AgentLine> {
    let to_line = |a: &QueueAgent| AgentLine {
        key: a.key(),
        session: a.agent.id.clone(),
    };
    sections
        .turns
        .iter()
        .chain(sections.groups.iter().flat_map(RoleGroup::shown))
        .chain(&sections.automations.active)
        .chain(
            finished_open
                .then_some(sections.automations.finished.iter())
                .into_iter()
                .flatten(),
        )
        .map(to_line)
        .collect()
}

/// The agent rows of the queue sidebar, top to bottom, as the keyboard walks them.
pub(crate) fn agent_rows(state: &State) -> Vec<AgentLine> {
    let bands = queue::bands(&state.facts, state.window.now_ms);
    let data = sections(state, &bands);
    section_agent_lines(&data, state.window.automations_finished_open)
}

/// Where the row the arrows reached is now: the same row, or, once its agent moved to another
/// band, that agent's first row.
pub(crate) fn reached(rows: &[AgentLine], cursor: &AgentLine) -> Option<usize> {
    rows.iter()
        .position(|row| row == cursor)
        .or_else(|| rows.iter().position(|row| row.session == cursor.session))
}

/// The slot badge a queue row carries for its desktop: its number among the slotted
/// desktops, or `·` for a desktop without a shortcut.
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
    on_screen: &[String],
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
                state.window.on_screen(&state.facts).as_deref() == Some(session.id.as_str()),
            )
            .asking(&state.facts, session)
            .chained(session, &state.facts);
            if on_screen.contains(&session.id) {
                row
            } else {
                row.off_screen(session)
            }
        },
        slot: slot_of(state, row.desktop),
        desktop_title: row.desktop_title.clone(),
        age: if band == Band::Turn {
            queue::turn_age(session.turn_opened_at.as_deref(), now_ms)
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
    })
}

pub(crate) fn view(state: &State, t: &Tokens) -> El {
    let facts = &state.facts;
    let window = &state.window;
    let marked = Marked::of(state);
    let logos_on = super::logos(state);
    let mut countdowns: Vec<(String, String)> = window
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
        ),
        (
            std::sync::Arc::as_ptr(&facts.garden) as usize,
            std::sync::Arc::as_ptr(&facts.outposts) as usize,
            std::sync::Arc::as_ptr(&facts.crew) as usize,
            std::sync::Arc::as_ptr(&facts.harnesses) as usize,
            std::sync::Arc::as_ptr(&state.keymap) as usize,
            logos_on,
            state.logos.revision(),
            window.crew_rows.armed(),
            crate::chief::view(state),
        ),
        (
            window.view,
            window.agent_list_open,
            window.automations_finished_open,
            roles::folded(),
            roles::chosen(),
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
        let crew_entries = super::crew::desktop_entries(state);
        let has_crew = !crew_entries.is_empty();
        let bands = queue::bands(facts, window.now_ms);
        let data = sections(state, &bands);
        let rows = section_agent_lines(&data, window.automations_finished_open);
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
                marked.shown(&qa.agent.id),
                logos_on,
                logo_rev,
                &t,
            )
        };

        let head_of_role = (!data.chips.chosen.is_empty())
            .then(|| data.turns.iter().find(|qa| !qa.agent.offline))
            .flatten()
            .map(|qa| qa.agent.id.clone());
        let has_owed = data.waiting > 0 || data.unreachable > 0;
        let waiting_block = if has_owed {
            ListRow::well("queue.waiting-well", true, &t)
                .child(waiting_head(
                    "queue.waiting-head".into(),
                    (data.waiting, data.unreachable),
                    jump_keys,
                    head_of_role.clone(),
                    true,
                    &t,
                ))
                .children(data.turns.iter().map(|qa| row_el(qa, true)))
        } else {
            waiting_head(
                "queue.waiting-head".into(),
                (0, 0),
                jump_keys,
                None,
                false,
                &t,
            )
        };

        let mut queue_children: Vec<El> = Vec::new();
        if data.chips.shown() {
            queue_children.push(role_chips(&data.chips, &t));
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

#[allow(clippy::too_many_arguments)]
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
            let bar = super::settling_bar(state, &key, &a.agent, t);
            queue_row(state, key.clone(), a, in_well, cursor, shown, logos, t).children(bar)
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

/// The row of role chips at the top of the sidebar: pressing one adds its role to the roles
/// everything below is narrowed to, or drops it when it is already one, and All shows every agent.
fn role_chips(chips: &RoleChips, t: &Tokens) -> El {
    let all = role_chip(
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
            &format!("queue.chip.{}", section.key()),
            section.label(),
            *n,
            chips.chosen.has(*section),
            Some(*section),
            chips.chosen.toggled(*section),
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
    let ink = if lit { t.text_primary } else { t.text_tertiary };
    let said = format!("{label} {count}");
    let face = match section {
        Some(section) => system::glyph(chip_glyph(section), IconSize::Small, ink),
        None => words("All", Type::Small, ink).single_line(),
    };
    system::pill_surface(key, said.clone(), look, t)
        .role("button")
        .focusable(true)
        .a11y_value(if lit { "selected" } else { "" })
        .help(said)
        .child(face.a11y_hidden())
        .on_press_tx(move |_: &mut State, _: &mut Tx| roles::choose(pressed))
}

/// The mark a section's chip draws: the role icon its rows carry in the delegation chain.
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

/// The heading of a role section in the open agent list: its name and how many agents it holds,
/// which folds and unfolds the section when pressed.
fn role_head(group: &RoleGroup, t: &Tokens) -> El {
    let label = format!("{} {}", group.section.label(), group.agents.len());
    let section = group.section;
    GroupHead::new(format!("queue.role.{}", section.key()), label.clone())
        .open(!group.folded)
        .section(label)
        .build(t)
        .on_press_tx(move |_: &mut State, _: &mut Tx| roles::toggle_folded(section))
}

fn keys_of(state: &State, action: &Action) -> Option<String> {
    state
        .keymap
        .binding(action)
        .map(|binding| state.keymap.label(binding))
}

/// What a section rule does, with its key when it has one.
fn says(does: &str, keys: Option<&String>) -> String {
    match keys {
        Some(keys) => format!("{does} ({keys})"),
        None => does.to_owned(),
    }
}

/// What the queue owes, as the head and the collapsed bar say it: "2 waiting · 1 unreachable".
pub(crate) fn owed_label((waiting, unreachable): (usize, usize)) -> Option<String> {
    let parts: Vec<String> = [(waiting, "waiting"), (unreachable, "unreachable")]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, said)| format!("{n} {said}"))
        .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn waiting_head(
    key: String,
    (waiting, unreachable): (usize, usize),
    keys: Option<String>,
    head_of_role: Option<String>,
    in_well: bool,
    t: &Tokens,
) -> El {
    let label = owed_label((waiting, unreachable)).unwrap_or_else(|| "Nothing owed".into());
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
    GroupHead::new(key, label)
        .on(surface)
        .name_el(owed_words((waiting, unreachable), t))
        .keys(keys)
        .disabled(waiting == 0)
        .build(t)
        .description(description)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| match &head_of_role {
            Some(id) => open_agent(state, id, tx),
            None => super::actions::jump_to_waiting(state, tx),
        })
}

/// What the queue owes: the number of waiting turns in bold warning, the words in primary, and
/// an unreachable count in tertiary.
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
        1 => "1 more agent".to_owned(),
        n => format!("{n} more agents"),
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
        .on_press_tx(|state: &mut State, tx: &mut Tx| super::actions::toggle_agent_list(state, tx))
}

/// The Automations section heading in queue flow: matches desktop flow's header with an inline
/// waiting pill (`⌘⇧J`) and `all` action to open the Automations drawer.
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

/// The field that narrows the agent list as it is typed into.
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

#[allow(clippy::too_many_arguments)]
fn queue_row(
    state: &State,
    key: String,
    a: &QueueAgent,
    in_well: bool,
    cursor: bool,
    shown: Shown,
    logos: bool,
    t: &Tokens,
) -> El {
    let id = a.agent.id.clone();
    let surface = if in_well {
        ListRow::well_surface(t)
    } else {
        t.bg_panel
    };
    let ground = if a.agent.selected {
        if in_well {
            t.bg_selected
        } else {
            t.bg_elevated
        }
    } else {
        surface
    };
    let trailing = if !a.age.is_empty() {
        a.age.clone()
    } else {
        a.snoozed_until.clone()
    };
    let (title_kind, title_ink) = if a.band == Band::Turn {
        let needs_you = matches!(
            a.agent.state,
            AgentState::WaitingInput | AgentState::PendingApproval
        ) || a.agent.asks > 0;
        if a.agent.selected || needs_you {
            (Type::Name, t.text_primary)
        } else {
            (Type::Body, t.text_primary)
        }
    } else {
        super::title_style(&a.agent, false, t)
    };
    let name = super::flagged(&key, &a.agent, t).shrink().child(
        words(a.agent.name.clone(), title_kind, title_ink)
            .single_line()
            .truncate()
            .shrink(),
    );
    let mut row = ListRow::new(key.clone(), format!("Open {}", a.agent.name))
        .on(surface)
        .role("listitem")
        .unfocusable()
        .cursor(cursor)
        .lead(badged_lead(state, &key, a, logos, ground, t))
        .title_el(name)
        .in_view(a.agent.selected)
        .tint(super::row_tint(&a.agent, shown, t))
        .hover_controls(row_controls(&key, a));
    if let Some(chain) = &a.agent.chain {
        row = crate::desktop::chain::on_row(row, &key, &a.agent.id, chain, t);
    }
    if a.band == Band::Run
        && let Some(run) = &a.agent.run
    {
        row = row.badge(crate::desktop::provenance::run_view(&key, run, t));
    }
    if let Some(asks) = crate::asks::marker(&key, a.agent.asks, t) {
        row = row.aside(asks);
    }
    if !trailing.is_empty() {
        row = row.aside(words(trailing, Type::Mono, t.text_dimmed).key(format!("{key}.age")));
    }
    let row = row
        .build(t)
        .a11y_value(a.agent.state.wire())
        .help(a.agent.hover())
        .on_press_tx(move |state: &mut State, tx: &mut Tx| open_agent(state, &id, tx));
    let row = super::outlined(row, shown, t);
    match &a.agent.chain {
        Some(_) => crate::desktop::chain::row_hovers(row, &key, &a.agent.id),
        None => row,
    }
}

/// A queue row's lead with its desktop's slot tucked under its lower right corner: it takes no
/// room in the row.
fn badged_lead(
    state: &State,
    key: &str,
    a: &QueueAgent,
    logos: bool,
    ground: rune::Color,
    t: &Tokens,
) -> El {
    row()
        .center()
        .child(lead(state, key, &a.agent, logos, None, ground, t))
        .children((!a.slot.is_empty() && a.band != Band::Run).then(|| {
            system::slot_badge(format!("{key}.slot"), a.slot.clone(), ground, t).pin(
                None,
                None,
                Some(-SLOT_OVERHANG),
                Some(-SLOT_OVERHANG),
            )
        }))
}

/// How far the desktop's slot hangs past its lead's corner.
const SLOT_OVERHANG: f32 = 4.0;

/// The buttons a queue row shows while it is hovered or holds focus.
fn row_controls(key: &str, a: &QueueAgent) -> Vec<system::IconButton> {
    let id = &a.agent.id;
    let name = &a.agent.name;
    let settle = a.settle.then(|| {
        let id = id.clone();
        control(
            key,
            "settle",
            format!("Settle {name}"),
            "✓",
            move |state, _| super::actions::settle(state, &id),
        )
    });
    let unsnooze = a.unsnooze.then(|| {
        let id = id.clone();
        control(
            key,
            "unsnooze",
            format!("Unsnooze {name}"),
            "↩",
            move |state, _| super::actions::wake(state, &id),
        )
    });
    let snooze = a.snooze.then(|| {
        let (id, name, under) = (id.clone(), name.clone(), format!("{key}.snooze"));
        control(
            key,
            "snooze",
            format!("Snooze {name}"),
            attn_ui::glyph::MOON,
            move |state, tx| super::snooze::open(state, &id, name.clone(), Some(under.clone()), tx),
        )
    });
    unsnooze
        .into_iter()
        .chain(snooze)
        .chain([super::actions_button(key, &a.agent, None)])
        .chain(settle)
        .collect()
}

pub(super) fn control(
    row_key: &str,
    name: &str,
    label: String,
    glyph: impl Into<attn_ui::Glyph>,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> system::IconButton {
    system::icon_button(format!("{row_key}.{name}"), label, glyph, IconSize::Small)
        .on_press_tx(press)
}
