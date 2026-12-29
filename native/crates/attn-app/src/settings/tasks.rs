use std::collections::HashSet;

use attn_protocol::{Task, TaskListMessage, TaskListResultMessage, TaskRetryMessage};
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Disclosure, Inline, Notice, SettingGroup, SettingItem, Status};
use attn_ui::system::{Button, Size, Tone, Type, tag, words};
use rune::{El, Tx};

use super::Section;
use crate::State;
use crate::requests::Answer;

#[derive(Default)]
pub(crate) struct Tasks {
    list: Vec<Task>,
    error: Option<String>,
    loading: bool,
    epoch: u64,
    seen: u64,
    retrying: HashSet<String>,
    diagnostics_shown: HashSet<String>,
}

fn shown(state: &State) -> bool {
    super::is_open(state) && state.window.settings.section == Section::BackgroundTasks
}

pub(super) fn arrive(state: &mut State, tx: &mut Tx) {
    if shown(state) {
        read(state, tx);
    }
}

pub(super) fn follow(state: &mut State, tx: &mut Tx) {
    if shown(state) && state.window.settings.tasks.seen != state.facts.tasks_changed {
        read(state, tx);
    }
}

fn read(state: &mut State, tx: &mut Tx) {
    let tasks = &mut state.window.settings.tasks;
    tasks.epoch += 1;
    tasks.loading = true;
    tasks.seen = state.facts.tasks_changed;
    let epoch = tasks.epoch;
    state.ask(
        |request_id| TaskListMessage {
            request_id: Some(request_id),
            ..TaskListMessage::new()
        },
        move |state, answer, _tx: &mut Tx| {
            let tasks = &mut state.window.settings.tasks;
            if tasks.epoch != epoch {
                return;
            }
            tasks.loading = false;
            match answer.outcome() {
                Ok(reply) => {
                    tasks.list = reply
                        .parse::<TaskListResultMessage>()
                        .and_then(|r| r.tasks)
                        .unwrap_or_default();
                    tasks.error = None;
                }
                Err(why) => tasks.error = Some(why),
            }
        },
        tx,
    );
}

fn retry(state: &mut State, id: String, tx: &mut Tx) {
    state.window.settings.tasks.retrying.insert(id.clone());
    let task_id = id.clone();
    state.ask(
        |request_id| TaskRetryMessage {
            request_id: Some(request_id),
            task_id,
            ..TaskRetryMessage::new()
        },
        move |state, _answer: Answer, _tx: &mut Tx| {
            state.window.settings.tasks.retrying.remove(&id);
        },
        tx,
    );
}

pub(super) fn page(state: &State, now_ms: i64, t: &Tokens) -> Vec<Block> {
    let tasks = &state.window.settings.tasks;
    if let Some(error) = &tasks.error {
        return vec![
            Notice::error("settings.tasks.error", error.clone())
                .action(
                    Button::new("Try again")
                        .on_press(read)
                        .build(t)
                        .key("settings.tasks.try-again"),
                )
                .build(t),
        ];
    }
    let mut group = SettingGroup::new("settings.tasks.group", "Tasks");
    if tasks.list.is_empty() {
        group = group.row(if tasks.loading {
            SettingItem::block(
                "settings.tasks.empty.row",
                Status::new("settings.tasks.empty", "Loading tasks…", true).build(t),
            )
        } else {
            SettingItem::empty("settings.tasks.empty", "No background tasks.")
        });
        return vec![group.build(t)];
    }
    group = group.list_keyed("settings.tasks", "Background tasks");
    for task in &tasks.list {
        group = group.row(row_of(tasks, task, now_ms, t));
    }
    vec![group.build(t)]
}

fn tone_of(state: &str) -> Tone {
    match state {
        "running" => Tone::Good,
        "failed" | "dead" => Tone::Bad,
        _ => Tone::Neutral,
    }
}

fn row_of(tasks: &Tasks, task: &Task, now_ms: i64, t: &Tokens) -> SettingItem {
    let key = format!("settings.task.{}", task.id);
    let subject = format!("{}:{}", task.kind, task.subject);
    let retrying = tasks.retrying.contains(&task.id);
    let can_retry = matches!(task.state.as_str(), "failed" | "dead");
    let next = (!matches!(task.state.as_str(), "done" | "dead"))
        .then(|| next_attempt(&task.next_attempt_at, now_ms))
        .flatten();
    let tries = [
        Some(format!("attempts: {}", task.attempts)),
        next.map(|next| format!("next: {next}")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    let id = task.id.clone();
    let mut item = SettingItem::item(key.clone(), subject.clone())
        .title_el(
            words(subject, Type::Mono, t.text_primary)
                .wrap_anywhere()
                .w_full()
                .min_w(0.0),
        )
        .subtitle_el(
            Inline::tight()
                .child(El::from(tag(
                    format!("{key}.state"),
                    &task.state,
                    tone_of(&task.state),
                    t,
                )))
                .child(words(tries, Type::Small, t.text_tertiary).wrap()),
        );
    if can_retry {
        item = item.actions([Button::new(if retrying { "Retrying…" } else { "Retry" })
            .size(Size::Compact)
            .disabled(retrying)
            .on_press(move |state: &mut State, tx: &mut Tx| retry(state, id.clone(), tx))
            .build(t)
            .key(format!("{key}.retry"))
            .label("Retry")
            .into()]);
    }
    let mut under = Vec::new();
    if let Some(error) = task.last_error.as_deref().filter(|e| !e.is_empty()) {
        under.push(Notice::error(format!("{key}.error"), error.to_owned()).build(t));
    }
    if let Some(diagnostic) = task.last_diagnostic.as_deref().filter(|d| !d.is_empty()) {
        let id = task.id.clone();
        under.push(
            Disclosure::new(
                format!("{key}.diagnostics"),
                "Diagnostic output",
                tasks.diagnostics_shown.contains(&task.id),
                move |state: &mut State, _: &mut Tx| {
                    let shown = &mut state.window.settings.tasks.diagnostics_shown;
                    if !shown.remove(&id) {
                        shown.insert(id.clone());
                    }
                },
            )
            .region("Diagnostic output")
            .push(Block::custom(
                format!("{key}.diagnostic.block"),
                words(diagnostic.to_owned(), Type::Mono, t.text_secondary)
                    .key(format!("{key}.diagnostic"))
                    .label(diagnostic.to_owned())
                    .wrap_anywhere(),
            ))
            .build(t),
        );
    }
    item.under_blocks(under)
}

fn next_attempt(at: &str, now_ms: i64) -> Option<String> {
    let at_ms = crate::sidebar::queue::epoch_ms(at)?;
    let year: i64 = at.split('-').next()?.parse().ok()?;
    if year <= 1 {
        return None;
    }
    let delta = ((at_ms - now_ms) as f64 / 1000.0).round() as i64;
    let abs = delta.abs();
    if abs < 5 {
        return Some("now".into());
    }
    let unit = if abs < 60 {
        format!("{abs}s")
    } else if abs < 3600 {
        format!("{}m", (abs as f64 / 60.0).round() as i64)
    } else {
        format!("{}h", (abs as f64 / 3600.0).round() as i64)
    };
    Some(if delta >= 0 {
        format!("in {unit}")
    } else {
        format!("{unit} ago")
    })
}
