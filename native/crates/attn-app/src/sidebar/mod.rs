pub(crate) mod actions;
pub(crate) mod bar_peek;
pub(crate) mod bots;
mod chips;
pub(crate) mod crew;
pub(crate) mod crowding;
pub(crate) mod dock;
pub(crate) mod model;
pub(crate) mod queue;
pub(crate) mod queue_view;
pub(crate) mod rename;
pub(crate) mod reorder;
pub(crate) mod roles;
pub(crate) mod session_menu;
pub(crate) mod snooze;
pub(crate) mod tab_folds;
pub(crate) mod width;

use std::cell::Cell;

use attn_protocol::DesktopShowSessionMessage;
use attn_tile::Row;
use attn_tile::give_way::{self, Frees, GivesWay};
use attn_ui::Tokens;
use attn_ui::blocks::{
    AgentFace, AgentLead, Countdown, DesktopMark, SettlingLine, agent_tint, agent_title,
    row_control, settling_line,
};
use attn_ui::system::{
    self, DotShape, DotSize, GroupHead, IconSize, ListRow, PillFace, PillWears, TreeLines, Type,
    words,
};
use rune::{El, ScrollSpec, Tx, col, memo, row};
use rune_kit::ScrollBar;

pub use model::AgentState;
pub(crate) use model::{AgentRow, Line, display_name, tile_icon};
use model::{DesktopHeader, TabRow, TabsUnder, TileRow};

use crate::State;
use crate::action::Action;
use crate::desktop::header_pop::{Marked, Shown};
use crate::shell::View;

pub(crate) const HARNESS_LOGOS: &str = "sidebar_harness_logos_enabled";

/// The sidebar paints under the tiles, so the tiles taking its room cover it as it leaves.
const UNDER_THE_TILES: i16 = -1;
/// The rail paints under the sidebar, so the sidebar that takes its place covers its chips as
/// they fade.
const UNDER_THE_SIDEBAR: i16 = -2;

thread_local! {
    static ROWS_BUILT: Cell<usize> = const { Cell::new(0) };
}

pub(crate) use queue_view::QueueLine;

pub(crate) fn view(state: &State, t: &Tokens) -> Option<El> {
    if crate::desktop::shows_an_agent_alone(state) {
        return None;
    }
    let sidebar = match (actions::queue_flow(state), state.window.sidebar_hidden) {
        (true, false) => queue_view::view(state, t),
        (true, true) => return None,
        (false, false) => desktop_sidebar(state, t),
        (false, true) => return Some(chips::rail(state, t)),
    };
    Some(frame(state, t, sidebar))
}

pub(crate) fn frame(state: &State, t: &Tokens, sidebar: El) -> El {
    row()
        .key("sidebar.frame")
        .paint_order(UNDER_THE_TILES)
        .transition(comes_and_goes())
        .motion_intent(rune::MotionIntent::OVERSHOOT | rune::MotionIntent::IMPULSE)
        .h_full()
        .child(sidebar)
        .child(width::handle(t))
        .children(width::label_view(state, t))
}

fn comes_and_goes() -> rune::Transition {
    let fades = rune::Transition::opacity();
    rune::Transition::asymmetric(rune::Transition::move_edge(rune::Edge::Leading), fades).springs(
        rune::SpringPair {
            enter: attn_ui::blocks::Shelf::row_spring(),
            exit: fades.springs.exit,
        },
    )
}

/// attn's own middle of the title bar, with the `shelf` unless the bar gave it up.
pub(crate) fn title_middle(state: &State, shelf: Option<El>, t: &Tokens) -> (El, crowding::Middle) {
    if actions::queue_flow(state) && state.window.sidebar_hidden {
        let bands = queue::bands(&state.facts, state.window.now_ms);
        chips::queue_bar(state, &bands, shelf, t)
    } else {
        let middle = rune::row().items_center().h_full().children(shelf);
        let middle_holds = crowding::Middle {
            gives_way: gives_way([crate::desktop::SHELF_SLOT]),
            ..crowding::Middle::default()
        };
        (filled(middle), middle_holds)
    }
}

/// attn's own `middle` of the title bar across all its room, with a last part that ends it a gap
/// past the others.
fn filled(middle: El) -> El {
    middle
        .grow(1.0)
        .shrink()
        .child(rune::el().key(MIDDLE_END).w(0.0))
}

const MIDDLE_END: &str = "titlebar.middle.end";

/// How attn's own middle of the title bar gives way with `parts` in a row, the shelf one of them.
fn gives_way<const N: usize>(parts: [&str; N]) -> GivesWay {
    let shelf = crate::desktop::SHELF_SLOT.to_owned();
    GivesWay {
        steps: [(give_way::SHELF, vec![Frees::Part(shelf)])].into(),
        rows: vec![Row {
            key: crowding::MIDDLE.to_owned(),
            parts: parts.map(str::to_owned).to_vec(),
        }],
        ends: vec![MIDDLE_END.to_owned()],
        ..GivesWay::default()
    }
}

pub(crate) fn dispatch(state: &mut State, action: &crate::Action, tx: &mut Tx) -> bool {
    use crate::Action;
    let queue = actions::queue_flow(state);
    match action {
        Action::SessionGoToDashboard => crate::home::go(state, false, tx),
        Action::OpenAgent { session } => open_agent(state, session, tx),
        Action::SessionJumpToWaiting => actions::jump_to_waiting(state, tx),
        Action::SidebarAgentList
            if queue
                && !state.window.sidebar_hidden
                && !crate::desktop::shows_an_agent_alone(state)
                && !crate::module::draws_sidebar(state) =>
        {
            actions::toggle_agent_list(state, tx)
        }
        Action::SidebarAgentList => crate::palette::open(state, crate::palette::Face::Agents, tx),
        Action::SessionSettle => actions::settle_key(state, tx),
        Action::NextAgentItem => crate::asks::tile::step_on_screen(state, 1, tx),
        Action::PreviousAgentItem => crate::asks::tile::step_on_screen(state, -1, tx),
        Action::RenameSession { session } => {
            let under = rename::Opener::Tile(tile_header_of(state, session));
            rename::session(state, session, under, tx)
        }
        Action::ReloadSession { session } => session_menu::reload_session(state, session, tx),
        Action::UnsnoozeSession { session } => actions::wake(state, session),
        Action::ResumeSession { session } => crate::ledger::resume_session(state, session, tx),
        Action::SessionPriority => actions::priority_key(state, tx),
        Action::SessionSnooze => actions::snooze_key(state, tx),
        Action::SessionCancelCountdown => actions::cancel_countdown(state),
        Action::SidebarWider => width::step_by_key(state, true, tx),
        Action::SidebarNarrower => width::step_by_key(state, false, tx),
        Action::SessionPrev if queue => actions::step(state, -1, tx),
        Action::SessionNext if queue => actions::step(state, 1, tx),
        _ => return false,
    }
    true
}

pub(crate) use actions::{advance, go_on_from, queue_flow, settle, step, toggle_priority, wake};
pub(crate) use queue_view::{automations as queue_automations, rows as queue_rows};
pub(crate) const DESKTOP_LIST: &str = "sidebar.desktops";
pub(crate) const AUTOMATIONS_LIST: &str = "sidebar.automations";

pub(crate) fn next_change(state: &State, now_ms: i64) -> Option<i64> {
    let run_snooze = state
        .facts
        .sessions
        .iter()
        .filter(|s| {
            s.profile_id.as_str() == state.facts.profiles.selected && queue::in_automations_queue(s)
        })
        .filter_map(|s| queue::epoch_ms(s.turn_snoozed_until.as_deref()?))
        .filter(|&at| at > now_ms)
        .min();
    let new_day = bots::next_change(&state.facts, now_ms);
    let sooner = [run_snooze, new_day].into_iter().flatten().min();
    if !actions::queue_flow(state) {
        return sooner;
    }
    let age = queue::bands(&state.facts, now_ms)
        .since()
        .filter_map(|since| queue::next_age_change(Some(since), now_ms))
        .min();
    let wake = queue::next_wake(&state.facts, now_ms);
    [age, sooner, wake].into_iter().flatten().min()
}

pub fn rows_built() -> usize {
    ROWS_BUILT.with(Cell::get)
}

pub(crate) fn drop_scope(state: &State, [_, y]: [f32; 2]) -> &'static str {
    if y < attn_ui::blocks::WindowBar::HEIGHT && crate::module::draws_in_title_bar(state) {
        "titlebar"
    } else if crate::module::draws_sidebar(state) {
        "module.sidebar"
    } else if actions::queue_flow(state) && state.window.sidebar_hidden {
        "titlebar"
    } else {
        "sidebar"
    }
}

pub(crate) fn desktop_at(state: &State, path: &str) -> Option<String> {
    let slot = path.split('/').find_map(|segment| {
        ["queue.desktop.", "queue-bar.desktop."]
            .iter()
            .find_map(|prefix| segment.strip_prefix(prefix)?.parse::<i64>().ok())
    });
    if let Some(slot) = slot {
        let desktops = &state.facts.desktops;
        return desktops
            .iter()
            .find(|d| d.shortcut_slot == Some(slot))
            .map(|d| d.id.clone());
    }
    if path.split('/').any(|segment| segment == AUTOMATIONS_LIST) {
        return automation_row_at(state, path).map(|run| run.desktop);
    }
    lines(state)
        .into_iter()
        .find(|l| {
            path_holds(path, &l.key())
                || path_holds(path, &format!("sidebar.group.{}", l.desktop()))
        })
        .map(|l| l.desktop().to_owned())
}

pub(crate) fn draws_row(state: &State, key: &str) -> bool {
    if state.window.sidebar_hidden {
        return false;
    }
    if actions::queue_flow(state) {
        queue_view::rows(state).iter().any(|r| r.key == key)
    } else {
        if lines(state).iter().any(|l| l.key() == key) {
            return true;
        }
        let section = automations(state);
        section
            .active
            .iter()
            .chain(
                state
                    .window
                    .automations_finished_open
                    .then_some(section.finished.iter())
                    .into_iter()
                    .flatten(),
            )
            .any(|run| format!("sidebar.session.{}", run.row.id) == key)
    }
}

pub(crate) fn lines(state: &State) -> Vec<Line> {
    let home = state.window.view == View::Home;
    let on_screen = crate::desktop::on_screen_sessions(state);
    model::desktop_lines(
        &state.facts,
        Some(&state.window.profile.garden),
        Some(&state.notebook),
        Some(&state.shared),
        home,
        &on_screen,
        &crew::desktop_entries(state),
        &tab_folds::of(state),
    )
}

pub(crate) fn automations(state: &State) -> model::AutomationSection {
    let home = state.window.view == View::Home;
    let on_screen = crate::desktop::on_screen_sessions(state);
    model::desktop_automations(&state.facts, home, &on_screen, state.window.now_ms)
}

fn desktop_sidebar(state: &State, t: &Tokens) -> El {
    let facts = &state.facts;
    let home = state.window.view == View::Home;
    let on_screen = crate::desktop::on_screen_sessions(state);
    let drag_marks = state
        .window
        .desk
        .drag
        .as_ref()
        .and_then(|d| d.desktop_marks());
    let new_desktop = state
        .window
        .desk
        .drag
        .as_ref()
        .and_then(|d| d.new_desktop());
    let dock = dock::of(state);
    let home_keys = crate::palette::label_of(state, &Action::SessionGoToDashboard);
    let overview_keys = crate::palette::label_of(state, &Action::DesktopOverview);
    let next_run_keys = crate::palette::label_of(state, &Action::SessionNextRun);
    let snoozed_automations = facts
        .sessions
        .iter()
        .filter(|s| {
            s.profile_id.as_str() == facts.profiles.selected
                && queue::in_automations_queue(s)
                && queue::is_snoozed(s.turn_snoozed_until.as_deref(), state.window.now_ms)
        })
        .count();
    let chief = crate::chief::view(state);
    let active_session = state.window.on_screen(facts);
    let marked = Marked::of(state);
    let logos_on = logos(state);
    let mut countdowns: Vec<(attn_protocol::SessionID, String)> = state
        .window
        .countdowns
        .iter()
        .map(|(id, c)| (id.clone(), c.fires_at.clone()))
        .collect();
    countdowns.sort();
    let waiting = crate::cold::waiting(facts);
    let reads = (
        (
            std::sync::Arc::as_ptr(&facts.sessions) as usize,
            std::sync::Arc::as_ptr(&facts.desktops) as usize,
            std::sync::Arc::as_ptr(&facts.profiles) as usize,
            std::sync::Arc::as_ptr(&facts.crew) as usize,
            std::sync::Arc::as_ptr(&facts.bots) as usize,
            bots::enabled(facts),
            state
                .window
                .profile
                .bots
                .reads(state.window.profile.generation),
            crate::calendar::local_day(state.window.now_ms),
            facts.tile_contents.revision,
        ),
        (
            std::sync::Arc::as_ptr(&facts.asks) as usize,
            std::sync::Arc::as_ptr(&facts.automations) as usize,
            std::sync::Arc::as_ptr(&facts.garden) as usize,
            state.window.garden.revision,
            std::sync::Arc::as_ptr(&facts.outposts) as usize,
            std::sync::Arc::as_ptr(&facts.harnesses) as usize,
            std::sync::Arc::as_ptr(&state.keymap) as usize,
            logos_on,
            state.logos.revision(),
        ),
        (
            home,
            marked.clone(),
            countdowns,
            state.window.automations_finished_open,
            snoozed_automations,
        ),
        (on_screen.clone(), active_session.clone()),
        width::of(state).to_bits(),
        (
            state.window.reorder.clone(),
            drag_marks,
            new_desktop,
            (
                dock.clone(),
                home_keys.clone(),
                overview_keys.clone(),
                next_run_keys.clone(),
            ),
            (chief, state.window.crew_rows.armed()),
        ),
        (
            *t,
            facts.notifications.unread_critical,
            facts.notifications.critical_title.clone(),
            waiting.clone(),
        ),
    );
    let islands = crate::desktop::shows_islands(state);
    let edit_titles = state.notebook.tile_document_titles_hash();
    let artifacts = crate::artifact::tile::reads(state);
    let folds = tab_folds::of(state);
    let unread = crate::browser::unread::marks(&state.shared);
    let reads = (
        reads,
        islands,
        edit_titles,
        artifacts,
        folds.clone(),
        unread,
    );
    memo("sidebar", reads, || {
        let bots_section = bots::section(state, active_session.as_ref(), t);
        let has_bots = bots_section.is_some();
        let crew_entries = crew::desktop_entries(state);
        let has_crew = !crew_entries.is_empty();
        let lines = model::desktop_lines(
            facts,
            Some(&state.window.profile.garden),
            Some(&state.notebook),
            Some(&state.shared),
            home,
            &on_screen,
            &crew_entries,
            &folds,
        );
        let automations = model::desktop_automations(facts, home, &on_screen, state.window.now_ms);
        let has_automations = !automations.active.is_empty() || !automations.finished.is_empty();
        let t = *t;
        col()
            .key("sidebar")
            .role("navigation")
            .label("Sidebar")
            .w(width::of(state))
            .h_full()
            .fill(t.bg_panel)
            .border_sides([0.0, line_against_tiles(islands), 0.0, 0.0], t.border)
            .children(crate::notifications::critical_strip(
                &facts.notifications,
                &t,
            ))
            .children(
                facts
                    .home_desktop()
                    .is_none()
                    .then(|| home_row(home, home_keys.clone(), &t)),
            )
            .child(
                ListRow::column()
                    .key("sidebar.scroll")
                    .grow(1.0)
                    .min_h(0.0)
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .children(bots_section)
                    .children(has_bots.then(|| {
                        rune::el()
                            .key("sidebar.rule.bots.gap")
                            .w_full()
                            .h(ListRow::section_gap())
                            .a11y_hidden()
                    }))
                    .children(has_crew.then(|| {
                        col()
                            .key("sidebar.crew.section")
                            .w_full()
                            .child(queue_view::crew_rule("sidebar.rule.crew".into(), &t))
                            .child(crew::pill_bar(state, &crew_entries, logos_on, &t))
                    }))
                    .children(has_crew.then(|| {
                        rune::el()
                            .key("sidebar.rule.desktops.gap")
                            .w_full()
                            .h(ListRow::section_gap())
                            .a11y_hidden()
                    }))
                    .child(desktops_rule(overview_keys.clone(), &t))
                    .child(
                        rune::el()
                            .key("sidebar.desktops.gap")
                            .w_full()
                            .h(ListRow::well_pad_y())
                            .a11y_hidden(),
                    )
                    .child(
                        col()
                            .key(DESKTOP_LIST)
                            .role("list")
                            .label("Desktops")
                            .w_full()
                            .children(desktop_groups(state, &lines, &marked, logos_on, &t)),
                    )
                    .children(waiting.clone().map(|waiting| {
                        ListRow::wrapped_note(
                            "sidebar.waiting-for-home",
                            waiting,
                            attn_ui::system::Type::Small,
                            t.text_secondary,
                            &t,
                        )
                    }))
                    .children(has_automations.then(|| {
                        automations_section(
                            state,
                            &automations,
                            next_run_keys.clone(),
                            &marked,
                            logos_on,
                            &t,
                        )
                    }))
                    .children(new_desktop.map(|over| new_desktop_drop(over, &t)))
                    .scroll_bar_styled(attn_ui::scroll_bar(&t)),
            )
            .child(dock::view(&dock, &t))
    })
}

pub(crate) fn home_row(home: bool, keys: Option<String>, t: &Tokens) -> El {
    ListRow::column().child(
        nav_row("sidebar.home", &attn_ui::icon::HOME, "Home", keys, home, t)
            .a11y_value(if home { "current" } else { "" })
            .on_press(|state: &mut State, tx: &mut Tx| crate::home::go(state, false, tx)),
    )
}

fn desktops_rule(overview_keys: Option<String>, t: &Tokens) -> El {
    GroupHead::new("sidebar.rule.desktops", "Desktops")
        .heading()
        .section("Desktops")
        .action(
            "sidebar.overview",
            "overview",
            "Desktop overview",
            |state: &mut State, tx: &mut Tx| {
                crate::desktop::run(state, &Action::DesktopOverview, tx);
            },
        )
        .action_keys(overview_keys)
        .build(t)
}

fn automations_section(
    state: &State,
    section: &model::AutomationSection,
    next_run_keys: Option<String>,
    marked: &Marked,
    logos_on: bool,
    t: &Tokens,
) -> El {
    let logo_rev = if logos_on { state.logos.revision() } else { 0 };
    let build = RowBuild {
        marked,
        logos_on,
        logo_rev,
        in_current: false,
    };
    let finished_open = state.window.automations_finished_open;
    let finished_count = section.finished.len();
    col()
        .key("sidebar.automations.section")
        .w_full()
        .child(
            rune::el()
                .key("sidebar.rule.automations.gap")
                .w_full()
                .h(ListRow::section_gap())
                .a11y_hidden(),
        )
        .child(automations_rule(section.needing, next_run_keys, t))
        .child(
            col()
                .key(AUTOMATIONS_LIST)
                .role("list")
                .label("Automations")
                .w_full()
                .children(
                    section
                        .active
                        .iter()
                        .map(|run| automation_run_row(state, run, &build, t)),
                )
                .children(
                    (finished_count > 0)
                        .then(|| finished_runs_toggle(finished_count, finished_open, t)),
                )
                .children(
                    finished_open
                        .then(|| {
                            section
                                .finished
                                .iter()
                                .map(|run| automation_run_row(state, run, &build, t))
                        })
                        .into_iter()
                        .flatten(),
                ),
        )
}

fn automations_rule(needing: usize, next_run_keys: Option<String>, t: &Tokens) -> El {
    let mut head = GroupHead::new("sidebar.rule.automations", "Automations")
        .heading()
        .section("Automations")
        .action(
            "sidebar.automations.all",
            "all",
            "Open Automations",
            |state: &mut State, tx: &mut Tx| crate::automations::open(state, tx),
        );
    if needing > 0 {
        head = head.aside(automations_needing_pill(
            "sidebar.automations.needing".into(),
            needing,
            next_run_keys,
            crate::automations::runs::open_oldest,
            t,
        ));
    }
    head.build(t)
}

pub(super) fn automations_needing_pill(
    key: String,
    needing: usize,
    next_run_keys: Option<String>,
    on_press: fn(&mut State, &mut Tx),
    t: &Tokens,
) -> El {
    let label = format!("{needing} waiting");
    let help = match &next_run_keys {
        Some(keys) => format!("Open the oldest automation turn waiting for you ({keys})"),
        None => "Open the oldest automation turn waiting for you".to_owned(),
    };
    system::face_pill(
        key,
        format!("{label} — open next"),
        PillWears::Tone(t.warning),
        PillFace {
            dot: true,
            text: Some(label),
            ..PillFace::default()
        },
        t,
    )
    .help(help)
    .on_press(on_press)
}

pub(super) fn finished_runs_toggle(count: usize, open: bool, t: &Tokens) -> El {
    let label = if count == 1 {
        "1 finished run".to_owned()
    } else {
        format!("{count} finished runs")
    };
    ListRow::fold("sidebar.automations.finished", label, open, t).on_press(|state: &mut State| {
        state.window.automations_finished_open = !state.window.automations_finished_open;
    })
}

fn automation_run_row(
    state: &State,
    run: &model::AutomationRunLine,
    build: &RowBuild<'_>,
    t: &Tokens,
) -> El {
    let key = format!("sidebar.session.{}", run.row.id);
    let shown = build.marked.shown(run.row.id.as_str());
    let draining = state.window.countdowns.contains_key(&run.row.id);
    let logos_on = build.logos_on;
    let logo_rev = build.logo_rev;
    let mark = state
        .window
        .desk
        .drag
        .as_ref()
        .and_then(|drag| drag.desktop_mark(&run.desktop));
    memo(
        key.clone(),
        (run, draining, logos_on, logo_rev, shown, mark, *t),
        || {
            ROWS_BUILT.with(|n| n.set(n.get() + 1));
            let bar = settling(state, &run.row).map(|line| settling_line(&key, line, t));
            let tile = Some((run.desktop.clone(), run.leaf.clone()));
            let controls = run
                .row
                .settle_run
                .then(|| settle_button(&key, &run.row))
                .into_iter()
                .chain([actions_button(&key, &run.row, tile)]);
            let row = agent_row(
                state,
                key.clone(),
                &run.row,
                false,
                shown,
                logos_on,
                controls.collect(),
                t,
            )
            .children(bar);
            drop_mark(row, mark, false, t)
        },
    )
}

struct RowBuild<'a> {
    marked: &'a Marked,
    logos_on: bool,
    logo_rev: u64,
    in_current: bool,
}

fn desktop_groups(
    state: &State,
    lines: &[Line],
    marked: &Marked,
    logos_on: bool,
    t: &Tokens,
) -> Vec<El> {
    let seam_target = reorder::seam_target(state, lines);
    let logo_rev = if logos_on { state.logos.revision() } else { 0 };
    let mut seen_sessions: std::collections::HashMap<&str, usize> =
        std::collections::HashMap::new();
    let mut groups = Vec::new();
    let mut folded_empty: Vec<&DesktopHeader> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let Line::Desktop(desktop) = &lines[i] else {
            i += 1;
            continue;
        };
        let start = i;
        i += 1;
        while i < lines.len() && !matches!(lines[i], Line::Desktop(_)) {
            i += 1;
        }
        if !reorder::stacked(desktop) {
            folded_empty.push(desktop);
            continue;
        }
        let first = groups.is_empty();
        let key = format!("sidebar.group.{}", desktop.id);
        let group = if desktop.current {
            ListRow::well(key, first, t)
        } else {
            ListRow::group(key, first)
        };
        let build = RowBuild {
            marked,
            logos_on,
            logo_rev,
            in_current: desktop.current,
        };
        let rows: Vec<El> = (start..i)
            .map(|at| {
                let occurrence = match &lines[at] {
                    Line::Agent { row, .. } => {
                        let count = seen_sessions.entry(row.id.as_str()).or_insert(0);
                        let current = *count;
                        *count += 1;
                        current
                    }
                    _ => 0,
                };
                let seam = seam_target
                    .filter(|(target, _)| *target == at)
                    .map(|(_, seam)| seam);
                line(state, &lines[at], occurrence, seam, &build, t)
                    .paint_order(crate::desktop::paint_order_in_row(at - start, i - start))
            })
            .collect();
        groups.push(group.children(rows));
    }
    if !folded_empty.is_empty() {
        let strip = ListRow::pill_strip("sidebar.empty_desktops")
            .role("list")
            .label("Empty desktops")
            .children(
                folded_empty
                    .into_iter()
                    .map(|desktop| empty_desktop_pill(state, desktop, t)),
            );
        groups.push(ListRow::group("sidebar.empty_desktops.group", groups.is_empty()).child(strip));
    }
    groups
}

fn empty_desktop_pill(state: &State, desktop: &DesktopHeader, t: &Tokens) -> El {
    let key = format!("sidebar.desktop.{}", desktop.id);
    let id = desktop.id.clone();
    let keys = desktop
        .slot
        .and_then(Action::desktop_select)
        .and_then(|select| crate::palette::label_of(state, &select));
    let mark = state
        .window
        .desk
        .drag
        .as_ref()
        .and_then(|d| d.desktop_mark(&desktop.id));
    let help = match &keys {
        Some(keys) => format!("{} ({keys})", desktop.title),
        None => desktop.title.clone(),
    };
    let pill = system::pill_surface(
        key,
        format!("Open {}", desktop.title),
        system::PillLook::Dashed,
        t,
    )
    .role("button")
    .focusable(true)
    .a11y_value("Empty desktop")
    .help(help)
    .children(desktop.slot.map(|slot| {
        words(slot.to_string(), Type::Tag, t.text_tertiary)
            .single_line()
            .a11y_hidden()
    }))
    .children((desktop.named || desktop.slot.is_none()).then(|| {
        words(desktop.title.clone(), Type::Small, t.text_tertiary)
            .single_line()
            .truncate()
            .shrink()
            .min_w(0.0)
            .a11y_hidden()
    }))
    .on_press(move |state: &mut State, tx: &mut Tx| open_desktop(state, &id, tx));
    let pill = match keys {
        Some(keys) => pill.description(keys),
        None => pill,
    };
    pill_drop_mark(pill, mark, t)
}

fn pill_drop_mark(pill: El, mark: Option<DesktopMark>, t: &Tokens) -> El {
    match mark {
        None => pill,
        Some(DesktopMark::Source) => pill.opacity(0.45),
        Some(DesktopMark::Accepts) => pill
            .fill(t.accent.alpha(0.07))
            .border(1.0, t.accent.alpha(0.45)),
        Some(DesktopMark::Target) => pill
            .border_dash(0.0, 0.0)
            .fill(t.accent.alpha(0.14))
            .border(1.0, t.accent),
    }
}

fn nav_row(
    key: &str,
    glyph: impl Into<attn_ui::Glyph>,
    label: &str,
    keys: Option<String>,
    selected: bool,
    t: &Tokens,
) -> El {
    let row = ListRow::new(key, label)
        .lead(ListRow::place_icon(glyph, selected, t))
        .quiet_title(label.to_owned())
        .keys(keys.clone(), t)
        .current(selected)
        .build(t);
    match keys {
        Some(keys) => row.description(keys),
        None => row,
    }
}

fn line(
    state: &State,
    line: &Line,
    occurrence: usize,
    seam: Option<reorder::Seam>,
    build: &RowBuild<'_>,
    t: &Tokens,
) -> El {
    let key = line.key();
    let unique_key = if occurrence == 0 {
        key.clone()
    } else {
        format!("{key}#{}", occurrence + 1)
    };
    let shown = match line {
        Line::Agent { row, .. } => build.marked.shown(row.id.as_str()),
        _ => Shown::default(),
    };
    let draining = match line {
        Line::Agent { row, .. } => state.window.countdowns.contains_key(&row.id),
        _ => false,
    };
    let mark = state
        .window
        .desk
        .drag
        .as_ref()
        .and_then(|d| d.desktop_mark(line.desktop()));
    let keys = match line {
        Line::Desktop(desktop) if desktop.home => {
            crate::palette::label_of(state, &Action::SessionGoToDashboard)
        }
        Line::Desktop(desktop) => desktop
            .slot
            .and_then(Action::desktop_select)
            .and_then(|select| crate::palette::label_of(state, &select)),
        _ => None,
    };
    let in_current = build.in_current;
    let logos_on = build.logos_on;
    let logo_rev = build.logo_rev;
    memo(
        unique_key.clone(),
        (
            line,
            in_current,
            draining,
            seam,
            mark,
            logos_on,
            logo_rev,
            keys.clone(),
            shown,
            *t,
        ),
        || {
            ROWS_BUILT.with(|n| n.set(n.get() + 1));
            let row = match line {
                Line::Desktop(desktop) => desktop_row(key.clone(), desktop, keys.clone(), t),
                Line::Agent { desktop, leaf, row } => {
                    let bar = settling(state, row).map(|line| settling_line(&key, line, t));
                    let tile = Some((desktop.clone(), leaf.clone()));
                    let controls = row
                        .settle_run
                        .then(|| settle_button(&key, row))
                        .into_iter()
                        .chain([actions_button(&key, row, tile)]);
                    agent_row(
                        state,
                        key.clone(),
                        row,
                        in_current,
                        shown,
                        logos_on,
                        controls.collect(),
                        t,
                    )
                    .children(bar)
                }
                Line::Tile(tile) => tile_row(key.clone(), tile, in_current, t),
                Line::Tab(tab) => tab_row(key.clone(), tab, in_current, t),
            };
            let row = if occurrence > 0 {
                row.key(unique_key.clone())
            } else {
                row
            };
            drop_mark(row, mark, matches!(line, Line::Desktop(_)), t).children(seam.map(|seam| {
                let edge = match seam {
                    reorder::Seam::Above => (Some(0.0), None),
                    reorder::Seam::Below => (None, Some(0.0)),
                };
                rune::el()
                    .key(format!("{key}.seam"))
                    .pin(Some(0.0), edge.0, Some(0.0), edge.1)
                    .h(EDGE_LINE)
                    .fill(t.accent)
            }))
        },
    )
}

fn drop_mark(line: El, mark: Option<DesktopMark>, heading: bool, t: &Tokens) -> El {
    match mark {
        None => line,
        Some(DesktopMark::Source) => line.opacity(0.45),
        Some(DesktopMark::Accepts) if heading => line
            .fill(t.accent.alpha(0.07))
            .border(1.0, t.accent.alpha(0.32)),
        Some(DesktopMark::Accepts) => line,
        Some(DesktopMark::Target) => line
            .fill(t.accent.alpha(0.14))
            .border_sides([0.0, 0.0, 0.0, 3.0], t.accent),
    }
}

fn new_desktop_drop(over: bool, t: &Tokens) -> El {
    system::drop_zone("sidebar.new_desktop", "New desktop", over, t)
}

pub(super) fn line_height(line: &Line) -> f32 {
    match line {
        Line::Desktop(_) => GroupHead::height(),
        Line::Tab(_) => ListRow::compact_height(),
        _ => ListRow::height(),
    }
}

fn desktop_row(key: String, desktop: &DesktopHeader, keys: Option<String>, t: &Tokens) -> El {
    let id = desktop.id.clone();
    let dragged = desktop.id.clone();
    let home = desktop.home;
    let surface = if desktop.current {
        ListRow::well_surface(t)
    } else {
        t.bg_panel
    };
    let mut head = GroupHead::new(key.clone(), format!("Open {}", desktop.title))
        .on(surface)
        .current(desktop.current)
        .keys(keys.clone());
    if !desktop.home {
        head = head.controls([
            rename_desktop_button(&key, desktop),
            close_desktop_button(&key, desktop),
        ]);
    }
    if desktop.home {
        head = head
            .mark(system::icon(
                &attn_ui::icon::HOME,
                IconSize::Regular,
                if desktop.current {
                    t.text_primary
                } else {
                    t.text_secondary
                },
            ))
            .name(desktop.title.clone());
    } else if let Some(slot) = desktop.slot {
        head = head.mark(system::number_chip(slot, desktop.current, desktop.empty, t));
        if desktop.named {
            head = head.name(desktop.title.clone());
        }
    } else {
        head = head.name(desktop.title.clone());
    }
    let head = head
        .build(t)
        .a11y_value(match (desktop.current, desktop.empty) {
            (true, true) => "current, Empty desktop",
            (true, false) => "current",
            (false, true) => "Empty desktop",
            (false, false) => "",
        })
        .on_press(move |state: &mut State, tx: &mut Tx| match home {
            true => crate::home::go(state, false, tx),
            false => open_desktop(state, &id, tx),
        })
        .on_drag(move |state: &mut State, d: &mut rune::Drag, tx: &mut Tx| {
            reorder::drag(state, &dragged, d, tx)
        });
    match keys {
        Some(keys) => head.description(keys),
        None => head,
    }
}

/// A line along a row's edge, the seam a dragged row drops at or an agent's settling bar: two
/// points, the thinnest that still reads over the row's hover fill.
const EDGE_LINE: f32 = 2.0;

/// How much of an agent's name stays before the marks after it give way: about six
/// characters of body text, enough to tell agents apart.
const NAME_MIN_W: f32 = 64.0;

fn agent_row(
    state: &State,
    key: String,
    agent: &AgentRow,
    in_current: bool,
    shown: Shown,
    logos: bool,
    controls: Vec<system::IconButton>,
    t: &Tokens,
) -> El {
    let id = agent.id.clone();
    let surface = if in_current {
        ListRow::well_surface(t)
    } else {
        t.bg_panel
    };
    let resting = match in_current {
        true => t.text_secondary,
        false => t.text_tertiary,
    };
    let (title_kind, title_ink) = agent_title(
        agent.state,
        agent.asks > 0,
        agent.selected,
        false,
        resting,
        t,
    );
    let name = words(agent.name.clone(), title_kind, title_ink)
        .key(format!("{key}.name"))
        .single_line()
        .truncate()
        .shrink()
        .min_w(NAME_MIN_W);
    let row = ListRow::new(key.clone(), format!("Open {}", agent.name))
        .on(surface)
        .opaque()
        .in_view(agent.selected);
    let ground = row.ground(t);
    let mut row = row
        .lead(lead(state, &key, agent, logos, None).build(ground, t))
        .title_el(name)
        .tint(agent_tint(shown.picked, agent.offline, t))
        .hover_controls(controls);
    if let Some(pr) = &agent.pr {
        row = row.badge(crate::desktop::provenance::badge_view(&key, pr, t));
    }
    row = row.mark_control(crate::asks::opener(&key, agent, t));
    if let Some(chain) = &agent.chain {
        row = crate::desktop::chain::on_row(row, &key, agent.id.as_str(), chain, t);
    }
    if let Some(run) = &agent.run {
        row = row.badge(crate::desktop::provenance::run_view(&key, run, t));
    }
    if agent.state == AgentState::Recoverable {
        row = row.badge(
            words("recoverable", Type::Mono, t.text_tertiary).key(format!("{key}.recoverable")),
        );
    }
    let row = row
        .build(t)
        .a11y_value(agent.state.wire())
        .help(agent.hover())
        .on_press(move |state: &mut State, tx: &mut Tx| open_agent(state, &id, tx))
        .on_drag(|state: &mut State, d: &mut rune::Drag, tx: &mut Tx| {
            crate::desktop::drag::gesture(state, d, tx, crate::desktop::drag::Owner::Sidebar)
        });
    let row = if shown.opened {
        ListRow::ringed(row, t)
    } else {
        row
    };
    match &agent.chain {
        Some(_) => crate::desktop::chain::row_hovers(row, &key, agent.id.as_str()),
        None => row,
    }
}

fn rename_desktop_button(row_key: &str, desktop: &DesktopHeader) -> system::IconButton {
    let (id, under) = (desktop.id.clone(), format!("{row_key}.rename"));
    control(
        row_key,
        "rename",
        format!("Rename {}", desktop.title),
        attn_ui::glyph::PENCIL,
        move |state, tx| rename::desktop(state, &id, rename::Opener::Control(under.clone()), tx),
    )
}

fn settle_button(row_key: &str, agent: &AgentRow) -> system::IconButton {
    let id = agent.id.clone();
    control(
        row_key,
        "settle",
        format!("Settle {}", agent.name),
        "✓",
        move |state, tx| actions::settle(state, &id, tx),
    )
}

fn close_desktop_button(row_key: &str, desktop: &DesktopHeader) -> system::IconButton {
    let id = desktop.id.clone();
    control(
        row_key,
        "close",
        format!("Close {}", desktop.title),
        "×",
        move |state, tx| {
            crate::dispatch::dispatch(
                state,
                Action::CloseDesktop {
                    desktop: id.clone(),
                },
                tx,
            );
        },
    )
}

pub(crate) fn actions_button(
    row_key: &str,
    agent: &AgentRow,
    tile: Option<(String, String)>,
) -> system::IconButton {
    control(
        row_key,
        "actions",
        format!("Actions for {}", agent.name),
        "•••",
        opens_actions(row_key, agent, tile),
    )
}

fn opens_actions(
    row_key: &str,
    agent: &AgentRow,
    tile: Option<(String, String)>,
) -> impl Fn(&mut State, &mut Tx) + 'static {
    let (id, name, under) = (
        agent.id.clone(),
        agent.name.clone(),
        format!("{row_key}.actions"),
    );
    move |state, tx| session_menu::open(state, &id, name.clone(), under.clone(), tile.clone(), tx)
}

fn control(
    row_key: &str,
    name: &str,
    label: String,
    glyph: impl Into<attn_ui::Glyph>,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> system::IconButton {
    row_control(row_key, name, label, glyph).on_press(press)
}

pub(crate) fn follow_countdowns(state: &mut State, now_ms: i64) -> bool {
    let counting = |s: &&attn_protocol::Session| {
        matches!(model::Settling::of(s), model::Settling::Counting(_))
    };
    if state.window.countdowns.is_empty() && !state.facts.sessions.iter().any(|s| counting(&s)) {
        return false;
    }
    let on_screen = crate::desktop::on_screen_sessions(state);
    let off_screen: Vec<(attn_protocol::SessionID, String)> = state
        .facts
        .sessions
        .iter()
        .filter(|s| counting(s) && !on_screen.contains(&s.id))
        .filter_map(|s| Some((s.id.clone(), s.auto_settle_fires_at.clone()?)))
        .collect();
    let countdowns = &mut state.window.countdowns;
    let before = countdowns.len();
    countdowns.retain(|id, c| {
        off_screen
            .iter()
            .any(|(i, at)| i == id && *at == c.fires_at)
    });
    let mut changed = countdowns.len() != before;
    for (id, fires_at) in off_screen {
        countdowns.entry(id).or_insert_with(|| {
            changed = true;
            countdown(fires_at, now_ms)
        });
    }
    changed
}

pub(crate) fn logos(state: &State) -> bool {
    crate::setting::on(&state.facts.settings, HARNESS_LOGOS)
}

/// How long the countdown of `fires_at` has left at `now_ms`.
pub(crate) fn countdown(fires_at: String, now_ms: i64) -> Countdown {
    let left_ms = queue::epoch_ms(&fires_at).map_or(0, |at| (at - now_ms).max(0));
    Countdown::seen(fires_at, std::time::Duration::from_millis(left_ms as u64))
}

pub(crate) fn settling<'a>(state: &'a State, agent: &AgentRow) -> Option<SettlingLine<'a>> {
    match &agent.settling {
        model::Settling::Off => None,
        model::Settling::Held => Some(SettlingLine::Held),
        model::Settling::Counting(_) => Some(SettlingLine::Counting(
            state.window.countdowns.get(&agent.id),
        )),
    }
}

/// `agent`'s mark in the row or pill `row_key`, with `own` in place of its harness's logo.
pub(crate) fn lead<'a>(
    state: &State,
    row_key: &'a str,
    agent: &'a AgentRow,
    logos: bool,
    own: Option<&'a attn_ui::Glyph>,
) -> AgentLead<'a> {
    AgentLead {
        key: Some(row_key),
        id: Some(agent.id.as_str()),
        face: match own.filter(|_| logos || !agent.offline) {
            Some(own) => AgentFace::Own(own),
            None if logos => AgentFace::Logo(crate::harness::logo::of(state, &agent.agent)),
            None => AgentFace::Dot,
        },
        state: Some(agent.state),
        offline: agent.offline,
        ringed: crate::harness::catalog::normalize(&agent.agent)
            != crate::harness::catalog::TERMINAL,
        said: Some(agent.lead()),
        slot: None,
    }
}

pub(crate) fn state_mark(row_key: &str, agent: &AgentRow, size: DotSize, t: &Tokens) -> El {
    rune::row()
        .key(format!("{row_key}.state"))
        .role("img")
        .label(agent.lead())
        .a11y_value(agent.state.wire())
        .child(system::state_dot(
            agent.state.ink(t),
            agent.offline,
            size,
            t,
        ))
}

fn tile_row(key: String, tile: &TileRow, in_current: bool, t: &Tokens) -> El {
    let (desktop, leaf) = (tile.desktop.clone(), tile.id.clone());
    let surface = if in_current {
        ListRow::well_surface(t)
    } else {
        t.bg_panel
    };
    let ground = if tile.selected {
        if in_current {
            t.bg_selected
        } else {
            t.bg_elevated
        }
    } else {
        surface
    };
    let (title_kind, title_ink) = if tile.selected {
        (Type::Name, t.text_primary)
    } else if in_current {
        (Type::Body, t.text_secondary)
    } else {
        (Type::Body, t.text_tertiary)
    };
    let controls = [move_tile_button(&key, tile)]
        .into_iter()
        .chain((tile.kind == crate::browser::KIND).then(|| reload_tile_button(&key, tile)))
        .chain([close_tile_button(&key, tile)]);
    let lead = match &tile.tabs {
        Some(tabs) => fold_tabs_button(&key, tile, *tabs == TabsUnder::Listed, t),
        None => system::icon(tile.icon(), IconSize::Regular, t.text_tertiary),
    };
    let row = ListRow::new(key.clone(), format!("Open {}", tile.title))
        .on(surface)
        .opaque()
        .lead(lead)
        .title_el(
            words(tile.title.clone(), title_kind, title_ink)
                .single_line()
                .truncate()
                .shrink(),
        );
    let row = match tile.tabs {
        Some(TabsUnder::Folded { count, unread }) => {
            let row = if unread {
                row.aside(system::unread_dot(t))
            } else {
                row
            };
            row.aside(words(count.to_string(), Type::Small, t.text_tertiary).single_line())
                .value(match unread {
                    true => format!("{count} tabs, unread"),
                    false => format!("{count} tabs"),
                })
        }
        _ => match &tile.unread {
            Some(unread) => row
                .aside(system::unread_mark(unread, t))
                .value(unread.spoken()),
            None => row,
        },
    };
    row.aside(system::quiet_tag(
        format!("{key}.kind"),
        tile.word(),
        ground,
        t,
    ))
    .hover_controls(controls)
    .in_view(tile.selected)
    .build(t)
    .on_press(move |state: &mut State, tx: &mut Tx| open_tile(state, &desktop, &leaf, tx))
    .on_drag(|state: &mut State, d: &mut rune::Drag, tx: &mut Tx| {
        crate::desktop::drag::gesture(state, d, tx, crate::desktop::drag::Owner::Sidebar)
    })
}

fn fold_tabs_button(row_key: &str, tile: &TileRow, open: bool, t: &Tokens) -> El {
    let page = tile_key(tile);
    let (mark, does) = match open {
        true => (&attn_ui::icon::DISCLOSE_OPEN, "Hide"),
        false => (&attn_ui::icon::DISCLOSE_CLOSED, "Show"),
    };
    El::from(
        system::icon_button(
            format!("{row_key}.fold"),
            format!("{does} the tabs of {}", tile.title),
            mark,
            IconSize::Regular,
        )
        .size(system::Size::Small)
        .ink(t.text_secondary)
        .on_press(move |state: &mut State, _: &mut Tx| tab_folds::toggle(state, &page))
        .build(t),
    )
    .expanded(open)
}

fn tab_row(key: String, tab: &TabRow, in_current: bool, t: &Tokens) -> El {
    let page = attn_client::TileKey {
        desktop: tab.desktop.clone(),
        tile: tab.tile.clone(),
    };
    let (id, index) = (tab.id.clone(), tab.index);
    let surface = if in_current {
        ListRow::well_surface(t)
    } else {
        t.bg_panel
    };
    let ink = match (in_current, tab.shown) {
        (_, false) => t.text_tertiary,
        (true, true) => t.text_primary,
        (false, true) => t.text_secondary,
    };
    let mark = match (tab.pinned, tab.shown) {
        (true, _) => system::icon(&attn_ui::icon::PIN, IconSize::Small, ink),
        (false, true) => system::dot(ink, DotShape::Filled, DotSize::Regular),
        (false, false) => system::dot(ink, DotShape::Hollow, DotSize::Regular),
    };
    let what = if tab.pinned { "pinned tab" } else { "tab" };
    let close = (!tab.pinned).then(|| {
        let (closed, id) = (page.clone(), tab.id.clone());
        control(
            &key,
            "close",
            format!("Close tab {}", tab.title),
            attn_ui::glyph::TIMES,
            move |state, tx| crate::browser::close_tab(state, &closed, &id, tx),
        )
    });
    let (middle, middle_id) = (page.clone(), tab.id.clone());
    let row = ListRow::new(key, format!("Show {what} {}", tab.title))
        .on(surface)
        .opaque()
        .compact()
        .depth(1)
        .tree_lines(TreeLines {
            through: Vec::new(),
            more: !tab.last,
        })
        .tint(tab.shown.then_some(t.brand))
        .lead(mark)
        .title_el(
            words(tab.title.clone(), Type::Small, ink)
                .single_line()
                .truncate()
                .shrink(),
        );
    let row = match &tab.unread {
        Some(unread) => row.aside(system::unread_mark(unread, t)),
        None => row,
    };
    let said: Vec<String> = (tab.shown.then(|| "shown".to_owned()).into_iter())
        .chain(tab.unread.as_ref().map(system::Unread::spoken))
        .collect();
    let row = match said.is_empty() {
        true => row,
        false => row.value(said.join(", ")),
    };
    let row = match close {
        Some(close) if tab.shown => {
            let close = close.size(system::Size::Small).build(t);
            row.controls([El::from(close)], system::Reveal::Always)
        }
        close => row.hover_controls(close),
    };
    row.build(t)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            crate::browser::show_stored_tab(state, page.clone(), &id, index, tx)
        })
        .on_middle_press(move |state: &mut State, tx: &mut Tx| {
            crate::browser::close_tab(state, &middle, &middle_id, tx)
        })
}

fn tile_key(tile: &TileRow) -> attn_client::TileKey {
    attn_client::TileKey {
        desktop: tile.desktop.clone(),
        tile: tile.id.clone(),
    }
}

fn move_tile_button(row_key: &str, tile: &TileRow) -> system::IconButton {
    let (desktop, leaf) = (tile.desktop.clone(), tile.id.clone());
    control(
        row_key,
        "move",
        format!("Move {} to desktop", tile.title),
        &attn_ui::icon::OVERVIEW,
        move |state, tx| {
            crate::palette::open_move_to_desktop(state, desktop.clone(), leaf.clone(), tx)
        },
    )
}

fn close_tile_button(row_key: &str, tile: &TileRow) -> system::IconButton {
    let (desktop, leaf) = (tile.desktop.clone(), tile.id.clone());
    control(
        row_key,
        "close",
        format!("Close {}", tile.title),
        "×",
        move |state, tx| crate::desktop::remove_tile(state, desktop.clone(), leaf.clone(), tx),
    )
}

fn reload_tile_button(row: &str, tile: &TileRow) -> system::IconButton {
    let page = tile_key(tile);
    system::icon_button(
        format!("{row}.reload"),
        format!("Reload {}", tile.title),
        attn_ui::glyph::RELOAD,
        IconSize::Small,
    )
    .on_press(move |_: &mut State, _: &mut Tx| crate::browser::reload(&page))
}

fn tile_header_of(state: &State, session: &attn_protocol::SessionID) -> String {
    let pane = state
        .facts
        .current_desktop()
        .and_then(|d| d.panes.iter().find(|p| p.session_id == session.as_str()))
        .map(|p| p.pane_id.clone())
        .unwrap_or_default();
    format!("tile.{pane}.header")
}

pub(crate) fn open_tile(state: &mut State, desktop: &str, tile: &str, tx: &mut Tx) {
    let action = crate::Action::OpenTile {
        desktop: desktop.into(),
        tile: tile.into(),
    };
    crate::dispatch(state, action, tx);
}

pub(crate) fn open_agent(state: &mut State, session: &attn_protocol::SessionID, tx: &mut Tx) {
    open_agent_beside(state, session, None, tx);
}

/// Shows the agent `session`; one on no desktop gets a tile beside that of the agent `beside`.
pub(crate) fn open_agent_beside(
    state: &mut State,
    session: &attn_protocol::SessionID,
    beside: Option<&attn_protocol::SessionID>,
    tx: &mut Tx,
) {
    crate::asks::tile::land(state, session);
    reach_agent(state, session, beside, tx);
}

/// Goes to the tile of `session` and leaves what it shows as it is.
pub(crate) fn reach_agent(
    state: &mut State,
    session: &attn_protocol::SessionID,
    beside: Option<&attn_protocol::SessionID>,
    tx: &mut Tx,
) {
    let tiled = pane_of(state, session);
    if let Some((desktop, leaf)) = &tiled
        && !crate::desktop::is_popped(state, desktop, leaf)
    {
        crate::desktop::give_keyboard(state, desktop, leaf, tx);
    }
    show_agent_beside(state, session, beside, tx);
    if tiled.is_none() {
        crate::desktop::arrival::hand_keyboard(state);
    }
}

pub(crate) fn show_agent(state: &mut State, session: &attn_protocol::SessionID, tx: &mut Tx) {
    crate::asks::tile::land(state, session);
    show_agent_beside(state, session, None, tx);
}

fn show_agent_beside(
    state: &mut State,
    session: &attn_protocol::SessionID,
    beside: Option<&attn_protocol::SessionID>,
    tx: &mut Tx,
) {
    let shown = pane_of(state, session);
    if let Some((desktop, leaf)) = &shown
        && state.window.desk.pick(desktop, leaf)
    {
        tx.instant();
    }
    let from_home = state.window.view == View::Home;
    state.window.shows_asked += 1;
    let this_show = state.window.shows_asked;
    crate::shell::show_desktop(state, tx);
    state.window.follow_next_turn = false;
    if let Some((desktop, leaf)) = &shown
        && crate::desktop::show_here(state, desktop, leaf, tx)
    {
        return;
    }
    let awaited = crate::desktop::arrival::Shown::Session(session.as_str().to_owned());
    crate::desktop::arrival::expect(state, awaited.clone(), true, tx);
    let session_id = session.clone();
    let beside_session_id = beside.cloned();
    state.ask(
        |request_id| DesktopShowSessionMessage {
            request_id,
            session_id,
            beside_session_id,
            ..DesktopShowSessionMessage::new()
        },
        move |state: &mut State, answer, tx: &mut Tx| {
            let Err(reason) = answer.outcome() else {
                return;
            };
            crate::desktop::arrival::forget(state, &awaited);
            let latest = state.window.shows_asked == this_show;
            let lost = latest
                && shown.as_ref().is_some_and(|(desktop, _)| {
                    crate::desktop::take_back_ahead(state, desktop, tx)
                });
            let text = if lost {
                crate::desktop::lost_while_switching(&reason)
            } else {
                format!("Could not show that agent: {reason}")
            };
            state.window.notify(text, tx);
            if !latest {
                return;
            }
            if from_home && state.window.view == View::Desktop {
                state.window.go_home();
            }
            let keyboard_went_there = shown.is_some_and(|(desktop, pane)| {
                state
                    .window
                    .keyboard
                    .as_ref()
                    .is_some_and(|k| k.desktop == desktop && k.pane == pane)
            });
            if keyboard_went_there {
                keyboard_to_screen(state, tx);
            }
        },
        tx,
    );
}

pub(crate) fn row_source_at(state: &State, path: &str) -> Option<crate::desktop::drag::Source> {
    let all = lines(state);
    let mut seen_sessions: std::collections::HashMap<&str, usize> =
        std::collections::HashMap::new();
    if let Some(found) = all.iter().find_map(|line| {
        let occurrence = match line {
            Line::Agent { row, .. } => {
                let count = seen_sessions.entry(row.id.as_str()).or_insert(0);
                let current = *count;
                *count += 1;
                current
            }
            _ => 0,
        };
        let key = line.key();
        let unique = if occurrence == 0 {
            key
        } else {
            format!("{key}#{}", occurrence + 1)
        };
        if !path_holds(path, &unique) {
            return None;
        }
        match line {
            Line::Agent { desktop, leaf, row } => Some(crate::desktop::drag::Source::Row {
                desktop: desktop.clone(),
                leaf: leaf.clone(),
                label: row.name.clone(),
            }),
            Line::Tile(tile) => Some(crate::desktop::drag::Source::Row {
                desktop: tile.desktop.clone(),
                leaf: tile.id.clone(),
                label: tile.title.clone(),
            }),
            Line::Desktop(_) | Line::Tab(_) => None,
        }
    }) {
        return Some(found);
    }
    automation_row_at(state, path).map(|run| crate::desktop::drag::Source::Row {
        desktop: run.desktop,
        leaf: run.leaf,
        label: run.row.name,
    })
}

fn path_holds(path: &str, key: &str) -> bool {
    let segment = rune::path_segment(key);
    path.split('/').any(|s| s == segment)
}

fn automation_row_at(state: &State, path: &str) -> Option<model::AutomationRunLine> {
    let session = path
        .split('/')
        .find_map(|segment| segment.strip_prefix("sidebar.session."))?;
    let section = automations(state);
    section
        .active
        .into_iter()
        .chain(
            state
                .window
                .automations_finished_open
                .then_some(section.finished)
                .into_iter()
                .flatten(),
        )
        .find(|run| run.row.id.as_str() == session)
}

pub(crate) fn pane_of(
    state: &State,
    session: &attn_protocol::SessionID,
) -> Option<(String, String)> {
    state.facts.desktops.iter().find_map(|d| {
        let pane = d.panes.iter().find(|p| p.session_id == session.as_str())?;
        Some((d.id.clone(), pane.pane_id.clone()))
    })
}

pub(crate) fn give_way_to_an_agent_alone(state: &mut State, tx: &mut Tx) {
    if !crate::desktop::shows_an_agent_alone(state) {
        return;
    }
    let window = &mut state.window;
    let held =
        window.agent_list_open || window.agent_filter.focused || window.queue_cursor.is_some();
    window.agent_list_open = false;
    window.agent_filter = rune::TextEdit::default();
    window.queue_cursor = None;
    if held {
        keyboard_to_screen(state, tx);
    }
}

pub(crate) fn keyboard_to_screen(state: &mut State, tx: &mut Tx) {
    let pane = state
        .window
        .on_screen(&state.facts)
        .and_then(|session| pane_of(state, &session));
    match pane {
        Some((desktop, leaf)) => {
            crate::desktop::give_keyboard(state, &desktop, &leaf, tx);
        }
        None => tx.blur(),
    }
}

pub(crate) fn open_desktop(state: &mut State, desktop: &str, tx: &mut Tx) {
    let action = crate::Action::GoToDesktop {
        desktop: desktop.into(),
    };
    crate::dispatch(state, action, tx);
}

pub(crate) fn line_against_tiles(islands: bool) -> f32 {
    if islands { 0.0 } else { 1.0 }
}
