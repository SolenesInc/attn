use std::sync::Arc;

use attn_git::checkout::LocalPath;
use attn_harness::harness::{Left, Reporter, Stop, Turn, TurnEvent};
use attn_protocol::{Session, StopMessage};
use attn_rt::files;
use attn_session_monitor::{
    ConversationObservation, ConversationProposal, Origin, StopClassification,
};

use crate::prelude::*;
use crate::stop_terminality::running_work;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const STATE_SOURCE_STOP_HOOK: &str = "hook_stop";

#[methods]
impl Daemon {
    pub async fn stop_hook_reported(self: &Arc<Self>, stop: StopMessage) {
        let terminal = stop.id.as_str();
        let session = self.session_in_terminal(terminal).await;
        let monitor = self.monitor_in_terminal(terminal, &session).await;
        let own = self.session_monitor(&session);
        let reported = LocalPath::saved_here(
            &stop.transcript_path.trimmed(),
            "stop hook runs on the session's machine",
        );
        let reported = reported.as_str();
        let row = self
            .store
            .across_profiles("load terminal session for stop hook")
            .session(&session)
            .await;
        let mut path = self.stop_transcript_path(row.as_ref(), reported).await;
        let watches = |monitor: &Arc<_>| own.as_ref().is_some_and(|own| Arc::ptr_eq(own, monitor));
        if let Some(monitor) = monitor.as_ref().filter(|monitor| !watches(monitor)) {
            path = monitor.session_facts().await.path;
        }
        if !reported.is_empty() && path != reported {
            self.logf(&format!(
                "handleStop: ignored transcript path for session={session}: reported={reported} bound={path}"
            ));
        }
        self.logf(&format!(
            "handleStop: session={session}, transcript_path={path}"
        ));
        let Some(monitor) = monitor else {
            return self.harness_reported(&session).await;
        };

        let classifies = !monitor.consume_forced_stop();
        if classifies {
            monitor.cancel_auto_settle("stop judged").await;
        }
        let scheduled = stop.scheduled_work.unwrap_or_default();
        let tasks = stop.background_tasks.unwrap_or_default();
        let running = match monitor.policy().chief_of_staff {
            true => Vec::new(),
            false => tasks.clone(),
        };
        let work = running_work(&running);
        let yielded = !running.is_empty();
        monitor
            .record_background_tasks(tasks, self.clock.wall())
            .await;
        let ended = TurnEvent {
            turn: Turn::Ended,
            stop: Some(Stop {
                left: Some(Left {
                    running,
                    pending_cron: scheduled > 0,
                }),
                yielded,
                classifies,
            }),
            ..TurnEvent::default()
        };
        let from = Reporter::Terminal(stop.id.clone());
        self.turn_reported(&from, self.clock.wall(), ended).await;
        if yielded {
            let named = work.join(", ");
            self.logf(&format!(
                "handleStop: non-terminal stop session={session} scheduled_work={scheduled} running_work=[{named}]"
            ));
            let origin = Origin {
                source: STATE_SOURCE_STOP_HOOK.into(),
                detail: format!("non-terminal stop: {named}"),
                observed_at: None,
            };
            self.trace_state_evidence(&session, origin, "");
            if !classifies {
                return self.logf(&format!(
                    "handleStop: skipping yield classification for daemon-terminated session={session}"
                ));
            }
            let stop = StopClassification {
                yielded,
                running_background_tasks: work,
            };
            let started = self.clock.wall();
            return self.go_held("classifyStop", |ctx| async move {
                monitor.classify_stop(&ctx, &path, stop, started).await;
            });
        }

        let watched = monitor.session();
        if !watched.is_empty() {
            monitor.ensure_transcript_watcher(&path);
        }
        let kind = self.kind_of(&watched).await;
        let adapter = self.harnesses().adapter_of(&monitor.agent(), kind);
        let native = adapter.conversations().id_from_path(&path);
        if !native.is_empty() {
            let observation = ConversationObservation {
                native_id: native,
                transcript_path: path.clone().into(),
                forked: false,
            };
            let proposal = ConversationProposal::Observed;
            monitor
                .propose_conversation(observation, proposal, "", "")
                .await;
        }
        monitor.touch(self.clock.wall()).await;
        if !classifies {
            return self.logf(&format!(
                "handleStop: skipping classification for daemon-terminated session={session}"
            ));
        }
        let started = self.clock.wall();
        let (judged, transcript) = (monitor.clone(), path.clone());
        self.go_held("classifySessionState", |ctx| async move {
            let stop = StopClassification::default();
            judged.classify_stop(&ctx, &transcript, stop, started).await;
        });
        self.life.go("maybeGenerateSessionTitle", async move {
            monitor.title_from_transcript(&path).await;
        });
    }

    /// Empty when the session is bound to a transcript that is not there.
    async fn stop_transcript_path(&self, session: Option<&Session>, reported: &str) -> String {
        let Some(session) = session else {
            return reported.into();
        };
        let bound = self
            .store
            .across_profiles("read bound transcript path for stop hook")
            .session_conversation(session.id.as_str())
            .await;
        let bound = LocalPath::saved_here(
            &bound.transcript_path.trimmed(),
            "stop hook runs on the session's machine",
        );
        let there = (!bound.is_empty()).then(|| bound.as_str().to_string());
        let found = files::outside(move |fs| there.filter(|path| fs.metadata(path).is_ok())).await;
        if let Some(found) = found {
            return found;
        }
        if let Some(monitor) = self.session_monitor(session.id.as_str()) {
            let watched = monitor.live_transcript_path(&session.agent);
            if !watched.is_empty() {
                return watched;
            }
        }
        match bound.is_empty() {
            true => reported.into(),
            false => String::new(),
        }
    }
}
