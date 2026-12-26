use std::collections::{BTreeMap, HashMap};
use std::sync::Weak;

use attn_harness::Error;
use attn_rt::{golang, pausepoint};
use attn_session_monitor::{
    After, Background, CostSave, Exit, FileReport, PullRequest, SavedConversation, Saver, View,
    cost_change,
};
use attn_store::{
    AgentDriverReportCursor, SessionCostWrite, SessionExitScreen, SessionExitWrite,
    SessionRuntimeBundle, SessionRuntimeState,
};
use attn_transcript::sessioncost::Checkpoint;
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};

use super::index::names;
use crate::daemon::Daemon;
use crate::pausepoints;

pub(super) struct StoreSaver(pub Weak<Daemon>);

impl Saver for StoreSaver {
    fn save_runtime<'a>(
        &'a self,
        session: &'a str,
        saved: &'a View,
        view: &'a View,
        cost: Option<CostSave>,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let d = self.0.upgrade().ok_or("the daemon has stopped")?;
            let cost = cost.map(|cost| SessionCostWrite {
                checkpoint: cost.checkpoint(),
                durable: cost.durable,
            });
            d.save_view(session, saved, view, cost).await
        })
    }

    fn release_save(&self, session: &str, epoch: &str, revision: u64) -> After {
        let d = self.0.upgrade().filter(|_| !session.is_empty())?;
        let index = &d.monitors.index;
        let released = d.release_monitor_holds(index.release_holds_up_to(session, epoch, revision));
        released.then(|| -> attn_rt::BoxFuture<()> {
            Box::pin(async move { d.announce_committed().await })
        })
    }

    fn move_pending<'a>(
        &'a self,
        from: &'a str,
        to: &'a str,
        remaining: Vec<SavedConversation>,
        moved: Vec<SavedConversation>,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let d = self.0.upgrade().ok_or("the daemon has stopped")?;
            let mut pending = HashMap::from([(from.into(), encode_pending(&remaining))]);
            pending.insert(to.into(), encode_pending(&moved));
            d.store.save_session_pending_conversations(pending).await?;
            Ok(())
        })
    }
}

impl Daemon {
    /// Saves a view that was not saved by its own monitor.
    pub(super) async fn save_applied(
        &self,
        session: &str,
        saved: &View,
        view: &View,
    ) -> Result<(), Error> {
        let change = cost_change(saved, view);
        let cost = change.changed.then(|| SessionCostWrite {
            checkpoint: Checkpoint::from_source_totals(view.cost_initialized, (*view.cost).clone()),
            durable: change.durable,
        });
        self.save_view(session, saved, view, cost).await
    }

    async fn save_view(
        &self,
        session: &str,
        saved: &View,
        view: &View,
        cost: Option<SessionCostWrite>,
    ) -> Result<(), Error> {
        let point = format!(
            "{}:{}",
            pausepoints::MONITOR_RUNTIME_SAVING,
            view.state.state
        );
        pausepoint::at(&point).await;
        if self.store.session(session).await.is_none() {
            return Ok(());
        }
        let host = self.store.session_host(session).await;
        let copied = host.is_some_and(|(_, copied)| copied);
        let mut bundle = SessionRuntimeBundle {
            cost,
            ..SessionRuntimeBundle::default()
        };
        let exit = view.exit.as_deref();
        if let Some(exit) = exit.filter(|exit| !same_exit_screen(exit, saved.exit.as_deref())) {
            bundle.exit_screen = Some(exit_write(session, exit));
        }
        if !same_reports(&view.sent_files, &saved.sent_files)
            || !same_reports(&view.edited_files, &saved.edited_files)
        {
            bundle.file_reports = Some(encode_file_reports(view));
        }
        let facts = match copied {
            true => Vec::new(),
            false => self.monitor_runtime_facts(session, saved, view).await,
        };
        let runtime = runtime_of(view);
        if runtime != runtime_of(saved) || !facts.is_empty() {
            bundle.runtime = Some(runtime);
        }
        let kept = bundle.exit_screen.as_ref().map(|exit| exit.screen.clone());
        let (index, bus) = (self.monitors.index.clone(), self.bus.clone());
        let (id, committed, names) = (session.to_string(), view.clone(), names(&facts));
        let on_commit = move |seqs: &[i64]| {
            index.commit_snapshot(&id, &committed);
            if let Some(first) = seqs.iter().min() {
                let view = (&*committed.epoch, committed.revision);
                index.note_committed_facts(&id, view, names, bus.hold(*first));
            }
        };
        let now = attn_rt::clock::process().wall();
        let done = self
            .store
            .save_session_runtime_bundle(session, bundle, facts, now, on_commit)
            .await;
        if let Err(err) = done {
            if kept.is_some() {
                self.logf(&format!(
                    "exit screen not kept: session={session} err={err}"
                ));
            }
            return Err(err.into());
        }
        if let Some(screen) = kept {
            self.logf(&format!(
                "exit screen kept: session={session} code={} signal={} text_bytes={}",
                screen.exit_code,
                golang::quote(&screen.exit_signal),
                screen.text.len()
            ));
        }
        Ok(())
    }
}

fn exit_write(session: &str, exit: &Exit) -> SessionExitWrite {
    SessionExitWrite {
        screen: SessionExitScreen {
            session_id: session.into(),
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

fn runtime_of(view: &View) -> SessionRuntimeState {
    let (state, driver) = (&view.state, &view.run_record);
    let conversation = &view.conversation.observation;
    SessionRuntimeState {
        live: view.live,
        state: state.state.clone(),
        since: state.since,
        updated: state.updated,
        turn: store_turn_stamps(view),
        last_model_request_at: view.last_model_request_at,
        driver: AgentDriverReportCursor {
            plugin_name: driver.owner.clone(),
            run_id: driver.id.clone(),
            seq: driver.sequence,
            route: driver.route.clone(),
            ..AgentDriverReportCursor::default()
        },
        driver_metadata: driver.note.clone(),
        driver_transcript: driver.path.clone(),
        branch: view.branch.clone(),
        harness_title: view.harness_title.clone(),
        last_seen: view.last_seen,
        pull_requests: encode_pull_requests(&view.pull_requests),
        conversation_native_id: conversation.native_id.clone(),
        conversation_transcript_path: conversation.transcript_path.clone(),
        server_completion: view.server_completion,
        background: encode_background(view),
        notification_stop: view.notification_stop,
        judged_through: view.judged_through,
    }
}

pub(super) fn store_turn_stamps(view: &View) -> attn_store::TurnStamps {
    let turn = &view.turn;
    attn_store::TurnStamps {
        opened_at: turn.opened_at,
        settled_at: turn.settled_at,
        snoozed_until: turn.snoozed_until,
        agent_at: turn.agent_at,
        requested_at: turn.requested_at,
        capture_at: turn.capture_at,
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub(super) struct SavedFileReports {
    #[serde(
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "golang::zero_if_null"
    )]
    pub sent: BTreeMap<String, FileReport>,
    #[serde(
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "golang::zero_if_null"
    )]
    pub edited: BTreeMap<String, FileReport>,
}

fn encode_file_reports(view: &View) -> String {
    if view.sent_files.is_empty() && view.edited_files.is_empty() {
        return String::new();
    }
    let reports = SavedFileReports {
        sent: (*view.sent_files).clone(),
        edited: (*view.edited_files).clone(),
    };
    golang::json(&reports).unwrap_or_default()
}

fn encode_pull_requests(links: &BTreeMap<String, PullRequest>) -> String {
    if links.is_empty() {
        return String::new();
    }
    let unsequenced = |link: &PullRequest| PullRequest {
        sequence: 0,
        ..link.clone()
    };
    let saved = links.iter().map(|(id, link)| (id, unsequenced(link)));
    let saved: BTreeMap<&String, PullRequest> = saved.collect();
    golang::json(&saved).unwrap_or_default()
}

fn encode_background(view: &View) -> String {
    if !view.background_reported && view.background_tasks.is_empty() {
        return String::new();
    }
    let background = Background {
        reported: view.background_reported,
        tasks: (*view.background_tasks).clone(),
    };
    golang::json(&background).unwrap_or_default()
}

fn encode_pending(pending: &[SavedConversation]) -> String {
    match pending.first() {
        Some(first) if !first.conversation.observation.native_id.is_empty() => {
            golang::json(&pending).unwrap_or_default()
        }
        _ => String::new(),
    }
}

/// Text that does not read is as good as none.
pub(super) fn decoded<T: serde::de::DeserializeOwned + Default>(raw: &str) -> T {
    if raw.is_empty() {
        return T::default();
    }
    serde_json::from_str(raw).unwrap_or_default()
}

/// One conversation that is not in a list is how earlier versions saved it.
pub(crate) fn decode_pending(raw: &str) -> Vec<SavedConversation> {
    if raw.is_empty() {
        return Vec::new();
    }
    if let Ok(pending) = serde_json::from_str::<Option<Vec<SavedConversation>>>(raw) {
        return pending.unwrap_or_default();
    }
    let legacy = serde_json::from_str::<SavedConversation>(raw).ok();
    let legacy = legacy.filter(|one| !one.conversation.observation.native_id.is_empty());
    legacy.into_iter().collect()
}
