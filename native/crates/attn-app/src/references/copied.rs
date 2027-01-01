use attn_ui::Tokens;
use attn_ui::blocks::{Lift, LiftStep};
use rune::{El, LiveRegion, Runtime, Tx};

use super::Subject;
use super::action::{Drawn, Hit};
use crate::State;

const SHOWN: f64 = rune_kit::CopyButton::DEFAULT_DURATION;

/// The one copied id the window speaks of. A newer copy, another profile or the id leaving the
/// screen ends it, and an answer from the clipboard to an older attempt says nothing.
#[derive(Default)]
pub(crate) struct Copied {
    attempt: u64,
    shown: Option<Shown>,
}

struct Shown {
    hit: Hit,
    /// The line of the words this was first drawn over, as the window shows it.
    over: Option<[f32; 4]>,
    done: bool,
    until: f64,
    leaving: bool,
}

impl Copied {
    pub(crate) fn clear(&mut self) -> bool {
        self.attempt += 1;
        self.shown.take().is_some()
    }

    pub(crate) fn expire(&mut self, tx: &mut Tx) -> bool {
        let now = tx.clock();
        let Some(shown) = self.shown.as_mut() else {
            return false;
        };
        if now >= shown.until {
            self.shown = None;
            return true;
        }
        let leaves = now >= shown.until - Lift::LEAVES && !shown.leaving;
        if leaves {
            shown.leaving = true;
            tx.wake_at(shown.until);
        }
        leaves
    }
}

/// Ends the feedback whose words the window no longer draws where it first drew it over them.
pub(crate) fn drawn(rt: &mut Runtime<State>) -> bool {
    let Some(Shown { hit, over, .. }) = &rt.state.window.copied.shown else {
        return false;
    };
    let (hit, over) = (hit.clone(), *over);
    let lines: Vec<[f32; 4]> = match &hit.drawn {
        Drawn::Link(id) => (rt.links(id).into_iter())
            .filter(|link| link.id == *id)
            .flat_map(|link| link.lines)
            .collect(),
        Drawn::Element(key) => rt.presented(key).map(|(at, _)| at).into_iter().collect(),
        Drawn::Terminal(runtime) => match rt.presented(&crate::terminal::slot_key(runtime)) {
            Some((slot, _)) => (rt.state.terminals)
                .lines_of(runtime, &hit.target)
                .into_iter()
                .map(|line| crate::terminal::in_window(line, slot))
                .collect(),
            None => Vec::new(),
        },
    };
    let now = match over {
        Some(over) => lines.into_iter().find(|line| *line == over),
        None => lines.into_iter().find(|line| is_in(hit.words, *line)),
    };
    if let Some(shown) = &mut rt.state.window.copied.shown {
        shown.over = now;
    }
    now.is_none() && rt.update_if(|state, _| state.window.copied.clear())
}

/// Whether the middle of `line`, which the window may have cut at an edge, is in `words`.
fn is_in([x, y, w, h]: [f32; 4], line: [f32; 4]) -> bool {
    let (across, down) = (line[0] + line[2] / 2.0, line[1] + line[3] / 2.0);
    (x..=x + w).contains(&across) && (y..=y + h).contains(&down)
}

pub(super) fn copy(state: &mut State, hit: Hit, short: String, tx: &mut Tx) {
    let copied = &mut state.window.copied;
    copied.clear();
    let attempt = copied.attempt;
    tx.copy_then(short.clone(), move |state: &mut State, result, tx| {
        if state.window.copied.attempt != attempt {
            return;
        }
        let done = result.is_ok();
        let said = said(&hit.target, done);
        let told = if done {
            format!("{said}, {short}")
        } else {
            format!("{said} {short}")
        };
        tx.announce(told, LiveRegion::Polite);
        let until = tx.clock() + SHOWN;
        tx.wake_at(until - Lift::LEAVES);
        state.window.copied.shown = Some(Shown {
            hit,
            over: None,
            done,
            until,
            leaving: false,
        });
    });
}

fn said(target: &Subject, done: bool) -> &'static str {
    match (done, target) {
        (false, _) => "Couldn’t copy",
        (true, Subject::Seed(_)) => "Seed id copied",
        (true, Subject::Session(_)) => "Session id copied",
    }
}

pub(crate) fn layers(state: &State, is_reduced_motion: bool, t: &Tokens) -> Vec<El> {
    let copied = &state.window.copied;
    let Some(shown) = &copied.shown else {
        return Vec::new();
    };
    let said = said(&shown.hit.target, shown.done);
    let lift = if shown.done {
        Lift::done(said)
    } else {
        Lift::failed(said)
    };
    let step = match (is_reduced_motion, shown.leaving) {
        (true, _) => LiftStep::Still,
        (false, false) => LiftStep::Rising,
        (false, true) => LiftStep::Leaving,
    };
    lift.over(
        shown.hit.words,
        &format!("copied.{}", copied.attempt),
        step,
        t,
    )
}
