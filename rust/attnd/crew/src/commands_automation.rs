use std::collections::BTreeMap;
use std::sync::Arc;

use attn_foundation::command::{
    AutomationApplyArgs, AutomationCleanupArgs, AutomationDeleteArgs, AutomationDisableArgs,
    AutomationEnableArgs, AutomationListArgs, AutomationOutputArgs, AutomationRevertArgs,
    AutomationRunArgs, AutomationRunsArgs, AutomationSetArgs, AutomationShowArgs,
    AutomationStopArgs, AutomationValidateArgs, Caller, HandlerError, Refusal, Then, refuse, usage,
};
use attn_foundation::protocol::mentioned_text;
use attn_protocol::go_values::LAUNCH_DESKTOP_KIND_AUTOMATION;
use attn_protocol::{
    AutomationCleanupResult, AutomationDeleteResult, AutomationListResult, AutomationOutputResult,
    AutomationRevertResult, AutomationRunsResult, AutomationShowResult, AutomationValidateResult,
    ProfileID, ProfileRef, SessionID,
};
use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use serde_json::value::RawValue;

use crate::automations::{RunAsked, new_run_id};
use crate::automations_definitions::{AutomationEdit, AutomationRefusal, LaunchDesktopWrite};
use crate::launch_desktops::{LaunchDesktopAsk, wire_launch_item};
use crate::prelude::*;
use attnd_base::crew::filled;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.catalog_legacy("automation apply", Daemon::run_automation_apply);
    f.catalog_legacy("automation validate", Daemon::run_automation_validate);
    f.catalog_legacy("automation list", Daemon::run_automation_list);
    f.catalog_legacy("automation show", Daemon::run_automation_show);
    f.catalog_legacy("automation set", Daemon::run_automation_set);
    f.catalog_legacy("automation enable", Daemon::run_automation_enable);
    f.catalog_legacy("automation disable", Daemon::run_automation_disable);
    f.catalog_legacy("automation runs", Daemon::run_automation_runs);
    f.catalog_legacy("automation run", Daemon::run_automation_run);
    f.catalog_legacy("automation stop", Daemon::run_automation_stop);
    f.catalog_legacy("automation output", Daemon::run_automation_output);
    f.catalog_legacy("automation cleanup", Daemon::run_automation_cleanup);
    f.catalog_legacy("automation delete", Daemon::run_automation_delete);
    f.catalog_legacy("automation revert", Daemon::run_automation_revert);
}

fn automation_id(id: Option<i64>) -> Result<i64, Refusal> {
    let positive = id.filter(|&id| id >= 1);
    positive.ok_or_else(|| usage("{id} must be a positive number, as automation list prints it"))
}

/// The error without what it refers to, as the app is told it.
fn told(err: HandlerError) -> HandlerError {
    err.to_string().into()
}

fn command_refusal(err: HandlerError) -> HandlerError {
    match err.downcast_ref::<AutomationRefusal>() {
        Some(refused) => refuse(refused.code, mentioned_text(&*refused.cause)).into(),
        None => err,
    }
}

#[methods]
impl Daemon {
    pub(super) async fn automation_scope(
        &self,
        caller: &Caller,
    ) -> Result<ProfileID, HandlerError> {
        let (session, profile) = (&caller.session, ProfileRef::new(&caller.profile));
        Ok(self.resolve_garden_profile(session, &profile, "").await?.id)
    }

    async fn run_automation_apply(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: AutomationApplyArgs,
    ) -> Result<Then, HandlerError> {
        if args.definition.is_empty() {
            return Err(usage("{definition} is required").into());
        }
        if !args.desktop_name.is_empty() && args.launch_desktop.is_empty() {
            let why = "{desktop_name} needs {launch_desktop} own or an empty slot";
            return Err(refuse("desktop_name_needs_desktop", why).into());
        }
        let scope = self.automation_scope(&caller).await?;
        let edit = AutomationEdit {
            yaml: &args.definition,
            profile: scope.as_str(),
            scope: scope.as_str(),
            launch: Some(LaunchDesktopWrite {
                reference: filled(&args.launch_desktop),
                name: filled(&args.desktop_name),
                setting: None,
            }),
            by: SessionID::new(caller.session),
            ..AutomationEdit::default()
        };
        let applied = self.automation_apply(self.life.ctx(), edit).await;
        let definition = applied.map_err(command_refusal)?;
        Then::answer(&self.automation_summary(&definition, None).await)
    }

    async fn run_automation_validate(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: AutomationValidateArgs,
    ) -> Result<Then, HandlerError> {
        if args.definition.is_empty() {
            return Err(usage("{definition} is required").into());
        }
        let scope = self.automation_scope(&caller).await?;
        let valid = self
            .automation_validate(&args.definition, scope.as_str())
            .await;
        valid.map_err(told)?;
        Then::answer(&AutomationValidateResult { valid: true })
    }

    async fn run_automation_list(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        _: AutomationListArgs,
    ) -> Result<Then, HandlerError> {
        let scope = self.automation_scope(&caller).await?;
        let definitions = self
            .automation_summaries(scope.as_str())
            .await
            .map_err(told)?;
        Then::answer(&AutomationListResult { definitions })
    }

    async fn run_automation_show(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: AutomationShowArgs,
    ) -> Result<Then, HandlerError> {
        let id = automation_id(args.id)?;
        let scope = self.automation_scope(&caller).await?;
        let shown = self
            .automation_shown(scope.as_str(), id)
            .await
            .map_err(told)?;
        Then::answer(&AutomationShowResult {
            definition: shown.summary.unwrap_or_default(),
            spec_yaml: shown.spec_yaml,
        })
    }

    async fn run_automation_set(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: AutomationSetArgs,
    ) -> Result<Then, HandlerError> {
        if args.launch_desktop.is_empty() && args.path.is_empty() {
            return Err(usage("pass {launch_desktop}, {path}, or both").into());
        }
        let mut paths = BTreeMap::new();
        for pair in &args.path {
            let named = pair.split_once('=');
            let Some((field, path)) =
                named.filter(|(field, path)| !field.is_empty() && !path.is_empty())
            else {
                return Err(usage(
                    "{path} takes <field>=<path>, such as location.path=/home/me/code/api",
                )
                .into());
            };
            paths.insert(field, path);
        }
        let id = automation_id(args.id)?;
        let scope = self.automation_scope(&caller).await?;
        let (store, item) = (self.store.for_profile(scope.as_str()), id.to_string());
        if store
            .automation_definition_including_deleted(id)
            .await?
            .is_none()
        {
            return Err(format!("automation {} does not exist", quote(&item)).into());
        }
        if !paths.is_empty() {
            self.set_automation_paths(
                &ctx,
                id,
                scope.as_str(),
                &paths,
                SessionID::new(caller.session),
            )
            .await?;
        }
        let kind = LAUNCH_DESKTOP_KIND_AUTOMATION;
        if args.launch_desktop.is_empty() {
            let item = store.launch_desktop_item(kind, &item).await?;
            return Then::answer(&wire_launch_item(item));
        }
        let name = filled(&args.desktop_name);
        let asked = LaunchDesktopAsk {
            scope: scope.as_str(),
            kind,
            id: &item,
            setting: None,
            reference: Some(&args.launch_desktop),
            name: name.as_deref(),
        };
        let set = self.launch_desktops(asked).await.map_err(told)?;
        Then::answer(&set.item)
    }

    async fn run_automation_enable(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: AutomationEnableArgs,
    ) -> Result<Then, HandlerError> {
        self.set_automation_from_command(caller, args.id, true)
            .await
    }

    async fn run_automation_disable(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: AutomationDisableArgs,
    ) -> Result<Then, HandlerError> {
        self.set_automation_from_command(caller, args.id, false)
            .await
    }

    async fn set_automation_from_command(
        self: &Arc<Self>,
        caller: Caller,
        id: Option<i64>,
        enabled: bool,
    ) -> Result<Then, HandlerError> {
        let id = automation_id(id)?;
        let scope = self.automation_scope(&caller).await?;
        let ctx = self.life.ctx();
        let set = self
            .automation_set_enabled(ctx, scope.as_str(), id, enabled)
            .await;
        let definition = set.map_err(told)?;
        Then::answer(&self.automation_summary(&definition, None).await)
    }

    async fn run_automation_runs(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: AutomationRunsArgs,
    ) -> Result<Then, HandlerError> {
        let id = automation_id(args.id)?;
        let scope = self.automation_scope(&caller).await?;
        let runs = self.automation_run_summaries(scope.as_str(), id).await;
        let (runs, truncated) = runs.map_err(told)?;
        Then::answer(&AutomationRunsResult {
            definition_id: id,
            runs,
            truncated: truncated.then_some(true),
        })
    }

    async fn run_automation_delete(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: AutomationDeleteArgs,
    ) -> Result<Then, HandlerError> {
        let id = automation_id(args.id)?;
        let scope = self.automation_scope(&caller).await?;
        let deleted = self.automation_delete(
            self.life.ctx(),
            scope.as_str(),
            id,
            SessionID::new(caller.session),
        );
        deleted.await.map_err(told)?;
        Then::answer(&AutomationDeleteResult { deleted: id })
    }

    async fn run_automation_run(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: AutomationRunArgs,
    ) -> Result<Then, HandlerError> {
        let input = args.input.as_deref().map(RawValue::get).unwrap_or_default();
        if !args.pr_url.is_empty() && !input.is_empty() {
            return Err(usage("{input} and {pr_url} are mutually exclusive").into());
        }
        let id = automation_id(args.id)?;
        let scope = self.automation_scope(&caller).await?;
        let request = filled(&args.request_id).unwrap_or_else(new_run_id);
        let asked = RunAsked {
            scope: scope.as_str(),
            id,
            request: &request,
            wait: args.wait,
        };
        let ctx = self.life.ctx();
        let run = match &args.pr_url[..] {
            "" => self.run_automation(ctx, asked, input).await?,
            url => self.run_automation_on_pull_request(ctx, asked, url).await?,
        };
        Then::answer(&self.asked_run_summary(run).await)
    }

    async fn run_automation_stop(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: AutomationStopArgs,
    ) -> Result<Then, HandlerError> {
        let id = automation_id(args.id)?;
        let scope = self.automation_scope(&caller).await?;
        let run = self.automation_stop(scope.as_str(), id).await?;
        Then::answer(&self.asked_run_summary(run).await)
    }

    async fn run_automation_output(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: AutomationOutputArgs,
    ) -> Result<Then, HandlerError> {
        let id = automation_id(args.id)?;
        let scope = self.automation_scope(&caller).await?;
        let (run, output) = self
            .automation_output(scope.as_str(), id, args.run.trim())
            .await?;
        Then::answer(&AutomationOutputResult {
            run: self.asked_run_summary(run).await,
            output,
        })
    }

    async fn run_automation_cleanup(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: AutomationCleanupArgs,
    ) -> Result<Then, HandlerError> {
        let id = automation_id(args.id)?;
        let scope = self.automation_scope(&caller).await?;
        let done = self
            .clean_automation(self.life.ctx(), scope.as_str(), id)
            .await;
        let done = done.map_err(told)?;
        Then::answer(&AutomationCleanupResult {
            cleaned: done.cleaned,
            kept_dirty: done.kept_dirty,
            kept_active: done.kept_active,
        })
    }

    async fn run_automation_revert(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: AutomationRevertArgs,
    ) -> Result<Then, HandlerError> {
        let id = automation_id(args.id)?;
        let scope = self.automation_scope(&caller).await?;
        let reverted = self.automation_revert(
            self.life.ctx(),
            scope.as_str(),
            id,
            SessionID::new(caller.session),
        );
        let definition = reverted.await.map_err(command_refusal)?;
        let removed = definition.deleted_at.is_some();
        Then::answer(&AutomationRevertResult {
            id,
            removed,
            definition: match removed {
                true => None,
                false => Some(self.automation_summary(&definition, None).await),
            },
        })
    }
}
