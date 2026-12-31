use std::collections::HashSet;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::command::HandlerError;
use attn_foundation::crashpoint;
use attn_foundation::delegationprefs::Resolved;
use attn_foundation::protocol::RefusedError;
use attn_foundation::who::{Actor, Address};
use attn_garden::garden::{COLLECTION_SEEDS, closed};
use attn_garden::inbox::{Item, NOTICE};
use attn_git::git::parse_identity;
use attn_git::repository_places::FoundRepository;
use attn_git::worktree_maintenance::{CleanupProtection, ForegroundProtection};
use attn_machine::jobs::{EnqueueOptions, Failure, Followed, HandlerConfig, NewJob};
use attn_protocol::go_values::REFUSAL_NOT_FOUND;
use attn_protocol::{
    DelegateAssignmentKind, DelegateCheckout, DelegateCheckoutKind, DelegateMessage,
    DelegateResult, DelegateStatusMessage, DelegationOperation, DelegationOperationMessage,
    DelegationOperationState, DelegationRoute, ProfileRef, RepositoryPlacement, SessionID,
};
use attn_rt::golang::{filepath, quote};
use attn_rt::receive::{Denied, From};
use attn_rt::{BoxFuture, CancelCtx, CtxError, clock, gojson, golang, pausepoint};
use attn_store::{
    DelegationChanges, DelegationHandoverSnapshot, DelegationOperationRecord, Kind, SessionClose,
    StoreError,
};
use attn_transcript::prompts::render_text;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::delegate::LaunchFailure;
use crate::delegate_request::{
    DelegationLaunch, LEGACY_REQUEST, Reserved, said, unavailable_base, validate_shape,
};
use crate::prelude::*;
use attnd_base::daemon::command_scope::profile_asked;
use attnd_base::delegation::delegation_failed::{FailedDelegation, KIND};
use attnd_base::delegation::delegation_operation::{
    WORKER_CLOSED_SOURCE, WaitEnded, accepted_profile, settled,
};
use attnd_base::garden::notes::NewNote;
use attnd_base::pausepoints;
use attnd_base::repositories::checkout_machine::checkout_commit;
use attnd_macros::methods;
use attnd_state::daemon::features::{Features, Runs};
use attnd_state::daemon::{Daemon, STOPPING};
use attnd_state::delegation::delegation_operation::Operations;

const REQUEST_CONFLICT: &str = "delegation request id already has different inputs";

const RECORD_RETRY_TIMER: &str = "delegation-record-retry";

const FIRST_RECORD_RETRY: Duration = Duration::from_millis(100); // Go's own numbers, not measured there either.

const LONGEST_RECORD_RETRY: Duration = Duration::from_secs(5);

/// Where the agent that created a worker hears of its close, and in which words.
pub struct Creator {
    address: Address,
    source: &'static str,
    words: &'static str,
}

pub fn register(f: &mut Features) {
    let config = HandlerConfig {
        max_concurrent: usize::MAX,
        ..HandlerConfig::default()
    };
    f.job(KIND, Runs::Everywhere, config, |d, ctx, job| async move {
        let failed: FailedDelegation = job.decode_payload()?;
        d.tell_failed_delegation(&ctx, failed).await?;
        Ok(String::new())
    });
}

/// One run of an operation. No other starts until it is dropped.
struct Run {
    id: String,
    running: Arc<Mutex<HashSet<String>>>,
}

impl Drop for Run {
    fn drop(&mut self) {
        self.running.lock().remove(&self.id);
    }
}

fn no_such_delegation(id: &str) -> HandlerError {
    RefusedError::new(
        REFUSAL_NOT_FOUND,
        format!("no delegation {id} in this profile"),
    )
    .into()
}

#[methods]
impl Operations {
    fn begin(&self, id: &str) -> Option<Run> {
        let begun = self.running.lock().insert(id.into());
        begun.then(|| Run {
            id: id.into(),
            running: self.running.clone(),
        })
    }
}

/// Where a request goes, settled when it is accepted.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Target {
    #[serde(rename = "resolved_host", deserialize_with = "golang::zero_if_null")]
    pub host: String,
    #[serde(rename = "resolved_cwd", deserialize_with = "golang::zero_if_null")]
    pub cwd: String,
    #[serde(
        rename = "resolved_repository",
        skip_serializing_if = "String::is_empty",
        deserialize_with = "golang::zero_if_null"
    )]
    pub repository: String,
    #[serde(
        skip_serializing_if = "std::ops::Not::not",
        deserialize_with = "golang::zero_if_null"
    )]
    pub pinned: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route: Option<DelegationRoute>,
    #[serde(rename = "resolved_by", deserialize_with = "golang::none_if_empty")]
    pub by: Option<Actor>,
}

#[derive(Serialize)]
struct Accepted<'a> {
    #[serde(flatten)]
    request: &'a DelegateMessage,
    #[serde(flatten)]
    target: &'a Target,
}

/// How far an operation is. Empty fields leave what is stored.
#[derive(Default)]
struct Ending<'a> {
    state: &'a str,
    progress: &'a str,
    profile_id: &'a str,
    worktree_path: &'a str,
    result: Option<DelegateResult>,
}

fn starts_at_home(cwd: &str) -> bool {
    let cwd = cwd.trim();
    cwd == "~" || cwd.starts_with("~/")
}

fn absolute(cwd: &str) -> bool {
    filepath::is_abs(cwd) || starts_at_home(cwd)
}

/// The folder a request names, under the caller's own when both are on one machine.
pub fn cwd_from(msg: &DelegateMessage, same_machine: bool) -> String {
    let base = msg.cwd_base.as_deref().unwrap_or_default();
    match base.is_empty() || !same_machine || absolute(&msg.cwd) {
        true => msg.cwd.clone(),
        false => format!("{base}/{}", msg.cwd),
    }
}

/// Two requests are the same when what this leaves of them is.
fn normalize(msg: &mut DelegateMessage) {
    let source = msg.source_session_id.as_ref().map_or("", SessionID::as_str);
    if source.trim().is_empty() {
        msg.source_session_id = None;
    }
    if absolute(&msg.cwd) || msg.repo.is_some() {
        msg.cwd_base = None;
    }
}

fn placement_line(placement: &RepositoryPlacement, machine: &str) -> String {
    let RepositoryPlacement {
        identity,
        path,
        rule,
        ..
    } = placement;
    let mut line = format!("repository {identity}: {path} on {machine}, {rule}");
    if let Some(pinned) = &placement.pinned_to {
        line += &format!(". It is pinned to {pinned}");
    }
    if !placement.others.is_empty() {
        let others = placement.others.join(", ");
        line += &format!(". Others: {others}. Pass --cwd <path> to use another");
    }
    line
}

#[methods]
impl Daemon {
    fn delegation_changes(&self) -> &DelegationChanges {
        &self.delegation.operations.changes
    }

    /// Accepts a request, or finds the operation that it already is, and starts the work.
    pub async fn start_delegation(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        msg: DelegateMessage,
        by: Option<Actor>,
    ) -> Result<DelegationOperation, HandlerError> {
        let gone = async {
            ctx.done().await;
        };
        match self.start_delegation_for_wait(ctx, msg, by, gone).await {
            Ok(operation) => Ok(operation),
            Err(WaitEnded::Stopping) => Err(STOPPING.into()),
            Err(WaitEnded::Refused(err)) => Err(err),
            Err(WaitEnded::CallerGone) => Err(ctx.err().unwrap_or(CtxError::Canceled).into()),
        }
    }

    pub(crate) async fn start_delegation_for_wait(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        mut msg: DelegateMessage,
        by: Option<Actor>,
        gone: impl Future<Output = ()>,
    ) -> Result<DelegationOperation, WaitEnded> {
        msg.request_id = match msg.request_id.trim() {
            "" => uuid::Uuid::new_v4().to_string(),
            given => given.into(),
        };
        let request_id = msg.request_id.clone();
        if request_id.starts_with("op-") {
            return Err("request_id uses reserved operation prefix op-".into());
        }
        msg.cmd = <DelegateMessage as attn_protocol::Command>::CMD.into();
        validate_shape(&msg)?;
        normalize(&mut msg);
        let source = SessionID::new(said(&msg.source_session_id));
        let named = profile_asked(&msg.profile_id);
        let profile = self
            .resolve_garden_profile(source.as_str(), named, "")
            .await?;
        msg.profile_id = Some(ProfileRef::new(profile.id.as_str()));
        let seed_ref = msg.assignment.seed_id.clone().unwrap_or_default();
        if !seed_ref.is_empty() {
            let seed = self
                .resolve_seed_ref(&seed_ref, profile.id.as_str())
                .await?;
            let required = self.require_seed_in_profile(&seed, profile.id.as_str(), false);
            required.await.map_err(|err| match by.as_ref() {
                Some(by) if by.as_client().is_some() => err.hiding_other_profiles(),
                _ => err,
            })?;
            msg.assignment.seed_id = Some(seed);
        }
        let encoded = golang::json(&msg);
        let encoded = encoded.map_err(|err| format!("encode delegation request: {err}"))?;

        let ps = self.store.for_profile(profile.id.as_str());
        match ps.delegation_operation(&request_id).await {
            Ok(Some(existing)) => {
                let mut saved: DelegateMessage = gojson::parse(existing.request_json.as_bytes())?;
                normalize(&mut saved);
                if golang::json(&saved)? != encoded {
                    return Err(REQUEST_CONFLICT.into());
                }
                let id = &existing.operation.operation_id;
                if settled(&existing.operation) {
                    self.await_delegation_told(profile.id.as_str(), id, gone)
                        .await?;
                } else {
                    self.go_delegation_operation(id);
                }
                return Ok(existing.operation);
            }
            Ok(None) => {}
            Err(err) if err.is(Kind::NoRows) => {}
            Err(err) => return Err(err.into()),
        }
        let desktop = said(&msg.desktop);
        if !desktop.is_empty() {
            let asking = ps.session(source.as_str()).await;
            if asking.is_some() || source.is_empty() {
                self.delegation_destination(asking.as_ref(), desktop, profile.id.as_str())
                    .await?;
            }
        }
        let place = self.place_delegation(ctx, &msg).await?;
        let resolved = self
            .resolve_delegation_preferences(ctx, &msg, &place.host)
            .await?;
        let resolved_json = resolved.as_ref().map(golang::json).transpose()?;
        let chief = match self.is_chief_of_staff_session(source.as_str()).await {
            true => source.clone(),
            false => SessionID::default(),
        };
        let (mut seed_id, mut parent, mut handover) = Default::default();
        if msg.assignment.kind == DelegateAssignmentKind::Seed {
            seed_id = said(&msg.assignment.seed_id).to_string();
            if msg.assignment.handover.is_some() {
                handover = self.seed_to_hand_over(&seed_id).await?;
            }
        }
        if msg.assignment.kind == DelegateAssignmentKind::New && !source.is_empty() {
            parent = self
                .dispatch_crown(source.as_str())
                .await
                .unwrap_or_default();
        }
        let mut target = Target {
            host: place.host.clone(),
            by,
            pinned: place.pinned,
            route: place.route.clone(),
            repository: place.repository.clone(),
            ..Target::default()
        };
        let mut base_commit = String::new();
        if target.repository.is_empty() {
            let caller = self.machine_for(&self.origin_host(ctx));
            let cwd = cwd_from(&msg, caller.id() == target.host);
            let checkout = msg.checkout.as_ref();
            let inspection = self.require_checkout(&target.host, &cwd, checkout).await?;
            target.cwd = inspection.cwd.as_unverified_str().into();
            if let Some(checkout) =
                checkout.filter(|checkout| checkout.kind == DelegateCheckoutKind::NewWorktree)
            {
                if inspection.main_repo.is_empty() {
                    let cwd = &inspection.cwd;
                    return Err(format!("checkout flags are invalid outside Git: {cwd}").into());
                }
                let base = said(&checkout.from);
                base_commit = checkout_commit(&inspection, base).to_string();
                if base_commit.is_empty() {
                    return Err(unavailable_base(base).into());
                }
            }
        }
        let request_json = golang::json(&Accepted {
            request: &msg,
            target: &target,
        })?;
        let (new_id, new_session) = (
            format!("op-{}", uuid::Uuid::new_v4()),
            SessionID::new(uuid::Uuid::new_v4().to_string()),
        );
        let claimed = self
            .store
            .claim_delegation_operation_with_handover_snapshot(
                &request_id,
                &new_id,
                &new_session,
                &chief,
                &seed_id,
                &request_json,
                resolved_json.as_deref().unwrap_or_default(),
                &base_commit,
                &parent,
                handover,
                self.clock.wall(),
            );
        let (record, claimed) = claimed.await?;
        let operation = record.operation;
        let id = &operation.operation_id;
        if claimed && !place.cascade.is_empty() {
            ps.set_delegation_session_routing(id, operation.session_id.as_str(), &place.cascade)
                .await?;
        }
        if claimed || !settled(&operation) {
            self.go_delegation_operation(id);
        }
        Ok(operation)
    }

    async fn await_delegation_told(
        &self,
        profile: &str,
        id: &str,
        gone: impl Future<Output = ()>,
    ) -> Result<(), WaitEnded> {
        pausepoint::at(pausepoints::DELEGATION_TELLING_AWAITED).await;
        self.await_delegation_settled(profile, id, gone)
            .await
            .map(|_| ())
    }

    async fn seed_to_hand_over(
        &self,
        id: &str,
    ) -> Result<DelegationHandoverSnapshot, HandlerError> {
        let (seed, stamp) = self.read_seed(id).await?;
        if closed(&seed.status) {
            let status = &seed.status;
            return Err(format!("seed {id} is {status}; replant it before delegating").into());
        }
        Ok(DelegationHandoverSnapshot {
            seed_rev: stamp.rev,
            tender: seed.tender,
        })
    }

    /// Works on an operation until it is settled, or until this machine stops being the home.
    fn go_delegation_operation(self: &Arc<Self>, id: &str) {
        let Some(home) = self.role.context() else {
            return;
        };
        let (ctx, held) = self.clock.hold_under(&home);
        let (d, id) = (self.clone(), id.to_string());
        self.life.go("runDelegationOperation", async move {
            let _held = held;
            d.run_delegation_operation(&ctx, &id).await;
        });
    }

    async fn run_delegation_operation(self: &Arc<Self>, home: &CancelCtx, id: &str) {
        let Some(_run) = self.delegation.operations.begin(id) else {
            return;
        };
        if home.wait(self.recovery_settled()).await.is_err() || home.err().is_some() {
            return;
        }
        let record = match self
            .store
            .across_profiles("background delegation runner loads operation by id")
            .delegation_operation(id)
            .await
        {
            Ok(record) => record,
            Err(err) => return self.logf(&format!("delegate operation {id} disappeared: {err}")),
        };
        if matches!(
            record.operation.state,
            DelegationOperationState::Completed | DelegationOperationState::Failed
        ) {
            return;
        }
        let ready = match gojson::parse::<Target>(record.request_json.as_bytes()) {
            Ok(target) => self.wait_for_delegation_host(home, id, &target.host).await,
            Err(err) => Err(err.into()),
        };
        if home.err().is_some() || self.life.ended() {
            return;
        }
        if let Err(err) = ready {
            return self
                .fail_delegation(home, &record, &LaunchFailure::Failed(err))
                .await;
        }
        let maintenance = &self.repositories.maintenance;
        let protection = maintenance.protect_from_automatic_cleanup(home).await;
        let ctx = protection.ctx().clone();
        match self.carry_out_delegation(&protection, &record).await {
            Ok(done) => {
                let ending = done.ending();
                let store = || self.write_delegation(id, &ending);
                self.store_delegation_end(&ctx, id, store).await;
            }
            Err(LaunchFailure::Interrupted) => {}
            Err(failure) => self.fail_delegation(&ctx, &record, &failure).await,
        }
        let closed_by_user = &self.delegation.operations.closed_by_user;
        closed_by_user.lock().remove(&record.operation.session_id);
    }

    async fn wait_for_delegation_host(
        &self,
        home: &CancelCtx,
        id: &str,
        host: &str,
    ) -> Result<(), HandlerError> {
        if self.machine_for(host).outpost().is_empty() {
            return Ok(());
        }
        let mut name = host.to_string();
        let mut reported = false;
        let mut changes = self.machines.outposts.changes();
        loop {
            let rows = self.store.list_outposts().await?;
            let Some(row) = rows.into_iter().find(|row| row.id == host) else {
                return Err(format!("delegation outpost {} was removed", quote(&name)).into());
            };
            name = row.name;
            if self.outpost_conn(host).await.is_ok() {
                return Ok(());
            }
            if !reported {
                let waiting = format!("waiting for outpost {} to reconnect", quote(&name));
                self.note_delegation_progress(id, &waiting, "", "").await?;
                reported = true;
            }
            let _let_go = clock::let_go(home);
            let _ = home.wait(changes.changed()).await?;
        }
    }

    pub async fn note_delegation_progress(
        &self,
        id: &str,
        progress: &str,
        profile_id: &str,
        worktree_path: &str,
    ) -> Result<(), StoreError> {
        let progress = Ending {
            state: DelegationOperationState::Preparing.as_str(),
            progress,
            profile_id,
            worktree_path,
            ..Ending::default()
        };
        self.write_delegation(id, &progress).await
    }

    pub(crate) async fn note_delegation_progress_or_log(
        &self,
        id: &str,
        progress: &str,
        profile_id: &str,
        worktree_path: &str,
    ) {
        if let Err(err) = self
            .note_delegation_progress(id, progress, profile_id, worktree_path)
            .await
        {
            self.logf(&format!("delegate operation {id} progress: {err}"));
        }
    }

    /// Lets the seed of a closed agent go before its launch has ended, and tells its creator of a bot's worker that the
    /// user closed.
    pub async fn end_delegation_of_closed(self: &Arc<Self>, session: &str, closed: &SessionClose) {
        if closed.delegation_knows_why {
            return;
        }
        let failed = self.store.fail_pending_delegation_of(
            session,
            "the agent was closed before its first turn",
            self.clock.wall(),
            self.delegation_changes(),
        );
        let was_starting = failed.await.unwrap_or_else(|err| {
            self.logf(&format!("fail the delegation of closed {session}: {err}"));
            false
        });
        let told = closed.by_user()
            && !closed.with_its_bot
            && self.tell_creator_of_closed_worker(session).await;
        if told && was_starting {
            let closed_by_user = &self.delegation.operations.closed_by_user;
            closed_by_user.lock().insert(SessionID::new(session));
        }
    }

    /// Whether the user closed the worker while it started, and the agent that created it knows.
    pub async fn user_ended_start_of(&self, worker: &str) -> bool {
        self.outlast_session_close(worker).await;
        let closed_by_user = &self.delegation.operations.closed_by_user;
        closed_by_user.lock().contains(worker)
    }

    /// The agent that created a bot's worker, or None when that is a worker that is closed for good.
    async fn creator_to_tell(&self, worker: &str) -> Option<Creator> {
        let bot = self.bot_of_worker(worker).await?;
        let above = self.dispatches().await.chain(worker);
        let creator = above.first()?;
        if self.bot_chats().await.bot_of(creator.as_str()).is_some() {
            let chat = self.chat_above_worker(worker).await?;
            return Some(Creator {
                address: self.inbox_address_of(chat.as_str()).await,
                source: "delegation",
                words: "worker-closed",
            });
        }
        let waits = match self.tended_stake_of(creator.as_str()).await {
            Some(stake) => !matches!(self.open_wait_of(&stake).await, Ok(None)),
            None => false,
        };
        if !waits {
            self.store
                .for_profile(&bot.profile_id)
                .session(creator.as_str())
                .await?;
        }
        Some(Creator {
            address: self.work_mail_of(creator.as_str()).await?,
            source: WORKER_CLOSED_SOURCE,
            words: "worker-closed-to-worker",
        })
    }

    async fn tell_creator_of_closed_worker(self: &Arc<Self>, worker: &str) -> bool {
        let Some(creator) = self.creator_to_tell(worker).await else {
            return false;
        };
        let Some(stake) = self.dispatch_crown(worker).await else {
            return false;
        };
        let seed = self.read_seed(&stake).await;
        if seed.is_ok_and(|(seed, _)| closed(&seed.status)) {
            return false;
        }
        let entry = self
            .store
            .across_profiles("closed worker notice reads worker label from ledger")
            .session_ledger_entry(worker)
            .await;
        let name = entry.map(|entry| entry.label).unwrap_or_default();
        let values = [("name", &*name), ("seed_id", &*stake)];
        let told = self.send_to_inbox(Item {
            id: String::new(),
            to: creator.address,
            kind: NOTICE.into(),
            source: creator.source.into(),
            text: render_text("delegation", creator.words, &values),
            hint: String::new(),
            key: stake.clone(),
            notice: None,
        });
        let told = told.await.inspect_err(|err| {
            self.logf(&format!(
                "delegation: tell the creator of {worker} that the user closed it: {err}"
            ));
        });
        told.is_ok()
    }

    async fn write_delegation(&self, id: &str, to: &Ending<'_>) -> Result<(), StoreError> {
        self.store
            .update_delegation_operation(
                id,
                to.state,
                to.progress,
                to.profile_id,
                "",
                to.worktree_path,
                to.result.clone(),
                None,
                self.clock.wall(),
                self.delegation_changes(),
            )
            .await
    }

    async fn carry_out_delegation(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        record: &DelegationOperationRecord,
    ) -> Result<Done, LaunchFailure> {
        let ctx = protection.ctx();
        let operation = &record.operation;
        let id = &*operation.operation_id;
        self.note_delegation_progress_or_log(id, "validating delegation request", "", "")
            .await;
        let undecoded = |err| format!("decode accepted delegation request: {err}");
        let raw = record.request_json.as_bytes();
        let shape: Value = gojson::parse(raw).map_err(undecoded)?;
        if shape["assignment"].is_null() {
            return self.settle_legacy_delegation(ctx, record).await;
        }
        let mut msg: DelegateMessage = gojson::parse(raw).map_err(undecoded)?;
        let target: Target = gojson::parse(raw)?;
        msg.host = Some(target.host.clone());
        if !target.cwd.is_empty() {
            msg.cwd = target.cwd.clone();
        }
        let mut placement = None;
        if !target.repository.is_empty() {
            let checkout = msg.checkout.as_ref();
            let placed = self
                .place_delegation_repository(id, &target, checkout)
                .await?;
            msg.cwd = placed.path.clone();
            msg.repo = None;
            placement = Some(placed);
        }
        let resolved: Option<Resolved> = match record.resolved_preferences.as_str() {
            "" => None,
            stored => gojson::parse(stored.as_bytes())
                .map_err(|err| format!("decode resolved preferences: {err}"))?,
        };
        let by = match target.by.clone() {
            Some(by) => Some(by),
            None => {
                let source = said(&msg.source_session_id);
                self.session_or_owner(source).await
            }
        };
        let worktree_path = operation.worktree_path.as_deref().unwrap_or_default();
        let reserved = Reserved {
            operation_id: id,
            session_id: operation.session_id.as_str(),
            seed_id: operation.seed_id.as_deref().unwrap_or_default(),
            parent_seed_id: &record.parent_seed_id,
            base_commit: &record.base_commit,
            note_id: &record.handoff_note_id,
            worktree_path,
            handover_seed_rev: record.handover_seed_rev,
            handover_tender: record.handover_tender.as_ref(),
        };
        let launch = self.resolve_delegation_launch(msg, reserved, by).await?;
        self.record_delegation_launch(id, &launch).await?;
        self.plant_delegated_brief(protection, &launch)
            .await
            .map_err(|err| format!("plant the delegation's seed: {err}"))?;
        crashpoint::at("delegation-seed-planted").await;
        self.watch_delegated_seed(&launch)
            .await
            .map_err(|err| format!("watch the delegation's seed: {err}"))?;
        let launched = self.launch_delegate(protection, launch, record, resolved.as_ref());
        let mut result = launched.await?;
        self.worker_started(record.operation.session_id.as_str())
            .await;
        result.repository = placement;
        result.routing = target.route;
        Ok(Done {
            progress: "delegation ready",
            profile_id: result.profile_id.clone().unwrap_or_default().into_inner(),
            worktree_path: String::new(),
            result,
        })
    }

    async fn record_delegation_launch(
        &self,
        id: &str,
        launch: &DelegationLaunch,
    ) -> Result<(), String> {
        let worktree = launch.worktree.as_ref();
        let branch = match (worktree, &launch.request.checkout) {
            (Some(worktree), _) => worktree.branch.trim(),
            (None, Some(checkout)) => checkout.branch.trim(),
            (None, None) => "",
        };
        let note = launch
            .handover
            .as_ref()
            .map(|handover| said(&handover.note_id));
        let recorded = self.store.record_delegation_resolution(
            id,
            launch.seed_id.trim(),
            launch.inspection.cwd.as_unverified_str(),
            branch,
            worktree.map_or("", |worktree| said(&worktree.starting_from)),
            note.unwrap_or_default(),
            self.clock.wall(),
            self.delegation_changes(),
        );
        let recorded = recorded.await;
        recorded.map_err(|err| format!("record resolved delegation: {err}"))
    }

    /// A request from before assignments were explicit counts as done when its agent still runs, and fails otherwise.
    async fn settle_legacy_delegation(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        record: &DelegationOperationRecord,
    ) -> Result<Done, LaunchFailure> {
        let existing = self
            .store
            .across_profiles("legacy delegation reconciliation looks up worker session")
            .session(record.operation.session_id.as_str())
            .await;
        if let Some(existing) = existing
            && self
                .delegated_runtime_survives(ctx, existing.id.as_str())
                .await
                .map_err(|err| format!("check the delegated session's runtime: {err}"))?
        {
            let created = record.worktree_owned;
            let mut result = self.completed_delegation_result(&existing, created).await;
            if let Some(seed) = self.dispatch_crown(existing.id.as_str()).await {
                result.seed_id = seed;
            }
            let path = record.operation.worktree_path.clone();
            return Ok(Done {
                progress: "reconciled legacy delegated session",
                profile_id: existing.profile_id.into_inner(),
                worktree_path: path.unwrap_or_default(),
                result,
            });
        }
        Err(format!(
            "{LEGACY_REQUEST}; no live successor can prove the old implicit launch intent. Submit a new request with the known seed, cwd, and checkout"
        )
        .into())
    }

    async fn place_delegation_repository(
        self: &Arc<Self>,
        id: &str,
        target: &Target,
        checkout: Option<&DelegateCheckout>,
    ) -> Result<RepositoryPlacement, HandlerError> {
        let found = FoundRepository {
            identity: parse_identity(&target.repository)?,
            scans: Default::default(),
        };
        let reuse = checkout.filter(|checkout| checkout.kind == DelegateCheckoutKind::Reuse);
        let reuse = reuse.map_or("", |checkout| checkout.branch.trim());
        let (d, operation) = (self.clone(), id.to_string());
        let report = move |progress: String| -> BoxFuture<()> {
            let (d, id) = (d.clone(), operation.clone());
            Box::pin(async move {
                let noted = d.note_delegation_progress(&id, &progress, "", "").await;
                if let Err(err) = noted {
                    d.logf(&format!("delegate operation {id} progress: {err}"));
                }
            })
        };
        let ctx = self.life.ctx();
        let placed = self.place_repository(ctx, found, &target.host, reuse, &report);
        let mut placement = placed.await?;
        if target.pinned {
            placement.pinned_to = Some(self.repository_machine_name(&target.host).await);
        }
        let machine = self.repository_machine_name(&placement.host).await;
        report(placement_line(&placement, &machine)).await;
        Ok(placement)
    }

    /// Leaves the operation pending when the daemon is stopping, so that the next start goes on with it.
    async fn fail_delegation(
        &self,
        ctx: &CancelCtx,
        record: &DelegationOperationRecord,
        failure: &LaunchFailure,
    ) {
        let id = &record.operation.operation_id;
        let why = failure.to_string();
        if self.life.ended() {
            return self.logf(&format!(
                "delegate operation {id} stays pending across daemon stop: {why}"
            ));
        }
        pausepoint::at(pausepoints::DELEGATION_FAILING).await;
        let request = gojson::parse::<DelegateMessage>(record.request_json.as_bytes());
        let failed = FailedDelegation {
            operation_id: id.clone(),
            profile_id: request
                .ok()
                .map(|request| accepted_profile(&request).into())
                .unwrap_or_default(),
            exited: matches!(failure, LaunchFailure::Exited(_)),
            closed_by_user: self
                .user_ended_start_of(record.operation.session_id.as_str())
                .await,
        };
        let tell = NewJob::new(
            KIND,
            EnqueueOptions {
                payload: json!(failed).to_string(),
                ..EnqueueOptions::default()
            },
        );
        let runner = self.jobs.runner();
        let told = match &runner {
            Some(runner) => runner.follow(&tell.id),
            None => Followed::nothing(),
        };
        let telling = &self.delegation.operations.telling;
        telling.lock().insert(id.clone());
        let fail = || {
            let (now, changes) = (self.clock.wall(), self.delegation_changes());
            self.store
                .fail_delegation_operation(id, &why, tell.clone(), now, changes)
        };
        if self.store_delegation_end(ctx, id, fail).await {
            crashpoint::at(pausepoints::DELEGATION_FAILED).await;
            if let Some(runner) = &runner {
                runner.wake();
            }
            let _ = told.ended().await;
        }
        telling.lock().remove(id);
        self.delegation_changes().notify();
    }

    /// Safe to run twice: then the seed can get the note twice.
    async fn tell_failed_delegation(
        &self,
        ctx: &CancelCtx,
        failed: FailedDelegation,
    ) -> Result<(), Failure> {
        let recovered = ctx.wait(self.recovery_settled()).await;
        recovered.map_err(|err| Failure::not_now(err.to_string()))?;
        let id = &failed.operation_id;
        let record = self
            .store
            .across_profiles("failed delegation job loads operation record by id")
            .delegation_operation(id)
            .await;
        let record = record.map_err(|err| err.to_string())?;
        let request = gojson::parse::<DelegateMessage>(record.request_json.as_bytes());
        let request = request.map_err(|err| err.to_string())?;
        let operation = record.operation;
        let replaced_words = match request.assignment.kind {
            DelegateAssignmentKind::Seed => said(&request.authorization),
            _ => "",
        };
        let restored =
            self.restore_claim_of_dropped_delegate(&operation.session_id, replaced_words);
        if let Err(err) = restored.await {
            self.logf(&format!("delegate operation {id} failed; {err}"));
        }
        crashpoint::at(pausepoints::DELEGATION_CLAIM_RESTORED).await;
        pausepoint::at(pausepoints::DELEGATION_CLAIM_RESTORED).await;
        if failed.closed_by_user {
            return Ok(());
        }
        let request_id = ("request_id", &*operation.request_id);
        let why = ("failure", said(&operation.error));
        let seed = said(&operation.seed_id);
        if !seed.is_empty() {
            if failed.exited {
                return Ok(());
            }
            let mut redelegate = format!("attn delegate --seed {seed}");
            if request.assignment.handover.is_some() {
                redelegate += " --handover";
            }
            let values = [request_id, why, ("redelegate", &redelegate)];
            let text = render_text("delegation", "failed-note", &values);
            let note = NewNote {
                body: &text,
                attention_requested: true,
                ..NewNote::default()
            };
            match self.append_seed_note(seed, Some(Actor::ATTN), note).await {
                Ok(_) => return Ok(()),
                Err(err) => self.logf(&format!(
                    "delegate operation {id} failed; noting it on {seed}: {err}"
                )),
            }
        }
        let source = said(&request.source_session_id);
        if source.is_empty() {
            return Ok(());
        }
        let told = self.send_to_inbox(Item {
            id: format!("delegation-failed/{}", operation.operation_id),
            to: Address::session(source),
            kind: NOTICE.into(),
            source: "delegation".into(),
            text: render_text("delegation", "failed", &[request_id, why]),
            hint: String::new(),
            key: String::new(),
            notice: None,
        });
        if let Err(err) = told.await {
            self.logf(&format!(
                "delegate operation {id} failed; telling {source}: {err}"
            ));
        }
        Ok(())
    }

    /// Tries again until the end is stored. False when the daemon stopped first.
    async fn store_delegation_end<F>(
        &self,
        ctx: &CancelCtx,
        id: &str,
        store: impl Fn() -> F,
    ) -> bool
    where
        F: Future<Output = Result<(), StoreError>>,
    {
        let mut delay = FIRST_RECORD_RETRY;
        while let Err(err) = store().await {
            self.logf(&format!(
                "persist terminal delegation operation {id}: {err}"
            ));
            {
                let _let_go = clock::let_go(ctx);
                let mut retry = self.clock.new_timer(RECORD_RETRY_TIMER, delay);
                let _ = self.life.ctx().wait(retry.fired()).await;
            }
            if self.life.ended() {
                return false;
            }
            if delay < LONGEST_RECORD_RETRY {
                delay *= 2;
            }
        }
        true
    }

    /// The operation, with what is known now of its agent and its seed.
    pub async fn delegation_operation(
        &self,
        profile: &str,
        id: &str,
    ) -> Result<DelegationOperation, HandlerError> {
        let ps = self.store.for_profile(profile);
        let missing = || format!("delegation operation not found: {id}");
        let mut operation = match ps.delegation_operation(id.trim()).await {
            Ok(Some(record)) => record.operation,
            Ok(None) => return Err(missing().into()),
            Err(err) if err.is(Kind::NoRows) => return Err(missing().into()),
            Err(err) => return Err(err.into()),
        };
        let worker = match ps.session(operation.session_id.as_str()).await {
            None => "worker state is unknown",
            Some(session) => match self.session_live(session.id.as_str()).await {
                true => "worker is running",
                false => "worker is not running",
            },
        };
        let mut facts = vec![operation.progress, worker.into()];
        let seed_id = said(&operation.seed_id);
        if !seed_id.is_empty() {
            facts.push(match self.read_seed(seed_id).await {
                Err(_) => format!("seed {seed_id} state is unknown"),
                Ok((seed, _)) => {
                    let holder = match &seed.tender {
                        Some(tender) => self.party_name(tender).await,
                        None => "nobody".into(),
                    };
                    format!("seed {seed_id} is held by {holder}")
                }
            });
        }
        operation.progress = facts.join("; ");
        let session = operation.session_id.as_str();
        let unplaced = matches!(ps.session_placement(session).await, Ok(None));
        if unplaced && self.bot_of_worker(session).await.is_some() {
            operation.off_desktop = Some(true);
        }
        Ok(operation)
    }

    async fn seed_is_stored(&self, id: &str) -> Result<bool, HandlerError> {
        let of = self.garden_collection(COLLECTION_SEEDS).await?;
        Ok(self.documents.get(&of, id).await?.is_some())
    }

    /// Refuses an operation of another profile. One that is not known passes, and its reader says so.
    pub async fn require_delegation_operation_in_profile(
        &self,
        selected: &str,
        id: &str,
    ) -> Result<(), Denied> {
        let id = id.trim();
        let Ok(record) = self
            .store
            .across_profiles("delegation profile guard checks operation ownership")
            .delegation_operation(id)
            .await
        else {
            return Ok(());
        };
        let request = gojson::parse::<DelegateMessage>(record.request_json.as_bytes());
        let named = request.map(|request| accepted_profile(&request).trim().to_string());
        let mut owner = named.unwrap_or_default();
        if owner.is_empty() {
            let session = &record.operation.session_id;
            owner = self.session_profile_owner(session.as_str()).await;
        }
        match owner.is_empty() || owner == selected {
            true => Ok(()),
            false => Err(Denied {
                reason: format!("delegation {id} belongs to another profile"),
                refusal: None,
            }),
        }
    }

    async fn scoped_delegation_operation(
        &self,
        m: &DelegateStatusMessage,
        selected: &str,
    ) -> Result<DelegationOperation, HandlerError> {
        let id = &*m.id;
        let source = m.source_session_id.as_ref().map_or("", SessionID::as_str);
        let requested = profile_asked(&m.profile_id);
        let profile = self
            .resolve_garden_profile(source, requested, selected)
            .await?;
        if !selected.is_empty() && profile.id.as_str() != selected {
            return Err(self
                .source_of_another_profile(&profile.name, selected)
                .await);
        }
        let ps = self.store.for_profile(profile.id.as_str());
        let record = match ps.delegation_operation(id.trim()).await {
            Ok(Some(record)) => record,
            Ok(None) => return Err(no_such_delegation(id)),
            Err(err) if err.is(Kind::NoRows) => return Err(no_such_delegation(id)),
            Err(err) => return Err(err.into()),
        };
        let request: DelegateMessage = gojson::parse(record.request_json.as_bytes())?;
        let owner = accepted_profile(&request);
        if !owner.is_empty() && owner != profile.id.as_str() {
            return Err(no_such_delegation(id));
        }
        let seed = record.operation.seed_id.unwrap_or_default();
        if !seed.is_empty() && self.seed_is_stored(&seed).await? {
            self.require_seed_in_profile(&seed, profile.id.as_str(), false)
                .await?;
        }
        self.delegation_operation(profile.id.as_str(), id).await
    }

    pub async fn source_of_another_profile(&self, source: &str, selected: &str) -> HandlerError {
        match self.store.get_profile(selected).await {
            Err(err) => err.into(),
            Ok(app) => format!(
                "source session belongs to profile {}; app belongs to profile {}",
                quote(source),
                quote(&app.name)
            )
            .into(),
        }
    }

    pub async fn resume_pending_delegations(self: Arc<Self>) {
        match self.store.pending_delegation_operations().await {
            Err(err) => self.logf(&format!("load pending delegation operations: {err}")),
            Ok(records) => {
                for record in records {
                    self.go_delegation_operation(&record.operation.operation_id);
                }
            }
        }
    }

    /// The operation now, or once it is no longer as the caller last saw it.
    pub async fn delegation_status(
        &self,
        m: &DelegateStatusMessage,
        selected: &str,
        gone: impl Future<Output = ()>,
    ) -> Result<DelegationOperation, WaitEnded> {
        let seen = said(&m.wait_past);
        let read = || self.scoped_delegation_operation(m, selected);
        self.watch_delegation(gone, read, |operation| {
            seen.is_empty() || operation.updated_at != seen || settled(operation)
        })
        .await
    }

    pub async fn answer_delegate_status(
        self: Arc<Self>,
        from: From<Self>,
        m: DelegateStatusMessage,
    ) {
        let gone = from.client.gone.cancelled();
        let mut reply = DelegationOperationMessage::new();
        match self.delegation_status(&m, &from.profile, gone).await {
            Ok(operation) => {
                reply.success = true;
                reply.operation = Some(operation);
            }
            Err(WaitEnded::CallerGone) => return,
            Err(WaitEnded::Stopping) => reply.error = Some(STOPPING.into()),
            Err(WaitEnded::Refused(err)) => reply.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &reply);
    }
}

/// A delegation whose agent is up.
pub struct Done {
    progress: &'static str,
    profile_id: String,
    worktree_path: String,
    result: DelegateResult,
}

impl Done {
    fn ending(&self) -> Ending<'_> {
        Ending {
            state: DelegationOperationState::Completed.as_str(),
            progress: self.progress,
            profile_id: &self.profile_id,
            worktree_path: &self.worktree_path,
            result: Some(self.result.clone()),
        }
    }
}
