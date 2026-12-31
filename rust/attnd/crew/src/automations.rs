use std::sync::Arc;

use attn_asks::automation::{DefinitionSpec, Snapshot, effective, parse_pull_request_input};
use attn_foundation::command::HandlerError;
use attn_foundation::protocol::RefusedError;
use attn_garden::garden::{COLLECTION_SEEDS, new_id};
use attn_protocol::SessionID;
use attn_protocol::go_values::{REFUSAL_INVALID_INPUT, REFUSAL_WRONG_STATE};
use attn_rt::docstore::DocError;
use attn_rt::{CancelCtx, golang, pausepoint};
use attn_store::{
    AUTOMATION_RUN_STATE_FAILED, AUTOMATION_RUN_STATE_PENDING, AutomationRun,
    AutomationRunReservation, Kind,
};
use serde::de::IgnoredAny;
use uuid::Uuid;

use crate::automations_broadcast::automation_changed;
use crate::prelude::*;
use attnd_base::pausepoints::AUTOMATION_RUN_RESERVED;
use attnd_macros::methods;
use attnd_state::daemon::{Daemon, STOPPING};

const SEED_ID_ATTEMPTS: usize = 3;

/// A run that somebody asks for now.
#[derive(Clone, Copy)]
pub(super) struct RunAsked<'a> {
    /// The profile that the caller is in.
    pub scope: &'a str,
    pub id: i64,
    /// Two requests with one id are one run.
    pub request: &'a str,
    /// Whether the caller waits until the run is delivered.
    pub wait: bool,
}

pub(super) fn no_such_automation(id: i64) -> HandlerError {
    format!("automation {id} not found").into()
}

pub(super) fn new_run_id() -> String {
    Uuid::new_v4().to_string()
}

#[methods]
impl Daemon {
    pub(super) async fn run_automation(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        asked: RunAsked<'_>,
        input: &str,
    ) -> Result<AutomationRun, HandlerError> {
        let RunAsked { id, request, .. } = asked;
        if request.trim().is_empty() {
            return Err("request_id is required".into());
        }
        let input = match input {
            "" => "{}",
            input => input,
        };
        if serde_json::from_str::<IgnoredAny>(input).is_err() {
            return Err("input_json must be valid JSON".into());
        }
        if let Some(held) = self.move_holds_agents() {
            let why =
                format!("automation {id} does not run: {held}; run it again once the move ends");
            return Err(RefusedError::new(REFUSAL_WRONG_STATE, why).into());
        }
        let _held = self.life.hold("automationRun").ok_or(STOPPING)?;
        let store = self.store.for_profile(asked.scope);
        let definition = store.automation_definition(id).await?;
        let definition = definition.ok_or_else(|| no_such_automation(id))?;
        let spec: DefinitionSpec = serde_json::from_str(&definition.spec_json)?;
        let snapshot = effective(&spec, definition.revision)?.on_demand();
        let mut payload = input.to_string();
        let mut subject = String::new();
        if spec.location.kind == "repository_worktree" {
            if input == "{}" {
                let why = format!(
                    "automation {id} works on a pull request; give it one: {{attn automation run {id} --pr-url <url>}}"
                );
                return Err(RefusedError::new(REFUSAL_INVALID_INPUT, why).into());
            }
            let pull_request = parse_pull_request_input(input)?;
            payload = golang::json(&pull_request)?;
            subject = pull_request.subject_key();
        }
        let reservation = self.new_automation_reservation(&snapshot).await?;
        let snapshot = golang::json(&snapshot)?;
        let claimed = self.store.claim_manual_automation_run(
            id,
            request,
            &subject,
            &payload,
            definition.revision,
            &snapshot,
            self.clock.now(),
            reservation,
        );
        let (run, created) = claimed.await.map_err(|err| -> HandlerError {
            if !err.is(Kind::AutomationCommandRuns) {
                return err.into();
            }
            let why = format!(
                "{err}, and only one runs at a time; wait for its end, or end it with {{attn automation stop {id}}}"
            );
            RefusedError::new(REFUSAL_WRONG_STATE, why).into()
        })?;
        let run = run.ok_or("automation run missing")?;
        pausepoint::at(AUTOMATION_RUN_RESERVED).await;
        if asked.wait {
            return self
                .deliver_claimed_run(ctx, &definition.profile_id, &run, created)
                .await;
        }
        if created && run.state == AUTOMATION_RUN_STATE_FAILED {
            return Err(run.last_error.into());
        }
        let (d, claimed) = (self.clone(), run.clone());
        let delivering = self.life.go("automationRunDelivery", async move {
            let profile = &definition.profile_id;
            let delivered = d.deliver_claimed_run(d.life.ctx(), profile, &claimed, created);
            if let Err(err) = delivered.await {
                d.logf(&format!("automation run {} of {id}: {err}", claimed.id));
            }
        });
        match delivering {
            true => Ok(run),
            false => Err(STOPPING.into()),
        }
    }

    async fn deliver_claimed_run(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        claimed: &AutomationRun,
        created: bool,
    ) -> Result<AutomationRun, HandlerError> {
        let _automations = self.crew.automations.lock().await;
        let store = self.store.for_profile(profile);
        let run = store.automation_run(&claimed.id).await?;
        let run = run.ok_or("automation run missing")?;
        #[expect(
            clippy::disallowed_methods,
            reason = "the run was claimed by the caller, and a repeated request tells of it again"
        )]
        self.publish_facts(automation_changed(run.definition_id))
            .await;
        if created && run.state == AUTOMATION_RUN_STATE_FAILED {
            return Err(run.last_error.into());
        }
        if run.state != AUTOMATION_RUN_STATE_PENDING {
            return Ok(run);
        }
        self.deliver_or_fail(ctx, &run).await?;
        let delivered = store.automation_run(&run.id).await?;
        delivered.ok_or_else(|| "automation run missing".into())
    }

    /// The ids of a run to come. One that starts no agent has neither a seed nor a session.
    pub(super) async fn new_automation_reservation(
        &self,
        snapshot: &Snapshot,
    ) -> Result<AutomationRunReservation, HandlerError> {
        let mut reservation = AutomationRunReservation {
            run_id: new_run_id(),
            occurrence_id: new_run_id(),
            ..AutomationRunReservation::default()
        };
        if snapshot.starts_agent() {
            reservation.seed_id = self.new_automation_seed_id().await?;
            reservation.session_id = SessionID::new(new_run_id());
        }
        Ok(reservation)
    }

    async fn new_automation_seed_id(&self) -> Result<String, HandlerError> {
        let seeds = match self.garden_collection(COLLECTION_SEEDS).await {
            Err(DocError::Undeclared { .. }) => return Ok(new_id()),
            seeds => seeds?,
        };
        for _ in 0..SEED_ID_ATTEMPTS {
            let id = new_id();
            if self.documents.get(&seeds, &id).await?.is_none() {
                return Ok(id);
            }
        }
        Err(format!(
            "minted {SEED_ID_ATTEMPTS} seed ids and every one was already planted, which a working random source does not do"
        )
        .into())
    }
}
