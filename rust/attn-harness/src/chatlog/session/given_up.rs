use super::super::go_back::Side;
use super::super::{
    Add, Approval, ApprovalState, Batch, CallStatus, Change, Compaction, Data, End, Failure,
    FailureKind, Head, NEWEST, Notice, NoticeEvent, Outcome, Result,
};
use super::Kept;

impl Kept {
    /// Ends all that is open for the agent with that journal, with why as the reason. The next agent finds no state of a mapper,
    /// so that it does not go on with the run.
    pub(in super::super) async fn give_up(
        &mut self,
        journal: &str,
        why: &str,
        at: i64,
    ) -> Result<(Head, bool)> {
        let head = self.head();
        if head.journal.host != journal || head.journal_ended == journal {
            return Ok((head, false));
        }
        let agent = journal.split_once('/').map_or(journal, |(_, agent)| agent);
        let mut failure = Failure::new(FailureKind::AttnFailed, why);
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
        if compact_on_request && !has_work && !end.compact_has_own_fix() {
            end.outcome = Outcome::ANSWERED;
            end.failure = None;
        }
        entries.push(Change::Add(Add {
            id: format!("end/{agent}/given-up/{}", head.position),
            data: Data::End(end),
        }));
        let batch = Batch {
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
