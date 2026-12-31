use std::collections::BTreeMap;
use std::sync::Arc;

use attn_foundation::crashpoint;
use attn_harness::Error;
use attn_protocol::{SessionID, SessionState};
use attn_rt::bus::{BusHold, Event};
use attn_rt::{golang, pausepoint};
use attn_session_monitor::{
    After, CostSave, Exit, FileReport, PullRequest, SavedConversation, View, cost_change,
};
use attn_store::{
    SessionCostWrite, SessionExitScreen, SessionExitWrite, SessionPullRequestRecord,
    SessionPullRequestWrite, SessionRuntimeBundle,
};
use attn_transcript::sessioncost::Checkpoint;
use parking_lot::Mutex;
use serde::Serialize;

use crate::prelude::*;
use crate::reactions::{Reacting, input_may_place, may_close_compacting};
use attnd_base::monitor::index::Committing;
use attnd_base::pausepoints;
use attnd_base::sessions::session_exit::{close_job, ended_normally};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const CRASH_LINK_COMMITTED: &str = "pull-request-link-committed-before-react";

const SESSION_PULL_REQUEST_CHANGED: &str = "session.pull_request.changed";

#[derive(Serialize)]
struct PullRequestFact<'a> {
    pr_id: &'a str,
}

#[methods]
impl Daemon {
    pub(crate) async fn commit_runtime(
        self: &Arc<Self>,
        from: Committing<'_>,
        view: View,
        cost: Option<CostSave>,
    ) -> Result<After, Error> {
        let index = &self.monitors.index;
        let mut _connected = None;
        if let Some(bridge) = from.bridge {
            _connected = Some(index.outpost_apply.read().await);
            if !bridge.active() {
                return Err("outpost bridge is no longer active".into());
            }
        }
        let session = from.session.as_str();
        let Some(binding) = from.binding(index) else {
            return Ok(None);
        };
        let mut committed = binding.committed.lock().await;
        if !from
            .binding(index)
            .is_some_and(|current| Arc::ptr_eq(&current, &binding))
        {
            return Ok(None);
        }
        let previous = committed.clone();
        let (prev_core, next_core) = (&previous.record.core, &view.record.core);
        if prev_core.epoch == next_core.epoch && prev_core.revision >= next_core.revision {
            return Ok(None);
        }
        let point = format!(
            "{}:{}",
            pausepoints::MONITOR_RUNTIME_SAVING,
            next_core.state
        );
        pausepoint::at(&point).await;
        let open = self
            .store
            .across_profiles(
                "checks whether the session is still open before committing monitor view",
            )
            .session(session)
            .await
            .is_some();
        let (hold, committed_facts, snapshot_committed) = if open {
            let cost = match cost {
                Some(cost) => Some(SessionCostWrite {
                    checkpoint: cost.checkpoint(),
                    durable: cost.durable,
                }),
                None if from.monitor.is_none() => {
                    let change = cost_change(&previous, &view);
                    change.changed.then(|| SessionCostWrite {
                        checkpoint: Checkpoint::from_source_totals(
                            view.cost_initialized,
                            (*view.cost).clone(),
                        ),
                        durable: change.durable,
                    })
                }
                None => None,
            };
            let mut bundle = SessionRuntimeBundle {
                cost,
                ..SessionRuntimeBundle::default()
            };
            if let Some(exit) = view
                .record
                .exit
                .as_deref()
                .filter(|exit| !same_exit_screen(exit, previous.record.exit.as_deref()))
            {
                bundle.exit_screen = Some(exit_write(session, exit));
                if !binding.copied && ended_normally(exit) {
                    bundle.after_exit = Some(close_job(session));
                }
            }
            if !same_reports(&view.record.sent_files, &previous.record.sent_files)
                || !same_reports(&view.record.edited_files, &previous.record.edited_files)
            {
                bundle.file_reports = Some(view.record.encode_file_reports());
            }
            let facts = match binding.copied {
                true => Vec::new(),
                false => {
                    bundle.pull_requests = new_pull_requests(session, &previous, &view);
                    self.monitor_runtime_facts(session, &previous, &view).await
                }
            };
            let has_new_prs = !bundle.pull_requests.is_empty();
            if !view.record.same_persisted(&previous.record) || !facts.is_empty() || has_new_prs {
                bundle.runtime = Some(view.record.clone());
            }
            let kept = bundle.exit_screen.as_ref().map(|exit| exit.screen.clone());
            let held: Arc<Mutex<Option<BusHold>>> = Arc::new(Mutex::new(None));
            let (index_c, bus, held_c) = (index.clone(), self.bus.clone(), held.clone());
            let (id, snapshot) = (session.to_string(), view.clone());
            let on_commit = move |seqs: &[i64]| {
                index_c.commit_snapshot(&id, &snapshot);
                *held_c.lock() = seqs.iter().min().and_then(|first| bus.hold(*first));
            };
            let now = attn_rt::clock::process().wall();
            let outcome = match self
                .store
                .save_session_runtime_bundle(session, bundle, facts, now, on_commit)
                .await
            {
                Ok(outcome) => outcome,
                Err(err) => {
                    if kept.is_some() {
                        self.logf(&format!(
                            "exit screen not kept: session={session} err={err}"
                        ));
                    }
                    return Err(err.into());
                }
            };
            if outcome.found {
                if let Some(screen) = kept {
                    self.logf(&format!(
                        "exit screen kept: session={session} code={} signal={} text_bytes={}",
                        screen.exit_code,
                        golang::quote(&screen.exit_signal),
                        screen.text.len()
                    ));
                }
                if has_new_prs {
                    crashpoint::at(CRASH_LINK_COMMITTED).await;
                }
                (held.lock().take(), !outcome.seqs.is_empty(), true)
            } else {
                (None, false, false)
            }
        } else {
            (None, false, false)
        };
        if !snapshot_committed {
            index.commit_snapshot(session, &view);
        }
        if let Some(monitor) = &from.monitor {
            monitor.trace_applied(&view);
        }
        let point = format!("{}:{}", pausepoints::MONITOR_RUNTIME_SAVED, next_core.state);
        pausepoint::at(&point).await;
        *committed = view.clone();
        if previous.record.core.state != next_core.state {
            self.messages_may_be_new(session);
        }
        if binding.copied {
            index.views_changed.send_replace(());
            drop(committed);
            if input_may_place(&previous, &view) {
                self.place_returned(session);
            }
            if may_close_compacting(&previous, &view) {
                self.kick_compacting_close(session);
            }
            return Ok(None);
        }
        if from.monitor.is_some() {
            let point = format!("{}:{}", pausepoints::MONITOR_VIEW_APPLYING, next_core.state);
            pausepoint::at(&point).await;
        }
        let recoverable = next_core.state == SessionState::Recoverable || !next_core.live;
        self.sync_session_monitor_liveness(session, recoverable)
            .await;
        let reacting = Reacting {
            session,
            previous: &previous,
            view: &view,
            hold,
            committed_facts,
            usage_changed: cost_change(&previous, &view).usage_changed,
        };
        let after = self.react_committed(reacting).await;
        drop(committed);
        drop(_connected);
        Ok(after)
    }
}

fn pull_request_target(link: &PullRequest) -> (&str, i64, &str) {
    (&link.repository, link.number, &link.url)
}

fn new_pull_requests(session: &str, previous: &View, view: &View) -> Vec<SessionPullRequestWrite> {
    let mut writes = Vec::new();
    for (id, link) in view.record.pull_requests.iter() {
        let known = previous.record.pull_requests.get(id);
        if known.is_some_and(|known| pull_request_target(known) == pull_request_target(link)) {
            continue;
        }
        writes.push(SessionPullRequestWrite {
            record: SessionPullRequestRecord {
                session_id: SessionID::new(session),
                pr_id: id.clone(),
                repository: link.repository.clone(),
                number: link.number,
                url: link.url.clone(),
                ..SessionPullRequestRecord::default()
            },
            fact: pull_request_fact(session, id),
        });
    }
    writes
}

pub(super) fn pull_request_fact(session: &str, id: &str) -> Event {
    let payload = PullRequestFact { pr_id: id };
    Event::with_payload(SESSION_PULL_REQUEST_CHANGED, session, &payload)
}

fn exit_write(session: &str, exit: &Exit) -> SessionExitWrite {
    SessionExitWrite {
        screen: SessionExitScreen {
            session_id: SessionID::new(session),
            text: exit.text.clone(),
            cols: exit.cols,
            rows: exit.rows,
            exit_code: exit.code,
            exit_signal: exit.signal.clone(),
            ..SessionExitScreen::default()
        },
        at: exit.at.unwrap_or_else(golang::zero_time),
    }
}

pub(super) fn same_exit_screen(a: &Exit, b: Option<&Exit>) -> bool {
    let screen = |exit: &Exit| {
        let Exit { text, signal, .. } = exit.clone();
        (text, exit.cols, exit.rows, exit.code, signal, exit.at)
    };
    b.is_some_and(|b| screen(a) == screen(b))
}

fn same_reports(a: &BTreeMap<String, FileReport>, b: &BTreeMap<String, FileReport>) -> bool {
    let same = |(path, report): (&String, &FileReport)| {
        b.get(path).is_some_and(|known| known.same(report))
    };
    a.len() == b.len() && a.iter().all(same)
}

pub(super) fn encode_pending(pending: &[SavedConversation]) -> String {
    match pending.first() {
        Some(first) if !first.conversation.observation.native_id.is_empty() => {
            golang::json(&pending).unwrap_or_default()
        }
        _ => String::new(),
    }
}
