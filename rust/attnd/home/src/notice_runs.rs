//! What each run cost that a notice of the attention supervisor started. An outpost tells its home.

use std::sync::Arc;
use std::time::SystemTime;

use attn_protocol::{NoticeRun, NoticeRunReportMessage, ProfileID, SessionID};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, pausepoint};
use attn_store::model_call_time;
use uuid::Uuid;

use crate::analytics_runs::RunProps;
use crate::prelude::*;
use attnd_base::daemon::route::Nothing;
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.commands.machine(false, Daemon::receive_notice_run_report);
}

#[methods]
impl Daemon {
    pub(super) async fn keep_notice_run(
        self: &Arc<Self>,
        session: &str,
        ended_at: Option<SystemTime>,
        props: &RunProps,
    ) {
        let tokens = props.tokens.as_ref();
        let run = NoticeRun {
            ended_at: model_call_time(ended_at.unwrap_or_else(|| self.clock.wall())),
            session_id: SessionID::new(session),
            tokens_in: tokens.map(|used| used.input + used.cache_read + used.cache_write),
            tokens_out: tokens.map(|used| used.output),
            usd: props.usd,
        };
        let profile = self.session_profile_owner(session).await;
        if !self.enrollment_status().is_outpost() {
            return self.add_notice_run(&profile, "", run).await;
        }
        let report = NoticeRunReportMessage {
            id: Uuid::new_v4().to_string(),
            profile_id: ProfileID::new(profile),
            run,
            ..NoticeRunReportMessage::new()
        };
        self.enqueue_home_report(report, None);
    }

    async fn receive_notice_run_report(
        self: Arc<Self>,
        _: CancelCtx,
        m: NoticeRunReportMessage,
    ) -> Result<Nothing, PartError> {
        self.add_notice_run(m.profile_id.as_str(), &m.id, m.run)
            .await;
        pausepoint::at(pausepoints::NOTICE_RUN_REPORT_KEPT).await;
        Ok(Nothing {})
    }

    async fn add_notice_run(&self, profile: &str, report: &str, run: NoticeRun) {
        let session = run.session_id.clone();
        if let Err(err) = self.store.add_notice_run(profile, report, run).await {
            self.logf(&format!(
                "notice run: keep the run of session {session}: {err}"
            ));
        }
    }
}
