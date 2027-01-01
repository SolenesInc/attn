//! What a home sends to each outpost of the rows that the outpost keeps a copy of, and how the outpost takes them.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use attn_harness::harness::Lifetime;
use attn_links::bridge;
use attn_links::bridge::{Conn, Error, MAX_CALL_REQUEST, Route};
use attn_machine::jobs::{BACKOFF_BASE, BACKOFF_CAP};
use attn_network::enrollment;
use attn_network::enrollment::Status;
use attn_protocol::{CopyRow, CopyTable, DropOutpostCopyMessage, Response};
use attn_rt::receive::{Recovery, SocketCaller, everyone};
use attn_rt::{CancelCtx, files, gojson, golang, pausepoint};

use crate::prelude::*;
use attnd_base::pausepoints::{
    COPY_BATCH_APPLIED, DAEMON_ENROLLMENT_LOADED, OUTBOX_APPROVAL_RULES_APPLIED,
    OUTBOX_SESSION_APPLIED, OUTBOX_SESSION_READ,
};
use attnd_macros::methods;
use attnd_state::daemon::features::{End, Features};
use attnd_state::daemon::steps::Step;
use attnd_state::daemon::{Daemon, STOPPING};

const COPY: &str = "copy";

const RETRY_TIMER: &str = "outpost-copy-retry";

/// A harness, by the profile whose sessions this machine no longer keeps in its server.
type Released = BTreeMap<String, String>;

pub fn register(f: &mut Features) {
    f.step(Step::DropStaleCopyBeforeStart, |d, _| async move {
        let unchanged = [Step::ConfigureOutposts, Step::ReloadBrout];
        if let Err(err) = d.refresh_enrollment(&unchanged).await {
            d.logf(&format!(
                "drop the copy of terminals run for another home: {err}"
            ));
        }
        pausepoint::at(DAEMON_ENROLLMENT_LOADED).await;
        Ok(())
    });
    f.commands.socket(
        |d: Arc<Daemon>, _: SocketCaller, _: DropOutpostCopyMessage| async move {
            let dropped = d.drop_stale_copy().await;
            Response {
                ok: dropped.is_ok(),
                error: dropped.err(),
                ..Response::default()
            }
        },
        everyone("outpost copy cleanup is machine-wide"),
        Recovery::Served,
    );
    f.step(Step::DropStaleCopy, |d, _| async move {
        d.drop_stale_copy().await
    });
    f.bridge_channel(End::Outpost, COPY, |d, conn, incoming| async move {
        let (serving, home) = (d.clone(), conn.peer().home_id.clone());
        d.serve_outpost_channel(&conn, incoming, "applyCopy", |ctx, incoming| async move {
            let apply = |ctx, rows: Vec<u8>| async move {
                serving.apply_copy_call(&ctx, &home, &rows).await
            };
            bridge::answer(&ctx, incoming, apply).await
        });
    });
}

fn carries(rows: &[CopyRow], table: CopyTable) -> bool {
    rows.iter().any(|row| row.table == table)
}

#[methods]
impl Daemon {
    /// Sends each change until the bridge or `ctx` ends.
    pub async fn send_outpost_copy(&self, ctx: &CancelCtx, host: &str, conn: &Conn) {
        let mut retry: Option<Duration> = None;
        loop {
            if !self.role.wait_active(ctx).await {
                return;
            }
            let Some(home) = self.role.context() else {
                continue;
            };
            let changed = self.store.home().outbox_changed();
            let sent = self.send_outpost_copy_batch(ctx, Some(&home), host, conn);
            let mut again = None;
            match sent.await {
                Ok(true) => {
                    retry = None;
                    continue;
                }
                Ok(false) => {}
                Err(_) if ctx.err().is_some() => return,
                Err(_) if !self.role.active() => {
                    retry = None;
                    continue;
                }
                Err(err) => {
                    let wait = retry.map_or(BACKOFF_BASE, |last| (last * 2).min(BACKOFF_CAP));
                    retry = Some(wait);
                    let shown = golang::duration_string(wait);
                    self.logf(&format!(
                        "outpost {host} copy: {err}; sending again in {shown}"
                    ));
                    again = Some(self.clock.new_timer(RETRY_TIMER, wait));
                }
            }
            let due = async {
                match &mut again {
                    Some(timer) => {
                        timer.fired().await;
                    }
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = changed => {}
                () = due => {}
                () = conn.done() => return,
                _ = ctx.done() => return,
            }
        }
    }

    /// Whether there was something to send. `home` ends the call as well as `ctx`.
    pub async fn send_outpost_copy_batch(
        &self,
        ctx: &CancelCtx,
        home: Option<&CancelCtx>,
        host: &str,
        conn: &Conn,
    ) -> Result<bool, Error> {
        let failed = |err: attn_store::StoreError| Error::new(err.to_string());
        let store = self.store.home();
        let batch = store
            .outbox_batch(host, MAX_CALL_REQUEST)
            .await
            .map_err(failed)?;
        if batch.ids.is_empty() {
            return Ok(false);
        }
        if carries(&batch.rows, CopyTable::Sessions) {
            pausepoint::at(OUTBOX_SESSION_READ).await;
        }
        let route = Route::new();
        let call = conn.call(ctx, COPY, &batch.rows, &route);
        match home {
            Some(home) => home.wait(call).await??,
            None => call.await?,
        };
        store.ack_outbox(batch.ids).await.map_err(failed)?;
        Ok(true)
    }

    /// What a bridge asks waits until the daemon knows its terminals.
    pub async fn recovered(&self) -> Result<(), String> {
        let settled = self.life.ctx().wait(self.recovery_settled()).await;
        settled.map_err(|_| STOPPING.into())
    }

    async fn apply_copy_call(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        home: &str,
        rows: &[u8],
    ) -> Result<(), String> {
        let rows: Vec<CopyRow> =
            gojson::parse(rows).map_err(|err| format!("decode copy batch: {err}"))?;
        let sessions = carries(&rows, CopyTable::Sessions);
        let approval_rules = carries(&rows, CopyTable::ApprovalRules);
        self.apply_outpost_copy(ctx, home, rows, "").await?;
        self.stop_terminals_without_session().await;
        if sessions {
            pausepoint::at(OUTBOX_SESSION_APPLIED).await;
        }
        if approval_rules {
            pausepoint::at(OUTBOX_APPROVAL_RULES_APPLIED).await;
        }
        pausepoint::at(COPY_BATCH_APPLIED).await;
        Ok(())
    }

    /// Takes rows of the home. `launching` is a session whose terminal is only being made.
    pub async fn apply_outpost_copy(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        home: &str,
        rows: Vec<CopyRow>,
        launching: &str,
    ) -> Result<(), String> {
        let mut released = Released::new();
        for row in &rows {
            if row.table == CopyTable::Sessions && row.columns.is_none() {
                self.note_released(&row.key, &mut released).await;
            }
        }
        let settings = rows.iter().filter(|row| row.table == CopyTable::Settings);
        let settings: Vec<String> = settings.map(|row| row.key.clone()).collect();
        let before = (!settings.is_empty()).then(|| self.setting_values());
        let has_sessions = carries(&rows, CopyTable::Sessions);
        let limits = match has_sessions {
            true => self.store.session_memory_limits().await,
            false => HashMap::new(),
        };
        let applied = self.store.mirror().apply_copy(ctx, home, rows).await;
        applied.map_err(|err| err.to_string())?;
        if has_sessions && self.store.session_memory_limits().await != limits {
            self.machines.agent_limits.changed.notify_one();
        }
        if let Some(before) = before {
            let restated: Vec<&str> = settings.iter().map(String::as_str).collect();
            self.refresh_changed_settings(&before, &restated).await;
        }
        self.replay_pending_conversations().await;
        self.bind_monitor_terminals_skipping(launching).await;
        self.tell_released("linkReleasedAfterCopy", released);
        Ok(())
    }

    /// Takes the rows of a session here that the home answered a save with.
    pub async fn apply_session_copy(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        rows: Vec<CopyRow>,
    ) -> Result<(), String> {
        let home = self.home_bridge().ok_or("the home saved the switch, and this machine no longer reaches it to apply the session's copy")?;
        self.apply_outpost_copy(ctx, &home.peer().home_id, rows, "")
            .await
    }

    async fn note_released(&self, session: &str, released: &mut Released) {
        if let Some(session) = self
            .store
            .across_profiles("outpost enrollment refresh notes released harnesses across profiles")
            .session(session)
            .await
            && self.lifetime(session.id.as_str()).await == Lifetime::InServer
        {
            released.insert(session.profile_id.into_inner(), session.agent);
        }
    }

    fn tell_released(self: &Arc<Self>, name: &str, released: Released) {
        for (profile, agent) in released {
            let d = self.clone();
            self.life.go(
                name,
                async move { d.harness_released(&agent, &profile).await },
            );
        }
    }

    /// Whether the session is a copy of one that the home keeps.
    pub async fn copied_session(&self, session: &str) -> bool {
        let host = self.store.session_host(session).await;
        host.is_some_and(|(_, copied)| copied)
            || !self.store.session_runtime_home_id(session).await.is_empty()
    }

    pub async fn drop_stale_copy(self: &Arc<Self>) -> Result<(), String> {
        self.refresh_enrollment(&[Step::ConfigureOutposts]).await
    }

    /// Takes the enrollment as its record has it now, and drops what this machine keeps of any other home. `unchanged` names
    /// the steps of a home that this does not call for.
    async fn refresh_enrollment(self: &Arc<Self>, unchanged: &[Step]) -> Result<(), String> {
        let mut released = Released::new();
        for session in self
            .store
            .across_profiles("outpost enrollment refresh scans copied sessions across profiles")
            .sessions("")
            .await
        {
            if self.copied_session(session.id.as_str()).await {
                self.note_released(session.id.as_str(), &mut released).await;
            }
        }
        let before = self.setting_values();
        let former = self.enrollment_status().copied_from().to_owned();
        let status = self.read_enrollment().await?;
        self.forget_shared_build_of_former_home().await;
        if status.adopting() {
            self.adopt_home_id(&status).await?;
        }
        self.configure_home_dial().await;
        let home = status.copied_from();
        if let Some(session) = self.machines.outpost.home()
            && (home.is_empty() || session.conn().peer().home_id != home)
        {
            session.close().await;
        }
        if former != home {
            self.end_programs_for_home().await;
        }
        let dropped = self.store.mirror().drop_copy_not_from(home).await;
        dropped.map_err(|err| err.to_string())?;
        self.refresh_changed_settings(&before, &[]).await;
        self.stop_terminals_without_session().await;
        self.tell_released("linkReleasedAfterEnrollment", released);
        self.drop_notebook_sync_from_other_home().await?;
        self.apply_enrollment(unchanged).await
    }

    async fn read_enrollment(&self) -> Result<Status, String> {
        let _recording = self.machines.outpost.recording.lock().await;
        let root = self.data_root.to_string_lossy().into_owned();
        let machine = self.store.machine_id().to_string();
        let read = move |fs: &files::Fs| {
            let (status, read) = enrollment::load(fs, &root);
            read?;
            if status.awaits_home_id() || status.machine_id == machine {
                return Ok(status);
            }
            enrollment::record_machine_id(fs, &root, &machine)
        };
        let read: Result<Status, enrollment::Error> = files::run(read).await;
        let status = read.map_err(|err| err.to_string())?;
        self.install_enrollment(status.clone());
        Ok(status)
    }
}
