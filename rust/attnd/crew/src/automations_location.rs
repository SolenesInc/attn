use attn_asks::automation::{
    PreparedLocation, PullRequestInput, ResolvedLocation, WorkRequest, parse_pull_request_input,
};
use attn_foundation::command::HandlerError;
use attn_git::checkout_coordinator::{CheckoutKey, LeaseKind, checkout_mutation};
use attn_git::git::canonicalize_path;
use attn_git::worktree_maintenance::CleanupProtection;
use attn_git::{Cause, Error, disk};
use attn_rt::golang::filepath;
use attn_rt::{CancelCtx, files, golang};
use attn_store::{AUTOMATION_RUN_STATE_DELIVERED, AutomationRun};
use serde_json::value::RawValue;

use crate::automations_deliver::{TriedAgain, context_of};
use crate::prelude::*;
use crate::repos::{AUTOMATION_GIT, pre_store_automation_cache};
use attnd_base::crew::failed;
use attnd_base::garden::dispatches::active_crown;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

fn repository_error(host: &str, err: Error) -> HandlerError {
    let err = match err.cause() {
        Cause::AuthorizationMissing => format!("GitHub host {host} is not authenticated").into(),
        _ => err.into(),
    };
    TriedAgain(err).into()
}

fn resolved(location: &ResolvedLocation) -> Result<Option<Box<RawValue>>, HandlerError> {
    Ok(Some(RawValue::from_string(golang::json(location)?)?))
}

/// The folder as attn's tables name it.
pub(super) async fn existing_directory(path: &str) -> Result<String, HandlerError> {
    let asked = path.to_string();
    let found = files::outside(move |fs| -> Result<String, Error> {
        let path = canonicalize_path(fs, &asked);
        let info = disk::stat(fs, &path).map_err(|err| err.within("delegation directory"))?;
        match info.is_dir() {
            true => Ok(path),
            false => Err(Error::new(format!(
                "delegation directory is not a directory: {path}"
            ))),
        }
    });
    Ok(found.await?)
}

#[methods]
impl Daemon {
    /// The run that began the thread that this one goes on with.
    pub(super) async fn automation_continuation_origin(
        &self,
        request: &WorkRequest,
    ) -> Result<Option<AutomationRun>, HandlerError> {
        if request.continuity_key.is_empty() {
            return Ok(None);
        }
        let binding = self
            .store
            .active_automation_continuity_binding(request.definition_id, &request.continuity_key);
        let origin = binding.await?.map(|binding| binding.origin_run_id);
        let origin = origin.filter(|id| !id.is_empty() && *id != request.run_id);
        let Some(origin) = origin else {
            return Ok(None);
        };
        let origin = self
            .store
            .for_profile(&request.ids.profile_id)
            .automation_run(&origin)
            .await?;
        Ok(Some(origin.ok_or("continuity origin run missing")?))
    }

    pub(super) async fn continuity_origin_pull_request(
        &self,
        origin: &AutomationRun,
    ) -> Result<PullRequestInput, HandlerError> {
        const MISSING: &str = "continuity origin occurrence missing";
        let occurrence = self
            .store
            .automation_occurrence(&origin.occurrence_id)
            .await;
        let occurrence = occurrence.map_err(|err| format!("{MISSING}\n{err}"))?;
        let payload = occurrence.ok_or(MISSING)?.payload_json;
        let parsed = parse_pull_request_input(&payload);
        Ok(parsed.map_err(|err| format!("continuity origin payload: {err}"))?)
    }

    pub(super) async fn prepare_automation_location(
        &self,
        ctx: &CancelCtx,
        request: &WorkRequest,
    ) -> Result<PreparedLocation, HandlerError> {
        match &request.location.kind[..] {
            "directory" => {
                let wanted = &request.location.path;
                let directory = existing_directory(wanted).await?;
                if directory != filepath::clean(wanted) {
                    return Err(
                        "automation location no longer resolves to its approved directory".into(),
                    );
                }
                let resolved = resolved(&ResolvedLocation {
                    kind: "directory".into(),
                    path: directory.clone(),
                    ..ResolvedLocation::default()
                })?;
                Ok(PreparedLocation {
                    directory,
                    resolved,
                    ..PreparedLocation::default()
                })
            }
            "repository_worktree" => self.prepare_automation_worktree(ctx, request).await,
            kind => Err(format!("unsupported location {}", golang::quote(kind)).into()),
        }
    }

    async fn prepare_automation_worktree(
        &self,
        ctx: &CancelCtx,
        request: &WorkRequest,
    ) -> Result<PreparedLocation, HandlerError> {
        let pull_request = parse_pull_request_input(context_of(request))?;
        let origin = self.automation_continuation_origin(request).await?;
        if let Some(origin) = &origin {
            let was = self
                .continuity_origin_pull_request(origin)
                .await?
                .subject_key();
            let (is, key) = (pull_request.subject_key(), &request.continuity_key);
            if was != is || (!key.is_empty() && is != *key) {
                return Err("automation reviewer pull-request identity changed; refusing to reuse its worktree".into());
            }
        }
        let root = self.data_root.to_string_lossy();
        let session = &request.ids.session_id;
        let repository = &pull_request.repository;
        let worktree = filepath::join(&[&root, "automation", "worktrees", session, repository]);
        let mut persisted = false;
        if let Some(existing) = self
            .store
            .for_profile(&request.ids.profile_id)
            .session(session)
            .await
        {
            if filepath::clean(existing.directory.as_unverified_str()) != worktree
                || existing.agent != request.launch.agent
            {
                return Err("persisted session does not match automation snapshot".into());
            }
            persisted = true;
        }
        if origin.is_some_and(|origin| origin.state == AUTOMATION_RUN_STATE_DELIVERED) {
            self.require_worktree_of_thread(request, &worktree).await?;
            persisted = true;
        }
        let (host, number, revision) = (
            &pull_request.host,
            pull_request.number,
            &pull_request.head_sha,
        );
        let identity = &pull_request.repository_identity();
        let authorization = &self.git_https_authorization(host);
        let git = &self.repositories.git;
        let _store = self.lock_repository_store(identity).await;
        let sources = &request.location.repository_sources;
        let old_store = pre_store_automation_cache(&root, identity);
        let (source, main_repo) = if let Some(source) = sources.overrides.get(identity) {
            let checked = git.run(ctx, AUTOMATION_GIT, |ctx, client| async move {
                client
                    .validate_local_clone(&ctx, &source.path, identity)
                    .await
            });
            let checked = checked.await;
            let main_repo =
                checked.map_err(|err| failed("local repository override", err.into()))?;
            (source, main_repo)
        } else if persisted && self.worktree_belongs_to(ctx, &worktree, &old_store).await {
            (&sources.default, old_store)
        } else {
            let store = self
                .ensure_repository_store(ctx, identity, authorization)
                .await;
            let store = store.map_err(|err| match err.cause() {
                Cause::AuthorizationMissing => repository_error(host, err),
                _ => TriedAgain(failed("repository store", err.into())).into(),
            })?;
            (&sources.default, store)
        };
        self.store.monitor_worktree_repository(&main_repo).await;
        let (main_repo, worktree) = (&main_repo, &worktree);
        git.run(ctx, AUTOMATION_GIT, |ctx, client| async move {
            client
                .ensure_pull_request_revision(
                    &ctx,
                    main_repo,
                    "origin",
                    number,
                    revision,
                    authorization,
                )
                .await
        })
        .await
        .map_err(|err| repository_error(host, err))?;
        let created = async {
            let maintenance = &self.repositories.maintenance;
            let protection = maintenance.protect_from_automatic_cleanup(ctx).await;
            let ctx = protection.ctx();
            let target = CheckoutKey::of(worktree, main_repo, "");
            let checkouts = &self.repositories.checkouts;
            let lease = checkouts
                .acquire_exclusive(ctx, target.clone(), LeaseKind::Creating)
                .await?;
            checkout_mutation(
                git,
                ctx,
                Some(&lease),
                &target,
                AUTOMATION_GIT,
                |ctx, client| async move {
                    client
                        .ensure_automation_session_worktree(
                            &ctx,
                            main_repo,
                            worktree,
                            revision,
                            authorization,
                            persisted,
                        )
                        .await
                },
            )
            .await
        };
        created.await.map_err(|err: Error| TriedAgain(err.into()))?;
        Ok(PreparedLocation {
            directory: worktree.clone(),
            revision: revision.clone(),
            resolved: resolved(&ResolvedLocation {
                kind: "repository_worktree".into(),
                repository: identity.clone(),
                configured_source: source.clone(),
                main_repository: main_repo.clone(),
                worktree: worktree.clone(),
                revision: revision.clone(),
                provider_ref: format!("refs/pull/{number}/head"),
                ..ResolvedLocation::default()
            })?,
        })
    }

    async fn require_worktree_of_thread(
        &self,
        request: &WorkRequest,
        worktree: &str,
    ) -> Result<(), HandlerError> {
        let dispatch = self.garden_dispatch(&request.ids.session_id).await;
        let owns = dispatch.is_some_and(|dispatch| {
            active_crown(&dispatch) == request.ids.seed_id
                && filepath::clean(dispatch.cwd.as_unverified_str()) == worktree
        });
        if !owns {
            return Err("reviewer continuity seed does not own the expected worktree".into());
        }
        let looked = worktree.to_string();
        match files::outside(move |fs| disk::stat(fs, &looked)).await {
            Ok(_) => Ok(()),
            Err(err) if err.not_found() => Err(
                "reviewer continuity worktree is missing; refusing to recreate it silently".into(),
            ),
            Err(err) => Err(failed("inspect reviewer continuity worktree", err.into())),
        }
    }
}
