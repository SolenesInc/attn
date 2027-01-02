use std::ops::ControlFlow;
use std::sync::Arc;

use attn_harness::Error;
use attn_harness::chatlog::{
    Call, CallStatus, Chat as Log, Data, End, Entry, FailureKind, Input, NoticeEvent, Outcome,
};

use super::{Compaction, PAGE_SIZE, STOP_UNSENT, attn_author};

/// The newest run that ended.
#[derive(Default)]
pub(super) struct LastRun {
    pub end: Option<RunEnd>,
    /// What the run's last prompt carried, or for a run whose prompt was never read, all of it.
    pub prompt: Vec<Arc<Data>>,
    pub said: String,
    calls: Vec<(String, Call)>,
}

pub(super) struct RunEnd {
    pub id: String,
    pub seq: i64,
    pub end: End,
}

/// Visits the entries of the chat, newest first, until visit breaks off.
async fn backward(
    log: &Log,
    mut visit: impl FnMut(&Entry) -> ControlFlow<()>,
) -> Result<(), Error> {
    let mut before = 0;
    loop {
        let page = log.page(before, PAGE_SIZE).await?;
        if page
            .entries
            .iter()
            .rev()
            .try_for_each(&mut visit)
            .is_break()
            || (page.entries.len() as i64) < PAGE_SIZE
        {
            return Ok(());
        }
        before = page.entries[0].seq;
    }
}

struct NewestEnd {
    ended: Option<(Entry, End)>,
    /// The person continued the chat after that end, or closed its failure.
    went_on: bool,
    compacted: bool,
}

/// Finds the newest end that is not passed over. With shown, that is not the end of a /compact, which answers nothing and
/// which its own notice tells apart.
async fn newest_end(
    log: &Log,
    shown: bool,
    passes: impl Fn(&End) -> bool,
) -> Result<NewestEnd, Error> {
    let mut newest = NewestEnd {
        ended: None,
        went_on: false,
        compacted: false,
    };
    backward(log, |entry| {
        if entry.is_sent_alone() {
            return ControlFlow::Continue(());
        }
        match (&*entry.data, &newest.ended) {
            (_, Some(_)) if !shown => return ControlFlow::Break(()),
            (Data::Notice(notice), Some(_)) => {
                newest.compacted |= notice.event == NoticeEvent::COMPACTED;
                if notice.event == NoticeEvent::CONTINUED {
                    return ControlFlow::Break(());
                }
                if notice.compacts_on_request() {
                    newest.ended = None;
                }
            }
            (_, Some(_)) => return ControlFlow::Break(()),
            (Data::End(end), None) if !passes(end) => {
                newest.ended = Some((entry.clone(), end.clone()));
                if end.outcome != Outcome::ANSWERED {
                    return ControlFlow::Break(());
                }
            }
            (Data::Notice(notice), None) => {
                newest.went_on |= notice.event == NoticeEvent::CONTINUED
                    || notice.event == NoticeEvent::DISMISSED;
                newest.compacted |= notice.event == NoticeEvent::COMPACTED;
            }
            _ => {}
        }
        ControlFlow::Continue(())
    })
    .await?;
    Ok(newest)
}

/// The failure that the chat's newest run ended with, unless the chat went on after it or the person closed it.
pub(super) async fn failure_it_stands_on(log: &Log) -> Result<Option<FailureKind>, Error> {
    let newest = newest_end(log, true, |_| false).await?;
    let ended = newest.ended.filter(|_| !newest.went_on);
    let kind = ended.and_then(|(_, end)| Some(end.failure?.kind));
    Ok(kind.filter(|kind| !(*kind == FailureKind::ContextFull && newest.compacted)))
}

/// Reads the newest run that ended, or with shown, the newest one that did not end with no reply and was not a /compact.
pub(super) async fn last_run(log: &Log, shown: bool) -> Result<LastRun, Error> {
    let passes = |end: &End| shown && end.outcome == Outcome::NO_REPLY;
    let newest = newest_end(log, shown, passes).await?.ended;
    let mut run = LastRun::default();
    let Some((entry, end)) = newest else {
        return Ok(run);
    };
    let texts = log.texts_until(&entry).await?;
    if texts.bots_own
        && let Some(Data::Assistant(said)) = texts.newest().map(|entry| &*entry.data)
    {
        run.said.clone_from(&said.text);
    }
    let ended = RunEnd {
        id: entry.id,
        seq: entry.seq,
        end,
    };
    backward(log, |entry| {
        if entry.seq >= ended.seq {
            return ControlFlow::Continue(());
        }
        match &*entry.data {
            Data::End(_) => return ControlFlow::Break(()),
            Data::User(_) | Data::Attn(_) => {
                if !entry.data.is_taken_back() {
                    run.prompt.push(entry.data.clone());
                }
                if ended.end.stop_reason != STOP_UNSENT {
                    return ControlFlow::Break(());
                }
            }
            Data::Assistant(said) if run.said.is_empty() && texts.message(entry) => {
                run.said.clone_from(&said.text);
            }
            Data::Call(call) => run.calls.push((entry.id.clone(), (**call).clone())),
            _ => {}
        }
        ControlFlow::Continue(())
    })
    .await?;
    run.end = Some(ended);
    run.prompt.reverse();
    run.calls.reverse();
    Ok(run)
}

/// The end of the newest run that ended before that time, 0 when none has.
pub(super) async fn last_end_before(log: &Log, at: i64) -> Result<i64, Error> {
    let mut last = 0;
    backward(log, |entry| match &*entry.data {
        Data::End(end) if end.at < at => {
            last = entry.seq;
            ControlFlow::Break(())
        }
        _ => ControlFlow::Continue(()),
    })
    .await?;
    Ok(last)
}

/// Whether no person wrote what the newest run and every other that ended after that place answer, and those runs, if any,
/// ended well. A run that no words started goes on with what the run before it left at work.
pub(super) async fn ran_unprompted(log: &Log, after: i64) -> Result<bool, Error> {
    let (mut ended, mut told, mut unprompted) = (false, false, true);
    backward(log, |entry| {
        match &*entry.data {
            Data::End(end) if !ended || entry.seq > after => {
                (ended, told) = (true, false);
                unprompted = end.outcome.completed();
            }
            Data::End(_) if told => return ControlFlow::Break(()),
            Data::User(_) => unprompted = entry.data.is_taken_back(),
            Data::Attn(_) => told |= !entry.data.is_taken_back(),
            _ => {}
        }
        match unprompted {
            true => ControlFlow::Continue(()),
            false => ControlFlow::Break(()),
        }
    })
    .await?;
    Ok(unprompted)
}

pub(super) async fn run_open(log: &Log) -> Result<bool, Error> {
    let mut open = false;
    since_end(log, |entry| {
        open = entry.data.in_run();
        !open
    })
    .await?;
    Ok(open)
}

pub(super) async fn open_compaction(log: &Log) -> Result<Option<Compaction>, Error> {
    let mut open = None;
    since_end(log, |entry| {
        let Data::Notice(notice) = &*entry.data else {
            return true;
        };
        if notice.compacting() {
            open = Some(Compaction {
                id: entry.id.clone(),
                notice: notice.clone(),
            });
        }
        notice.compaction.is_none()
    })
    .await?;
    Ok(open)
}

/// Visits the entries after the newest end of a run, newest first, while visit asks for more.
async fn since_end(log: &Log, mut visit: impl FnMut(&Entry) -> bool) -> Result<(), Error> {
    backward(log, |entry| match &*entry.data {
        _ if entry.is_sent_alone() => ControlFlow::Continue(()),
        Data::End(_) => ControlFlow::Break(()),
        _ if visit(entry) => ControlFlow::Continue(()),
        _ => ControlFlow::Break(()),
    })
    .await
}

impl LastRun {
    /// Leaves out the rings of a run whose prompt was never read: the inbox gets them back and rings again.
    pub async fn leave_rings(&mut self, log: &Log) -> Result<(), Error> {
        let ended = self.end.as_ref();
        if ended.is_none_or(|ended| ended.end.stop_reason != STOP_UNSENT) {
            return Ok(());
        }
        let mut kept = Vec::new();
        for data in self.prompt.drain(..) {
            let id = match &*data {
                Data::User(user) => &user.input,
                Data::Attn(attn) => &attn.input,
                _ => continue,
            };
            let inputs = log.inputs_with_prefix(id).await?;
            if !(inputs.iter()).any(|input| input.id == *id && input.ring.is_some()) {
                kept.push(data);
            }
        }
        self.prompt = kept;
        Ok(())
    }

    /// The prompt of a run whose agent never read it, to go to the agent again.
    pub fn resend(&self, id: &str) -> Vec<Input> {
        let inputs = self.prompt.iter().enumerate().map(|(i, data)| {
            let id = match i {
                0 => id.to_string(),
                _ => format!("{id}/{i}"),
            };
            match &**data {
                Data::User(user) => Input {
                    id,
                    author: user.author.clone(),
                    text: user.text.clone(),
                    pictures: user.pictures.clone(),
                    ask: user.ask.clone(),
                    shown: user.shown.clone(),
                    ..Input::default()
                },
                Data::Attn(attn) => Input {
                    id,
                    author: attn_author(),
                    text: attn.text.clone(),
                    from: Some(attn.from.clone()),
                    ..Input::default()
                },
                _ => Input {
                    id,
                    ..Input::default()
                },
            }
        });
        inputs.collect()
    }

    /// What the agent reads of the run when the person continues it.
    pub fn facts(&self, end: &End) -> String {
        let ended = if end.outcome == Outcome::CUT_SHORT {
            "Your last turn was cut short: your process ended before it finished.".into()
        } else if end.outcome == Outcome::INTERRUPTED {
            "The user stopped your last turn.".into()
        } else {
            format!("Your last turn failed: {}.", end.why())
        };
        let started = self
            .calls
            .iter()
            .filter(|(id, call)| call.status == CallStatus::RUNNING || end.calls.contains(id));
        let started = started.map(|(_, call)| {
            let what = format!("{} {}", call.name, call.subject);
            format!("- {}", what.trim())
        });
        let started = started.collect::<Vec<_>>().join("\n");
        let started = match started.is_empty() {
            true => String::new(),
            false => format!(" These calls had started and not returned:\n{started}\n"),
        };
        format!("{ended}{started}\nCarry on from where you stopped.")
    }
}
