use attn_foundation::launchcontract::{ApprovalRoute, UnattendedLaunchSpec};
use attn_rt::golang::quote;
use attn_store::LaunchIntent;
use attn_terminals::ptybackend::SpawnOptions;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

/// None when nothing was recorded.
pub fn recorded_approval_route(
    route: &str,
    yolo_mode: bool,
    unattended: &UnattendedLaunchSpec,
) -> Result<Option<ApprovalRoute>, String> {
    if !route.is_empty() {
        let read = ApprovalRoute::read(route);
        let invalid = || format!("invalid recorded approval route {}", quote(route));
        return read.map(Some).ok_or_else(invalid);
    }
    if !unattended.is_zero() {
        let valid = unattended.validate();
        valid.map_err(|err| format!("invalid recorded unattended launch contract: {err}"))?;
        return Ok(Some(ApprovalRoute::resolve(false, false, unattended)));
    }
    Ok(yolo_mode.then_some(ApprovalRoute::Bypass))
}

pub fn apply_approval_route(
    options: &mut SpawnOptions,
    route: ApprovalRoute,
) -> Result<(), String> {
    options.yolo_mode = false;
    options.auto_approve = false;
    options.approval_route = route.as_str().into();
    if !options.unattended_launch.is_zero() {
        return match route {
            ApprovalRoute::Reviewer => Ok(()),
            _ => Err(format!(
                "unattended launch requires reviewer approval route, got {}",
                quote(route.as_str())
            )),
        };
    }
    options.auto_approve = route == ApprovalRoute::Reviewer;
    options.yolo_mode = route == ApprovalRoute::Bypass;
    Ok(())
}

pub fn launch_intent_of(options: &SpawnOptions) -> LaunchIntent {
    LaunchIntent {
        yolo_mode: options.yolo_mode,
        approval_route: options.approval_route.clone(),
        executable: options.executable.clone(),
        model: options.model.clone(),
        effort: options.effort.clone(),
        unattended_launch: options.unattended_launch.clone(),
        ..LaunchIntent::default()
    }
}

#[methods]
impl Daemon {
    /// The route that the session's terminal runs with, which its host still knows after a restart.
    pub async fn recovered_approval_route(&self, session: &str) -> Option<ApprovalRoute> {
        if self.terminal_carries_launch(session).await {
            let terminal = self.primary_terminal(session).await;
            let params = self.backend.session_launch_params(terminal.as_str()).await;
            if let Ok(params) = params
                && params.recorded
            {
                let recorded = recorded_approval_route(
                    &params.approval_route,
                    params.yolo_mode,
                    &params.unattended_launch,
                );
                match recorded {
                    Err(err) => {
                        self.logf(&format!(
                            "recovery: ignoring invalid worker approval route for {session}: {err}"
                        ));
                        return None;
                    }
                    Ok(Some(route)) => {
                        self.keep_recovered_route(session, route).await;
                        return Some(route);
                    }
                    Ok(None) => {}
                }
            }
        }
        self.intended_approval_route(session).await
    }

    async fn keep_recovered_route(&self, session: &str, route: ApprovalRoute) {
        let Some(mut intent) = self.store.launch_intent(session).await else {
            return;
        };
        if intent.approval_route == route.as_str() {
            return;
        }
        intent.approval_route = route.as_str().into();
        if let Err(err) = self.store.set_launch_intent(session, intent).await {
            self.logf(&format!("save approval route: {err}"));
        }
    }

    pub async fn intended_approval_route(&self, session: &str) -> Option<ApprovalRoute> {
        let intent = self.store.launch_intent(session).await?;
        let recorded = recorded_approval_route(
            &intent.approval_route,
            intent.yolo_mode,
            &intent.unattended_launch,
        );
        recorded.unwrap_or_else(|err| {
            self.logf(&format!(
                "ignoring invalid stored approval route for {session}: {err}"
            ));
            None
        })
    }
}
