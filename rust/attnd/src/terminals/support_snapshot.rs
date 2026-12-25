//! What a report of a problem says of the daemon's terminals and of the input that the app traced through it.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_links::bridge;
use attn_protocol::{
    PROTOCOL_VERSION, PtyInputMessage, SupportInputTrace, SupportRuntimeEvidence,
    SupportSnapshotMessage, SupportSnapshotResultMessage,
};
use attn_rt::receive::{From, Holds, Recovery, Rules, within_profile};
use attn_rt::{CancelCtx, CtxError};
use attn_terminals::ptybackend::{Error, Kind};

use crate::daemon::{Daemon, Features};

const TRACE_CAPACITY: usize = 512;
const LONGEST_NAME: usize = 80;
const BACKEND: &str = "shared";
const EVIDENCE_TIMEOUT: Duration = Duration::from_secs(2);

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::support_snapshot,
        Holds,
        within_profile(|d: &Daemon, profile, m: &SupportSnapshotMessage| {
            Box::pin(async move {
                for terminal in m.runtime_ids.iter().flatten() {
                    d.require_terminal_in_profile(profile, terminal).await?;
                }
                Ok(())
            })
        }),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
}

#[derive(Clone)]
struct Traced {
    profile: String,
    entry: SupportInputTrace,
}

/// The newest inputs that the app traced. It keeps their size and never their text.
#[derive(Default)]
pub struct InputTraces {
    newest: VecDeque<Traced>,
    total: i64,
    of_no_profile: i64,
    of_profile: HashMap<String, i64>,
}

impl InputTraces {
    fn append(&mut self, profile: String, mut entry: SupportInputTrace) {
        self.total += 1;
        entry.sequence = self.total;
        match &*profile {
            "" => self.of_no_profile += 1,
            _ => *self.of_profile.entry(profile.clone()).or_default() += 1,
        }
        if self.newest.len() == TRACE_CAPACITY {
            self.newest.pop_front();
        }
        self.newest.push_back(Traced { profile, entry });
    }

    fn total_of(&self, profile: Option<&str>) -> i64 {
        profile.map_or(self.total, |profile| {
            self.of_profile.get(profile).unwrap_or(&0) + self.of_no_profile
        })
    }
}

/// The name when it is one that a report may carry.
fn plain_name(name: &str) -> Option<&str> {
    let name = name.trim();
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b':');
    let fits = !name.is_empty() && name.len() <= LONGEST_NAME && name.bytes().all(plain);
    fits.then_some(name)
}

fn input_source(source: &str) -> &str {
    match source.trim() {
        "" => "user",
        known @ ("user" | "pointer" | "response" | "automation" | "attach_replay") => known,
        _ => "other",
    }
}

pub fn error_class(err: &(dyn std::error::Error + 'static)) -> &'static str {
    let unanswered = |err: &bridge::Error| matches!(err.kind(), bridge::Kind::Unanswered);
    if err.downcast_ref().is_some_and(unanswered) {
        return "bridge_unanswered";
    }
    let (terminal, ctx) = (err.downcast_ref::<Error>(), err.downcast_ref::<CtxError>());
    let is = |kind| terminal.is_some_and(|err| err.is(kind));
    let os = err
        .downcast_ref::<std::io::Error>()
        .and_then(std::io::Error::raw_os_error);
    if is(Kind::SessionNotFound) || is(Kind::FileMissing) {
        "session_not_found"
    } else if is(Kind::TimedOut) || ctx == Some(&CtxError::DeadlineExceeded) {
        "deadline_exceeded"
    } else if is(Kind::Canceled) || ctx == Some(&CtxError::Canceled) {
        "canceled"
    } else if os == Some(libc::EPIPE) {
        "broken_pipe"
    } else if os == Some(libc::EIO) {
        "io_error"
    } else {
        "runtime_error"
    }
}

fn unix_ms(at: SystemTime) -> i64 {
    let since = at.duration_since(SystemTime::UNIX_EPOCH);
    since.unwrap_or_default().as_millis() as i64
}

impl Daemon {
    pub async fn trace_input(
        &self,
        m: &PtyInputMessage,
        received: SystemTime,
        took: Duration,
        failed: Option<&'static str>,
    ) {
        let Some(trace) = m.trace_id.as_deref().and_then(plain_name) else {
            return;
        };
        let entry = SupportInputTrace {
            trace_id: trace.into(),
            runtime_id: m.id.clone(),
            received_at_unix_ms: unix_ms(received),
            source: input_source(m.source.as_deref().unwrap_or_default()).into(),
            byte_count: m.data.len() as i64,
            write_duration_us: took.as_micros() as i64,
            write_result: if failed.is_none() {
                "accepted"
            } else {
                "failed"
            }
            .into(),
            error_class: failed.map(str::to_string),
            sequence: 0,
        };
        let session = self.terminals.owner(&m.id).unwrap_or_default();
        let profile = self.store.session_profile_id(&session).await;
        let mut traces = self.terminals.traces.lock();
        traces.append(profile.unwrap_or_default(), entry);
    }

    async fn support_snapshot(self: Arc<Self>, from: From<Self>, m: SupportSnapshotMessage) {
        let selected = from.client.selected_profile();
        let everywhere = selected.is_empty() || self.enrollment_status().is_outpost();
        let profile = (!everywhere).then_some(&*selected);
        let shown = async |terminal: &str| match profile {
            Some(profile) => self
                .require_terminal_in_profile(profile, terminal)
                .await
                .is_ok(),
            None => true,
        };
        let (newest, total) = {
            let traces = self.terminals.traces.lock();
            (traces.newest.clone(), traces.total_of(profile))
        };
        let mut input_traces = Vec::new();
        for Traced { profile: of, entry } in newest {
            if profile == Some(&*of)
                || (of.is_empty() || everywhere) && shown(&entry.runtime_id).await
            {
                input_traces.push(entry);
            }
        }
        let mut terminals = BTreeSet::new();
        if let Some(asked) = &m.runtime_ids {
            for terminal in asked.iter().map(|terminal| terminal.trim()) {
                if !terminal.is_empty() && shown(terminal).await {
                    terminals.insert(terminal.to_string());
                }
            }
        } else {
            terminals.extend(input_traces.iter().map(|trace| trace.runtime_id.clone()));
            for terminal in self.backend.terminal_ids() {
                if !shown(&terminal).await {
                    continue;
                }
                terminals.insert(terminal);
                if terminals.len() >= TRACE_CAPACITY {
                    break;
                }
            }
        }
        let (ctx, _done) = CancelCtx::background().with_timeout(EVIDENCE_TIMEOUT);
        let mut runtimes = Vec::with_capacity(terminals.len());
        for terminal in terminals {
            let attached = from.client.attached.lock().contains_key(&terminal);
            runtimes.push(self.terminal_evidence(&ctx, terminal, attached).await);
        }
        let warnings = self.warnings();
        let codes = warnings
            .iter()
            .map(|warning| plain_name(&warning.code).unwrap_or("other").to_string());
        let answer = SupportSnapshotResultMessage {
            event: "support_snapshot_result".into(),
            request_id: m.request_id,
            protocol_version: PROTOCOL_VERSION.into(),
            daemon_instance_id: self.daemon_instance_id.clone(),
            daemon_started_at_unix_ms: unix_ms(self.started_at),
            captured_at_unix_ms: unix_ms(self.clock.wall()),
            backend: BACKEND.into(),
            warning_codes: codes.collect(),
            trace_capacity: TRACE_CAPACITY as i64,
            trace_total: total,
            input_traces,
            runtimes,
        };
        self.send_to_client(&from.client, &answer);
    }

    async fn terminal_evidence(
        &self,
        ctx: &CancelCtx,
        terminal: String,
        attached: bool,
    ) -> SupportRuntimeEvidence {
        let build = self.backend.session_terminal_build(&terminal);
        let info = self.backend.session_info(ctx, &terminal).await;
        let evidence = SupportRuntimeEvidence {
            runtime_id: terminal,
            backend: BACKEND.into(),
            attached,
            terminal_build_known: build.is_some(),
            terminal_build: build,
            ..SupportRuntimeEvidence::default()
        };
        match info {
            Err(err) => SupportRuntimeEvidence {
                info_error_class: Some(error_class(&err).into()),
                ..evidence
            },
            Ok(info) => SupportRuntimeEvidence {
                running: Some(info.running),
                state: Some(info.state),
                cols: Some(info.cols.into()),
                rows: Some(info.rows.into()),
                pid: Some(info.pid.into()),
                last_seq: Some(info.last_seq.into()),
                ..evidence
            },
        }
    }
}
