//! Usage analytics: when it is on, the secret that hashes what it names, and what the app asks about its records.

use std::io::{ErrorKind, Write};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::{config, setting};
use attn_machine::analytics::Stream;
use attn_machine::jobs::{Failure, HandlerConfig, Job, encode};
use attn_protocol::{
    AnalyticsOutboxRow, AppPerformance, ClearAnalyticsRecordsMessage,
    ClearAnalyticsRecordsResultMessage, ForgetAnalyticsInstallMessage,
    ForgetAnalyticsInstallResultMessage, GetAnalyticsStatusMessage,
    GetAnalyticsStatusResultMessage, GetCommandUsageMessage, GetCommandUsageResultMessage,
    ListAnalyticsRecordsMessage, ListAnalyticsRecordsResultMessage, ModelCosts, ModelCostsMessage,
    RecordAnalyticsMessage, RecordCommandUsageMessage, RecordCommandUsageResultMessage,
    WebSocketEvent,
};
use attn_rt::files::{self, Fs};
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::golang::{filepath, quote, rfc3339_nano};
use attn_rt::receive::{Beside, From, Holds, Recovery, Rules, everyone, within_profile};
use attn_rt::{CancelCtx, random};
use attn_store::AnalyticsPage;
use parking_lot::Mutex;
use serde_json::json;

use super::analytics_ship::Upload;
use crate::daemon::app_requests::AppRequests;
use crate::daemon::facts::VENT_CHANGED;
use crate::daemon::websocket::WsClient;
use crate::daemon::{Daemon, Features, Runs, Step};

pub(super) const SECRET_FILE: &str = "analytics-secret";
const SECRET_BYTES: usize = 32;

const PRUNE: &str = "analytics_outbox_prune";
// Go's own numbers, unmeasured there too.
const PRUNE_EVERY: Duration = Duration::from_secs(60 * 60);
const PRUNE_TIMEOUT: Duration = Duration::from_secs(60);
const RETENTION: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const UNSENT_RETENTION: Duration = Duration::from_secs(30 * 24 * 60 * 60);

const PAGE_LIMIT: i64 = 1000;

pub fn register(f: &mut Features) {
    f.commands.socket_conn(
        |d: Arc<Daemon>, caller, m: RecordAnalyticsMessage, _conn| async move {
            d.handle_record_analytics(m, caller.session).await;
        },
        within_profile(|d: &Daemon, profile, m: &RecordAnalyticsMessage| {
            Box::pin(async move {
                let session = m.session_id.as_deref().unwrap_or_default();
                d.require_session_in_profile(profile, session).await
            })
        }),
        Recovery::Served,
    );
    f.commands.app(
        |d: Arc<Daemon>, _from, m: RecordAnalyticsMessage| async move {
            d.handle_record_analytics(m, String::new()).await;
        },
        Holds,
        within_profile(|d: &Daemon, profile, m: &RecordAnalyticsMessage| {
            Box::pin(async move {
                let session = m.session_id.as_deref().unwrap_or_default();
                d.require_session_in_profile(profile, session).await
            })
        }),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        Daemon::list_analytics_records,
        Beside,
        everyone("analytics outbox is install-wide"),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        Daemon::get_analytics_status,
        Beside,
        everyone("analytics status is install-wide"),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        Daemon::clear_analytics_records,
        Beside,
        everyone("analytics outbox is install-wide"),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        Daemon::handle_forget_analytics_install,
        Beside,
        everyone("analytics install id is install-wide"),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        Daemon::app_performance_result,
        Holds,
        everyone("request-correlated reply from the connected app"),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::model_costs_of_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &ModelCostsMessage| {
            Box::pin(async move {
                let asked = m.profile_id.as_deref().unwrap_or_default();
                d.require_client_profile(profile, asked).await
            })
        }),
        Recovery::Served,
        Rules {
            unlogged: true,
            refuses: Some(|d, client, m, refusal| {
                let refused = Err(refusal.reason().into());
                d.send_model_costs(client, m.request_id.clone(), refused);
            }),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::get_command_usage,
        Holds,
        within_profile(|d: &Daemon, profile, m: &GetCommandUsageMessage| {
            Box::pin(d.require_client_profile(profile, &m.profile_id))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m, refusal| {
                let result = GetCommandUsageResultMessage {
                    request_id: m.request_id.clone(),
                    profile_id: m.profile_id.clone(),
                    error: Some(refusal.reason().into()),
                    ..GetCommandUsageResultMessage::new()
                };
                d.send_to_client(client, &result);
            }),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::record_command_usage,
        Holds,
        within_profile(|d: &Daemon, profile, m: &RecordCommandUsageMessage| {
            Box::pin(d.require_client_profile(profile, &m.profile_id))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m, refusal| {
                let result = RecordCommandUsageResultMessage {
                    request_id: m.request_id.clone(),
                    error: Some(refusal.reason().into()),
                    ..RecordCommandUsageResultMessage::new()
                };
                d.send_to_client(client, &result);
            }),
            ..Rules::default()
        },
    );
    f.step(Step::ConfigureAnalytics, |d, _| async move {
        d.configure_analytics().await;
        Ok(())
    });
    f.step(Step::RecordDaemonStart, |d, _| async move {
        if let Some(run) = d.run.get() {
            d.record_analytics(Stream::SAMPLE, "daemon_start", &run.this.id, &run.previous)
                .await;
        }
        Ok(())
    });
    f.cron(
        PRUNE,
        Runs::Everywhere,
        |_| Some(PRUNE_EVERY),
        HandlerConfig {
            timeout: PRUNE_TIMEOUT,
            ..HandlerConfig::default()
        },
        Daemon::prune_analytics,
    );
    f.setting_changed([&setting::ANALYTICS_ENABLED], |d, _| async move {
        d.configure_analytics().await;
        if d.role.active()
            && !d.on(&setting::ANALYTICS_ENABLED)
            && let Err(err) = d.end_outpost_analytics_generation().await
        {
            d.logf(&format!(
                "analytics: tell outposts to drop what they recorded: {err}"
            ));
        }
    });
    f.setting_changed([&setting::ANALYTICS_SUBJECT_SECRET], |d, _| async move {
        d.analytics_secret_changed().await;
    });
    f.setting_changed(
        [
            &setting::ANALYTICS_ENABLED,
            &setting::ANALYTICS_SHARING_ENABLED,
        ],
        |d, _| async move {
            if !d.analytics_sharing() {
                d.home.analytics.upload.withdraw();
            }
            d.queue_analytics_ship().await;
        },
    );
    f.client_drained(|d, client| async move {
        d.home.analytics.performance.fail_for(&client, || None);
    });
}

/// What the daemon keeps of its usage analytics.
#[derive(Default)]
pub struct Analytics {
    on_since: Mutex<Option<SystemTime>>,
    pub app: Mutex<AppIdentity>,
    pub(super) performance: AppRequests<Option<AppPerformance>>,
    pub upload: Upload,
}

/// The app that said hello last.
#[derive(Clone, Default)]
pub struct AppIdentity {
    pub version: String,
    pub channel: String,
}

impl Daemon {
    pub fn analytics_enabled(&self) -> bool {
        let shares_the_home = || {
            !self.enrollment_status().is_home()
                && !self.setting(&setting::ANALYTICS_SUBJECT_SECRET).is_empty()
        };
        self.on(&setting::ANALYTICS_ENABLED) && (self.role.active() || shares_the_home())
    }

    /// The home whose copied secret and generation the records here belong to, or "" at the home.
    pub(super) fn analytics_copy_source(&self) -> String {
        self.enrollment_status().copied_from().into()
    }

    pub(super) async fn analytics_secret(&self) -> Result<Vec<u8>, String> {
        if !self.enrollment_status().is_home() {
            return decode_hex(&self.setting(&setting::ANALYTICS_SUBJECT_SECRET));
        }
        if let Some(refusal) = self.role.refusal("not running as home") {
            return Err(refusal);
        }
        let root = self.data_root.to_string_lossy().into_owned();
        let secret = files::run(move |fs| ensure_secret(fs, &root)).await?;
        let (key, encoded) = (&setting::ANALYTICS_SUBJECT_SECRET.key, encode_hex(&secret));
        if self.store.setting(key) != encoded {
            let copied = self.store.set_setting(key, &encoded, Vec::new()).await;
            copied.map_err(|err| format!("copy the analytics secret to outposts: {err}"))?;
        }
        Ok(secret)
    }

    async fn analytics_secret_changed(self: &Arc<Self>) {
        if let Err(err) = self.stop_analytics_mirror().await {
            self.logf(&format!("analytics: {err}"));
        }
        if let Err(err) = self.store.clear_analytics_outbox().await {
            self.logf(&format!(
                "analytics: clear records hashed with the old secret: {err}"
            ));
        }
        self.configure_analytics().await;
    }

    /// Outposts drop what they recorded before this moment.
    async fn end_outpost_analytics_generation(&self) -> Result<(), String> {
        let (key, now) = (
            &setting::ANALYTICS_CLEARED_AT.key,
            rfc3339_nano(self.clock.wall()),
        );
        let ended = self.store.set_setting(key, &now, Vec::new()).await;
        ended.map_err(|err| err.to_string())
    }

    pub fn analytics_captured_since(&self, at: Option<SystemTime>) -> bool {
        let since = *self.home.analytics.on_since.lock();
        at.zip(since).is_some_and(|(at, since)| at >= since) && self.analytics_enabled()
    }

    pub async fn configure_analytics(self: &Arc<Self>) {
        if !self.analytics_enabled() {
            *self.home.analytics.on_since.lock() = None;
            if let Err(err) = self.stop_analytics_mirror().await {
                self.logf(&format!("analytics: {err}"));
            }
            return;
        }
        if let Err(err) = self.start_analytics().await {
            return self.logf(&format!("analytics: {err}"));
        }
        let now = self.clock.wall();
        self.home.analytics.on_since.lock().get_or_insert(now);
    }

    pub async fn start_analytics(self: &Arc<Self>) -> Result<(), String> {
        let secret = self.analytics_secret().await?;
        self.start_analytics_mirror(secret).await
    }

    async fn prune_analytics(self: Arc<Self>, _: CancelCtx, _: Job) -> Result<String, Failure> {
        let before = self.clock.wall() - RETENTION;
        let unsent_before = match self.analytics_sharing() {
            true => self.clock.wall() - UNSENT_RETENTION,
            false => before,
        };
        let pruned = self.store.prune_analytics_outbox(before, unsent_before);
        let pruned = pruned
            .await
            .map_err(|err| format!("pruning the analytics outbox: {err}"))?;
        encode(&json!({"pruned": pruned}))
    }

    async fn list_analytics_records(
        self: Arc<Self>,
        from: From<Self>,
        m: ListAnalyticsRecordsMessage,
    ) {
        let mut result = ListAnalyticsRecordsResultMessage {
            request_id: m.request_id.clone().unwrap_or_default(),
            ..ListAnalyticsRecordsResultMessage::new()
        };
        let profile = from.client.selected_profile();
        match self.analytics_records(&m, &profile).await {
            Ok(page) => {
                let rows = page.rows.into_iter().map(|row| AnalyticsOutboxRow {
                    id: row.id,
                    record: row.record,
                });
                result.success = true;
                result.waiting = page.waiting;
                result.records = Some(rows.collect::<Vec<_>>()).filter(|rows| !rows.is_empty());
            }
            Err(err) => result.error = Some(err),
        }
        self.send_to_client(&from.client, &result);
    }

    async fn analytics_records(
        &self,
        m: &ListAnalyticsRecordsMessage,
        profile: &str,
    ) -> Result<AnalyticsPage, String> {
        if !(1..=PAGE_LIMIT).contains(&m.limit) {
            return Err(format!(
                "limit must be between 1 and {PAGE_LIMIT}, got {}",
                m.limit
            ));
        }
        let stream = m.stream.as_deref().unwrap_or_default();
        let known = [
            "",
            Stream::BUS,
            Stream::APP,
            Stream::CLI,
            Stream::SAMPLE,
            Stream::VENT,
            Stream::RUN,
        ];
        if !known.contains(&stream) {
            return Err(format!(
                "unknown analytics stream {}: use bus, app, cli, sample, vent or run",
                quote(stream)
            ));
        }
        let store = self.store.for_profile(profile);
        let page = store.analytics_records(stream, m.before_id.unwrap_or_default(), m.limit);
        page.await.map_err(|err| err.to_string())
    }

    async fn get_analytics_status(self: Arc<Self>, from: From<Self>, m: GetAnalyticsStatusMessage) {
        let mut result = GetAnalyticsStatusResultMessage {
            request_id: m.request_id,
            ..GetAnalyticsStatusResultMessage::new()
        };
        match self.store.analytics_status().await {
            Ok(status) => {
                result.success = true;
                result.records = status.records;
                result.bytes = status.bytes;
                result.waiting = status.waiting;
                result.last_sent_at = status.last_sent_at.map(rfc3339_nano);
                result.last_refusal = self.home.analytics.upload.last_refusal();
                result.ingest_url = config::analytics_ingest_url();
                result.ingest_off_reason = config::analytics_ingest_off_reason();
            }
            Err(err) => result.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &result);
    }

    async fn clear_analytics_records(
        self: Arc<Self>,
        from: From<Self>,
        m: ClearAnalyticsRecordsMessage,
    ) {
        let mut result = ClearAnalyticsRecordsResultMessage {
            request_id: m.request_id,
            ..ClearAnalyticsRecordsResultMessage::new()
        };
        let profile = from.client.selected_profile();
        match self.clear_analytics(&profile, &mut result).await {
            Ok(()) => result.success = true,
            Err(err) => result.error = Some(err),
        }
        self.send_to_client(&from.client, &result);
    }

    async fn clear_analytics(
        &self,
        profile: &str,
        result: &mut ClearAnalyticsRecordsResultMessage,
    ) -> Result<(), String> {
        let ended = self.end_outpost_analytics_generation().await;
        ended.map_err(|err| {
            format!("nothing was cleared: telling outposts to clear failed: {err}")
        })?;
        let cleared = self.store.clear_analytics_outbox().await;
        let cleared = cleared.map_err(|err| err.to_string())?;
        result.records = i64::try_from(cleared).unwrap_or(i64::MAX);
        let store = self.store.for_profile(profile);
        let vents = store.delete_dismissed_vents(VENT_CHANGED).await;
        let vents = vents.map_err(|err| {
            format!("cleared {cleared} records but not the dismissed vents: {err}")
        })?;
        self.announce_deleted_vents(&vents).await;
        result.vents = i64::try_from(vents.len()).unwrap_or(i64::MAX);
        Ok(())
    }

    async fn handle_forget_analytics_install(
        self: Arc<Self>,
        from: From<Self>,
        m: ForgetAnalyticsInstallMessage,
    ) {
        let mut result = ForgetAnalyticsInstallResultMessage {
            request_id: m.request_id,
            ..ForgetAnalyticsInstallResultMessage::new()
        };
        match self.forget_analytics_install().await {
            Ok(()) => result.success = true,
            Err(err) => result.error = Some(err),
        }
        self.send_to_client(&from.client, &result);
    }

    async fn model_costs_of_app(self: Arc<Self>, from: From<Self>, m: ModelCostsMessage) {
        let profile = from.client.selected_profile();
        let read = self.model_costs(&profile, &m).await;
        self.send_model_costs(
            &from.client,
            m.request_id,
            read.map_err(|err| err.to_string()),
        );
    }

    fn send_model_costs(
        &self,
        client: &Arc<WsClient>,
        request_id: Option<String>,
        read: Result<ModelCosts, String>,
    ) {
        let success = Some(read.is_ok());
        let (model_costs, error) = match read {
            Ok(costs) => (Some(costs), None),
            Err(err) => (None, Some(err)),
        };
        let result = WebSocketEvent {
            event: "model_costs_result".into(),
            request_id,
            success,
            error,
            model_costs,
            ..WebSocketEvent::default()
        };
        self.send_to_client(client, &result);
    }
}

pub(super) fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Go's hex.DecodeString, with its words.
fn decode_hex(text: &str) -> Result<Vec<u8>, String> {
    if let Some(wrong) = text.chars().find(|c| !c.is_ascii_hexdigit()) {
        let code = u32::from(wrong);
        return Err(format!(
            "encoding/hex: invalid byte: U+{code:04X} '{wrong}'"
        ));
    }
    if text.len() % 2 == 1 {
        return Err("encoding/hex: odd length hex string".into());
    }
    let pairs = (0..text.len()).step_by(2);
    let byte = |at: usize| u8::from_str_radix(&text[at..at + 2], 16);
    pairs
        .map(byte)
        .collect::<Result<_, _>>()
        .map_err(|err| err.to_string())
}

fn ensure_secret(fs: &Fs, root: &str) -> Result<Vec<u8>, String> {
    let path = filepath::join(&[root, SECRET_FILE]);
    if fs.metadata(&path).is_err() {
        create_secret(fs, root, &path)?;
    }
    let encoded = fs
        .read(&path)
        .map_err(|err| format!("read {path}: {}", PathError::new("open", &path, err)))?;
    decode_hex(String::from_utf8_lossy(&encoded).trim())
        .map_err(|err| format!("read {path}: {err}"))
}

fn create_secret(fs: &Fs, root: &str, path: &str) -> Result<(), String> {
    let secret = random::hex(SECRET_BYTES);
    let (mut file, draft) = fs
        .create_temp(root, &format!("{SECRET_FILE}."))
        .map_err(|err| format!("create analytics secret draft: {}", os_error(&err)))?;
    let written = file
        .write_all(secret.as_bytes())
        .and_then(|()| files::close(file))
        .map_err(|err| format!("write analytics secret draft: {}", os_error(&err)))
        .and_then(|()| match fs.hard_link(&draft, path) {
            Err(err) if err.kind() != ErrorKind::AlreadyExists => {
                Err(format!("create {path}: {}", os_error(&err)))
            }
            _ => Ok(()),
        });
    let _ = fs.remove_file(&draft);
    written
}
