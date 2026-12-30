use super::super::go_back::Side;
use super::super::{
    Add, Approval, ApprovalState, Attn, Batch, CallStatus, Change, Compaction, Data, End, Failure,
    FailureKind, HANDED_ENTRY, Head, Input, InputChange, InputState, Move, NEWEST, Notice,
    NoticeEvent, Outcome, Result, User, Withdrawn,
};
use super::Kept;

/// Why a run stopped that no agent read the words of.
pub const STOP_UNSENT: &str = "unsent";

/// How the id of the end begins that a run gets when that agent is given up.
pub fn given_up_end(agent: &str) -> String {
    format!("end/{agent}/given-up/")
}

pub fn handed(input: &Input, held: bool, at: i64) -> Add {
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

/// Gives back each stored input, with why no agent took it. Their messages are the prompt of the run that ends next.
pub fn given_back(stored: &[Input], why: &str, at: i64) -> (Vec<InputChange>, Vec<Change>) {
    let given_back = stored.iter().map(|input| {
        let unsent = InputChange::Move(Move {
            id: input.id.clone(),
            to: InputState::UNSENT,
            ..Move::default()
        });
        let entry = match input.compact.is_empty() {
            true => Change::Add(handed(input, false, at)),
            false => compaction_given_back(input, why, at),
        };
        (unsent, entry)
    });
    given_back.unzip()
}

/// Says of a stored compaction that no agent did it, and why.
fn compaction_given_back(input: &Input, why: &str, at: i64) -> Change {
    let failed = Notice {
        event: NoticeEvent::COMPACTION_FAILED,
        compaction: Some(Compaction {
            trigger: input.compact.clone(),
            message: why.into(),
            ..Compaction::default()
        }),
        at,
        ..Notice::default()
    };
    Change::Add(Add {
        id: format!("n/unsent/c/{}", input.id),
        data: Data::Notice(failed),
    })
}

/// Gives the words of an input whose go-back failed back to the person, and says why.
pub fn stays(input: &Input, why: &str, at: i64) -> Batch {
    let words = !input.text.is_empty() || !input.pictures.is_empty();
    let withdrawn = words.then(|| Withdrawn {
        input: input.id.clone(),
        author: input.author.clone(),
        text: input.text.clone(),
        pictures: input.pictures.clone(),
    });
    let asked = input.go_back.as_ref();
    let notice = Notice {
        event: NoticeEvent::INTERRUPTED,
        text: format!("The chat did not go on from there: {why}"),
        author: Some(input.author.clone()),
        request_id: asked.map_or_else(String::new, |asked| asked.request_id.clone()),
        withdrawn: withdrawn.into_iter().collect(),
        at,
        ..Notice::default()
    };
    Batch {
        inputs: vec![InputChange::Move(Move {
            id: input.id.clone(),
            to: InputState::WITHDRAWN,
            ..Move::default()
        })],
        entries: vec![Change::Add(Add {
            id: format!("stay/{}", input.id),
            data: Data::Notice(notice),
        })],
        ..Batch::default()
    }
}

/// Says that the agent goes on in a new session.
pub fn starts_over(input: &str, why: &str, at: i64) -> Change {
    Change::Add(Add {
        id: format!("reset/{input}"),
        data: Data::Notice(Notice {
            event: NoticeEvent::RESET,
            text: format!("The agent starts a new session, which reads this chat: {why}"),
            at,
            ..Notice::default()
        }),
    })
}

/// Ends the switch of a chat, which this harness has now.
pub fn unswitched(head: &Head, harness: &str, why: String, at: i64) -> Batch {
    let end = End {
        harness: harness.into(),
        not_started: true,
        at,
        ..End::failed(Failure::new(FailureKind::AttnFailed, why))
    };
    Batch {
        stays: true,
        entries: vec![Change::Add(Add {
            id: format!("end/switch/{}", head.position),
            data: Data::End(end),
        })],
        ..Batch::default()
    }
}

impl Kept {
    /// Ends the switch, which leaves the chat with the harness that it was set aside by: the other clears the pick as it takes
    /// the chat.
    pub(in super::super) async fn give_up_switch(
        &mut self,
        from: &str,
        to: &str,
        why: &str,
        at: i64,
    ) -> Result<(Head, bool)> {
        let head = self.head();
        let waits = head.leaving_for.as_ref();
        if !head.harness.is_empty() || waits.is_none_or(|waits| waits.harness != to) {
            return Ok((head, false));
        }
        let why = format!("The chat stays with the harness that it had. The switch failed: {why}");
        self.commit(unswitched(&head, from, why, at)).await
    }

    /// Ends the go-back of the input where it is. What it did outside of the log returns before the next agent starts. When
    /// that was given up too, nothing goes on in the session that it may have changed.
    pub(in super::super) async fn give_up_go_back(
        &mut self,
        input: &str,
        why: &str,
        at: i64,
    ) -> Result<(Head, bool)> {
        let head = self.head();
        let row = self.input(input).await?.input;
        let asked = row.go_back.clone().unwrap_or_default();
        if head.undoes == input {
            let way = self.way(asked.to).unwrap_or_default();
            let changed = way.keeps.unwrap_or_else(|| self.runs_in().into());
            return self
                .commit(Batch {
                    lost_session: changed,
                    undone: true,
                    entries: vec![starts_over(input, why, at)],
                    ..Batch::default()
                })
                .await;
        }
        if row.state != InputState::STORED || row.go_back.is_none() {
            return Ok((head, false));
        }
        if asked.begun {
            self.small.head.undoes = input.into();
        }
        let why = asked.failed.map_or(why.to_string(), |failed| failed.why);
        self.commit(stays(&row, &why, at)).await
    }

    /// Ends all that is open for the agent with that journal, with why as the reason. The next agent finds no state of a mapper,
    /// so that it does not go on with the run. An agent that had nothing to do, and only did not end in time, failed at nothing.
    pub(in super::super) async fn give_up(
        &mut self,
        journal: &str,
        kind: FailureKind,
        why: &str,
        at: i64,
    ) -> Result<(Head, bool)> {
        let head = self.head();
        if head.journal.host != journal || head.journal_ended == journal {
            return Ok((head, false));
        }
        let agent = journal.split_once('/').map_or(journal, |(_, agent)| agent);
        let mut failure = Failure::new(kind, why);
        if head.applied.agent == agent {
            failure.model.clone_from(&head.applied.model);
        }
        let mut end = End {
            model: head.applied.model.clone(),
            harness: head.harness.clone(),
            at,
            ..End::failed(failure)
        };
        let message = end.why();
        let held = self.small.holds.iter().map(|held| held.call.clone());
        let held: Vec<String> = held.collect();
        let mut entries = Vec::new();
        let mut compact_on_request = false;
        let mut has_work = false;
        let mut has_compaction = false;
        for (_, row) in self.timeline.run(&self.line(Side::Live), NEWEST) {
            let id = row.id.to_string();
            match self.data_of(row).await? {
                Data::User(_) | Data::Attn(_) | Data::Assistant(_) | Data::Reasoning(_) => {
                    has_work = true;
                }
                Data::Call(mut call) => {
                    has_work = true;
                    if call.status == CallStatus::RUNNING {
                        end.calls.push(id.clone());
                    }
                    if held.contains(&id)
                        && let Some(approval) = call.approval.take()
                    {
                        call.approval = Some(Approval {
                            state: ApprovalState::CANCELLED,
                            ..approval
                        });
                        let data = Data::Call(call);
                        entries.push(Change::Set { id, data });
                    }
                }
                Data::Notice(notice) if notice.compacting() => {
                    has_compaction = true;
                    compact_on_request |= notice.compacts_on_request();
                    let failed = Notice {
                        event: NoticeEvent::COMPACTION_FAILED,
                        compaction: Some(Compaction {
                            message: message.clone(),
                            ..notice.compaction.clone().unwrap_or_default()
                        }),
                        ..notice
                    };
                    let data = Data::Notice(failed);
                    entries.push(Change::Set { id, data });
                }
                _ => {}
            }
        }
        let mut inputs = Vec::new();
        if !has_work && !end.compact_has_own_fix() && head.ending.is_none() {
            let due = self.due().await?;
            let had_words = due.iter().any(|input| input.compact.is_empty());
            let (unsent, given_back) = given_back(&due, &message, at);
            entries.extend(given_back);
            inputs = unsent;
            if had_words {
                end.stop_reason = STOP_UNSENT.into();
                end.not_started = true;
            } else if compact_on_request || !inputs.is_empty() {
                end.outcome = Outcome::ANSWERED;
                end.failure = None;
            }
        }
        let has_open_run =
            has_work || has_compaction || self.inputs.now.values().any(|place| place.compact_open);
        let had_done_all = head.ending.is_some() && !has_open_run;
        if !had_done_all || kind != FailureKind::AgentSilent {
            entries.push(Change::Add(Add {
                id: format!("{}{}", given_up_end(agent), head.position),
                data: Data::End(end),
            }));
        }
        let batch = Batch {
            inputs,
            entries,
            journal_ended: journal.into(),
            passed: head.out_seq,
            answered: self.small.waits.keys().copied().collect(),
            released: held,
            state: Some(Vec::new()),
            background: Some(Vec::new()),
            ..Batch::default()
        };
        self.small.head.ending = None;
        self.commit(batch).await
    }
}
