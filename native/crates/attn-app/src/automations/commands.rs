//! What the drawer shows of automations that run a command: what it printed, how it went, and the way to stop it.

use attn_protocol::{
    AutomationCommandRun, AutomationDefinitionSummary, AutomationOutputGetMessage,
    AutomationOutputResultMessage, AutomationRunStopMessage, AutomationRunSummary,
};
use attn_ui::Tokens;
use attn_ui::blocks::Block;
use attn_ui::system::{Tone, Type, words};
use rune::Tx;

use super::{ProfileState, is_open};
use crate::State;
use crate::calendar;
use crate::requests::Scope;

const READ_AGAIN_SECONDS: f64 = 1.0;

/// The lines of a failed command that show without opening its run.
const LAST_LINES: usize = 6;

pub(crate) struct Output {
    text: String,
    ended: bool,
}

pub(super) fn runs_now(definition: &AutomationDefinitionSummary) -> bool {
    let last = definition.last_run.as_ref();
    last.is_some_and(|run| run.command.as_ref().is_some_and(|c| c.running))
}

pub(super) fn read_failures(state: &mut State, tx: &mut Tx) {
    let failed: Vec<(i64, String)> = state
        .window
        .profile
        .automations
        .definitions
        .iter()
        .filter_map(|d| Some((d.id, d.last_run.as_ref()?)))
        .filter(|(_, run)| run.command.is_some() && run.state == "failed")
        .map(|(id, run)| (id, run.id.clone()))
        .collect();
    let automations = &mut state.window.profile.automations;
    let read_run = automations.read_run.clone();
    automations.outputs.retain(|run, _| {
        read_run.as_ref() == Some(run) || failed.iter().any(|(_, shown)| shown == run)
    });
    for (definition, run) in failed {
        read(state, definition, &run, tx);
    }
}

pub(super) fn read_shown(state: &mut State, tx: &mut Tx) {
    let automations = &state.window.profile.automations;
    if let (Some(definition), Some(run)) = (automations.selected, automations.read_run.clone()) {
        read(state, definition, &run, tx);
    }
}

pub(super) fn toggle_run(state: &mut State, run: &str, tx: &mut Tx) {
    let automations = &mut state.window.profile.automations;
    if automations.read_run.as_deref() == Some(run) {
        automations.read_run = None;
        return;
    }
    automations.read_run = Some(run.to_owned());
    read_shown(state, tx);
}

pub(super) fn poll(state: &mut State, now: f64, tx: &mut Tx) {
    let due = state.window.profile.automations.output_due;
    if due.is_some_and(|due| now >= due) {
        state.window.profile.automations.output_due = None;
        if is_open(state) {
            read_shown(state, tx);
        }
    }
}

fn read(state: &mut State, definition: i64, run: &str, tx: &mut Tx) {
    let known = state.window.profile.automations.outputs.get(run);
    if known.is_some_and(|output| output.ended) {
        return;
    }
    let run = run.to_owned();
    let reply_run = run.clone();
    let scope = Scope {
        profile: Some(state.current_profile_gen()),
        slot: None,
    };
    state.ask_scoped(
        scope,
        move |request_id| AutomationOutputGetMessage {
            request_id: Some(request_id),
            definition_id: definition,
            run_id: run,
            ..AutomationOutputGetMessage::new()
        },
        move |state, answer, tx| {
            let read = answer.outcome().ok();
            let read = read.and_then(|reply| reply.parse::<AutomationOutputResultMessage>());
            let Some(read) = read else { return };
            let running = read
                .run
                .and_then(|run| run.command)
                .is_some_and(|c| c.running);
            let automations = &mut state.window.profile.automations;
            if running && automations.read_run.as_deref() == Some(&*reply_run) {
                let due = tx.clock() + READ_AGAIN_SECONDS;
                automations.output_due = Some(due);
                tx.wake_at(due);
            }
            let output = Output {
                text: read.output.unwrap_or_default(),
                ended: !running,
            };
            automations.outputs.insert(reply_run, output);
        },
        tx,
    );
}

pub(super) fn stop(state: &mut State, definition: i64, tx: &mut Tx) {
    let automations = &mut state.window.profile.automations;
    if !automations.stopping.insert(definition) {
        return;
    }
    automations.run_errors.remove(&definition);
    let scope = Scope {
        profile: Some(state.current_profile_gen()),
        slot: None,
    };
    state.ask_scoped(
        scope,
        |request_id| AutomationRunStopMessage {
            request_id: Some(request_id),
            definition_id: definition,
            ..AutomationRunStopMessage::new()
        },
        move |state, answer, _| {
            let automations = &mut state.window.profile.automations;
            automations.stopping.remove(&definition);
            if let Err(reason) = answer.outcome() {
                automations.run_errors.insert(definition, reason);
            }
        },
        tx,
    );
}

fn code(key: String, text: &str, t: &Tokens) -> Block {
    Block::custom(
        format!("{key}.block"),
        words(text.to_owned(), Type::Mono, t.text_secondary)
            .key(key)
            .label(text.to_owned())
            .wrap(),
    )
}

pub(super) fn of_definition(
    automations: &ProfileState,
    definition: &AutomationDefinitionSummary,
    t: &Tokens,
) -> Vec<Block> {
    let id = definition.id;
    let mut out = Vec::new();
    if let Some(command) = &definition.command {
        let lines = command.run.trim_end();
        out.push(code(format!("automations.command.{id}"), lines, t));
    }
    let failed = definition.last_run.as_ref().filter(|r| r.state == "failed");
    let printed = failed.and_then(|run| automations.outputs.get(&run.id));
    if let Some(printed) = printed.filter(|printed| !printed.text.trim().is_empty()) {
        let lines: Vec<&str> = printed.text.trim_end().lines().collect();
        let last = lines[lines.len().saturating_sub(LAST_LINES)..].join("\n");
        out.push(code(format!("automations.last-lines.{id}"), &last, t));
    }
    out
}

pub(super) fn of_run(
    automations: &ProfileState,
    run: &AutomationRunSummary,
    t: &Tokens,
) -> Option<Block> {
    if run.command.is_none() || automations.read_run.as_deref() != Some(&*run.id) {
        return None;
    }
    let output = automations.outputs.get(&run.id)?;
    let text = match output.text.trim_end() {
        "" if output.ended => "It printed nothing.",
        "" => "It has printed nothing yet.",
        text => text,
    };
    Some(code(format!("automations.run-output.{}", run.id), text, t))
}

/// The word for the state of a command's run, and its tone.
pub(super) fn state_word(
    run: &AutomationRunSummary,
    command: &AutomationCommandRun,
) -> (&'static str, Tone) {
    match &*run.state {
        _ if command.running => ("running", Tone::Neutral),
        "delivered" => ("succeeded", Tone::Good),
        "failed" => ("failed", Tone::Bad),
        _ => ("stopped", Tone::Neutral),
    }
}

/// How long the command took and its exit code.
pub(super) fn ending(command: &AutomationCommandRun) -> Vec<String> {
    let at = |time: &Option<String>| calendar::ms_of_rfc3339(time.as_deref()?);
    let took = at(&command.started_at).zip(at(&command.ended_at));
    let took = took.map(|(from, to)| {
        format!(
            "took {}",
            calendar::duration((to - from).max(0) as f64 / 1000.0)
        )
    });
    let code = command.exit_code.map(|code| format!("exit {code}"));
    took.into_iter().chain(code).collect()
}
