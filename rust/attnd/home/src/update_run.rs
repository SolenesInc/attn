//! A run that updates attn: who asks for it, the build it gets, the machines it brings along, and the helper that restarts
//! this daemon on the new build.

use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::process::Stdio;
use std::sync::Arc;

use attn_foundation::launchenv::merge_environment;
use attn_foundation::who::Address;
use attn_foundation::{buildinfo, config};
use attn_garden::inbox::{Item, NOTICE};
use attn_harness::harness::environ;
use attn_links::bridge;
use attn_links::bridge::{Build, version_of};
use attn_links::selfupdate::{
    BUILD_TIMEOUT_ENV, Install, Kind, Line, Log, Plan, StagedBuild, build_timeout_from_env,
    check_database, read_staged_build, restart_marker_path, take_failure,
};
use attn_machine::supervise::{START_DEADLINE, exit_of};
use attn_protocol::{
    DeclineUpdateMessage, DeclineUpdateResultMessage, NotificationSeverity, Response,
    StartUpdateMessage, StartUpdateResultMessage, UpdateChangedMessage, UpdateFailureReason,
    UpdateFromSourceMessage, UpdateMachineRole, UpdateOutpostProgress, UpdateOutpostState,
    UpdatePhase, UpdateRequestMessage, UpdateRequestResult, UpdateRun as ShownRun,
    UpdateStatusMessage,
};
use attn_rt::bus::Event;
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::golang::{duration_string, filepath};
use attn_rt::receive::{
    Denied, From, Holds, PartError, Recovery, Rules, SocketCaller, everyone, within_profile,
};
use attn_rt::{CancelCtx, CtxError, files, golang, pausepoint, process};
use attn_store::{
    NotificationAction, NotificationRecord, StoreError, UPDATE_OUTPOST_DONE, UPDATE_OUTPOST_FAILED,
    UPDATE_OUTPOST_SKIPPED, UPDATE_OUTPOST_STAGED, UPDATE_OUTPOST_SWITCHING,
    UPDATE_REQUEST_PENDING, UPDATE_REQUEST_STARTED, UPDATE_ROLE_APP_MACHINE, UPDATE_ROLE_HOME,
    UPDATE_ROLE_OUTPOST, UpdateRequest, UpdateRun, UpdateRunOutpost,
};
use serde_json::json;
use uuid::Uuid;

use crate::home_update::{
    ACTION_UPDATE_OUTPOST, Fault, INTERRUPTED, KIND_FLEET, KIND_HOME, failed_row,
};
use crate::prelude::*;
use crate::update_outposts::{is_outpost_row, left_behind};
use attnd_base::daemon::command_scope::profile_asked;
use attnd_base::daemon::facts::{NOTIFICATION_CREATED, NOTIFICATION_READ, UPDATE_CHANGED};
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;
use attnd_state::daemon::websocket::Outbound;

const PREPARING: &str = "preparing";

pub(super) const STAGING: &str = "staging";

pub(super) const APPLYING: &str = "applying";

const HOME_RESTARTED: &str = "home_restarted";

const OUTPOSTS: &str = "outposts";

pub(super) const DONE: &str = "done";

pub(super) const FAILED: &str = "failed";

const UPDATE_REQUESTED: &str = "update_requested";

pub(super) const START_UPDATE: &str = "start_update";

const DECLINE_UPDATE: &str = "decline_update";

const NOTICE_SOURCE: &str = "self-update";

const CUT: &str = "the update was interrupted: attn restarted before it finished";

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::handle_start_update,
        Holds,
        within_profile(|d: &Daemon, profile, m: &StartUpdateMessage| {
            let request = m.update_request_id.as_deref().unwrap_or_default();
            Box::pin(d.require_update_request_in_profile(profile, request))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m: &StartUpdateMessage, refusal| {
                let result = StartUpdateResultMessage {
                    request_id: m.request_id.clone(),
                    error: Some(refusal.reason().into()),
                    ..StartUpdateResultMessage::new()
                };
                d.send_to_client(client, &result);
            }),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::handle_decline_update,
        Holds,
        within_profile(|d: &Daemon, profile, m: &DeclineUpdateMessage| {
            Box::pin(d.require_update_request_in_profile(profile, &m.update_request_id))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m: &DeclineUpdateMessage, refusal| {
                let result = DeclineUpdateResultMessage {
                    request_id: m.request_id.clone(),
                    error: Some(refusal.reason().into()),
                    ..DeclineUpdateResultMessage::new()
                };
                d.send_to_client(client, &result);
            }),
            ..Rules::default()
        },
    );
    f.commands.socket(
        |d: Arc<Daemon>, from: SocketCaller, _: UpdateStatusMessage| async move {
            d.answer_update_status(d.asking_outpost(&from)).await
        },
        everyone("daemon update status is home-wide"),
        Recovery::Served,
    );
    f.commands.socket(
        |d: Arc<Daemon>, from: SocketCaller, m: UpdateRequestMessage| async move {
            answer(d.handle_update_request(&from, m).await, |result| Response {
                update_request_result: Some(result),
                ..Response::default()
            })
        },
        within_profile(|d: &Daemon, profile, m: &UpdateRequestMessage| {
            Box::pin(async move {
                let requested = profile_asked(&m.profile_id);
                d.require_client_profile(profile, requested).await?;
                let session = m.caller_session_id.as_deref().unwrap_or_default();
                d.require_session_in_profile(profile, session).await
            })
        })
        .caller_in(|m| m.caller_session_id.as_deref()),
        Recovery::Served,
    );
    f.commands.socket(
        |d: Arc<Daemon>, _, m: StartUpdateMessage| async move {
            answer(d.start_staged_update(m).await, |run| Response {
                update_run: run.map(shown_run),
                ..Response::default()
            })
        },
        everyone("staged daemon update is home-wide"),
        Recovery::Served,
    );
    f.commands.socket(
        |_: Arc<Daemon>, _, _: DeclineUpdateMessage| async {
            let refused = Err("only the attn app can decline an update".into());
            answer(refused, |()| Response::default())
        },
        everyone("always refused on Unix socket (app-only)"),
        Recovery::Served,
    );
    f.commands.machine(false, Daemon::update_from_source);
    f.first_screen(|d, _| async move {
        let run = d.latest_update_run_for_app().await;
        let shown = run.map(|run| ("update_run".into(), json!(run)));
        Ok(shown.into_iter().collect())
    });
    f.projections.on([UPDATE_CHANGED], |d, _| async move {
        d.project_update_run().await;
    });
    f.step(Step::FailRunOfOtherMachines, |d, _| async move {
        d.fail_run_of_other_machines().await;
        let latest = d.latest_update_run().await;
        *d.home.updates.at_start.lock() = latest.map(|run| run.id);
        Ok(())
    });
    f.step(Step::ReconcileUpdateRun, |d, _| async move {
        let reconciling = d.clone();
        d.life.go("reconcileUpdateRun", async move {
            reconciling.reconcile_update_run().await;
        });
        Ok(())
    });
}

fn answer<T>(asked: Result<T, String>, shown: impl FnOnce(T) -> Response) -> Response {
    match asked {
        Ok(result) => Response {
            ok: true,
            ..shown(result)
        },
        Err(error) => Response {
            error: Some(error),
            ..Response::default()
        },
    }
}

fn filled(text: String) -> Option<String> {
    Some(text).filter(|text| !text.is_empty())
}

pub(super) fn shown_run(run: UpdateRun) -> ShownRun {
    let created = golang::sortable(run.created_at.unwrap_or_else(golang::zero_time));
    let to_the_millisecond = &created[..created.len() - "000000Z".len()];
    let shown = |row: UpdateRunOutpost| UpdateOutpostProgress {
        id: row.id,
        name: row.name,
        state: UpdateOutpostState::from_wire(&row.state),
        role: filled(row.role).map(|role| UpdateMachineRole::from_wire(&role)),
        detail: filled(row.detail),
        build: filled(row.build),
        reason: filled(row.reason).map(|reason| UpdateFailureReason::from_wire(&reason)),
        action: filled(row.action),
    };
    ShownRun {
        id: run.id,
        created_at: Some(format!("{to_the_millisecond}Z")),
        target_build: run.target_build,
        install_kind: run.install_kind,
        phase: UpdatePhase::from_wire(&run.phase),
        log_path: run.log_path,
        requesters: run.requesters,
        outposts: run.outposts.into_iter().map(shown).collect(),
        outcome: filled(run.outcome),
    }
}

fn staged_target(staged: StagedBuild) -> Build {
    Build {
        version: staged.version,
        source_fingerprint: staged.source_fingerprint,
        protocol_version: staged.protocol_version,
    }
}

fn already_on(latest: Option<String>, followed: Line, own: Line) -> String {
    match (latest, followed, own) {
        (None, ..) => "No nightly is published yet.".into(),
        (Some(latest), Line::Nightly, _) => format!("Already on the latest nightly, {latest}."),
        (Some(latest), _, Line::Nightly) => {
            format!("This nightly is newer than the latest release, {latest}.")
        }
        (Some(latest), ..) => format!("Already on the latest release, {latest}."),
    }
}

fn of_profile(requests: Vec<UpdateRequest>, profile: &str) -> Vec<UpdateRequest> {
    let mut requests = requests;
    requests.retain(|request| request.profile_id == profile);
    requests
}

fn request_trigger<'a>(requests: impl Iterator<Item = &'a UpdateRequest>) -> String {
    let told = |request: &UpdateRequest| match request.reason.as_str() {
        "" => "An agent asked to update attn.".to_string(),
        reason => format!("An agent asked to update attn: {reason}"),
    };
    requests.map(told).collect::<Vec<_>>().join("\n")
}

/// Who asked for a finished run, and whether its end was kept.
pub(super) type Finished = (Vec<String>, Result<(), StoreError>);

#[methods]
impl Daemon {
    async fn require_update_request_in_profile(
        &self,
        selected: &str,
        request: &str,
    ) -> Result<(), Denied> {
        let request = request.trim();
        if request.is_empty() {
            return Ok(());
        }
        let pending = self.store.pending_update_requests().await;
        let mut pending = pending.unwrap_or_default().into_iter();
        match pending.find(|pending| pending.id == request) {
            Some(found) if !found.profile_id.is_empty() && found.profile_id != selected => {
                Err(Denied {
                    reason: format!("update request {request} belongs to another profile"),
                    refusal: None,
                })
            }
            _ => Ok(()),
        }
    }

    pub(super) async fn latest_update_run(&self) -> Option<UpdateRun> {
        let latest = self.store.latest_update_run().await;
        latest.unwrap_or_else(|err| {
            self.logf(&format!("update run: {err}"));
            None
        })
    }

    /// Without the run that a later connection of the two machines settled.
    pub(super) async fn latest_update_run_for_app(&self) -> Option<ShownRun> {
        let run = self.latest_update_run().await?;
        if run.install_kind == KIND_HOME && !run.open() {
            let shared = self.read_shared_build().await;
            if shared.is_some_and(|shared| shared.after(run.finished_at)) {
                return None;
            }
        }
        Some(shown_run(run))
    }

    async fn project_update_run(&self) {
        let Some(run) = self.latest_update_run_for_app().await else {
            return;
        };
        let changed = UpdateChangedMessage {
            event: "update_changed".into(),
            run,
        };
        let text = serde_json::to_string(&changed).unwrap_or_default();
        self.hub.broadcast_home_wide(|client| {
            self.send_outbound(client, Outbound::Text(text.clone()));
        });
    }

    async fn update_plan(&self) -> Result<Plan, String> {
        let root = self.data_root.to_string_lossy().into_owned();
        let named = root.clone();
        let origin = files::run(move |fs| config::instance_origin_worktree(fs, &named)).await;
        Plan::new(&self.own_install(), &root, &origin).await
    }

    /// How this machine gets a new attn. One that dials its home builds its own.
    fn own_install(&self) -> Install {
        let mut install = self.install();
        if self.dials_home() {
            install.facts.enrolled = false;
            install = Install::detect(install.facts);
        }
        install
    }

    /// The machine that has the source of this build, when this one cannot build the next. `via` is the one whose app asks.
    async fn update_builder(&self, via: &str) -> Result<Option<String>, String> {
        let Err(err) = self.update_plan().await else {
            return Ok(None);
        };
        if buildinfo::get().channel != "source" {
            return Err(err);
        }
        if !via.is_empty() {
            return Ok(Some(via.into()));
        }
        let machines = self.store.list_outposts().await;
        let machines = machines.map_err(|failed| format!("{err}\n{failed}"))?;
        let mut builder = None;
        for machine in machines.into_iter().filter(|machine| machine.reverse()) {
            if self.outpost_conn(&machine.id).await.is_ok() {
                return Ok(Some(machine.id));
            }
            builder.get_or_insert(machine.id);
        }
        builder.map(Some).ok_or(err)
    }

    async fn handle_update_request(
        &self,
        from: &SocketCaller,
        m: UpdateRequestMessage,
    ) -> Result<UpdateRequestResult, String> {
        self.update_builder("").await?;
        let caller = m.caller_session_id.unwrap_or_default();
        let requested = m.profile_id.unwrap_or_default();
        let profile = self
            .resolve_garden_profile(&caller, &requested, &from.profile)
            .await
            .map_err(|err| err.to_string())?;
        let reason = m.reason.unwrap_or_default();
        self.request_update(profile.id.into_inner(), caller, reason)
            .await
    }

    async fn request_update(
        &self,
        profile: String,
        requester: String,
        reason: String,
    ) -> Result<UpdateRequestResult, String> {
        let _asking = self.home.updates.runs.lock().await;
        let now = self.clock.wall();
        let mut request = UpdateRequest {
            id: Uuid::new_v4().to_string(),
            profile_id: profile.clone(),
            requester,
            reason,
            ..UpdateRequest::default()
        };
        let id = request.id.clone();
        let failed = |err: StoreError| err.to_string();
        if let Some(run) = self.latest_update_run().await.filter(UpdateRun::open) {
            let joined = self.store.add_update_request(
                request,
                UPDATE_REQUEST_STARTED,
                &run.id,
                now,
                update_changed(&run.id),
            );
            joined.await.map_err(failed)?;
            self.announce_committed().await;
            return Ok(UpdateRequestResult {
                request_id: id,
                joined_run: self.latest_update_run().await.map(shown_run),
            });
        }
        let pending = self.store.pending_update_requests().await.map_err(failed)?;
        let pending = of_profile(pending, &profile);
        self.resolve_request_notifications(&pending).await?;
        let action = |kind: &str, label: &str| NotificationAction {
            kind: kind.into(),
            label: label.into(),
            target_id: id.clone(),
            ..NotificationAction::default()
        };
        let note = NotificationRecord {
            id: format!("{UPDATE_REQUESTED}:{id}"),
            kind: UPDATE_REQUESTED.into(),
            severity: NotificationSeverity::Info,
            title: "Update attn?".into(),
            body: "An agent asked to update attn.".into(),
            trigger: request_trigger(pending.iter().chain([&request])),
            impact: "Update installs the new attn and restarts it. Your agents keep running."
                .into(),
            actions: Some(vec![
                action(START_UPDATE, "Update"),
                action(DECLINE_UPDATE, "Decline"),
            ]),
            source_kind: "update".into(),
            source_id: id.clone(),
            profile_id: profile,
            ..NotificationRecord::default()
        };
        let kept = self
            .store
            .ensure_notification(note, now, NOTIFICATION_CREATED);
        let (note, created) = kept.await.map_err(failed)?;
        request.notification_id = note.id;
        let kept =
            self.store
                .add_update_request(request, UPDATE_REQUEST_PENDING, "", now, Vec::new());
        kept.await.map_err(failed)?;
        if created {
            self.announce_committed().await;
        }
        Ok(UpdateRequestResult {
            request_id: id,
            joined_run: None,
        })
    }

    /// A build on another machine takes as long as it takes, so then the client does not wait.
    async fn handle_start_update(self: Arc<Self>, from: From<Self>, m: StartUpdateMessage) {
        let request = m.request_id;
        let via = self.relayed_from(&from.client);
        let answers = self.clone();
        let answer = move |started: Result<Option<ShownRun>, String>| {
            let result = StartUpdateResultMessage {
                request_id: request,
                success: started.is_ok(),
                error: started.as_ref().err().cloned(),
                run: started.ok().flatten(),
                ..StartUpdateResultMessage::new()
            };
            answers.send_to_client(&from.client, &result);
        };
        let without = m.without_outposts.unwrap_or_default();
        if let Ok(Some(machine)) = self.update_builder(&via).await {
            let asking = self.clone();
            self.life.go("updateFromSource", async move {
                let asked = asking.ask_to_update_from_source(machine, without).await;
                answer(asked.map(Some));
            });
            return;
        }
        let staged = m.staged_dir.unwrap_or_default();
        let started = self.start_update(without, staged).await;
        answer(started.map(|run| run.map(shown_run)));
    }

    async fn ask_to_update_from_source(
        self: &Arc<Self>,
        machine: String,
        without: Vec<String>,
    ) -> Result<ShownRun, String> {
        let asked = UpdateFromSourceMessage {
            host: machine.clone(),
            without_outposts: Some(without).filter(|without| !without.is_empty()),
            ..UpdateFromSourceMessage::new()
        };
        let started: Result<ShownRun, PartError> = self.call(self.life.ctx(), asked).await;
        let Err(err) = started else {
            return started.map_err(|err| err.to_string());
        };
        let rejected = err
            .downcast_ref::<bridge::Error>()
            .and_then(bridge::Error::call_rejected);
        let why = rejected.map_or_else(|| err.to_string(), |rejected| rejected.reason.to_string());
        Err(format!("{}: {why}", self.outpost_name(&machine).await))
    }

    async fn start_staged_update(
        self: &Arc<Self>,
        m: StartUpdateMessage,
    ) -> Result<Option<UpdateRun>, String> {
        let staged = m.staged_dir.unwrap_or_default();
        if staged.is_empty() {
            return Err("only the attn app can start an update that gets its own build; run `attn update request` to ask the user".into());
        }
        let without = m.without_outposts.unwrap_or_default();
        self.start_update(without, staged).await
    }

    async fn start_update(
        self: &Arc<Self>,
        without: Vec<String>,
        staged: String,
    ) -> Result<Option<UpdateRun>, String> {
        if !staged.is_empty() {
            return self.start_run(without, self.staged_plan(staged)).await;
        }
        if self.dials_home() {
            return self.start_manual_home_update().await;
        }
        self.start_run(without, self.update_plan()).await
    }

    async fn update_from_source(
        self: Arc<Self>,
        _: CancelCtx,
        m: UpdateFromSourceMessage,
    ) -> Result<ShownRun, PartError> {
        if !self.dials_home() {
            return Err("this machine does not dial its home, so the home updates itself".into());
        }
        let without = m.without_outposts.unwrap_or_default();
        let run = self.start_run(without, self.update_plan()).await?;
        run.map(shown_run)
            .ok_or_else(|| "the update run cannot be read".into())
    }

    /// Begins a run, or answers with the one that is open. The plan is made only for a new one.
    async fn start_run(
        self: &Arc<Self>,
        without: Vec<String>,
        plan: impl Future<Output = Result<Plan, String>>,
    ) -> Result<Option<UpdateRun>, String> {
        let _starting = self.home.updates.runs.lock().await;
        if let Some(run) = self.latest_update_run().await.filter(UpdateRun::open) {
            self.attach_pending_requests(&run.id, Vec::new()).await?;
            return Ok(self.latest_update_run().await);
        }
        let plan = plan.await?;
        let run = self.create_update_run(plan.kind.as_str()).await?;
        self.attach_pending_requests(&run.id, update_changed(&run.id))
            .await?;
        self.announce_committed().await;
        let updating = self.clone();
        self.life.go("runUpdate", async move {
            updating.run_update(run, plan, without).await;
        });
        Ok(self.latest_update_run().await)
    }

    pub(super) async fn create_update_run(&self, kind: &str) -> Result<UpdateRun, String> {
        let logs = filepath::join(&[&self.data_root.to_string_lossy(), "update-logs"]);
        let made = logs.clone();
        files::run(move |fs| filepath::mkdir_all(fs, &made, 0o700))
            .await
            .map_err(|err| format!("create the update log folder {logs}: {err}"))?;
        let id = Uuid::new_v4().to_string();
        let log = filepath::join(&[&logs, &format!("{id}.log")]);
        self.store
            .create_update_run(&id, kind, PREPARING, &log, self.clock.wall())
            .await
            .map_err(|err| err.to_string())
    }

    async fn staged_plan(&self, staged: String) -> Result<Plan, String> {
        let install = self.own_install();
        let plan = files::run(move |fs| Plan::of_staged(fs, &install, &staged)).await?;
        let staged = read_staged_build(self.life.ctx(), &plan.staged_daemon()).await?;
        let running = self.bridge_identity().build.to_string();
        if staged_target(staged).to_string() == running {
            return Err(format!(
                "the staged daemon is the build attn already runs, {running}"
            ));
        }
        Ok(plan)
    }

    pub(super) async fn attach_pending_requests(
        &self,
        run: &str,
        facts: Vec<Event>,
    ) -> Result<(), String> {
        let failed = |err: StoreError| err.to_string();
        let pending = self.store.pending_update_requests().await.map_err(failed)?;
        self.resolve_request_notifications(&pending).await?;
        let attached = self.store.attach_pending_update_requests(run, facts).await;
        attached.map_err(failed)
    }

    async fn resolve_request_notifications(
        &self,
        requests: &[UpdateRequest],
    ) -> Result<(), String> {
        let mut seen = Vec::new();
        for request in requests {
            let note = &request.notification_id;
            if note.is_empty() || seen.contains(&note) {
                continue;
            }
            seen.push(note);
            let now = self.clock.wall();
            let resolved = self
                .store
                .resolve_notification(note, now, NOTIFICATION_READ);
            if resolved.await.map_err(|err| err.to_string())? {
                self.announce_committed().await;
            }
        }
        Ok(())
    }

    async fn handle_decline_update(self: Arc<Self>, from: From<Self>, m: DeclineUpdateMessage) {
        let declined = self.decline_update(&m.update_request_id).await;
        let result = DeclineUpdateResultMessage {
            request_id: m.request_id,
            success: declined.is_ok(),
            error: declined.err(),
            ..DeclineUpdateResultMessage::new()
        };
        self.send_to_client(&from.client, &result);
    }

    async fn decline_update(&self, request: &str) -> Result<(), String> {
        let _declining = self.home.updates.runs.lock().await;
        let failed = |err: StoreError| err.to_string();
        let pending = self.store.pending_update_requests().await.map_err(failed)?;
        let asked = pending.iter().find(|pending| pending.id == request);
        let Some(profile) = asked.map(|request| request.profile_id.clone()) else {
            return Ok(());
        };
        let declined = of_profile(pending, &profile);
        self.resolve_request_notifications(&declined).await?;
        let kept = self
            .store
            .for_profile(&profile)
            .decline_pending_update_requests()
            .await;
        kept.map_err(failed)?;
        for request in declined {
            self.tell_requester(
                &request.requester,
                format!("update-declined/{}", request.id),
                "The user declined your request to update attn.".into(),
            )
            .await;
        }
        Ok(())
    }

    async fn tell_requester(&self, requester: &str, id: String, text: String) {
        if requester.is_empty() {
            return;
        }
        let notice = Item {
            id,
            to: Address::session(requester),
            kind: NOTICE.into(),
            text,
            hint: "attn update".into(),
            source: NOTICE_SOURCE.into(),
            key: String::new(),
            notice: None,
        };
        if let Err(err) = self.send_to_inbox(notice).await {
            self.logf(&format!("update run: tell {requester}: {err}"));
        }
    }

    pub(super) async fn set_update_phase(&self, run: &UpdateRun, phase: &str) {
        self.logf(&format!("update run {}: {phase}", run.id));
        if let Err(err) = self
            .store
            .set_update_run_phase(&run.id, phase, update_changed(&run.id))
            .await
        {
            self.logf(&format!("update run {}: set phase {phase}: {err}", run.id));
        }
        self.announce_committed().await;
    }

    /// For a caller that holds the lock of the runs, which then calls `tell_update_finished` without it.
    pub(super) async fn record_update_finished(
        &self,
        run: &UpdateRun,
        phase: &str,
        outcome: &str,
    ) -> Finished {
        self.logf(&format!("update run {} {phase}: {outcome}", run.id));
        let now = self.clock.wall();
        let facts = update_changed(&run.id);
        let kept = self
            .store
            .finish_update_run(&run.id, phase, outcome, now, facts);
        let kept = kept.await;
        let latest = self.latest_update_run().await;
        let latest = latest.filter(|latest| latest.id == run.id);
        let requesters = latest.map_or_else(|| run.requesters.clone(), |run| run.requesters);
        (requesters, kept)
    }

    pub(super) async fn tell_update_finished(
        &self,
        run: &UpdateRun,
        outcome: &str,
        (requesters, kept): Finished,
    ) {
        if let Err(err) = kept {
            self.logf(&format!("update run {}: finish: {err}", run.id));
        }
        self.announce_committed().await;
        for requester in requesters {
            self.tell_requester(
                &requester,
                format!("update-run/{}/{requester}", run.id),
                format!("attn update finished: {outcome}"),
            )
            .await;
        }
        pausepoint::at(pausepoints::UPDATE_RUN_FINISHED).await;
    }

    pub(super) async fn finish_update_run(&self, run: &UpdateRun, phase: &str, outcome: &str) {
        let finished = {
            let _finishing = self.home.updates.runs.lock().await;
            self.record_update_finished(run, phase, outcome).await
        };
        self.tell_update_finished(run, outcome, finished).await;
    }

    pub(super) async fn fail_update_run(self: &Arc<Self>, run: &UpdateRun, cause: &str) {
        self.remove_restart_marker().await;
        self.withdraw_outpost_notices(run).await;
        let cause = cause.strip_suffix('.').unwrap_or(cause);
        let outcome = format!("{cause}. Log: {}", run.log_path);
        self.finish_update_run(run, FAILED, &outcome).await;
    }

    async fn remove_restart_marker(&self) {
        let marker = restart_marker_path(&self.data_root.to_string_lossy());
        let _ = files::run(move |fs| fs.remove_file(marker)).await;
    }

    async fn update_environment(&self, plan: &Plan) -> Vec<String> {
        let mut env = merge_environment(&environ(), &self.latest_login_env().await);
        env.push(format!("REPOSITORY_PATH={}", plan.repository));
        env
    }

    async fn run_update(self: Arc<Self>, run: UpdateRun, plan: Plan, without: Vec<String>) {
        if let Err(cause) = self.update_to(run.clone(), &plan, &without).await {
            self.fail_update_run(&run, &cause).await;
        }
    }

    /// Up to the helper that restarts attn, or to a finished run. An error is why the run fails.
    async fn update_to(
        self: &Arc<Self>,
        mut run: UpdateRun,
        plan: &Plan,
        without: &[String],
    ) -> Result<(), String> {
        let path = run.log_path.clone();
        let opened = files::run(move |fs| {
            let mut how = OpenOptions::new();
            how.create(true).append(true).mode(0o600);
            let opened = fs.open(&how, &path);
            opened.map_err(|err| PathError::new("open", &path, err).to_string())
        });
        let could_not = |err: String| format!("could not open the build log: {err}");
        let file = opened.await.map_err(could_not)?;
        let copy = file.try_clone();
        let log = Log::new(
            copy.map_err(|err| could_not(os_error(&err)))?,
            &run.log_path,
        );
        let ctx = self.life.ctx();
        let env = self.update_environment(plan).await;
        if let Some(outcome) = self.get_update_build(ctx, plan, &env, &log).await? {
            self.finish_update_run(&run, DONE, &outcome).await;
            return Ok(());
        }
        let daemon = plan.staged_daemon();
        let target = staged_target(read_staged_build(ctx, &daemon).await?);
        run.target_build = target.to_string();
        let running = self.bridge_identity().build;
        if run.target_build == running.to_string() {
            let outcome = format!("Already running {}.", running.version);
            self.finish_update_run(&run, DONE, &outcome).await;
            return Ok(());
        }
        let kept = self.store.set_update_run_target(&run.id, &run.target_build);
        kept.await.map_err(|err| err.to_string())?;
        check_database(ctx, &daemon, &config::db_path(), &target.version).await?;
        self.set_update_phase(&run, STAGING).await;
        let limit = build_timeout_from_env();
        let (staging, _limit) = ctx.with_timeout(limit);
        let (mut home, mut failed) = (None, Vec::new());
        if self.dials_home() {
            let staged = self.stage_home_for_run(&staging, &run, &target, without);
            match staged.await {
                Ok(staged) => home = staged,
                Err(failure) => failed.push(failure),
            }
        } else {
            failed = self
                .stage_outposts(&staging, &run, &target, without, "")
                .await;
        }
        if !failed.is_empty() {
            return Err(match staging.err() {
                Some(CtxError::DeadlineExceeded) => format!(
                    "staging did not finish within its {} limit ({BUILD_TIMEOUT_ENV}). attn did not restart",
                    duration_string(limit)
                ),
                _ => format!(
                    "could not stage {}. attn did not restart",
                    failed.join("; ")
                ),
            });
        }
        pausepoint::at(pausepoints::UPDATE_OUTPOSTS_STAGED).await;
        self.notice_outposts(&run, &run.target_build).await;
        self.set_update_phase(&run, APPLYING).await;
        if let Some((staged, row)) = home {
            let row = UpdateRunOutpost {
                state: UPDATE_OUTPOST_SWITCHING.into(),
                detail: "restarts on the build at this machine's next dial".into(),
                ..row
            };
            self.set_update_row(&run, row.clone()).await;
            if let Err(fault) = self.switch_home_binaries(ctx, &staged).await {
                let cause = format!(
                    "could not switch {}: {fault}. attn did not restart",
                    row.name
                );
                self.set_update_row(&run, failed_row(row, &fault)).await;
                return Err(cause);
            }
        }
        self.start_update_helper(run, plan, &env, file).await
    }

    /// Gets the newest build into the plan's folder. Answers with the outcome when there is none newer.
    async fn get_update_build(
        &self,
        ctx: &CancelCtx,
        plan: &Plan,
        env: &[String],
        log: &Log,
    ) -> Result<Option<String>, String> {
        let own = buildinfo::get();
        let limit = build_timeout_from_env();
        let (limited, _limit) = ctx.with_timeout(limit);
        let failed = |what: &str, err: String| match limited.err() {
            Some(CtxError::DeadlineExceeded) => format!(
                "the {what} did not finish within its {} limit ({BUILD_TIMEOUT_ENV})",
                duration_string(limit)
            ),
            _ => err,
        };
        if matches!(plan.kind, Kind::ReleaseApp | Kind::ReleaseBinary) {
            let (source, line) = (&own.release_source, self.update_line());
            let fetched = plan.download(&limited, source, line, &own.version, env, log);
            let (latest, newer) = fetched.await.map_err(|err| failed("download", err))?;
            let latest = latest.map(|latest| latest.version);
            return Ok((!newer).then(|| already_on(latest, line, Line::of_version(&own.version))));
        }
        let commit = plan.checkout(ctx, env, log).await?;
        let known = !own.dirty && !own.git_commit.is_empty();
        if !commit.is_empty() && known && commit.starts_with(&own.git_commit) {
            let commit = &commit[..9];
            return Ok(Some(format!("Already on the latest commit, {commit}.")));
        }
        let built = plan.build(&limited, env, log).await;
        built.map_err(|err| failed("build", format!("the build failed: {err}")))?;
        Ok(None)
    }

    /// Starts the new build's own program, which installs it and restarts this daemon. When it ends while this daemon still
    /// runs, the run failed.
    async fn start_update_helper(
        self: &Arc<Self>,
        run: UpdateRun,
        plan: &Plan,
        env: &[String],
        log: std::fs::File,
    ) -> Result<(), String> {
        let could_not =
            |err: std::io::Error| format!("start the update helper: {}", os_error(&err));
        let program = plan.staged_daemon();
        let mut helper = process::command(&program);
        helper
            .args(["_update-apply", "--run", &run.id])
            .args(["--kind", plan.kind.as_str()])
            .args(["--dir", &plan.dir])
            .args(["--root", &plan.root])
            .args(["--instance", &plan.instance]);
        if plan.staged {
            helper.arg("--staged");
        }
        helper.current_dir(&self.data_root).env_clear();
        helper.envs(env.iter().filter_map(|entry| entry.split_once('=')));
        helper.stdin(Stdio::null());
        helper
            .stdout(log.try_clone().map_err(could_not)?)
            .stderr(log);
        let own_session = || match unsafe { libc::setsid() } {
            -1 => Err(std::io::Error::last_os_error()),
            _ => Ok(()),
        };
        unsafe { helper.pre_exec(own_session) };
        let started = process::spawn(START_DEADLINE, helper).await;
        let mut helper = started.map_err(|err| {
            let err = PathError::new("fork/exec", &program, err);
            format!("start the update helper: {err}")
        })?;
        let waiting = self.clone();
        self.life.go("awaitUpdateHelper", async move {
            let ended = exit_of(&helper.wait().await).error;
            let cause = waiting.taken_failure(&run.id).await;
            let cause = cause.unwrap_or_else(|| {
                let ended = if ended.is_empty() { "<nil>" } else { &ended };
                format!("the update helper exited without restarting attn: {ended}")
            });
            waiting.fail_update_run(&run, &cause).await;
        });
        Ok(())
    }

    async fn taken_failure(&self, run: &str) -> Option<String> {
        let (root, run) = (
            self.data_root.to_string_lossy().into_owned(),
            run.to_string(),
        );
        let cause = files::run(move |fs| take_failure(fs, &root, &run)).await;
        cause.filter(|cause| !cause.is_empty())
    }

    /// Ends a run that waited for other machines when this daemon stopped: the work was in its memory.
    async fn fail_run_of_other_machines(self: &Arc<Self>) {
        let Some(run) = self.latest_update_run().await.filter(UpdateRun::open) else {
            return;
        };
        let switched = || run.target_build == self.bridge_identity().build.to_string();
        match run.install_kind.as_str() {
            KIND_HOME => {}
            KIND_FLEET if !switched() => {}
            _ => return,
        }
        let fault = Fault::new(
            INTERRUPTED,
            "attn on this machine restarted before the update finished",
        );
        let ended = [
            UPDATE_OUTPOST_DONE,
            UPDATE_OUTPOST_FAILED,
            UPDATE_OUTPOST_SKIPPED,
        ];
        for row in &run.outposts {
            if ended.contains(&row.state.as_str()) {
                continue;
            }
            let mut cut = failed_row(row.clone(), &fault);
            match row.role.as_str() {
                UPDATE_ROLE_OUTPOST => cut.action = ACTION_UPDATE_OUTPOST.into(),
                UPDATE_ROLE_HOME => {
                    cut.action = String::new();
                    cut.detail += "; it shows the home's build once the home answers";
                }
                _ => {}
            }
            self.set_update_row(&run, cut).await;
        }
        self.finish_update_run(&run, FAILED, CUT).await;
    }

    /// Goes on with the run that restarted this daemon, or fails it when this is not the build it meant.
    async fn reconcile_update_run(self: &Arc<Self>) {
        self.remove_restart_marker().await;
        let at_start = self.home.updates.at_start.lock().take();
        let Some(run) = self.latest_update_run().await.filter(UpdateRun::open) else {
            return;
        };
        if at_start.as_ref() != Some(&run.id) {
            return;
        }
        let running = self.bridge_identity().build.to_string();
        if run.target_build != running {
            let cause = self.taken_failure(&run.id).await;
            let cause = cause.unwrap_or_else(|| CUT.into());
            return self.fail_update_run(&run, &cause).await;
        }
        self.set_update_phase(&run, HOME_RESTARTED).await;
        self.set_update_phase(&run, OUTPOSTS).await;
        self.settle_machine_rows(&run).await;
        self.switch_outposts(&run).await;
        self.finish_switched_run(&run.id).await;
        self.settle_machines_left_behind().await;
        self.redial_home();
    }

    /// Leaves alone a run that a newer one replaced while this one waited for its machines.
    async fn finish_switched_run(&self, id: &str) {
        let finishing = self.home.updates.runs.lock().await;
        let latest = self.latest_update_run().await;
        let Some(run) = latest.filter(|run| run.id == id && run.open()) else {
            return;
        };
        let outcome = outcome_of(&run);
        let finished = self.record_update_finished(&run, DONE, &outcome).await;
        drop(finishing);
        self.tell_update_finished(&run, &outcome, finished).await;
    }

    /// Makes the finished update a success on each machine that it left behind and that runs the build by now.
    pub async fn settle_machines_left_behind(&self) {
        let _settling = self.home.updates.runs.lock().await;
        let running = self.bridge_identity().build.to_string();
        let finished = self.latest_update_run().await;
        let Some(mut run) = finished.filter(|run| run.phase == DONE && run.target_build == running)
        else {
            return;
        };
        let mut settled = Vec::new();
        for row in &mut run.outposts {
            let left = [UPDATE_OUTPOST_FAILED, UPDATE_OUTPOST_SKIPPED];
            if !left.contains(&row.state.as_str()) || !self.runs_this_build(row).await {
                continue;
            }
            *row = UpdateRunOutpost {
                id: row.id.clone(),
                name: row.name.clone(),
                role: row.role.clone(),
                state: UPDATE_OUTPOST_DONE.into(),
                build: running.clone(),
                ..UpdateRunOutpost::default()
            };
            settled.push(row.clone());
        }
        if settled.is_empty() {
            return;
        }
        let outcome = outcome_of(&run);
        self.logf(&format!("update run {}: {outcome}", run.id));
        let ended = run.finished_at.unwrap_or_else(|| self.clock.wall());
        let facts = update_changed(&run.id);
        let kept = self
            .store
            .finish_update_run(&run.id, DONE, &outcome, ended, facts);
        if let Err(err) = kept.await {
            return self.logf(&format!("update run {}: settle: {err}", run.id));
        }
        for row in settled {
            self.set_update_row(&run, row).await;
        }
    }

    async fn runs_this_build(&self, row: &UpdateRunOutpost) -> bool {
        match row.role.as_str() {
            UPDATE_ROLE_HOME => self.home_runs_this_build(),
            _ if is_outpost_row(row) => {
                let conn = self.outpost_conn(&row.id).await;
                conn.is_ok_and(|conn| conn.peer().build == self.bridge_identity().build)
            }
            _ => false,
        }
    }

    async fn settle_machine_rows(self: &Arc<Self>, run: &UpdateRun) {
        let running = self.bridge_identity().build.to_string();
        for row in &run.outposts {
            if ![UPDATE_ROLE_HOME, UPDATE_ROLE_APP_MACHINE].contains(&row.role.as_str()) {
                continue;
            }
            let done = UpdateRunOutpost {
                state: UPDATE_OUTPOST_DONE.into(),
                detail: String::new(),
                build: running.clone(),
                ..row.clone()
            };
            let settled = match row.state.as_str() {
                UPDATE_OUTPOST_STAGED => done,
                UPDATE_OUTPOST_SWITCHING => {
                    match self.await_home_on_this_build(self.life.ctx()).await {
                        Ok(()) => done,
                        Err(fault) => failed_row(done, &fault),
                    }
                }
                _ => continue,
            };
            self.set_update_row(run, settled).await;
        }
    }
}

/// What a finished update says, from what became of each machine.
fn outcome_of(run: &UpdateRun) -> String {
    let mut said = format!("attn is now running {}.", version_of(&run.target_build));
    let home = run.outposts.iter().find(|row| row.role == UPDATE_ROLE_HOME);
    if let Some(home) = home.filter(|_| run.install_kind != KIND_FLEET) {
        let name = &home.name;
        said += &match home.state.as_str() {
            UPDATE_OUTPOST_DONE => format!(" {name} runs it too."),
            UPDATE_OUTPOST_FAILED => format!(" {name} switched to it, but {}.", home.detail),
            UPDATE_OUTPOST_SKIPPED => {
                format!(" {name} was unreachable; this machine updates it once it answers.")
            }
            _ => String::new(),
        };
    }
    said + &left_behind(run)
}

pub(super) fn update_changed(run: &str) -> Vec<Event> {
    vec![Event::new(UPDATE_CHANGED, run)]
}
