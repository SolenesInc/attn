use std::collections::HashSet;
use std::path::Path;

use attn_adapters::plugin::registration::{
    AFTER_CREATE, CAPTURE, CREATE_PROVIDER, DELETE, RESTORE, log_value,
};
use attn_git::git::canonicalize_path;
use attn_git::git_executor::GitLane;
use attn_git::rebuildable::{Claim, pin_rebuildable};
use attn_git::{Error, git};
use attn_rt::files::Fs;
use attn_rt::golang::{filepath, quote};
use attn_rt::{CancelCtx, files, gojson};
use attn_store::{PluginSetup, Rebuildable, SavedCheckout, Worktree};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::value::RawValue;

use crate::prelude::*;
use attnd_base::plugins::worktree::{
    BeforeCreate, CALL_TIMER, ProvidedWorktree, SetupBy, source_changed,
};
use attnd_base::repositories::worktree_saved::{Removal, kept};
use attnd_base::repositories::worktree_unrecoverable::observing;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::plugins::registry::SurfaceHandler;

const HANDLED: &str = "handled";

const DECLINE: &str = "decline";

const ERROR: &str = "error";

#[derive(Serialize)]
struct DeleteParams<'a> {
    main_repo: &'a str,
    path: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    branch: &'a str,
    force: bool,
}

#[derive(Serialize)]
struct SetupParams<'a> {
    main_repo: &'a str,
    path: &'a str,
    branch: &'a str,
    tip: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    setup: Option<&'a RawValue>,
}

fn as_written<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Box<RawValue>>, D::Error> {
    Box::<RawValue>::deserialize(from).map(Some)
}

gojson::from_json! {
    struct CreateResult {
        status: String,
        path: String,
        branch: String,
        error: String,
    }

    struct Outcome {
        status: String,
        error: String,
    }

    struct CaptureResult {
        status: String,
        setup: Option<Box<RawValue>> as "as_written",
        rebuildable: Vec<Claim>,
        error: String,
    }
}

fn operation_error(plugin: &str, surface: &str, message: &str) -> String {
    let message = match message.trim() {
        "" => "provider reported an error",
        message => message,
    };
    format!("worktree provider {} {surface}: {message}", quote(plugin))
}

async fn canonical(path: &str) -> String {
    let path = path.to_string();
    files::outside(move |fs| canonicalize_path(fs, &path)).await
}

#[methods]
impl Daemon {
    /// Waits for a plugin that may still be starting.
    pub async fn await_surface_handler(
        &self,
        ctx: &CancelCtx,
        plugin: &str,
        surface: &str,
    ) -> attn_git::Result<SurfaceHandler> {
        let registry = self.plugins.registry();
        loop {
            let (handler, mut changed) = registry.surface_handler(plugin, surface);
            if let Some(handler) = handler {
                return Ok(handler);
            }
            tokio::select! {
                _ = changed.changed() => {}
                () = self.login_env.plugins_had_their_time.cancelled() => {
                    return registry.surface_handler(plugin, surface).0.ok_or_else(|| {
                        let plugin = quote(plugin);
                        Error::new(format!(
                            "plugin {plugin} is not connected, so its {surface} did not run"
                        ))
                    });
                }
                ended = ctx.done() => return Err(Error::ended(ended)),
            }
        }
    }

    async fn ask_worktree_plugin<T: DeserializeOwned>(
        &self,
        ctx: &CancelCtx,
        handler: &SurfaceHandler,
        surface: &str,
        params: &(impl Serialize + Sync),
    ) -> attn_git::Result<T> {
        let (ctx, _within_the_limit) = self.clock.with_timeout(ctx, CALL_TIMER, handler.timeout);
        let connection = self.connected_plugin(&handler.plugin)?;
        Ok(connection.peer.ask(&ctx, surface, params).await?)
    }

    /// None when no plugin made the checkout, which leaves it to attn.
    pub async fn dispatch_worktree_create_provider(
        &self,
        ctx: &CancelCtx,
        asked: &BeforeCreate,
        accepts_earlier_worktree: bool,
    ) -> attn_git::Result<Option<ProvidedWorktree>> {
        let providers = self
            .plugins
            .registry()
            .handlers_for_surface(CREATE_PROVIDER);
        if providers.is_empty() {
            return Ok(None);
        }
        let earlier = match accepts_earlier_worktree {
            true => HashSet::new(),
            false => self
                .worktree_paths(ctx, &asked.main_repo)
                .await
                .map_err(|err| err.within("list worktrees before provider create"))?,
        };
        for provider in &providers {
            let plugin = &provider.plugin;
            let named = quote(plugin);
            let log = |status: &str, more: &str| {
                self.logf(&format!("worktree provider plugin={plugin} surface={CREATE_PROVIDER} status={status} {asked}{more}"));
            };
            let answered = self
                .ask_worktree_plugin(ctx, provider, CREATE_PROVIDER, asked)
                .await;
            let result: CreateResult = answered.map_err(|err| {
                log(
                    "call_failed",
                    &format!(" error={}", log_value(&err.to_string())),
                );
                err.within(&format!("worktree provider {named} create call failed"))
            })?;
            match result.status.trim() {
                DECLINE => log("decline", ""),
                ERROR => {
                    log("error", &format!(" error={}", log_value(&result.error)));
                    return Err(Error::new(operation_error(
                        plugin,
                        CREATE_PROVIDER,
                        &result.error,
                    )));
                }
                HANDLED => {
                    let made = self
                        .valid_created_worktree(ctx, &asked.main_repo, &result, &earlier)
                        .await;
                    let (path, branch) = made.map_err(|err| {
                        log(
                            "invalid_result",
                            &format!(" error={}", log_value(&err.to_string())),
                        );
                        err.within(&format!(
                            "worktree provider {named} returned invalid create result"
                        ))
                    })?;
                    self.logf(&format!(
                        "worktree provider plugin={plugin} surface={CREATE_PROVIDER} status=handled main_repo={} branch={} created_branch={branch} starting_from={} requested_path={} path={path}",
                        asked.main_repo,
                        asked.branch,
                        asked.starting_from,
                        asked.requested_path.as_deref().unwrap_or_default()
                    ));
                    return Ok(Some(ProvidedWorktree {
                        path,
                        branch,
                        plugin: plugin.clone(),
                    }));
                }
                _ => {
                    log(
                        "unsupported",
                        &format!(" provider_status={}", log_value(&result.status)),
                    );
                    let status = quote(&result.status);
                    return Err(Error::new(format!(
                        "worktree provider {named} returned unsupported create status {status}"
                    )));
                }
            }
        }
        self.logf(&format!(
            "worktree provider surface={CREATE_PROVIDER} status=fallback {asked}"
        ));
        Ok(None)
    }

    /// Says whether a plugin removed the checkout. It goes on when the caller's work is cancelled.
    pub async fn dispatch_worktree_delete_provider(
        &self,
        main_repo: &str,
        path: &str,
        branch: &str,
    ) -> attn_git::Result<bool> {
        let providers = self.plugins.registry().handlers_for_surface(DELETE);
        let params = DeleteParams {
            main_repo,
            path,
            branch,
            force: true,
        };
        let asked = format!("main_repo={main_repo} path={path} branch={branch}");
        for provider in &providers {
            let plugin = &provider.plugin;
            let named = quote(plugin);
            let log = |status: &str, more: &str| {
                self.logf(&format!("worktree provider plugin={plugin} surface={DELETE} status={status} {asked}{more}"));
            };
            let ctx = CancelCtx::background();
            let answered = self
                .ask_worktree_plugin(&ctx, provider, DELETE, &params)
                .await;
            let result: Outcome = answered.map_err(|err| {
                log(
                    "call_failed",
                    &format!(" error={}", log_value(&err.to_string())),
                );
                err.within(&format!("worktree provider {named} delete call failed"))
            })?;
            match result.status.trim() {
                DECLINE => log("decline", ""),
                ERROR => {
                    log("error", &format!(" error={}", log_value(&result.error)));
                    return Err(Error::new(operation_error(plugin, DELETE, &result.error)));
                }
                HANDLED => {
                    self.check_worktree_is_gone(main_repo, path)
                        .await
                        .map_err(|err| {
                            log(
                                "invalid_result",
                                &format!(" error={}", log_value(&err.to_string())),
                            );
                            err.within(&format!(
                                "worktree provider {named} returned invalid delete result"
                            ))
                        })?;
                    log("handled", "");
                    return Ok(true);
                }
                _ => {
                    log(
                        "unsupported",
                        &format!(" provider_status={}", log_value(&result.status)),
                    );
                    let status = quote(&result.status);
                    return Err(Error::new(format!(
                        "worktree provider {named} returned unsupported delete status {status}"
                    )));
                }
            }
        }
        if !providers.is_empty() {
            self.logf(&format!(
                "worktree provider surface={DELETE} status=fallback {asked}"
            ));
        }
        Ok(false)
    }

    async fn valid_created_worktree(
        &self,
        ctx: &CancelCtx,
        main_repo: &str,
        result: &CreateResult,
        earlier: &HashSet<String>,
    ) -> attn_git::Result<(String, String)> {
        let path = canonical(result.path.trim()).await;
        if path.is_empty() {
            return Err(Error::new("handled create result is missing path"));
        }
        if earlier.contains(&path) {
            let path = quote(&path);
            return Err(Error::new(format!(
                "handled create result path {path} already existed before provider create"
            )));
        }
        let branch = result.branch.trim();
        if branch.is_empty() {
            return Err(Error::new("handled create result is missing branch"));
        }
        let worktrees = self.live_worktrees(ctx, main_repo).await;
        let worktrees = worktrees.map_err(|err| err.within("list worktrees"))?;
        for worktree in worktrees {
            if canonical(&worktree.path).await != path {
                continue;
            }
            if worktree.branch != branch {
                let (is, reported) = (quote(&worktree.branch), quote(branch));
                return Err(Error::new(format!(
                    "created worktree branch is {is}, provider reported {reported}"
                )));
            }
            return Ok((path, branch.into()));
        }
        let (path, repo) = (quote(&path), quote(main_repo));
        Err(Error::new(format!(
            "created path {path} is not a worktree of {repo}"
        )))
    }

    async fn live_worktrees(
        &self,
        ctx: &CancelCtx,
        main_repo: &str,
    ) -> attn_git::Result<Vec<git::WorktreeEntry>> {
        let task = observing(GitLane::Interactive);
        let git = &self.repositories.git;
        git.run(ctx, task, |ctx, client| async move {
            client.observe_live_worktrees(&ctx, main_repo).await
        })
        .await
    }

    async fn worktree_paths(
        &self,
        ctx: &CancelCtx,
        main_repo: &str,
    ) -> attn_git::Result<HashSet<String>> {
        let mut paths = HashSet::new();
        for worktree in self.live_worktrees(ctx, main_repo).await? {
            paths.insert(canonical(&worktree.path).await);
        }
        Ok(paths)
    }

    async fn check_worktree_is_gone(&self, main_repo: &str, path: &str) -> attn_git::Result<()> {
        let expected = canonical(path).await;
        let paths = self
            .worktree_paths(&CancelCtx::background(), main_repo)
            .await;
        let paths = paths.map_err(|err| err.within("list worktrees"))?;
        match paths.contains(&expected) {
            true => {
                let (path, repo) = (quote(&expected), quote(main_repo));
                Err(Error::new(format!(
                    "deleted path {path} is still a worktree of {repo}"
                )))
            }
            false => Ok(()),
        }
    }

    pub fn setup_of_new_worktree(&self, provider: &str) -> Vec<String> {
        let mut plugins: Vec<String> = Vec::new();
        if !provider.is_empty() {
            plugins.push(provider.into());
        }
        self.add_plugins_of(AFTER_CREATE, &mut plugins);
        plugins
    }

    /// The connected plugins that take part in something, in their order.
    pub fn surface_plugins(&self, surface: &str) -> Vec<String> {
        let handlers = self.plugins.registry().handlers_for_surface(surface);
        handlers.into_iter().map(|handler| handler.plugin).collect()
    }

    pub fn setup_plugins_of(&self, wt: &Worktree) -> SetupBy {
        let plugins = wt.setup.clone().unwrap_or_else(|| {
            let mut plugins = Vec::new();
            for surface in [CREATE_PROVIDER, AFTER_CREATE, DELETE] {
                self.add_plugins_of(surface, &mut plugins);
            }
            plugins
        });
        SetupBy {
            known: wt.setup.is_some(),
            plugins,
        }
    }

    fn add_plugins_of(&self, surface: &str, plugins: &mut Vec<String>) {
        for plugin in self.surface_plugins(surface) {
            if !plugins.contains(&plugin) {
                plugins.push(plugin);
            }
        }
    }

    /// Gives what each plugin saved of its setup, or why the checkout is kept.
    pub async fn capture_worktree_setup(
        &self,
        ctx: &CancelCtx,
        wt: &Worktree,
        by: &SetupBy,
        tip: &str,
    ) -> Removal<Vec<PluginSetup>> {
        let captured = self.captured_setup(ctx, wt, by, tip).await;
        captured.map_err(|why| kept(&wt.path, why))
    }

    async fn captured_setup(
        &self,
        ctx: &CancelCtx,
        wt: &Worktree,
        by: &SetupBy,
        tip: &str,
    ) -> Result<Vec<PluginSetup>, String> {
        let registry = self.plugins.registry();
        let params = SetupParams {
            main_repo: &wt.main_repo,
            path: &wt.path,
            branch: &wt.branch,
            tip,
            setup: None,
        };
        let mut captured = Vec::new();
        for plugin in by.plugins.clone() {
            if registry.get(&plugin).is_none() {
                return Err(format!(
                    "plugin {plugin} set it up and is not connected, so its setup could not be saved; try again once it is"
                ));
            }
            let Some(handler) = registry.surface_handler(&plugin, CAPTURE).0 else {
                return Err(format!(
                    "plugin {plugin} set it up and cannot set it up again, because it does not handle {CAPTURE}"
                ));
            };
            let answered = self
                .ask_worktree_plugin(ctx, &handler, CAPTURE, &params)
                .await;
            let result: CaptureResult = answered.map_err(|err| {
                self.log_setup(&plugin, CAPTURE, "call_failed", &wt.path, Some(&err));
                format!("asking plugin {plugin} for its setup failed: {err}")
            })?;
            self.log_setup(&plugin, CAPTURE, &result.status, &wt.path, None);
            match result.status.trim() {
                HANDLED => {
                    let (root, claims) = (wt.path.clone(), result.rebuildable);
                    let pinned =
                        files::outside(move |fs| pin_rebuildable(fs, &root, &claims)).await;
                    captured.push(PluginSetup {
                        rebuildable: pinned.map_err(|err| format!("plugin {plugin}: {err}"))?,
                        setup: result.setup,
                        plugin,
                    });
                }
                DECLINE if !by.known => {}
                DECLINE => {
                    return Err(format!(
                        "plugin {plugin} set it up and declined to save its setup"
                    ));
                }
                ERROR => return Err(operation_error(&plugin, CAPTURE, &result.error)),
                _ => {
                    let status = quote(&result.status);
                    return Err(format!(
                        "plugin {plugin} answered {CAPTURE} with unsupported status {status}"
                    ));
                }
            }
        }
        Ok(captured)
    }

    fn log_setup(
        &self,
        plugin: &str,
        surface: &str,
        status: &str,
        path: &str,
        err: Option<&Error>,
    ) {
        let status = log_value(status);
        let err = err.map(|err| format!(" error={}", log_value(&err.to_string())));
        self.logf(&format!(
            "worktree setup plugin={plugin} surface={surface} status={status} path={path}{}",
            err.unwrap_or_default()
        ));
    }

    pub async fn restore_worktree_setup(
        &self,
        ctx: &CancelCtx,
        row: &SavedCheckout,
    ) -> attn_git::Result<()> {
        for setup in &row.setup {
            let (plugin, path) = (&setup.plugin, &row.path);
            let handler = self.await_surface_handler(ctx, plugin, RESTORE).await?;
            let params = SetupParams {
                main_repo: &row.main_repo,
                path,
                branch: &row.branch,
                tip: &row.head,
                setup: setup.setup.as_deref(),
            };
            let answered = self
                .ask_worktree_plugin(ctx, &handler, RESTORE, &params)
                .await;
            let result: Outcome = answered.map_err(|err| {
                self.log_setup(plugin, RESTORE, "call_failed", path, Some(&err));
                err.within(&format!("plugin {plugin} could not set {path} up again"))
            })?;
            self.log_setup(plugin, RESTORE, &result.status, path, None);
            match result.status.trim() {
                HANDLED => {}
                ERROR => {
                    return Err(Error::new(operation_error(plugin, RESTORE, &result.error)));
                }
                _ => {
                    let status = quote(&result.status);
                    return Err(Error::new(format!(
                        "plugin {plugin} answered {RESTORE} for {path} with {status}, so its setup is not back"
                    )));
                }
            }
            for entry in &setup.rebuildable {
                let (root, made) = (path.clone(), entry.clone());
                let back = files::outside(move |fs| made_again(fs, &root, &made)).await;
                let changed = back.map_err(|why| {
                    Error::new(format!("plugin {plugin} set {path} up again, but {why}"))
                })?;
                if let Some(changed) = changed {
                    self.logf(&format!(
                        "worktree setup plugin={plugin} path={path}: {changed}"
                    ));
                }
            }
        }
        Ok(())
    }
}

/// Checks that a plugin made the entry again, and says so when its source is another one now.
fn made_again(fs: &Fs, root: &str, entry: &Rebuildable) -> Result<Option<String>, String> {
    let made = filepath::join(&[root, &entry.path]);
    if !entry.from.is_empty() {
        return copied_file_back(fs, Path::new(&made), entry)
            .map_err(|why| format!("{}: {why}", entry.path));
    }
    match fs.symlink_metadata(&made) {
        Ok(info) if info.is_dir() => Ok(None),
        _ => Err(format!("did not make {} again", entry.path)),
    }
}

fn copied_file_back(fs: &Fs, made: &Path, entry: &Rebuildable) -> Result<Option<String>, String> {
    let from = &entry.from;
    let source = git::file_sum(fs, Path::new(from)).map_err(|err| match err.not_found() {
        true => format!("its source {from} is gone"),
        false => format!("its source {from}: {err}"),
    })?;
    if git::file_sum(fs, made).ok().as_ref() != Some(&source) {
        return Err(format!("it does not hold the bytes of {from}"));
    }
    Ok((source != entry.sha256).then(|| source_changed(entry)))
}
