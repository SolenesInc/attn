use std::sync::Arc;

use attn_harness::Error;
use attn_harness::chatlog::{
    Add, Attn, Change, CompactTrigger, Data, End, Entry, Failure, HANDED_ENTRY, Input, Notice,
    NoticeEvent, User,
};
use attn_harness::harness::ID;

use super::{Step, first_interrupt, is_compact_command};

#[derive(Clone, Debug, Default)]
pub struct Turn {
    pub open: bool,
    pub stopped: bool,
    pub refused: bool,
    pub cancelled: bool,
    pub own: bool,
    pub compact: CompactTrigger,
    pub compact_input: String,
    pub reported_compaction: bool,
    pub turned: bool,
    logged: LoggedRun,
}

/// The run that the log holds open.
#[derive(Clone, Copy, Debug, Default)]
struct LoggedRun {
    begun: bool,
    stopped: bool,
}

const BEGUN: LoggedRun = LoggedRun {
    begun: true,
    stopped: false,
};

impl LoggedRun {
    fn observe(&mut self, data: &Data) {
        match data {
            Data::End(_) => *self = LoggedRun::default(),
            Data::Notice(notice) if notice.event == NoticeEvent::INTERRUPTED => {
                self.stopped = true;
            }
            Data::Notice(notice) if notice.compaction.is_some() && !self.begun => *self = BEGUN,
            data if data.in_run() && !self.begun => *self = BEGUN,
            _ => {}
        }
    }
}

pub(crate) fn entry_of(add: &Add) -> Entry {
    Entry {
        seq: 0,
        id: add.id.clone(),
        changed: 0,
        data: Arc::new(add.data.clone()),
        versions: Vec::new(),
    }
}

pub(super) fn handed(input: &Input, held: bool, at: i64) -> Add {
    let (of, text) = (input.id.clone(), input.text.clone());
    let data = match &input.from {
        Some(from) => Data::Attn(Attn {
            input: of,
            from: from.clone(),
            text,
            held,
            at,
        }),
        None => Data::User(User {
            input: of,
            author: input.author.clone(),
            text,
            ask: input.ask.clone(),
            shown: input.shown.clone(),
            at,
            pictures: input.pictures.clone(),
            branch: input.branch.clone(),
            reaction: String::new(),
        }),
    };
    let id = [HANDED_ENTRY, &input.id].concat();
    Add { id, data }
}

impl Turn {
    pub fn reopen(&mut self) {
        (self.open, self.stopped) = (true, self.logged.stopped);
    }

    fn begin_when_closed(&mut self, own: bool) {
        if !self.open {
            (self.open, self.stopped, self.cancelled, self.own) = (true, false, false, own);
        }
    }

    pub fn observe(&mut self, entry: &Entry, open_on_output: bool) {
        self.logged.observe(&entry.data);
        match &*entry.data {
            Data::User(User { text, .. }) | Data::Attn(Attn { text, .. }) => {
                self.begin_when_closed(false);
                self.compact = match is_compact_command(text) {
                    true => CompactTrigger::REQUEST,
                    false => CompactTrigger::default(),
                };
            }
            Data::End(_) => self.reset(),
            Data::Notice(notice) => {
                if self.open && notice.event == NoticeEvent::INTERRUPTED {
                    self.stopped = true;
                }
            }
            Data::Assistant(_) | Data::Reasoning(_) | Data::Call(_) => {
                if open_on_output {
                    self.begin_when_closed(true);
                }
            }
            Data::Card(_) => {}
        }
    }

    /// Gives the entry of an input that shows.
    pub fn begin(&mut self, st: &mut Step, input: &Input, at: i64) -> Option<Entry> {
        let mut added = None;
        if input.compact.is_empty() {
            let add = handed(input, st.in_bot_chat, at);
            added = Some(entry_of(&add));
            st.change(Change::Add(add));
        }
        self.begin_when_closed(false);
        (self.compact, self.compact_input) = if !input.compact.is_empty() {
            (input.compact.clone(), input.id.clone())
        } else if is_compact_command(&input.text) {
            (CompactTrigger::REQUEST, String::new())
        } else {
            (CompactTrigger::default(), String::new())
        };
        self.reported_compaction = false;
        if input.compact != CompactTrigger::IDLE {
            self.turned = true;
        }
        added
    }

    pub fn begin_own(&mut self, idle_compact: bool) {
        if !self.open {
            self.begin_when_closed(true);
            if !idle_compact {
                self.turned = true;
            }
        }
    }

    pub fn finish(
        &mut self,
        st: &mut Step,
        id: String,
        end: End,
        at: i64,
        harness: &ID,
        quiet: bool,
    ) -> Entry {
        let failure = end.failure.map(|failure| match failure.model.is_empty() {
            true => Failure {
                model: st.applied.model.clone(),
                ..failure
            },
            false => failure,
        });
        let end = End {
            failure,
            at,
            harness: harness.clone(),
            ..end
        };
        let add = Add {
            id,
            data: Data::End(end),
        };
        let ended = entry_of(&add);
        st.change(Change::Add(add));
        self.reset();
        if !quiet {
            self.turned = true;
        }
        ended
    }

    pub fn take_turned(&mut self) -> bool {
        std::mem::take(&mut self.turned)
    }

    fn reset(&mut self) {
        *self = Turn {
            turned: self.turned,
            logged: self.logged,
            ..Turn::default()
        };
    }

    /// Whether the open turn is to stop, by the person or because its agent has to. Words that wait can stop more than one: the
    /// agent may start another by itself before it gets them.
    pub(super) async fn stops(&mut self, st: &mut Step, stored: &[Input]) -> Result<bool, Error> {
        if let Some(interrupt) = first_interrupt(stored)
            && !self.stopped
        {
            let mut id = format!("stop/{}", interrupt.id);
            if st.chat.log().entry(&id).await?.is_some() {
                id = format!("{id}/{}", st.head.position);
            }
            st.change(Change::Add(Add {
                id,
                data: Data::Notice(Notice {
                    event: NoticeEvent::INTERRUPTED,
                    author: Some(interrupt.author.clone()),
                    at: st.now(),
                    ..Notice::default()
                }),
            }));
            self.stopped = true;
        }
        self.stopped |= st.stopping() || st.going_back;
        Ok(self.stopped)
    }
}

/// Stops the open turn when it is to stop, and says whether it is.
pub(super) async fn cancel(of: &mut impl super::Pumping, stored: &[Input]) -> Result<bool, Error> {
    let (turn, st) = of.turn();
    if !turn.open || !turn.stops(st, stored).await? {
        return Ok(false);
    }
    of.cancel_holds().await;
    if !of.turn().0.cancelled && of.send_cancel().await? {
        of.turn().0.cancelled = true;
    }
    Ok(true)
}

pub fn has_work(stored: &[Input]) -> bool {
    stored
        .iter()
        .any(|input| input.compact != CompactTrigger::IDLE)
}

pub fn only_idle_compact(stored: &[Input]) -> bool {
    !stored.is_empty() && !has_work(stored)
}
