use std::collections::{BTreeMap, HashMap};
use std::sync::Weak;

use attn_harness::Error;
use attn_rt::{golang, pausepoint};
use attn_session_monitor::{
    After, CostSave, Exit, FileReport, SavedConversation, Saver, View, cost_change,
};
use attn_store::{SessionCostWrite, SessionExitScreen, SessionExitWrite, SessionRuntimeBundle};
use attn_transcript::sessioncost::Checkpoint;
use futures_util::future::BoxFuture;

use crate::index::names;
use crate::prelude::*;
use attnd_base::pausepoints;
use attnd_base::sessions::session_exit::{close_job, ended_normally};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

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

#[methods]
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
            view.record.core.state
        );
        pausepoint::at(&point).await;
        if self
            .store
            .across_profiles("checks whether the session is still open before saving monitor view")
            .session(session)
            .await
            .is_none()
        {
            return Ok(());
        }
        let host = self.store.session_host(session).await;
        let copied = host.is_some_and(|(_, copied)| copied);
        let mut bundle = SessionRuntimeBundle {
            cost,
            ..SessionRuntimeBundle::default()
        };
        let exit = view.record.exit.as_deref();
        if let Some(exit) =
            exit.filter(|exit| !same_exit_screen(exit, saved.record.exit.as_deref()))
        {
            bundle.exit_screen = Some(exit_write(session, exit));
            if !copied && ended_normally(exit) {
                bundle.after_exit = Some(close_job(session));
            }
        }
        if !same_reports(&view.record.sent_files, &saved.record.sent_files)
            || !same_reports(&view.record.edited_files, &saved.record.edited_files)
        {
            bundle.file_reports = Some(view.record.encode_file_reports());
        }
        let facts = match copied {
            true => Vec::new(),
            false => self.monitor_runtime_facts(session, saved, view).await,
        };
        if !view.record.same_persisted(&saved.record) || !facts.is_empty() {
            bundle.runtime = Some(view.record.clone());
        }
        let kept = bundle.exit_screen.as_ref().map(|exit| exit.screen.clone());
        let (index, bus) = (self.monitors.index.clone(), self.bus.clone());
        let (id, committed, names) = (session.to_string(), view.clone(), names(&facts));
        let on_commit = move |seqs: &[i64]| {
            index.commit_snapshot(&id, &committed);
            if let Some(first) = seqs.iter().min() {
                let core = &committed.record.core;
                let view = (&*core.epoch, core.revision);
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

fn encode_pending(pending: &[SavedConversation]) -> String {
    match pending.first() {
        Some(first) if !first.conversation.observation.native_id.is_empty() => {
            golang::json(&pending).unwrap_or_default()
        }
        _ => String::new(),
    }
}
