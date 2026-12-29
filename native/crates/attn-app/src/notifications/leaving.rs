//! The worktrees that a machine's cleanup is about to delete, read live under the warning that lists them.

use attn_protocol::{
    Notification, NotificationAction, Worktree, WorktreeKeepMessage, WorktreeKeepResultEvent,
    WorktreeListMessage, WorktreeListResultEvent,
};
use attn_ui::Tokens;
use attn_ui::blocks::{Actions, Block, List};
use attn_ui::system::{Button, ListRow, Look, Size, Type, words};
use rune::{El, Tx};

use crate::State;
use crate::ledger::query::{base_name, full_stamp, idle_stamp};
use crate::requests::Answer;
use crate::sidebar::queue::epoch_ms;

const ACTION: &str = "list_leaving_worktrees";

const SHOWN: usize = 5;

#[derive(Default)]
pub(super) struct Leaving {
    epoch: u64,
    seen: u64,
    read: Option<Result<Vec<Worktree>, String>>,
    keeping: usize,
    undoing: bool,
    kept: Vec<String>,
    refused: Option<String>,
}

/// The action that lists a machine's leaving worktrees under the notification.
fn listing(n: &Notification) -> Option<&NotificationAction> {
    let mut actions = n.actions.iter().flatten();
    actions.find(|action| action.kind == ACTION)
}

/// The machine whose leaving worktrees the notification lists.
pub(super) fn machine(n: &Notification) -> Option<&str> {
    listing(n).map(|action| action.target_id.as_str())
}

pub(crate) fn is_leaving(w: &Worktree) -> bool {
    w.sweep_status.as_deref() == Some("leaving")
}

fn of<'a>(state: &'a mut State, machine: &str) -> &'a mut Leaving {
    let leaving = &mut state.window.notifications.leaving;
    leaving.entry(machine.to_owned()).or_default()
}

fn answered<'a>(state: &'a mut State, machine: &str, asked_in: u64) -> Option<&'a mut Leaving> {
    let panel = &mut state.window.notifications;
    let current = panel.profile_switches == asked_in;
    current.then(|| panel.leaving.get_mut(machine)).flatten()
}

pub(super) fn follow(state: &mut State, tx: &mut Tx) {
    let seen = state.facts.worktrees.seq;
    let panel = &state.window.notifications;
    let open = panel.expanded.as_deref();
    let shown = panel
        .list
        .iter()
        .flatten()
        .find(|n| Some(n.id.as_str()) == open);
    let Some(machine) = shown.and_then(machine).map(str::to_owned) else {
        return;
    };
    let leaving = of(state, &machine);
    if leaving.epoch == 0 || leaving.seen != seen {
        read(state, machine, tx);
    }
}

pub(super) fn read(state: &mut State, machine: String, tx: &mut Tx) {
    let seen = state.facts.worktrees.seq;
    let asked_in = state.window.notifications.profile_switches;
    let leaving = of(state, &machine);
    leaving.epoch += 1;
    leaving.seen = seen;
    let (epoch, asked) = (leaving.epoch, machine.clone());
    state.ask(
        |request_id| WorktreeListMessage {
            request_id: Some(request_id),
            machine: Some(asked),
            ..WorktreeListMessage::new()
        },
        move |state, answer, _| {
            let Some(leaving) = answered(state, &machine, asked_in) else {
                return;
            };
            if leaving.epoch != epoch || matches!(answer, Answer::NotSent | Answer::Dropped) {
                return;
            }
            let listed = answer.parse::<WorktreeListResultEvent>();
            leaving.read = Some(match listed.filter(|reply| reply.success) {
                Some(reply) => {
                    let mut worktrees = reply.worktree_list_result.worktrees;
                    worktrees.retain(is_leaving);
                    worktrees.sort_by(|a, b| a.last_activity_at.cmp(&b.last_activity_at));
                    leaving
                        .kept
                        .retain(|path| worktrees.iter().all(|w| w.path != *path));
                    Ok(worktrees)
                }
                None => Err(answer.outcome().err().unwrap_or_default()),
            });
        },
        tx,
    );
}

fn keep(state: &mut State, machine: &str, paths: Vec<String>, keep: bool, tx: &mut Tx) {
    let asked_in = state.window.notifications.profile_switches;
    let leaving = of(state, machine);
    if leaving.keeping > 0 {
        return;
    }
    leaving.keeping = paths.len();
    leaving.undoing = !keep;
    leaving.refused = None;
    for path in paths {
        let (asked, of_machine) = (path.clone(), machine.to_owned());
        let machine = of_machine.clone();
        state.ask(
            |request_id| WorktreeKeepMessage {
                request_id: Some(request_id),
                path: asked,
                keep,
                machine: Some(of_machine),
                ..WorktreeKeepMessage::new()
            },
            move |state, answer, tx| {
                let Some(leaving) = answered(state, &machine, asked_in) else {
                    return;
                };
                leaving.keeping -= 1;
                let done = answer.parse::<WorktreeKeepResultEvent>();
                if done.is_some_and(|reply| reply.success) {
                    leaving.kept.retain(|kept| *kept != path);
                    if keep {
                        leaving.kept.push(path);
                    }
                } else {
                    leaving.refused = answer.outcome().err();
                }
                if leaving.keeping == 0 {
                    read(state, machine, tx);
                }
            },
            tx,
        );
    }
}

fn unreachable(state: &State, machine: &str, why: &str) -> String {
    let mut outposts = state.facts.outposts.iter();
    match outposts.find(|o| o.id == machine && o.state != "connected") {
        Some(outpost) => format!(
            "{} is unreachable, so attn cannot list its worktrees.",
            outpost.name
        ),
        None => why.to_owned(),
    }
}

fn open(state: &mut State, machine: &str, sought: Option<String>, tx: &mut Tx) {
    let away = state.facts.outposts.iter().any(|o| o.id == machine);
    super::close(state, tx);
    let query = if sought.is_some() { "" } else { "deleting" };
    crate::ledger::open_worktrees(state, away.then(|| machine.to_owned()), sought, query, tx);
}

pub(super) fn blocks(
    state: &State,
    n: &Notification,
    machine: &str,
    key: &str,
    t: &Tokens,
) -> Vec<Block> {
    let said = |part: &str, said: String| {
        Block::custom(
            format!("{key}.{part}.block"),
            words(said, Type::Body, t.text_primary)
                .key(format!("{key}.{part}"))
                .wrap(),
        )
    };
    let due_at = listing(n).and_then(|action| action.due_at.as_deref());
    let due = due_at.and_then(epoch_ms);
    let date = due.map(full_stamp).unwrap_or_default();
    if due.is_some_and(|due| due <= state.window.now_ms) {
        return vec![said("impact", format!("Cleanup started on {date}."))];
    }
    let warning = said(
        "impact",
        format!(
            "Idle worktrees will be deleted after {date}. Branches stay, and resuming a session brings a worktree back."
        ),
    );
    let Some(leaving) = state.window.notifications.leaving.get(machine) else {
        return vec![warning];
    };
    let worktrees = match &leaving.read {
        None => return vec![warning],
        Some(Err(why)) => return vec![warning, said("refused", unreachable(state, machine, why))],
        Some(Ok(worktrees)) => worktrees,
    };
    let mut shown = Vec::new();
    if !worktrees.is_empty() {
        shown.push(warning);
        shown.push(list(state, worktrees, machine, key, t));
    } else if leaving.kept.is_empty() {
        shown.push(said("impact", "No worktrees left to delete.".into()));
    }
    shown.extend(leaving.refused.clone().map(|why| said("refused", why)));
    if !leaving.kept.is_empty() {
        let kept = match leaving.kept.len() {
            1 => "Kept 1 worktree.".to_owned(),
            n => format!("Kept {n} worktrees."),
        };
        shown.push(said("kept", kept));
    }
    let busy = leaving.keeping > 0;
    let button = |part: &str, said: &'static str, look: Look, paths: Vec<String>, on: bool| {
        let machine = machine.to_owned();
        Button::new(if busy && on && !leaving.undoing {
            "Keeping…"
        } else {
            said
        })
        .size(Size::Compact)
        .look(look)
        .disabled(busy)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            keep(state, &machine, paths.clone(), on, tx)
        })
        .build(t)
        .key(format!("{key}.{part}"))
    };
    let mut actions = Actions::new(format!("{key}.leaving.actions"));
    if !worktrees.is_empty() {
        let label = match worktrees.len() {
            1 => "Keep worktree",
            _ => "Keep all",
        };
        let paths = worktrees.iter().map(|w| w.path.clone()).collect();
        actions = actions.push(button("keep-all", label, Look::Primary, paths, true));
    }
    if !leaving.kept.is_empty() {
        actions = actions.push(button(
            "undo",
            "Undo",
            Look::Plain,
            leaving.kept.clone(),
            false,
        ));
    }
    shown.push(actions.build());
    shown
}

fn list(state: &State, worktrees: &[Worktree], machine: &str, key: &str, t: &Tokens) -> Block {
    let mut list = List::new(format!("{key}.leaving"), "Worktrees");
    for w in worktrees.iter().take(SHOWN) {
        list = list.row(row(state, w, machine, key, t));
    }
    if worktrees.len() > SHOWN {
        let machine = machine.to_owned();
        let all: El = Button::new(format!("Show all {} in Worktrees →", worktrees.len()))
            .size(Size::Compact)
            .look(Look::Quiet)
            .on_press(move |state: &mut State, tx: &mut Tx| open(state, &machine, None, tx))
            .build(t)
            .key(format!("{key}.show-all"))
            .into();
        list = list.foot([all]);
    }
    list.build(t)
}

fn row(state: &State, w: &Worktree, machine: &str, key: &str, t: &Tokens) -> El {
    let name = base_name(&w.path).to_owned();
    let mut small = base_name(&w.main_repo).to_owned();
    if let Some(at) = w.last_activity_at.as_deref().and_then(epoch_ms) {
        small = format!("{small} · idle {}", idle_stamp(at, state.window.now_ms));
    }
    let (machine, path) = (machine.to_owned(), w.path.clone());
    ListRow::new(
        format!("{key}.leaving.{}", w.path),
        format!("{name} · {small}"),
    )
    .title(name)
    .subtitle(small, t)
    .on_press(move |state: &mut State, tx: &mut Tx| open(state, &machine, Some(path.clone()), tx))
    .build(t)
}
