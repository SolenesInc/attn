//! A start that names a repository instead of a folder.

use std::sync::Arc;

use attn_git::git::{Identity, RepoArg, parse_repo_arg};
use attn_git::repository_places::{FoundRepository, Scans};
use attn_harness::Error;
use attn_harness::harness::Kind;
use attn_protocol::{LaunchStep, SpawnSessionMessage};
use attn_rt::golang::text::to_lower;
use attn_rt::{BoxFuture, CancelCtx};
use parking_lot::Mutex;

use crate::prelude::*;
use attnd_base::sessions::spawn_pipeline::{SpawnPolicy, SpawnRequest};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

/// Whether a machine can start the agent. None when every machine can.
pub type AgentOffer = Box<dyn Fn(CancelCtx, String) -> BoxFuture<Result<(), String>> + Send + Sync>;

fn text(value: &Option<String>) -> &str {
    value.as_deref().unwrap_or_default().trim()
}

fn sentence(text: &str) -> String {
    let mut rest = text.chars();
    let first = rest.next().map(char::to_uppercase);
    first.into_iter().flatten().chain(rest).collect()
}

#[methods]
impl Daemon {
    /// The repository that the start names, once the start has its machine. None for a start that names none.
    pub async fn route_repository_start(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        msg: &mut SpawnSessionMessage,
        policy: &SpawnPolicy,
    ) -> Result<Option<FoundRepository>, Error> {
        let name = text(&msg.repository).to_string();
        if name.is_empty() {
            return Ok(None);
        }
        if !msg.cwd.is_empty() {
            return Err("a start names a repository or a cwd, not both".into());
        }
        if !policy.resumes_launch
            && self
                .store
                .across_profiles("repository start checks session id uniqueness across profiles")
                .session(msg.id.as_str())
                .await
                .is_some()
        {
            let id = &msg.id;
            return Err(format!(
                "session {id} already exists; a repository starts only a new session"
            )
            .into());
        }
        let identity: Identity = match parse_repo_arg(&name)? {
            RepoArg::Identity(identity) => identity,
            RepoArg::Short(_) => {
                return Err(
                    format!("name the repository in full, as host/owner/name, not {name}").into(),
                );
            }
        };
        if policy.resumes_launch || !text(&msg.host).is_empty() {
            return Ok(Some(FoundRepository {
                identity,
                scans: Scans::new(),
            }));
        }
        let offer = self.agent_offer(
            &msg.agent,
            msg.kind
                .as_ref()
                .map_or("", attn_protocol::SessionKind::as_str),
            text(&msg.executable),
        );
        let pool = self.launcher_pool().await?;
        let here = self.store.machine_id();
        let picked = self
            .route_repository(ctx, &identity, offer.as_deref(), pool.as_deref(), here)
            .await?;
        msg.host = self.store.wire_host(&picked.host);
        Ok(Some(picked.found))
    }

    pub fn agent_offer(
        self: &Arc<Self>,
        agent: &str,
        kind: &str,
        executable: &str,
    ) -> Option<AgentOffer> {
        let agent = to_lower(agent).trim().to_string();
        if agent.is_empty() || agent == "shell" {
            return None;
        }
        let harness = self.harnesses().find(&agent);
        let from_plugin = harness.is_ok_and(|found| !found.owner.is_empty());
        let kind = Kind::read(kind).unwrap_or_default();
        let (d, explicit) = (self.clone(), executable.to_string());
        Some(Box::new(move |ctx, host| {
            let (d, agent, explicit) = (d.clone(), agent.clone(), explicit.clone());
            Box::pin(async move {
                let host = d.store.wire_host(&host).unwrap_or_default();
                if from_plugin && host.is_empty() {
                    return Ok(());
                }
                d.require_catalog_agent(&ctx, &host, &agent, kind, &explicit, true)
                    .await
                    .map_err(|err| err.to_string())
            })
        }))
    }

    pub async fn repository_step_label(&self, found: &FoundRepository, host: &str) -> String {
        let machine = self.machine_for(host);
        let on = self.repository_machine_name(machine.id()).await;
        format!("Find {} on {on}", found.identity.name)
    }

    /// Finds or clones the repository, and starts the session in it. The step tells of a clone that starts.
    pub async fn find_launch_repository(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        req: &mut SpawnRequest,
        index: usize,
    ) -> Result<(), Error> {
        let Some(found) = req.repository.clone() else {
            return Ok(());
        };
        let host = self.machine_for(req.host()).id().to_string();
        let shown = Arc::new(Mutex::new(req.steps[index].step.clone()));
        let progress = {
            let (d, shown) = (self.clone(), shown.clone());
            let stored = req.recorded.then(|| req.msg.id.clone());
            move |said: String| -> BoxFuture<()> {
                let step = LaunchStep {
                    label: sentence(&said),
                    ..shown.lock().clone()
                };
                *shown.lock() = step.clone();
                let (d, stored) = (d.clone(), stored.clone());
                Box::pin(async move {
                    if let Some(id) = stored {
                        d.store_launch_step(id.as_str(), index, step).await;
                    }
                })
            }
        };
        let placed = self
            .place_repository(ctx, found, &host, "", &progress)
            .await;
        req.steps[index].step = shown.lock().clone();
        self.resolve_launch_cwd(req, placed?.path).await
    }
}
