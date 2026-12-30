//! The copy of the event log that analytics keeps, with what attn knows about each event's session and repository.

use std::sync::Arc;

use attn_git::git::read_repo_traits;
use attn_machine::analytics::{
    Derived, Launch, Record, RepoTraits, SessionTraits, Stream, bus_fields, hash_subject, props,
};
use attn_protocol::Session;
use attn_rt::bus::{Event, Filter, Handled};
use attn_rt::files;
use attn_store::LaunchIntent;
use serde::Deserialize;

use crate::prelude::*;
use attnd_base::daemon::facts::{SESSION_COST_CHANGED, SETTING_CHANGED, WORKTREE_SESSIONS_REMOVED};
use attnd_base::daemon::settings_registry::lookup_setting;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const MIRROR: &str = "analytics-mirror";

const VENT_FACTS: &str = "vent.";

const SESSION_FACTS: &str = "session.";

const WORKTREE_FACTS: &str = "worktree.";

#[methods]
impl Daemon {
    pub(super) async fn start_analytics_mirror(
        self: &Arc<Self>,
        secret: Vec<u8>,
    ) -> Result<(), String> {
        if self.bus.registered(MIRROR).await {
            return Ok(());
        }
        let (d, secret) = (Arc::downgrade(self), Arc::new(secret));
        let mirror = move |_, event: Event| {
            let (d, secret) = (d.upgrade(), secret.clone());
            async move {
                match d {
                    Some(d) => d.mirror_event(event, &secret).await,
                    None => Handled::Retry("the daemon is stopping".into()),
                }
            }
        };
        let registered = self.bus.register(MIRROR, Filter::all(), mirror).await;
        registered.map_err(|err| err.to_string())
    }

    pub(super) async fn stop_analytics_mirror(&self) -> Result<(), String> {
        let stopped = self.bus.unregister(MIRROR).await;
        stopped.map_err(|err| err.to_string())
    }

    async fn mirror_event(&self, event: Event, secret: &[u8]) -> Handled {
        if event.name.starts_with(VENT_FACTS) || event.name == SESSION_COST_CHANGED {
            return Handled::Done;
        }
        let derived = self.derived_fact_traits(&event).await;
        let record = Record {
            stream: Stream(Stream::BUS.into()),
            seq: event.seq,
            subject: mirrored_subject(secret, &event),
            at: event.created_at.unwrap_or(std::time::UNIX_EPOCH),
            bytes: i64::try_from(event.payload.len()).unwrap_or(i64::MAX),
            props: props(&event.payload, bus_fields(&event.name), secret, &derived),
            name: event.name,
        };
        let (build, home) = (self.analytics_build(), self.analytics_copy_source());
        let kept = self
            .store
            .append_analytics_record(record, build, secret.to_vec(), &home);
        match kept.await {
            Ok(()) => Handled::Done,
            Err(err) => Handled::Retry(err.to_string()),
        }
    }

    async fn derived_fact_traits(&self, event: &Event) -> Derived {
        if event.name.starts_with(SESSION_FACTS) {
            let Some(session) = self
                .store
                .across_profiles("analytics mirror derives session traits across all profiles")
                .session(&event.subject)
                .await
            else {
                return Derived::default();
            };
            let mut traits = self.session_traits_of(&session).await;
            if let Some(state) = self.state_at_event(&session.id, event).await {
                traits.state = state;
            }
            let directory = self.local_directory(&session).await;
            return Derived {
                session: Some(traits),
                repo: repo_traits(directory).await,
            };
        }
        if event.name.starts_with(WORKTREE_FACTS) && event.name != WORKTREE_SESSIONS_REMOVED {
            return Derived {
                session: None,
                repo: repo_traits(event.subject.clone()).await,
            };
        }
        Derived::default()
    }

    /// The state that the event carries, or else the one that the session has now.
    async fn state_at_event(&self, session: &str, event: &Event) -> Option<String> {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Carried {
            snapshot: Option<Snapshot>,
        }
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Snapshot {
            state: String,
        }
        let carried: Carried = serde_json::from_str(&event.payload).unwrap_or_default();
        let state = match carried.snapshot {
            Some(snapshot) => snapshot.state,
            None => self.session_runtime_view(session).await?.record.core.state,
        };
        Some(state).filter(|state| !state.is_empty())
    }

    pub(super) async fn session_traits(&self, session: &str) -> Option<SessionTraits> {
        let session = self
            .store
            .across_profiles("analytics session traits lookup reads session by id")
            .session(session)
            .await?;
        Some(self.session_traits_of(&session).await)
    }

    async fn session_traits_of(&self, session: &Session) -> SessionTraits {
        let intent = self.store.launch_intent(&session.id).await;
        let models = self
            .session_models(session, &intent.unwrap_or_default())
            .await;
        SessionTraits {
            harness: session.agent.clone(),
            model: models.reported,
            model_requested: models.requested,
            launch: self.session_launch_kind(&session.id).await,
            state: session.state.clone(),
        }
    }

    async fn session_launch_kind(&self, session: &String) -> Launch {
        let member = self.crew_member_bound_to_session(session).await;
        if let Some(member) = member {
            return match member.chief {
                true => Launch::Chief,
                false => Launch::Crew,
            };
        }
        let automated = self
            .store
            .latest_automation_provenance_record_for_session(session);
        match automated.await {
            Ok(Some(_)) => return Launch::Automation,
            Ok(None) => {}
            Err(err) => self.logf(&format!(
                "load automation provenance for session {session}: {err}"
            )),
        }
        match self.store.session_delegated(session).await {
            true => Launch::Delegation,
            false => Launch::User,
        }
    }

    /// The model that the session's main loop reported, and the one that was asked for at its launch.
    pub(super) async fn session_models(
        &self,
        session: &Session,
        intent: &LaunchIntent,
    ) -> SessionModels {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Launched {
            spawn: Spawn,
        }
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Spawn {
            model: Option<String>,
        }
        let reported = self.store.session_main_loop_model(&session.id).await;
        let reported = reported.unwrap_or_else(|err| {
            self.logf(&format!(
                "session {}: reading the main loop's model: {err}",
                session.id
            ));
            String::new()
        });
        let mut requested: String = intent.launched_model().into();
        if requested.is_empty()
            && let Some(launch) = self.store.session_launch(&session.id).await
        {
            let launched: Launched = serde_json::from_str(&launch.request).unwrap_or_default();
            requested = launched.spawn.model.unwrap_or_default();
        }
        SessionModels {
            reported,
            requested,
        }
    }
}

pub struct SessionModels {
    pub reported: String,
    pub requested: String,
}

fn mirrored_subject(secret: &[u8], event: &Event) -> String {
    if event.name == SETTING_CHANGED
        && let Some(spec) = lookup_setting(&event.subject)
    {
        return spec.key.to_string();
    }
    hash_subject(secret, &event.subject)
}

async fn repo_traits(directory: String) -> Option<RepoTraits> {
    if directory.is_empty() {
        return None;
    }
    let traits = files::outside(move |fs| read_repo_traits(fs, &directory)).await?;
    Some(RepoTraits {
        agents_md: traits.has_agents_md,
        claude_md: traits.has_claude_md,
        worktree: traits.is_worktree,
        remote: traits.has_remote,
    })
}
