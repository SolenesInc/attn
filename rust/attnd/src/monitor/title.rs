//! Names a session after its conversation: a job asks a small model, and its answer is made into a name.

use std::sync::Arc;
use std::time::Duration;

use attn_foundation::modeltiers;
use attn_harness::harness::{Bound, OneShotRequest};
use attn_harness::headless;
use attn_machine::jobs::{EnqueueOptions, Failure, HandlerConfig, Job, encode};
use attn_protocol::{Session, SessionID};
use attn_rt::{CancelCtx, golang};
use attn_session_monitor::{Monitor, TitleError};
use attn_store::SESSION_NAME_RUNES;
use attn_transcript::prompts;
use serde::{Deserialize, Serialize};

use crate::daemon::{Daemon, Features, Runs};

pub(crate) const KIND: &str = "session_title";
pub(crate) const TIMEOUT: Duration = Duration::from_secs(90);
const ATTEMPTS: i64 = 3;
const BUDGET_USD: &str = "0.05";
const MAX_TURNS: i64 = 2;
const PROVIDERS: [&str; 2] = ["claude", "codex"];

pub(super) fn register(f: &mut Features) {
    let config = HandlerConfig {
        timeout: TIMEOUT,
        ..HandlerConfig::default()
    };
    f.job(KIND, Runs::Everywhere, config, Daemon::write_session_title);
    f.job_failure(KIND, |d, job| async move {
        d.session_job_failure(
            &job,
            |name| format!("Couldn’t name {name}"),
            |_| "New conversation content triggered automatic session naming.".into(),
            "The session keeps its current fallback name.",
        )
        .await
    });
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Payload {
    #[serde(deserialize_with = "golang::zero_if_null")]
    conversation: String,
    #[serde(deserialize_with = "golang::zero_if_null")]
    session_id: SessionID,
    #[serde(deserialize_with = "golang::zero_if_null")]
    source: String,
}

pub(crate) fn auto_titles_enabled() -> bool {
    let switch = std::env::var("ATTN_SESSION_AUTO_TITLE").unwrap_or_default();
    !matches!(&*switch.trim().to_lowercase(), "0" | "false" | "off")
}

/// A closed session's jobs still belong to the profile that its monitor knows.
impl Daemon {
    pub(crate) fn monitor_profile_owner(&self, job: &Job, subject: &str) -> Option<String> {
        let about = |monitor: &Arc<Monitor>| {
            let session = monitor.session();
            !subject.is_empty() && session == subject
                || job.kind == KIND
                    && (session == job.unique_key || monitor.title_key() == job.unique_key)
        };
        let registry = self.monitors.index.registry.get().into_iter();
        let monitors = registry.flat_map(|registry| registry.monitors());
        let about = monitors.filter(|monitor| about(monitor));
        about
            .map(|monitor| monitor.title_target().0.profile_id)
            .find(|profile| !profile.is_empty())
    }
}

impl Daemon {
    pub(crate) async fn enqueue_session_title(
        &self,
        monitor: &Arc<Monitor>,
        conversation: String,
        source: String,
    ) -> Result<(), TitleError> {
        let Some(runner) = self.jobs.runner().filter(|runner| !runner.disabled()) else {
            return Err(TitleError::NoRunner);
        };
        let payload = Payload {
            conversation,
            session_id: monitor.session(),
            source,
        };
        let options = EnqueueOptions {
            unique_key: monitor.title_key(),
            payload: golang::json(&payload).map_err(|err| TitleError::Failed(err.into()))?,
            max_attempts: ATTEMPTS,
            ..EnqueueOptions::default()
        };
        let queued = runner.enqueue(KIND, options).await;
        queued
            .map(drop)
            .map_err(|err| TitleError::Failed(err.into()))
    }

    pub(crate) async fn write_session_title(
        self: Arc<Self>,
        ctx: CancelCtx,
        job: Job,
    ) -> Result<String, Failure> {
        let payload: Payload = job.decode_payload()?;
        let (named, key) = (&payload.session_id, &job.unique_key);
        let monitors = self.monitor_registry().monitors();
        let monitor = monitors.into_iter().find(|monitor| match &**named {
            "" => monitor.title_key() == *key || monitor.session() == *key,
            named => monitor.session() == named,
        });
        let nothing = || Ok(String::new());
        let Some(monitor) = monitor else {
            let (id, key) = (&job.id, golang::quote(key));
            self.logf(&format!(
                "session title {named}: skipped job {id}: no monitor for key {key}"
            ));
            return nothing();
        };
        let (session, allowed) = monitor.title_target();
        if !allowed {
            return nothing();
        }
        let id = &session.id;
        let answered = self
            .ask_session_title(&ctx, &session, &payload.conversation)
            .await;
        let title = sanitize(&answered.map_err(|failure| {
            let named = Failure::from(format!("session {id}: {failure}"));
            named.with_diagnostic(failure.diagnostic())
        })?);
        if title.is_empty() {
            return nothing();
        }
        let (session, allowed) = monitor.title_target();
        if !allowed {
            return nothing();
        }
        let id = &session.id;
        let Some(_committing) = job.commit_guard.enter() else {
            return Err(attn_rt::CtxError::Canceled.to_string().into());
        };
        if !monitor.report_harness_title(&title).await {
            return Err(format!("session {id}: harness title view was not applied").into());
        }
        let (quoted, source) = (golang::quote(&title), &payload.source);
        self.logf(&format!("session title {id}: {quoted} from {source}"));
        self.mirror_label(id).await;
        encode(&title)
    }

    async fn ask_session_title(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &Session,
        conversation: &str,
    ) -> Result<String, Failure> {
        let Some(agent) = self.title_provider(&session.agent) else {
            let agent = golang::quote(&session.agent);
            return Err(format!("no title provider available for agent {agent}").into());
        };
        let model = self
            .session_title_model(ctx, &session.profile_id, agent)
            .await;
        let task = headless::Task::SessionTitle;
        let call = match &*session.id {
            "" => {
                self.headless_for_profile(task, agent, &session.profile_id)
                    .await
            }
            id => self.headless(task, agent, id).await,
        };
        let request = OneShotRequest {
            model,
            system: prompts::render_text("session-title", "instructions", &[]),
            input: prompts::render_text(
                "session-title",
                "generate",
                &[("conversation", conversation)],
            ),
            effort: self.tier_of(agent, modeltiers::LIGHT).effort,
            bound: Bound {
                max_turns: MAX_TURNS,
                max_cost_usd: BUDGET_USD.into(),
            },
            ..OneShotRequest::default()
        };
        let answered = call.map_err(|err| err.to_string())?.run(ctx, request).await;
        let result = answered.map_err(|failure| {
            let failed = format!("{agent} title run failed: {failure}");
            Failure::from(failed).with_diagnostic(&failure.result.failure_output)
        })?;
        Ok(result.text)
    }

    fn title_provider<'a>(&self, agent: &'a str) -> Option<&'a str> {
        let candidates = std::iter::once(agent).chain(PROVIDERS);
        let mut named = candidates.filter(|agent| !agent.is_empty());
        named.find(|agent| self.answers_one_shot(agent))
    }

    async fn session_title_model(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        agent: &str,
    ) -> String {
        let named = format!("ATTN_{}_TITLE_MODEL", agent.to_uppercase());
        let explicit = std::env::var(named).unwrap_or_default();
        let light = modeltiers::LIGHT;
        let fallback = self.tier_of(agent, light).model;
        self.resolve_tier_model(ctx, profile, agent, light, &explicit, &fallback)
            .await
    }

    /// Gives a job that was queued before its session was known the session of this monitor.
    pub(crate) async fn bind_monitor_title(&self, monitor: &Arc<Monitor>) {
        let Some(runner) = self.jobs.runner().filter(|runner| !runner.disabled()) else {
            return;
        };
        let session = monitor.session();
        let bound = session.clone();
        let bind = move |raw: &str| -> Result<Option<String>, String> {
            let mut payload: Payload = serde_json::from_str(raw).map_err(|err| err.to_string())?;
            if !payload.session_id.is_empty() {
                return Ok(None);
            }
            payload.session_id = bound;
            golang::json(&payload)
                .map(Some)
                .map_err(|err| err.to_string())
        };
        if let Err(err) = runner
            .update_payload(KIND, &monitor.title_key(), bind)
            .await
        {
            self.logf(&format!("session title binding {session}: {err}"));
        }
    }
}

const QUOTES: [(char, char); 4] = [('"', '"'), ('\'', '\''), ('`', '`'), ('“', '”')];

pub(super) fn sanitize(raw: &str) -> String {
    let mut lines = raw.split('\n').map(str::trim);
    let mut line = lines.find(|line| !line.is_empty()).unwrap_or_default();
    for (open, close) in QUOTES {
        let inner = line.strip_prefix(open);
        if let Some(inner) = inner.and_then(|inner| inner.strip_suffix(close)) {
            line = inner.trim();
            break;
        }
    }
    let label = "title:";
    if line
        .get(..label.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(label))
    {
        line = line[label.len()..].trim();
    }
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    let line = line.trim_end_matches(['.', ',', ';', ':', '!', ' ', '\t']);
    match line.char_indices().nth(SESSION_NAME_RUNES) {
        Some((end, _)) => line[..end]
            .trim_end_matches(['-', '_', '.', ' ', '\t'])
            .into(),
        None => line.into(),
    }
}
