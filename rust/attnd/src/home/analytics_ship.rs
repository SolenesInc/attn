//! Sends the records on: from an outpost to its home, and from a home that shares them to attn-ingest.

use std::io::{ErrorKind, Write};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::{config, setting};
use attn_machine::analytics::{Batch, Build, Record, Registration, current_build, hash_subject};
use attn_machine::jobs::{CRON_KEY, EnqueueOptions, Failure, HandlerConfig, Job, encode};
use attn_protocol::ForwardAnalyticsMessage;
use attn_rt::bus::Event;
use attn_rt::files::{self, Fs};
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::golang::{self, filepath};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, CancelGuard, pausepoint};
use attn_store::{AnalyticsRow, Vent};
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::analytics::SECRET_FILE;
use super::analytics_ingest::{Ingest, IngestError};
use crate::daemon::facts::VENT_CHANGED;
use crate::daemon::{Daemon, Features, Runs, Step};
use crate::pausepoints;

const TOKEN_FILE: &str = "analytics-token";

const SHIP: &str = "analytics_ship";
const FORWARD: &str = "analytics_forward";
// Go's own numbers, unmeasured there too.
const SHIP_EVERY: Duration = Duration::from_secs(5 * 60);
const SHIP_TIMEOUT: Duration = Duration::from_secs(3 * 60);
const SHIP_BATCH_RECORDS: i64 = 5000;
const FORWARD_TIMEOUT: Duration = Duration::from_secs(60);
const FORWARD_BATCH_RECORDS: i64 = 1000;
/// What the job has to say: Go's nil.
const NOTHING: &str = "null";

pub fn register(f: &mut Features) {
    f.cron(
        SHIP,
        Runs::AtHome,
        |_| Some(SHIP_EVERY),
        HandlerConfig {
            timeout: SHIP_TIMEOUT,
            ..HandlerConfig::default()
        },
        Daemon::ship_analytics,
    );
    f.cron(
        FORWARD,
        Runs::Everywhere,
        |_| Some(SHIP_EVERY),
        HandlerConfig {
            timeout: FORWARD_TIMEOUT,
            ..HandlerConfig::default()
        },
        Daemon::forward_analytics,
    );
    f.commands
        .machine(false, Daemon::receive_forwarded_analytics);
    f.step(Step::WithdrawAnalytics, |d, _| async move {
        d.home.analytics.upload.withdraw();
        Ok(())
    });
}

/// The upload to attn-ingest.
#[derive(Default)]
pub struct Upload {
    /// Held over a whole upload, so nothing withdraws a record that is on its way out.
    pub(super) run: tokio::sync::Mutex<()>,
    state: Mutex<UploadState>,
}

#[derive(Default)]
struct UploadState {
    refusal: String,
    retry_at: Option<SystemTime>,
    cancel: Option<Arc<CancelGuard>>,
}

/// Forgets how to cancel the upload once it has ended.
struct Uploading<'a>(&'a Upload);

impl Drop for Uploading<'_> {
    fn drop(&mut self) {
        self.0.state.lock().cancel = None;
    }
}

impl Upload {
    /// Ends the upload that runs, and forgets why the last one failed.
    pub fn withdraw(&self) {
        let cancel = std::mem::take(&mut *self.state.lock()).cancel;
        if let Some(cancel) = cancel {
            cancel.cancel();
        }
    }

    fn settle(&self, failed: Option<&IngestError>, now: SystemTime) {
        let mut state = self.state.lock();
        state.refusal = failed.map(ToString::to_string).unwrap_or_default();
        state.retry_at = match failed {
            Some(IngestError::Refused(refused)) => u64::try_from(refused.refusal.retry_after_s)
                .ok()
                .filter(|seconds| *seconds > 0)
                .and_then(|seconds| now.checked_add(Duration::from_secs(seconds))),
            _ => None,
        };
    }

    pub(super) fn last_refusal(&self) -> Option<String> {
        Some(self.state.lock().refusal.clone()).filter(|refusal| !refusal.is_empty())
    }

    fn waiting(&self, now: SystemTime) -> bool {
        self.state.lock().retry_at.is_some_and(|at| now < at)
    }
}

impl Daemon {
    pub(super) fn analytics_build(&self) -> Build {
        let app = self.home.analytics.app.lock().clone();
        Build {
            app_version: app.version,
            app_channel: app.channel,
            ..current_build()
        }
    }

    pub(super) fn analytics_sharing(&self) -> bool {
        self.analytics_enabled() && self.on(&setting::ANALYTICS_SHARING_ENABLED)
    }

    async fn queue_analytics_job(&self, kind: &str, what: &str) {
        let Some(jobs) = self.jobs.runner() else {
            return;
        };
        let options = EnqueueOptions {
            unique_key: CRON_KEY.into(),
            run_now: true,
            ..EnqueueOptions::default()
        };
        if let Err(err) = jobs.enqueue(kind, options).await {
            self.logf(&format!("analytics: queue {what}: {err}"));
        }
    }

    pub(super) async fn queue_analytics_ship(&self) {
        if self.analytics_sharing() && self.role.active() {
            self.queue_analytics_job(SHIP, "an upload").await;
        }
    }

    #[expect(dead_code, reason = "no bridge to a home comes up yet")]
    pub async fn queue_analytics_forward(&self) {
        if !self.enrollment_status().is_home() && self.analytics_enabled() {
            self.queue_analytics_job(FORWARD, "a forward").await;
        }
    }

    async fn ship_analytics(self: Arc<Self>, ctx: CancelCtx, _: Job) -> Result<String, Failure> {
        let Some(home) = self.role.context() else {
            return Ok(NOTHING.into());
        };
        let upload = &self.home.analytics.upload;
        let _run = upload.run.lock().await;
        let (ctx, cancel) = ctx.with_cancel();
        let cancel = Arc::new(cancel);
        upload.state.lock().cancel = Some(cancel.clone());
        let _uploading = Uploading(upload);
        if !self.analytics_sharing() || upload.waiting(self.clock.wall()) {
            return Ok(NOTHING.into());
        }
        let ship = self.ship_analytics_batch(&ctx);
        tokio::pin!(ship);
        let sent = tokio::select! {
            biased;
            _ = home.done() => {
                cancel.cancel();
                ship.await
            }
            sent = &mut ship => sent,
        };
        if !self.analytics_sharing() {
            return Ok(NOTHING.into());
        }
        upload.settle(sent.as_ref().err(), self.clock.wall());
        let sent = sent.map_err(|err| format!("uploading analytics: {err}"))?;
        encode(&json!({"sent": sent}))
    }

    async fn ship_analytics_batch(&self, ctx: &CancelCtx) -> Result<usize, IngestError> {
        let unsent = self
            .store
            .unsent_analytics_records(SHIP_BATCH_RECORDS, self.analytics_build(), "")
            .await
            .map_err(|err| err.to_string())?;
        if unsent.rows.is_empty() {
            return Ok(0);
        }
        let records = unsent.rows.iter().map(record_of);
        let batch = Batch {
            build: unsent.build,
            records: records.collect::<Result<_, _>>()?,
        };
        let ingest = Ingest {
            url: config::analytics_ingest_url(),
        };
        let registration = self.analytics_registration(ctx, &ingest).await?;
        if let Err(err) = ingest.send(ctx, &registration.token, &batch).await {
            return Err(match err {
                IngestError::UnknownInstall => {
                    format!("{err}; Forget this install on Settings › Analytics to start a new one")
                        .into()
                }
                err => err,
            });
        }
        let sent = batch.records.len();
        let marked = self
            .store
            .mark_analytics_sent(batch.records, self.clock.wall());
        let vents = marked.await.map_err(|err| {
            format!("attn-ingest accepted {sent} records, but marking them sent failed, so they will be sent again and counted as duplicates: {err}")
        })?;
        self.announce_vent_sends(vents).await;
        Ok(sent)
    }

    async fn analytics_registration(
        &self,
        ctx: &CancelCtx,
        ingest: &Ingest,
    ) -> Result<Registration, IngestError> {
        let root = self.data_root.to_string_lossy().into_owned();
        let kept = {
            let root = root.clone();
            files::run(move |fs| read_registration(fs, &root)).await?
        };
        match kept {
            Kept::Token(registration) => return Ok(registration),
            Kept::Broken(why) => return Err(why.into()),
            Kept::Nothing => {}
        }
        let registration = ingest.register(ctx).await?;
        let new = registration.clone();
        files::run(move |fs| write_registration(fs, &root, &new)).await?;
        Ok(registration)
    }

    async fn forward_analytics(self: Arc<Self>, ctx: CancelCtx, _: Job) -> Result<String, Failure> {
        let mut forwarded = 0;
        while self.analytics_enabled()
            && !self.enrollment_status().is_home()
            && self.home_conn().await.is_ok()
        {
            match self.forward_analytics_batch(&ctx).await {
                Ok(0) => break,
                Ok(sent) => forwarded += sent,
                Err(err) => {
                    self.logf(&format!(
                        "analytics: forward to the home: {err}; the records wait for the next tick"
                    ));
                    break;
                }
            }
        }
        pausepoint::at(pausepoints::ANALYTICS_FORWARDED).await;
        encode(&json!({"forwarded": forwarded}))
    }

    async fn forward_analytics_batch(self: &Arc<Self>, ctx: &CancelCtx) -> Result<usize, String> {
        let (build, home) = (self.analytics_build(), self.analytics_copy_source());
        let unsent = self
            .store
            .unsent_analytics_records(FORWARD_BATCH_RECORDS, build, &home);
        let unsent = unsent.await.map_err(|err| err.to_string())?;
        if unsent.rows.is_empty() {
            return Ok(0);
        }
        pausepoint::at(pausepoints::ANALYTICS_FORWARD_READ).await;
        let secret = self.analytics_secret().await?;
        let machine = hash_subject(&secret, &self.enrollment_status().daemon_id);
        let mut records = Vec::with_capacity(unsent.rows.len());
        let mut forwarded = Vec::with_capacity(unsent.rows.len());
        for row in &unsent.rows {
            let record = record_of(row)?;
            let on_machine = Record {
                stream: record.stream.on_machine(&machine),
                ..record.clone()
            };
            let encoded = golang::json(&on_machine);
            forwarded.push(encoded.map_err(|err| format!("outbox row {}: {err}", row.id))?);
            records.push(record);
        }
        let message = ForwardAnalyticsMessage {
            build: unsent.build,
            records: forwarded,
            generation: unsent.generation,
            ..ForwardAnalyticsMessage::new()
        };
        let told = self.call::<_, Value>(ctx, message).await;
        told.map_err(|err| err.to_string())?;
        let sent = records.len();
        let marked = self.store.mark_analytics_sent(records, self.clock.wall());
        marked.await.map_err(|err| {
            format!("the home took {sent} records, but marking them sent failed, so they will be forwarded again and stored once: {err}")
        })?;
        Ok(sent)
    }

    async fn receive_forwarded_analytics(
        self: Arc<Self>,
        _: CancelCtx,
        m: ForwardAnalyticsMessage,
    ) -> Result<Value, PartError> {
        if !self.analytics_enabled() {
            return Err("usage analytics is off at this home".to_string().into());
        }
        pausepoint::at(pausepoints::ANALYTICS_FORWARD_IMPORTING).await;
        let imported = self
            .store
            .import_analytics_records(m.build, m.records, &m.generation);
        imported.await?;
        Ok(json!({}))
    }

    /// Deletes what attn-ingest has of this install, and starts a new one that nothing links to it. Answers whether
    /// that copy stays, because a damaged token file names no install.
    pub(super) async fn forget_analytics_install(self: &Arc<Self>) -> Result<bool, String> {
        let _run = self.home.analytics.upload.run.lock().await;
        let root = self.data_root.to_string_lossy().into_owned();
        let registration = {
            let root = root.clone();
            files::run(move |fs| read_registration(fs, &root)).await?
        };
        let server_copy_kept = matches!(registration, Kept::Broken(_));
        if let Kept::Token(registration) = registration {
            let ingest = Ingest {
                url: config::analytics_ingest_url(),
            };
            let ctx = CancelCtx::background();
            match ingest.delete(&ctx, &registration.token).await {
                Ok(()) | Err(IngestError::UnknownInstall) => {}
                Err(err) => return Err(format!("{err}. Nothing changed on this machine")),
            }
        }
        let restarted = self.start_new_install(root).await;
        restarted.map_err(|err| {
            let server_copy = match server_copy_kept {
                true => "the server copy stays, because the token file is damaged",
                false => "the server copy is deleted",
            };
            format!("{server_copy}, but starting a new install failed: {err}")
        })?;
        self.configure_analytics().await;
        self.home.analytics.upload.settle(None, self.clock.wall());
        Ok(server_copy_kept)
    }

    async fn start_new_install(&self, root: String) -> Result<(), String> {
        files::run(move |fs| {
            for name in [TOKEN_FILE, SECRET_FILE] {
                let path = filepath::join(&[&root, name]);
                match fs.remove_file(&path) {
                    Err(err) if err.kind() != ErrorKind::NotFound => {
                        return Err(PathError::new("remove", &path, err).to_string());
                    }
                    _ => {}
                }
            }
            Ok(())
        })
        .await?;
        self.stop_analytics_mirror().await?;
        self.analytics_secret().await?;
        let dropped = self.store.delete_unsent_analytics_records().await;
        dropped.map_err(|err| err.to_string())
    }

    async fn announce_vent_sends(&self, vents: Vec<Vent>) {
        if vents.is_empty() {
            return;
        }
        let facts = vents
            .into_iter()
            .map(|vent| Event::new(VENT_CHANGED, &vent.id));
        self.publish_facts(facts.collect()).await;
    }
}

fn record_of(row: &AnalyticsRow) -> Result<Record, String> {
    serde_json::from_str(&row.record).map_err(|err| format!("outbox row {}: {err}", row.id))
}

/// What the token file says of this install.
enum Kept {
    Nothing,
    Token(Registration),
    /// The file is there and holds no token, for the reason given.
    Broken(String),
}

fn read_registration(fs: &Fs, root: &str) -> Result<Kept, String> {
    let path = filepath::join(&[root, TOKEN_FILE]);
    let kept = match fs.read(&path) {
        Ok(kept) => kept,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Kept::Nothing),
        Err(err) => return Err(PathError::new("open", &path, err).to_string()),
    };
    Ok(match serde_json::from_slice::<Registration>(&kept) {
        Ok(registration) if !registration.token.is_empty() => Kept::Token(registration),
        _ => Kept::Broken(format!(
            "{path} holds no install token; Forget this install on Settings › Analytics to start a new one"
        )),
    })
}

fn write_registration(fs: &Fs, root: &str, registration: &Registration) -> Result<(), String> {
    let encoded = golang::json(registration).map_err(|err| err.to_string())?;
    let (mut file, draft) = fs
        .create_temp(root, &format!("{TOKEN_FILE}."))
        .map_err(|err| format!("create analytics token draft: {}", os_error(&err)))?;
    let path = filepath::join(&[root, TOKEN_FILE]);
    let written = file
        .write_all(encoded.as_bytes())
        .and_then(|()| files::close(file))
        .map_err(|err| format!("write analytics token draft: {}", os_error(&err)))
        .and_then(|()| {
            let renamed = fs.rename(&draft, &path);
            renamed.map_err(|err| format!("rename {} {path}: {}", draft.display(), os_error(&err)))
        });
    if written.is_err() {
        let _ = fs.remove_file(&draft);
    }
    written
}
