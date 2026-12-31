//! What a folder of a machine is, for a start or a delegation that is to work in it.

use std::sync::Arc;
use std::time::Duration;

use attn_foundation::command::HandlerError;
use attn_garden::garden::Execution;
use attn_git::checkout::{Admission, Inspector, LocalPath, Resolver, Target, Verdict};
use attn_git::checkout_coordinator::canonical;
use attn_git::git::{Operation, generate_worktree_path};
use attn_git::{Error, Result};
use attn_protocol::{
    CheckoutDirectory, CheckoutInspectMessage, CheckoutInspection, CheckoutRef, DelegateCheckout,
    PathPresence, SavedPath,
};
use attn_rt::golang::{filepath, quote, rfc3339_nano};
use attn_rt::{CancelCtx, CtxError};

use crate::prelude::*;
use crate::worktree_machine::DELEGATION;
use attnd_base::repositories::error_of;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

/// Round trips to an outpost took 35-89 ms in the bridge receipts.
const REMOTE_INSPECT_TRIPWIRE: Duration = Duration::from_secs(10);

const REMOTE_INSPECT_TIMER: &str = "remote-checkout-inspect";

pub fn register(f: &mut Features) {
    f.commands.machine(
        true,
        |d: Arc<Daemon>, ctx, m: CheckoutInspectMessage| async move {
            Ok(d.inspect_checkout_whole(&ctx, m).await?)
        },
    );
}

#[methods]
impl Daemon {
    /// The id of the machine that was asked for, else of the one that the session runs on. Refuses one out of reach.
    pub async fn resolve_caller_host(
        &self,
        source: &str,
        requested: Option<&str>,
    ) -> Result<String, HandlerError> {
        let place = match requested.map(str::trim).filter(|name| !name.is_empty()) {
            Some(name) => self.read_machine(name).await?,
            None => {
                let source = self
                    .store
                    .across_profiles("caller host resolution reads source session host")
                    .session(source)
                    .await;
                let host = source.and_then(|session| session.host);
                self.machine_for(&host.unwrap_or_default())
            }
        };
        if !place.outpost().is_empty() {
            if self.machine_by_id(place.id()).await?.is_none() {
                return Err(format!("outpost {} does not exist", quote(place.id())).into());
            }
            self.outpost_conn(place.id()).await?;
        }
        Ok(place.id().into())
    }

    /// The same for whoever asks now: a checkout that is being put back is not there yet.
    pub async fn inspect_checkout_whole(
        &self,
        ctx: &CancelCtx,
        msg: CheckoutInspectMessage,
    ) -> Result<CheckoutInspection> {
        if let Ok(cwd) = asked_folder(&msg).await
            && self
                .repositories
                .checkouts
                .covering_restore(cwd.as_str())
                .await
                .is_some()
        {
            return Ok(CheckoutInspection::new(
                SavedPath::new(cwd.into_string()),
                PathPresence::Missing,
            ));
        }
        self.inspect_checkout(ctx, msg).await
    }

    pub async fn inspect_checkout(
        &self,
        ctx: &CancelCtx,
        msg: CheckoutInspectMessage,
    ) -> Result<CheckoutInspection> {
        let cwd = asked_folder(&msg).await?;
        let local = Verdict::local(&cwd).await;
        if let Some(err) = local.error() {
            return Err(err.clone());
        }
        self.require_finished_checkout(cwd.as_str()).await?;
        let mut result =
            CheckoutInspection::new(SavedPath::new(cwd.as_str()), local.inspection().presence());
        if !local.present() {
            return Ok(result);
        }
        let (names, folders) = (&msg.refs, &msg.directories);
        let git = &self.repositories.git;
        let read = git.run(ctx, DELEGATION, |ctx, client| async move {
            let output = async |dir: &str, args: &[&str]| {
                let out = client.output(&ctx, Operation::Metadata, dir, args).await;
                let out = out.unwrap_or_else(|failed| failed.output);
                String::from_utf8_lossy(&out).trim().to_string()
            };
            let Ok(root) = client.repo_root(&ctx, cwd.as_str()).await else {
                return Ok(result);
            };
            result.repo_root = canonical(&root).await;
            let main_repo = client.resolve_main_repo_path(&ctx, &root).await;
            result.main_repo = canonical(&main_repo).await;
            let below = filepath::rel(&result.repo_root, cwd.as_str());
            if let Some(below) = below.ok().filter(|below| below != ".") {
                result.repository_subdir = below;
            }
            result.branch = output(cwd.as_str(), &["symbolic-ref", "--short", "HEAD"]).await;
            let repo = &result.main_repo;
            if let Ok(Some(id)) = client.origin_identity(&ctx, repo).await
                && !id.name.is_empty()
            {
                result.identity = Some(id.to_string());
            }
            for name in names.iter().flatten() {
                let commit = format!("{name}^{{commit}}");
                let commit = output(repo, &["rev-parse", "--verify", &commit]).await;
                let full = output(repo, &["rev-parse", "--symbolic-full-name", name]).await;
                result.refs.push(CheckoutRef {
                    r#ref: name.clone(),
                    commit,
                    remote: full.starts_with("refs/remotes/").then_some(true),
                });
            }
            for folder in folders.iter().flatten() {
                let root = client.repo_root(&ctx, folder).await.unwrap_or_default();
                result.directories.push(CheckoutDirectory {
                    path: folder.clone(),
                    repo_root: canonical(&root).await,
                });
            }
            Ok(result)
        });
        let mut result = read.await?;
        let named = asked(&msg.worktree_path).trim().to_string();
        let branch = asked(&msg.worktree_branch);
        let path = match named.is_empty() && !result.main_repo.is_empty() && !branch.is_empty() {
            true => generate_worktree_path(&result.main_repo, branch),
            false => named,
        };
        if !path.is_empty() {
            result.worktree_path = canonical_checkout_path(&path).await?;
        }
        Ok(result)
    }

    pub async fn inspect_remote_checkout(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        host: &str,
        cwd: &str,
    ) -> Result<CheckoutInspection> {
        let msg = CheckoutInspectMessage {
            host: host.into(),
            cwd: cwd.into(),
            ..CheckoutInspectMessage::new()
        };
        self.route_checkout_inspect(ctx, msg).await
    }

    pub async fn route_checkout_inspect(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        msg: CheckoutInspectMessage,
    ) -> Result<CheckoutInspection> {
        let (host, cwd) = (msg.host.clone(), msg.cwd.clone());
        let (limited, _limit) =
            self.clock
                .with_timeout(ctx, REMOTE_INSPECT_TIMER, REMOTE_INSPECT_TRIPWIRE);
        self.call(&limited, msg).await.map_err(|err| {
            if ctx.err().is_none() && limited.err() == Some(CtxError::DeadlineExceeded) {
                let within = REMOTE_INSPECT_TRIPWIRE.as_secs();
                return Error::new(format!(
                    "{host} did not answer checkout_inspect for {cwd} within {within}s"
                ));
            }
            error_of(err)
        })
    }

    /// Only whether the folder is there. Waits for a checkout that is being put back.
    pub async fn present_checkout(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        msg: CheckoutInspectMessage,
    ) -> Result<CheckoutInspection> {
        if !msg.host.is_empty() {
            return self.route_checkout_inspect(ctx, msg).await;
        }
        let cwd = asked_folder(&msg).await?;
        let key = self.shared_checkout_key(ctx, cwd.as_str()).await;
        self.repositories.checkouts.await_restore(ctx, key).await?;
        let local = Verdict::local(&cwd).await;
        self.require_finished_checkout(cwd.as_str()).await?;
        match local.error() {
            Some(err) => Err(err.clone()),
            None => Ok(local.inspection().clone()),
        }
    }

    pub fn checkout_resolver(self: &Arc<Self>) -> Resolver {
        let (whole, present) = (self.clone(), self.clone());
        let whole: Inspector = Arc::new(move |ctx, msg| {
            let d = whole.clone();
            Box::pin(async move { d.route_checkout_inspect(&ctx, msg).await })
        });
        let present: Inspector = Arc::new(move |ctx, msg| {
            let d = present.clone();
            Box::pin(async move { d.present_checkout(&ctx, msg).await })
        });
        Resolver::new(whole, present)
    }

    pub async fn require_checkout(
        self: &Arc<Self>,
        host: &str,
        cwd: &str,
        requested: Option<&DelegateCheckout>,
    ) -> Result<CheckoutInspection> {
        let target = checkout_target(host, cwd, requested);
        let ctx = &CancelCtx::background();
        let verdict = self.checkout_resolver().inspect(ctx, target).await;
        verdict.require()
    }

    pub fn delegation_execution(
        &self,
        session: &str,
        host: &str,
        agent: &str,
        inspection: &CheckoutInspection,
    ) -> Execution {
        Execution {
            session_id: attn_protocol::SessionID::new(session),
            machine: Some(host.into()),
            agent: agent.into(),
            cwd: inspection.cwd.clone(),
            branch: inspection.branch.clone(),
            repository_root: SavedPath::new(inspection.main_repo.clone()),
            repository_subdir: inspection.repository_subdir.clone(),
            captured_at: rfc3339_nano(self.clock.wall()),
            ..Execution::default()
        }
    }

    pub async fn admit_start(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        subject: &str,
        target: Target,
    ) -> Result<Admission> {
        let target = Target {
            machine: self.admission_machine(&target.machine),
            ..target
        };
        self.checkout_resolver().admit(ctx, subject, target).await
    }

    pub async fn admit_present(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        subject: &str,
        host: &str,
        cwd: &str,
    ) -> Result<Admission> {
        let machine = self.admission_machine(host);
        let resolver = self.checkout_resolver();
        resolver.admit_present(ctx, subject, &machine, cwd).await
    }

    pub fn admission_machine(&self, host: &str) -> String {
        self.store.wire_host(host).unwrap_or_default()
    }

    pub fn admitted_directory(
        &self,
        admission: &Admission,
        subject: &str,
        host: &str,
    ) -> Result<String> {
        let directory = admission.directory(subject, &self.admission_machine(host))?;
        Ok(directory.into())
    }
}

/// The folder that a request to this machine asks about.
async fn asked_folder(msg: &CheckoutInspectMessage) -> Result<LocalPath> {
    let path = LocalPath::saved_here(
        &msg.cwd,
        "the request came to the machine that it asks about",
    );
    Ok(LocalPath::here(
        canonical_checkout_path(path.as_str()).await?,
    ))
}

async fn canonical_checkout_path(path: &str) -> Result<String> {
    let path = canonical(path).await;
    filepath::abs(&path).map_err(|err| Error::new(err.to_string()))
}

fn asked(text: &Option<String>) -> &str {
    text.as_deref().unwrap_or_default()
}

pub fn checkout_target(host: &str, cwd: &str, requested: Option<&DelegateCheckout>) -> Target {
    let mut target = Target {
        machine: host.into(),
        cwd: cwd.into(),
        ..Target::default()
    };
    if let Some(requested) = requested {
        target.worktree_branch = Some(requested.branch.clone());
        target.worktree_path = requested.path.clone();
        target.refs = vec![format!("refs/heads/{}", requested.branch)];
        let base = requested.from.clone().filter(|base| !base.is_empty());
        target.refs.extend(base);
    }
    target
}
