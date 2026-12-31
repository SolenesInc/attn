use attn_protocol::{
    StartUpdateMessage, UpdateFailureReason, UpdateMachineRole, UpdateOutpostMessage,
    UpdateOutpostProgress, UpdateOutpostState, UpdatePhase, UpdateRun,
};
use attn_ui::Tokens;
use attn_ui::blocks::{self, BannerTone};
use attn_ui::system::Button;
use rune::{Cx, El, Tx};

use crate::State;
use crate::closing::{Closing, Tick};
use crate::requests::Refused;
use attn_client::{Connection, Facts};

const CLOSED_PREF: &str = "update_run.closed";
#[derive(Default)]
pub(crate) struct Banner {
    closed: Option<String>,
    closing: Closing,
}

pub(crate) fn is_open(run: &UpdateRun) -> bool {
    !matches!(run.phase, UpdatePhase::Done | UpdatePhase::Failed)
}

pub(crate) fn failed_outposts(run: &UpdateRun) -> Vec<&UpdateOutpostProgress> {
    if run.phase != UpdatePhase::Failed {
        return Vec::new();
    }
    run.outposts
        .iter()
        .filter(|o| o.state == UpdateOutpostState::Failed && is_outpost(o))
        .collect()
}

/// Whether an update under way brings the outpost to its build, so that nobody has to update it.
pub(crate) fn brings(facts: &Facts, outpost: &str) -> bool {
    let home = facts.update_run.as_ref().as_ref();
    let mut open = home
        .into_iter()
        .chain(facts.machine.update_run.as_deref())
        .filter(|run| is_open(run));
    open.any(|run| match run.outposts.iter().find(|o| o.id == outpost) {
        Some(row) => is_outpost(row) && !left_behind(row),
        None => matches!(run.phase, UpdatePhase::Preparing | UpdatePhase::Staging),
    })
}

fn left_behind(row: &UpdateOutpostProgress) -> bool {
    matches!(
        row.state,
        UpdateOutpostState::Failed | UpdateOutpostState::Skipped
    )
}

fn updating(facts: &Facts, outpost: &str) -> bool {
    let mut outposts = facts.outposts.iter();
    outposts.any(|o| o.id == outpost && crate::outpost::updating(o))
}

/// Whether the finished update asks to update the outpost again, so that nothing else has to ask.
pub(crate) fn asks_for(state: &State, outpost: &str) -> bool {
    current(state).is_some_and(|run| {
        let away = not_back(run, &state.facts);
        away.iter().any(|id| id == outpost)
    })
}

/// The outposts of a finished update that got the build, were not seen again, and had no update of their own since.
fn not_back(run: &UpdateRun, facts: &Facts) -> Vec<String> {
    if run.phase != UpdatePhase::Done {
        return Vec::new();
    }
    run.outposts
        .iter()
        .filter(|o| {
            is_outpost(o) && left_behind(o) && o.reason == Some(UpdateFailureReason::NotBack)
        })
        .filter(|o| {
            let mut outposts = facts.outposts.iter();
            !outposts.any(|row| row.id == o.id && row.update.is_some())
        })
        .map(|o| o.id.clone())
        .collect()
}

fn is_outpost(row: &UpdateOutpostProgress) -> bool {
    row.role
        .as_ref()
        .is_none_or(|role| *role == UpdateMachineRole::Outpost)
}

fn row(run: &UpdateRun, role: UpdateMachineRole) -> Option<&UpdateOutpostProgress> {
    run.outposts.iter().find(|o| o.role.as_ref() == Some(&role))
}

fn version(build: &str) -> &str {
    build.split(" (").next().unwrap_or(build)
}

#[derive(Clone)]
pub(crate) enum RowAction {
    Update,
    UpdateOutpost(String),
    Open(String),
    Copy(String),
}

impl RowAction {
    pub(crate) fn of(row: &UpdateOutpostProgress) -> Option<RowAction> {
        row.action.as_deref().map(|action| match action {
            "Update" => RowAction::Update,
            "Update outpost" => RowAction::UpdateOutpost(row.id.clone()),
            url if url.starts_with("https://") || url.starts_with("http://") => {
                RowAction::Open(url.to_owned())
            }
            command => RowAction::Copy(command.to_owned()),
        })
    }

    /// Whether it would start what already runs.
    pub(crate) fn under_way(&self, facts: &Facts) -> bool {
        matches!(self, RowAction::UpdateOutpost(id) if updating(facts, id))
    }

    fn needs_daemon(&self) -> bool {
        matches!(self, RowAction::Update | RowAction::UpdateOutpost(_))
    }
}

pub(crate) struct HomeSays {
    pub(crate) tone: BannerTone,
    pub(crate) head: String,
    pub(crate) note: Option<String>,
    pub(crate) action: Option<RowAction>,
}

pub(crate) fn home_says(run: &UpdateRun) -> Option<HomeSays> {
    if !matches!(run.install_kind.as_str(), "home" | "fleet") {
        return None;
    }
    let home = row(run, UpdateMachineRole::Home)?;
    let this = row(run, UpdateMachineRole::AppMachine);
    let builds = || {
        let theirs = version(home.build.as_deref().unwrap_or_default());
        let ours = version(this.and_then(|r| r.build.as_deref()).unwrap_or_default());
        format!(
            "{} {theirs} · {} {ours}",
            home.name,
            crate::machine::this_machine()
        )
    };
    if is_open(run) {
        return Some(HomeSays {
            tone: BannerTone::Calm,
            head: format!("Updating {} to {}", home.name, version(&run.target_build)),
            note: None,
            action: None,
        });
    }
    if run.phase == UpdatePhase::Done {
        let mut left_behind = run
            .outposts
            .iter()
            .filter(|o| is_outpost(o) && left_behind(o));
        let left = left_behind
            .clone()
            .find(|o| RowAction::of(o).is_some())
            .or_else(|| left_behind.next());
        return Some(match left {
            None => HomeSays {
                tone: BannerTone::Good,
                head: format!("Updated {}.", home.name),
                note: None,
                action: None,
            },
            Some(outpost) => HomeSays {
                tone: BannerTone::Warn,
                head: if outpost.reason == Some(UpdateFailureReason::NotBack) {
                    format!(
                        "Updated {}; {} switched and did not connect again.",
                        home.name, outpost.name
                    )
                } else {
                    format!(
                        "Updated {}; {} stays on its build.",
                        home.name, outpost.name
                    )
                },
                note: outpost.detail.clone(),
                action: RowAction::of(outpost),
            },
        });
    }
    if let Some(this) =
        this.filter(|r| r.reason.is_some() || r.state == UpdateOutpostState::Skipped)
    {
        let head = if this.reason == Some(UpdateFailureReason::Behind) {
            format!(
                "{} is behind {}.",
                crate::machine::this_machine_title(),
                home.name
            )
        } else {
            format!("{} runs another build.", home.name)
        };
        let action = RowAction::of(this);
        let note = match (&action, this.detail.as_deref().filter(|d| !d.is_empty())) {
            (None, Some(detail)) => detail.to_owned(),
            _ => builds(),
        };
        return Some(HomeSays {
            tone: BannerTone::Warn,
            head,
            note: Some(note),
            action,
        });
    }
    let Some(failed) = run.outposts.iter().find(|o| o.reason.is_some()) else {
        return Some(HomeSays {
            tone: BannerTone::Bad,
            head: "Update failed.".to_owned(),
            note: run.outcome.clone().filter(|o| !o.is_empty()),
            action: None,
        });
    };
    Some(HomeSays {
        tone: BannerTone::Bad,
        head: format!(
            "Update failed: {}: {}.",
            failed.name,
            failed
                .reason
                .as_ref()
                .map_or("", UpdateFailureReason::as_str)
                .replace('_', " ")
        ),
        note: failed.detail.clone(),
        action: RowAction::of(failed),
    })
}

pub(crate) fn current(state: &State) -> Option<&UpdateRun> {
    let own = state.facts.machine.update_run.as_deref();
    let home = state.facts.update_run.as_ref().as_ref();
    match &state.facts.connection {
        Connection::HomeUnreachable(_) => own.filter(|run| run.phase != UpdatePhase::Done),
        _ => match (own.filter(|run| run.install_kind != "home"), home) {
            (Some(own), Some(home)) if home.created_at >= own.created_at => Some(home),
            (Some(own), _) => Some(own),
            (None, home) => home,
        },
    }
}

fn reachable(state: &State) -> bool {
    match state.facts.connection {
        Connection::HomeUnreachable(_) => state.facts.machine.connected,
        ref connection => *connection == Connection::Connected,
    }
}

pub(crate) fn run_action(action: &RowAction, state: &mut State, tx: &mut Tx) {
    match action {
        RowAction::Update if matches!(state.facts.connection, Connection::HomeUnreachable(_)) => {
            let id = state.next_request_id();
            let command = StartUpdateMessage {
                request_id: Some(id.clone()),
                ..StartUpdateMessage::new()
            };
            state.act_on(
                attn_client::Reach::Machine,
                id,
                &command,
                Refused::Bare,
                |_, _, _| {},
                tx,
            );
        }
        RowAction::Update => start(state, None, tx),
        RowAction::UpdateOutpost(id) => update_outpost(state, id),
        RowAction::Open(url) => {
            if let Err(why) = tx.open_url(url) {
                eprintln!("attn-app: could not open {url}: {why}");
            }
        }
        RowAction::Copy(command) => tx.copy(command.clone()),
    }
}

fn update_outpost(state: &State, id: &str) {
    let _ = state.daemon.send(&UpdateOutpostMessage {
        id: id.to_owned(),
        ..UpdateOutpostMessage::new()
    });
}

pub(crate) fn action_text(action: &RowAction) -> &'static str {
    match action {
        RowAction::Update => "Update",
        RowAction::UpdateOutpost(_) => "Update outpost",
        RowAction::Open(_) => "Open release",
        RowAction::Copy(_) => "Copy command",
    }
}

pub(crate) fn action_button(action: &RowAction) -> Button {
    Button::new(action_text(action))
}

fn closes_by_itself(run: &UpdateRun) -> bool {
    run.phase == UpdatePhase::Done && !run.outposts.iter().any(left_behind)
}

fn phase_text(phase: &UpdatePhase) -> &str {
    match phase {
        UpdatePhase::Preparing => "Building the update.",
        UpdatePhase::Staging => "Getting the update ready.",
        UpdatePhase::Applying => {
            "Installing the update. attn will restart; your agents keep running."
        }
        UpdatePhase::HomeRestarted => "attn restarted.",
        UpdatePhase::Outposts => "Finishing up.",
        UpdatePhase::Done | UpdatePhase::Failed | UpdatePhase::Unrecognized(_) => phase.as_str(),
    }
}

pub(crate) fn outpost_step(outpost: &UpdateOutpostProgress) -> &str {
    match outpost.state {
        UpdateOutpostState::Staging => match outpost.detail.as_deref() {
            Some("connecting") => "Connecting.",
            Some("building") => "Building attn for Linux.",
            Some("downloading") => "Downloading attn for Linux.",
            Some("sending") => "Copying it over.",
            Some("verifying") => "Checking it runs.",
            _ => "Getting ready.",
        },
        UpdateOutpostState::Staged => "Ready.",
        UpdateOutpostState::Switching => "Switching to the new build.",
        UpdateOutpostState::Done => "Up to date.",
        UpdateOutpostState::Failed
        | UpdateOutpostState::Skipped
        | UpdateOutpostState::Unrecognized(_) => outpost
            .detail
            .as_deref()
            .unwrap_or_else(|| outpost.state.as_str()),
    }
}

fn outpost_notes(outposts: &[UpdateOutpostProgress]) -> Vec<(&str, String)> {
    let mut groups: Vec<(&str, Vec<&UpdateOutpostProgress>)> = Vec::new();
    for outpost in outposts {
        let step = outpost_step(outpost);
        match groups.iter_mut().find(|(said, _)| *said == step) {
            Some((_, group)) => group.push(outpost),
            None => groups.push((step, vec![outpost])),
        }
    }
    groups
        .into_iter()
        .map(|(step, group)| {
            let names: Vec<&str> = group.iter().map(|o| o.name.as_str()).collect();
            (
                group[0].id.as_str(),
                format!("{}: {step}", crate::outpost::names(&names)),
            )
        })
        .collect()
}

fn shown(state: &State) -> Option<&UpdateRun> {
    let run = current(state)?;
    let closed = match &state.window.update_run.closed {
        Some(id) => Some(id.clone()),
        None => crate::frame::pref_string(CLOSED_PREF),
    };
    (closed.as_deref() != Some(run.id.as_str())).then_some(run)
}

pub(crate) fn shows_home_update(state: &State) -> bool {
    shown(state).and_then(home_says).is_some()
}

pub(crate) fn follow(state: &mut State, tx: &mut Tx) {
    let due = shown(state)
        .filter(|run| closes_by_itself(run))
        .map(|run| run.id.clone());
    state.window.update_run.closing.follow(due, tx);
}

pub(crate) fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    match state.window.update_run.closing.poll(now, tx) {
        Tick::Same => false,
        Tick::Changed => true,
        Tick::RanOut => {
            close(state);
            true
        }
    }
}

fn hold(state: &mut State, inside: bool, tx: &mut Tx) {
    state.window.update_run.closing.hold(inside, tx);
}

fn close(state: &mut State) {
    let Some(id) = current(state).map(|run| run.id.clone()) else {
        return;
    };
    let banner = &mut state.window.update_run;
    banner.closing.stop();
    crate::frame::set_pref_string(CLOSED_PREF, &id);
    banner.closed = Some(id);
}

pub(crate) fn start(state: &mut State, without: Option<Vec<String>>, tx: &mut Tx) {
    state.act(
        |request_id| StartUpdateMessage {
            request_id: Some(request_id),
            without_outposts: without,
            ..StartUpdateMessage::new()
        },
        Refused::Bare,
        |_, _, _| {},
        tx,
    );
}

fn tone(run: &UpdateRun) -> BannerTone {
    if is_open(run) {
        BannerTone::Calm
    } else if run.phase == UpdatePhase::Failed {
        BannerTone::Bad
    } else if closes_by_itself(run) {
        BannerTone::Good
    } else {
        BannerTone::Warn
    }
}

pub(crate) fn banner(state: &State, t: &Tokens, cx: &Cx<State>) -> Option<El> {
    let banner = said(state)?.details(crate::shell::opens_details(crate::shell::Band::UpdateRun));
    Some(banner.build(t, cx))
}

pub(crate) fn identity(state: &State) -> Option<String> {
    shown(state).map(|run| format!("{}:{}", run.id, run.phase))
}

pub(crate) fn said(state: &State) -> Option<blocks::Banner> {
    let run = shown(state)?;
    let connected = state.facts.connection == Connection::Connected;
    let open = is_open(run);
    if let Some(home) = home_says(run) {
        return Some(home_banner(state, run, home, reachable(state)));
    }
    let says = if open {
        phase_text(&run.phase).to_owned()
    } else {
        run.outcome.clone().unwrap_or_default()
    };
    let mut banner = blocks::Banner::new("update-run", "attn update", tone(run))
        .value(run.phase.as_str())
        .says("update-run.text", says)
        .on_hover(hold);
    if open {
        for (id, note) in outpost_notes(&run.outposts) {
            banner = banner.item().note(format!("update-run.outpost.{id}"), note);
        }
    }
    if run.phase == UpdatePhase::Failed {
        banner = banner.action(
            "update-run.retry",
            Button::new("Retry").disabled(!connected),
            |state: &mut State, tx: &mut Tx| start(state, None, tx),
        );
    }
    let failed = failed_outposts(run);
    if !failed.is_empty() {
        let label = match failed.as_slice() {
            [one] => format!("Update without {}", one.name),
            many => format!("Update without {} outposts", many.len()),
        };
        let ids: Vec<String> = failed.iter().map(|o| o.id.clone()).collect();
        banner = banner.action(
            "update-run.without",
            Button::new(label).disabled(!connected),
            move |state: &mut State, tx: &mut Tx| start(state, Some(ids.clone()), tx),
        );
    }
    let away = not_back(run, &state.facts);
    if !away.is_empty() {
        let label = match away.len() {
            1 => "Update outpost",
            _ => "Update outposts",
        };
        banner = banner.action(
            "update-run.action",
            Button::new(label).disabled(!connected),
            move |state: &mut State, _: &mut Tx| {
                for id in &away {
                    update_outpost(state, id);
                }
            },
        );
    }
    if let Some(seconds) = state.window.update_run.closing.seconds(&run.id) {
        banner = banner.countdown("update-run.countdown", seconds);
    }
    if !open {
        banner = banner.dismiss("update-run.dismiss", "Dismiss update", close);
    }
    Some(banner)
}

fn home_banner(state: &State, run: &UpdateRun, home: HomeSays, connected: bool) -> blocks::Banner {
    let mut banner = blocks::Banner::new("update-run", "attn update", home.tone)
        .value(run.phase.as_str())
        .says("update-run.text", home.head)
        .on_hover(hold);
    if is_open(run) {
        for (id, note) in outpost_notes(&run.outposts) {
            banner = banner.item().note(format!("update-run.outpost.{id}"), note);
        }
    }
    if let Some(note) = home.note {
        banner = banner.item().note("update-run.note", note);
    }
    if let Some(action) = home.action.filter(|a| !a.under_way(&state.facts)) {
        let button = action_button(&action).disabled(action.needs_daemon() && !connected);
        banner = banner.action(
            "update-run.action",
            button,
            move |state: &mut State, tx: &mut Tx| run_action(&action, state, tx),
        );
    }
    if let Some(seconds) = state.window.update_run.closing.seconds(&run.id) {
        banner = banner.countdown("update-run.countdown", seconds);
    }
    if !is_open(run) {
        banner = banner.dismiss("update-run.dismiss", "Dismiss update", close);
    }
    banner
}
