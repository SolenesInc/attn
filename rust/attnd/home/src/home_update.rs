//! A machine that dials its home and the home run one build: the machine pushes its own to a home that refused it for the
//! build, and the home brings its outposts to it.

use std::fmt::{Display, Formatter};
use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::buildinfo;
use attn_links::bridge::{Build, Identity, Refusal, version_of};
use attn_links::outpostbuild::{Binaries, Source, cached, release_page_url};
use attn_links::outpostssh;
use attn_links::outpostssh::{Client, Pusher, UNKNOWN_COMMAND_EXIT};
use attn_links::selfupdate::{Kind, build_timeout_from_env};
use attn_protocol::{
    Response, StageFleetMessage, StageFleetResult, SupplyOutpostBuildMessage, UpdateStatusMessage,
};
use attn_rt::files::Fs;
use attn_rt::golang::{filepath, quote, tolerant_text};
use attn_rt::receive::{PartError, Recovery, SocketCaller, everyone};
use attn_rt::{CancelCtx, CtxError, files, gojson, golang, pausepoint};
use attn_store::{
    UPDATE_OUTPOST_DONE, UPDATE_OUTPOST_FAILED, UPDATE_OUTPOST_SKIPPED, UPDATE_OUTPOST_STAGED,
    UPDATE_OUTPOST_STAGING, UPDATE_OUTPOST_SWITCHING, UPDATE_ROLE_APP_MACHINE, UPDATE_ROLE_HOME,
    UPDATE_ROLE_OUTPOST, UpdateRun, UpdateRunOutpost,
};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use crate::prelude::*;
use crate::update_run::{APPLYING, DONE, FAILED, STAGING, shown_run, update_changed};
use crate::update_status::status_response;
use attnd_base::machines::outpost_update::{
    DID_NOT_CONNECT, REJOIN_AFTER_LAST_WORD, START_TRIPWIRE, STILL_STARTING,
};
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

/// A run in which this machine pushes its build to its home.
pub(super) const KIND_HOME: &str = "home";

/// A run at the home that brings its outposts to the build that a machine pushed.
pub(super) const KIND_FLEET: &str = "fleet";

const HOME_REJOIN_TIMER: &str = "home-update-rejoin";

const HOME_START_TIMER: &str = "home-update-start";

const BEHIND: &str = "behind";

pub(super) const INTERRUPTED: &str = "interrupted";

pub(super) const NO_BUILD: &str = "no_build";

pub(super) const NOT_BACK: &str = "not_back";

pub(super) const REFUSED: &str = "refused";

pub(super) const UNREACHABLE: &str = "unreachable";

const ACTION_UPDATE: &str = "Update";

pub(super) const ACTION_UPDATE_OUTPOST: &str = "Update outpost";

const REBUILD_FROM_WORKTREE: &str = "build it again from the changed worktree that built it";

pub fn register(f: &mut Features) {
    f.commands.socket(
        |d: Arc<Daemon>, _: SocketCaller, m: StageFleetMessage| d.answer_stage_fleet(m),
        everyone("fleet staging is home-wide"),
        Recovery::Served,
    );
    f.commands.machine(false, Daemon::supply_outpost_build);
}

/// Why a machine did not get the build, with the kind of reason that the app tells apart.
#[derive(Debug, Clone)]
pub struct Fault {
    pub(super) reason: &'static str,
    text: String,
}

impl Display for Fault {
    fn fmt(&self, to: &mut Formatter<'_>) -> std::fmt::Result {
        to.write_str(&self.text)
    }
}

impl std::error::Error for Fault {}

impl Fault {
    /// An error that is a fault already keeps its reason.
    pub(super) fn new(reason: &'static str, err: impl Into<PartError>) -> Fault {
        match err.into().downcast::<Fault>() {
            Ok(known) => *known,
            Err(err) => Fault {
                reason,
                text: err.to_string(),
            },
        }
    }
}

pub(super) fn ssh_fault(err: outpostssh::Error) -> Fault {
    let gone = match err.failure() {
        Some(failure) => failure.exit_code == 255,
        None => err.ended() == Some(&CtxError::DeadlineExceeded),
    };
    Fault::new(if gone { UNREACHABLE } else { REFUSED }, err)
}

pub(super) fn failed_row(row: UpdateRunOutpost, fault: &Fault) -> UpdateRunOutpost {
    UpdateRunOutpost {
        state: UPDATE_OUTPOST_FAILED.into(),
        detail: fault.to_string(),
        reason: fault.reason.into(),
        action: ACTION_UPDATE.into(),
        ..row
    }
}

/// Where work that cannot wait says which step it is at.
pub struct Steps(pub UnboundedSender<String>);

impl Steps {
    pub fn say(&self, step: &str) {
        let _ = self.0.send(step.into());
    }

    pub(super) fn teller(&self) -> impl FnMut(&str) + Send + '_ {
        |step| self.say(step)
    }
}

/// Runs the work and shows each step that it says, in order, all of them before this returns.
pub(super) async fn with_steps<W: Future, S: Future<Output = ()>>(
    work: impl FnOnce(Steps) -> W,
    show: impl Fn(String) -> S,
) -> W::Output {
    let (says, mut said) = unbounded_channel();
    let showing = async {
        while let Some(step) = said.recv().await {
            show(step).await;
        }
    };
    tokio::join!(work(Steps(says)), showing).0
}

gojson::from_json! {
    /// The build that this machine and its home both ran when they were last connected.
    #[derive(Clone, PartialEq, Serialize)]
    pub struct SharedBuild {
        pub home_id: String,
        pub build: Build,
        pub at: String,
    }
}

gojson::to_json!(SharedBuild);

impl SharedBuild {
    pub(super) fn after(&self, at: Option<SystemTime>) -> bool {
        let shared = golang::parse_rfc3339(&self.at).unwrap_or_else(golang::zero_time);
        shared > at.unwrap_or_else(golang::zero_time)
    }
}

gojson::from_json! {
    /// What the home last said of its fleet, for when it does not answer.
    #[derive(Clone, PartialEq, Serialize)]
    pub struct HeardFleet {
        pub home_kind: String,
        pub outpost: String,
        pub platforms: Vec<String>,
    }
}

gojson::to_json!(HeardFleet);

fn replace_file(fs: &Fs, path: &str, data: &str) -> Result<(), String> {
    let part = format!("{path}.tmp");
    let written = fs.write(&part, data.as_bytes(), 0o600);
    let kept = written.and_then(|()| fs.rename(&part, path));
    kept.map_err(|err| format!("{path}: {}", golang::text::os_error(&err)))
}

pub struct StagedHome {
    remote: Client,
    binaries: Binaries,
    build: Build,
}

struct HomeStagingGuard(Arc<Daemon>);

impl HomeStagingGuard {
    fn begin(daemon: &Arc<Daemon>) -> Self {
        daemon.home.updates.staging_home.set(true);
        Self(daemon.clone())
    }
}

impl Drop for HomeStagingGuard {
    fn drop(&mut self) {
        self.0.home.updates.staging_home.set(false);
    }
}

#[methods]
impl Daemon {
    fn beside_the_socket(&self, name: &str) -> String {
        filepath::join(&[&self.data_root.to_string_lossy(), name])
    }

    fn shared_build_path(&self) -> String {
        self.beside_the_socket("home-shared-build.json")
    }

    pub(super) async fn read_shared_build(&self) -> Option<SharedBuild> {
        let path = self.shared_build_path();
        let data = files::run(move |fs| fs.read(path)).await.ok()?;
        gojson::parse(&data).ok()
    }

    async fn record_shared_build(&self, record: SharedBuild) {
        let path = self.shared_build_path();
        let written = match golang::json(&record) {
            Ok(data) => files::run(move |fs| replace_file(fs, &path, &data)).await,
            Err(err) => Err(err.to_string()),
        };
        if let Err(err) = written {
            self.logf(&format!(
                "record the build shared with home {}: {err}",
                record.home_id
            ));
        }
    }

    /// Forgets what this machine shared with a home that is no longer its own.
    pub async fn forget_shared_build_of_former_home(&self) {
        let shared = self.read_shared_build().await;
        if shared.is_some_and(|shared| shared.home_id != self.enrollment_status().home_id) {
            self.forget_shared_build().await;
        }
    }

    pub async fn forget_shared_build(&self) {
        let path = self.shared_build_path();
        match files::run(move |fs| fs.remove_file(path)).await {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                self.logf(&format!("forget the build shared with the home: {err}"));
            }
            _ => {}
        }
    }

    pub(super) async fn set_update_row(&self, run: &UpdateRun, row: UpdateRunOutpost) {
        let role = match row.role.as_str() {
            "" => UPDATE_ROLE_OUTPOST,
            role => role,
        };
        let name = row.name.clone();
        self.logf(&format!(
            "update run {}: {role} {name} {} {}",
            run.id, row.state, row.detail
        ));
        if let Err(err) = self
            .store
            .set_update_run_outpost(&run.id, row, update_changed(&run.id))
            .await
        {
            self.logf(&format!("update run {}: record {name}: {err}", run.id));
        }
        self.announce_committed().await;
    }

    /// The home took this machine's bridge, so both run one build.
    pub async fn home_bridged(&self) {
        let shared = SharedBuild {
            home_id: self.enrollment_status().home_id,
            build: self.bridge_identity().build,
            at: golang::rfc3339_nano_local(self.clock.wall()),
        };
        self.record_shared_build(shared).await;
        *self.home.updates.refused_by.lock() = None;
        self.home.updates.bridged.notify_waiters();
        self.settle_machines_left_behind().await;
        pausepoint::at(pausepoints::HOME_BRIDGED).await;
    }

    pub fn home_still_starting(&self) {
        self.home.updates.home_starting.notify_waiters();
    }

    /// The home does not take this machine's bridge, because of the build. Gives what to say instead of its refusal, when
    /// there is more to say.
    pub async fn home_refused_by_build(
        self: &Arc<Self>,
        destination: &str,
        home: &Identity,
    ) -> Option<Refusal> {
        *self.home.updates.refused_by.lock() = Some(home.clone());
        let own = self.bridge_identity().build;
        let record = self.read_shared_build().await;
        let last = record.clone().unwrap_or_default().build;
        self.logf(&format!(
            "home {} refused build {own} with its build {}; the build they last shared: {last}",
            home.name, home.build
        ));
        let home_id = self.enrollment_status().home_id;
        let shared = record.filter(|record| record.home_id == home_id);
        match shared.map(|record| record.build) {
            Some(shared) if shared == home.build && shared != own => {
                let started = self.start_home_update(destination, home_row(home)).await;
                if let Err(err) = started {
                    self.logf(&format!("update home {}: {err}", home.name));
                }
                None
            }
            Some(shared) if shared == own => {
                let action = catch_up_action(&home.build);
                self.record_home_difference(home, true, &action).await;
                let action = match action.as_str() {
                    "" => REBUILD_FROM_WORKTREE,
                    action => action,
                };
                let detail = format!(
                    "{} runs a newer build than this machine; update this machine: {action}",
                    home.name
                );
                let mut refusal = Refusal::new("build", detail);
                refusal.peer = Some(home.clone());
                Some(refusal)
            }
            _ => {
                self.record_home_difference(home, false, "").await;
                None
            }
        }
    }

    fn app_machine_row(&self) -> UpdateRunOutpost {
        let own = self.bridge_identity();
        UpdateRunOutpost {
            id: self.store.machine_id().into(),
            name: own.name,
            role: UPDATE_ROLE_APP_MACHINE.into(),
            build: own.build.to_string(),
            ..UpdateRunOutpost::default()
        }
    }

    /// Shows in a finished run that the two builds differ, once for each pair of them.
    async fn record_home_difference(
        self: &Arc<Self>,
        home: &Identity,
        behind: bool,
        command: &str,
    ) {
        let running = self.bridge_identity().build;
        let own = running.to_string();
        let created = {
            let _starting = self.home.updates.runs.lock().await;
            if let Some(latest) = self.latest_update_run().await
                && (latest.open()
                    || latest.install_kind == KIND_HOME
                        && latest.target_build == own
                        && shows_home_on(&latest, &home.build.to_string())
                        && !self.home_run_settled(&latest).await)
            {
                return;
            }
            self.create_update_run(KIND_HOME).await
        };
        let run = match created {
            Ok(run) => run,
            Err(err) => {
                return self.logf(&format!(
                    "record the build difference with home {}: {err}",
                    home.name
                ));
            }
        };
        if let Err(err) = self.store.set_update_run_target(&run.id, &own).await {
            self.logf(&format!("update run {}: {err}", run.id));
        }
        let shown = UpdateRunOutpost {
            state: UPDATE_OUTPOST_DONE.into(),
            ..home_row(home)
        };
        self.set_update_row(&run, shown).await;
        let name = &home.name;
        let app = match behind {
            true => {
                let rebuild = match command {
                    "" => format!("; {REBUILD_FROM_WORKTREE}"),
                    _ => String::new(),
                };
                UpdateRunOutpost {
                    state: UPDATE_OUTPOST_FAILED.into(),
                    reason: BEHIND.into(),
                    action: command.into(),
                    detail: format!("{name} runs a newer build{rebuild}"),
                    ..self.app_machine_row()
                }
            }
            false => UpdateRunOutpost {
                state: UPDATE_OUTPOST_SKIPPED.into(),
                action: ACTION_UPDATE.into(),
                detail: format!("{name} runs another build"),
                ..self.app_machine_row()
            },
        };
        self.set_update_row(&run, app).await;
        let outcome = format!(
            "Nothing installed: {}.",
            home.build.against(name, &running, "this machine")
        );
        self.finish_update_run(&run, FAILED, &outcome).await;
    }

    /// Whether what the finished run shows of the home is over.
    async fn home_run_settled(&self, run: &UpdateRun) -> bool {
        if run.open() {
            return false;
        }
        let cut =
            |row: &UpdateRunOutpost| row.role == UPDATE_ROLE_HOME && row.reason == INTERRUPTED;
        if run.outposts.iter().any(cut) {
            return true;
        }
        let shared = self.read_shared_build().await;
        shared.is_some_and(|shared| shared.after(run.finished_at))
    }

    pub(super) async fn start_manual_home_update(
        self: &Arc<Self>,
    ) -> Result<Option<UpdateRun>, String> {
        if let Some(run) = self.latest_update_run().await.filter(UpdateRun::open) {
            return Ok(Some(run));
        }
        let refused_by = self.home.updates.refused_by.lock().clone();
        let home = match refused_by {
            Some(home) => home_row(&home),
            None => self.home_offered_an_update().await.ok_or(
                "this machine is not refused by its home's build, so there is nothing to push; outposts update from the home",
            )?,
        };
        let dial = self.enrollment_status().dial;
        self.start_home_update(&dial, home).await
    }

    async fn home_offered_an_update(&self) -> Option<UpdateRunOutpost> {
        let run = self.latest_update_run().await?;
        if run.install_kind != KIND_HOME || self.home_run_settled(&run).await {
            return None;
        }
        let of_the_two = [UPDATE_ROLE_HOME, UPDATE_ROLE_APP_MACHINE];
        let offers = |row: &UpdateRunOutpost| {
            of_the_two.contains(&row.role.as_str()) && row.action == ACTION_UPDATE
        };
        if !run.outposts.iter().any(offers) {
            return None;
        }
        let is_home = |row: &UpdateRunOutpost| row.role == UPDATE_ROLE_HOME;
        let shown = run.outposts.into_iter().rfind(is_home)?;
        Some(UpdateRunOutpost {
            id: shown.id,
            name: shown.name,
            role: UPDATE_ROLE_HOME.into(),
            build: match shown.reason == NOT_BACK {
                true => String::new(),
                false => shown.build,
            },
            ..UpdateRunOutpost::default()
        })
    }

    async fn start_home_update(
        self: &Arc<Self>,
        destination: &str,
        home: UpdateRunOutpost,
    ) -> Result<Option<UpdateRun>, String> {
        let _starting = self.home.updates.runs.lock().await;
        if let Some(run) = self.latest_update_run().await.filter(UpdateRun::open) {
            return Ok(Some(run));
        }
        self.forget_shared_build().await;
        let mut run = self.create_update_run(KIND_HOME).await?;
        run.target_build = self.bridge_identity().build.to_string();
        let kept = self.store.set_update_run_target(&run.id, &run.target_build);
        kept.await.map_err(|err| err.to_string())?;
        let app = UpdateRunOutpost {
            state: UPDATE_OUTPOST_DONE.into(),
            ..self.app_machine_row()
        };
        self.set_update_row(&run, app).await;
        self.set_update_row(&run, staging(&home, "connecting"))
            .await;
        let staging_guard = HomeStagingGuard::begin(self);
        let (d, destination) = (self.clone(), destination.to_string());
        self.life.go("updateHome", async move {
            d.run_home_update(run, &destination, home, staging_guard)
                .await;
        });
        Ok(self.latest_update_run().await)
    }

    async fn run_home_update(
        self: Arc<Self>,
        run: UpdateRun,
        destination: &str,
        home: UpdateRunOutpost,
        staging_guard: HomeStagingGuard,
    ) {
        let own = self.bridge_identity().build;
        let row = match self
            .push_to_home(&run, destination, &home, &own, staging_guard)
            .await
        {
            Ok(()) => UpdateRunOutpost {
                state: UPDATE_OUTPOST_DONE.into(),
                build: own.to_string(),
                ..home
            },
            Err(fault) => {
                self.logf(&format!(
                    "update run {}: home {} failed ({}): {fault}",
                    run.id, home.name, fault.reason
                ));
                let (row, outcome) = match fault.reason == NOT_BACK {
                    true => {
                        let outcome =
                            format!("{} switched to {}, but {fault}", home.name, own.version);
                        let build = run.target_build.clone();
                        (UpdateRunOutpost { build, ..home }, outcome)
                    }
                    false => {
                        let outcome = format!("{} stays on its build: {fault}", home.name);
                        (home, outcome)
                    }
                };
                self.set_update_row(&run, failed_row(row, &fault)).await;
                return self.finish_update_run(&run, FAILED, &outcome).await;
            }
        };
        self.logf(&format!(
            "update run {}: home {} is back on {own}",
            run.id, row.name
        ));
        let outcome = format!(
            "attn is now running {} on {}. Its outposts switch to it in the home's run.",
            own.version, row.name
        );
        self.set_update_row(&run, row).await;
        self.finish_update_run(&run, DONE, &outcome).await;
    }

    async fn push_to_home(
        self: &Arc<Self>,
        run: &UpdateRun,
        destination: &str,
        home: &UpdateRunOutpost,
        own: &Build,
        staging_guard: HomeStagingGuard,
    ) -> Result<(), Fault> {
        let ctx = self.life.ctx();
        let (limited, _limit) = ctx.with_timeout(build_timeout_from_env());
        self.set_update_phase(run, STAGING).await;
        pausepoint::at(pausepoints::HOME_UPDATE_STAGING).await;
        let limited = &limited;
        let staged = with_steps(
            |steps| async move {
                self.stage_home_and_fleet(limited, destination, own, &[], &steps)
                    .await
            },
            |step| async move {
                self.logf(&format!("update run {}: home {} {step}", run.id, home.name));
                self.set_update_row(run, staging(home, &step)).await;
            },
        );
        let staged = staged.await?;
        pausepoint::at(pausepoints::HOME_UPDATE_STAGED).await;
        self.set_update_phase(run, APPLYING).await;
        let switching = UpdateRunOutpost {
            state: UPDATE_OUTPOST_SWITCHING.into(),
            ..home.clone()
        };
        self.set_update_row(run, switching).await;
        self.switch_home(ctx, &staged, staging_guard).await
    }

    async fn stage_home_and_fleet(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        destination: &str,
        build: &Build,
        without: &[String],
        steps: &Steps,
    ) -> Result<StagedHome, Fault> {
        let remote = self.home_ssh(destination);
        let connected = remote.ensure_master(ctx).await;
        connected.map_err(|err| Fault::new(UNREACHABLE, err))?;
        let probe = remote.probe(ctx).await.map_err(ssh_fault)?;
        let (own, there) = (self.enrollment_status().home_id, &probe.enrollment);
        if !there.is_home() || there.home_id != own {
            let why = format!(
                "{destination} is not the home of this machine ({own}); it reports {}",
                there.describe()
            );
            return Err(Fault::new(REFUSED, why));
        }
        let binaries = self
            .outpost_binaries(ctx, build, &probe.platform, &mut steps.teller())
            .await
            .map_err(|err| Fault::new(NO_BUILD, err))?;
        remote
            .stage(ctx, &binaries, build, &mut steps.teller())
            .await
            .map_err(ssh_fault)?;
        steps.say("staging its outposts");
        self.stage_fleet_at_home(ctx, &remote, build, without, steps)
            .await?;
        Ok(StagedHome {
            remote,
            binaries,
            build: build.clone(),
        })
    }

    fn pusher(&self) -> Pusher {
        Pusher {
            machine_id: self.store.machine_id().into(),
            name: self.bridge_identity().name,
        }
    }

    async fn stage_fleet_at_home(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        remote: &Client,
        build: &Build,
        without: &[String],
        steps: &Steps,
    ) -> Result<(), Fault> {
        let from = self.pusher();
        let mut sent: Vec<String> = Vec::new();
        loop {
            let answer = match remote.stage_fleet(ctx, build, &from, without).await {
                Ok(answer) => answer,
                Err(err) => {
                    let failure = err.failure();
                    if failure.is_none_or(|failed| failed.exit_code != UNKNOWN_COMMAND_EXIT) {
                        return Err(ssh_fault(err));
                    }
                    self.logf(&format!("update to {build}: the home's attn predates stage-fleet, so its outposts stay on their build until Update outposts at the home"));
                    return Ok(());
                }
            };
            let result: StageFleetResult = serde_json::from_slice(&answer).map_err(|err| {
                let answer = quote(&tolerant_text(&answer));
                let why = format!(
                    "the home answered the request to stage its outposts with {answer}: {err}"
                );
                Fault::new(REFUSED, why)
            })?;
            let missing = result.missing_platforms.unwrap_or_default();
            if missing.is_empty() {
                return Ok(());
            }
            for platform in missing {
                if sent.contains(&platform) {
                    let why = format!(
                        "the home still lacks the {platform} binaries this machine sent it"
                    );
                    return Err(Fault::new(REFUSED, why));
                }
                steps.say(&format!("sending its outposts' {platform} binaries"));
                let binaries = self
                    .outpost_binaries(ctx, build, &platform, &mut steps.teller())
                    .await
                    .map_err(|err| Fault::new(NO_BUILD, err))?;
                let put = remote.put_cache(ctx, &binaries, build, &platform).await;
                put.map_err(ssh_fault)?;
                sent.push(platform);
            }
        }
    }

    pub(super) async fn switch_home_binaries(
        &self,
        ctx: &CancelCtx,
        home: &StagedHome,
    ) -> Result<(), Fault> {
        let from = self.pusher();
        let switched = home
            .remote
            .switch(ctx, &home.binaries, &home.build, true, Some(&from));
        switched.await.map_err(ssh_fault)?;
        pausepoint::at(pausepoints::HOME_UPDATE_SWITCHED).await;
        Ok(())
    }

    pub(super) fn home_runs_this_build(&self) -> bool {
        let bridge = self.home_bridge();
        bridge.is_some_and(|conn| conn.peer().build == self.bridge_identity().build)
    }

    async fn switch_home(
        &self,
        ctx: &CancelCtx,
        home: &StagedHome,
        staging_guard: HomeStagingGuard,
    ) -> Result<(), Fault> {
        if self.home_runs_this_build() {
            return Ok(());
        }
        self.switch_home_binaries(ctx, home).await?;
        drop(staging_guard);
        self.redial_home();
        self.await_home_on_this_build(ctx).await
    }

    pub(super) async fn await_home_on_this_build(&self, ctx: &CancelCtx) -> Result<(), Fault> {
        let bridged = self.home.updates.bridged.notified();
        tokio::pin!(bridged);
        bridged.as_mut().enable();
        if self.home_runs_this_build() {
            return Ok(());
        }
        let silence = || {
            self.clock
                .new_timer(HOME_REJOIN_TIMER, REJOIN_AFTER_LAST_WORD)
        };
        let mut silent = silence();
        let mut hung = self.clock.new_timer(HOME_START_TIMER, START_TRIPWIRE);
        loop {
            tokio::select! {
                biased;
                ended = ctx.done() => return Err(Fault::new(REFUSED, ended)),
                () = &mut bridged => return Ok(()),
                () = self.home.updates.home_starting.notified() => silent = silence(),
                _ = silent.fired() => return Err(Fault::new(NOT_BACK, DID_NOT_CONNECT)),
                _ = hung.fired() => return Err(Fault::new(NOT_BACK, STILL_STARTING)),
            }
        }
    }

    /// Puts the build beside the home's for a run of this machine. None when there is nothing to switch. An error names the
    /// home.
    pub(super) async fn stage_home_for_run(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        run: &UpdateRun,
        build: &Build,
        without: &[String],
    ) -> Result<Option<(StagedHome, UpdateRunOutpost)>, String> {
        let home = self.known_home_row();
        if home.build == build.to_string() {
            let row = UpdateRunOutpost {
                state: UPDATE_OUTPOST_DONE.into(),
                detail: "already runs this build".into(),
                ..home
            };
            self.set_update_row(run, row).await;
            return Ok(None);
        }
        self.set_update_row(run, staging(&home, "connecting")).await;
        let dial = self.enrollment_status().dial;
        let (dial, shown) = (&dial, &home);
        let staged = with_steps(
            |steps| async move {
                self.stage_home_and_fleet(ctx, dial, build, without, &steps)
                    .await
            },
            |step| async move { self.set_update_row(run, staging(shown, &step)).await },
        );
        match staged.await {
            Ok(staged) => {
                let row = UpdateRunOutpost {
                    state: UPDATE_OUTPOST_STAGED.into(),
                    ..home
                };
                self.set_update_row(run, row.clone()).await;
                Ok(Some((staged, row)))
            }
            Err(fault) if fault.reason == UNREACHABLE => {
                let row = UpdateRunOutpost {
                    state: UPDATE_OUTPOST_SKIPPED.into(),
                    reason: UNREACHABLE.into(),
                    detail: format!(
                        "Unreachable: {fault}; this machine updates it once it answers"
                    ),
                    ..home
                };
                self.set_update_row(run, row).await;
                Ok(None)
            }
            Err(fault) => {
                let failure = format!("{}: {fault}", home.name);
                self.set_update_row(run, failed_row(home, &fault)).await;
                Err(failure)
            }
        }
    }

    fn known_home_row(&self) -> UpdateRunOutpost {
        if let Some(conn) = self.home_bridge() {
            return home_row(conn.peer());
        }
        if let Some(home) = &*self.home.updates.refused_by.lock() {
            return home_row(home);
        }
        let status = self.enrollment_status();
        UpdateRunOutpost {
            id: status.home_id,
            name: status.dial,
            role: UPDATE_ROLE_HOME.into(),
            ..UpdateRunOutpost::default()
        }
    }

    /// What this machine answers itself of a question that is for its home: about its own run, or while the home is away.
    pub async fn update_status_away_from_home(
        &self,
        asked: &UpdateStatusMessage,
    ) -> Option<Response> {
        if let Some(run) = &asked.run_id
            && let Some(latest) = self.latest_update_run().await
            && latest.id == *run
        {
            return Some(self.answer_update_status(None).await);
        }
        if let Some(answer) = self.update_status_from_notice() {
            return Some(answer);
        }
        let (state, _, _) = self.outpost_settings();
        if self.enrollment_status().dial.is_empty() || state == "bridged" {
            return None;
        }
        let mut status = self.whole_update_status().await;
        if let Some(heard) = self.read_heard_fleet().await {
            status.kind = Kind::Outpost.as_str().into();
            status.home_kind = Some(heard.home_kind);
            status.outpost = Some(heard.outpost);
            status.fleet_platforms = Some(heard.platforms);
        }
        Some(status_response(status))
    }

    fn heard_fleet_path(&self) -> String {
        self.beside_the_socket("home-fleet.json")
    }

    async fn read_heard_fleet(&self) -> Option<HeardFleet> {
        let path = self.heard_fleet_path();
        let data = files::run(move |fs| fs.read(path)).await.ok()?;
        let heard: HeardFleet = gojson::parse(&data).ok()?;
        (!heard.platforms.is_empty()).then_some(heard)
    }

    /// Keeps what the home answered to a question about its update.
    pub async fn record_heard_fleet(&self, answer: &[u8]) {
        let Ok(answer) = serde_json::from_slice::<Response>(answer) else {
            return;
        };
        let Some(status) = answer.update_status else {
            return;
        };
        let platforms = status.fleet_platforms.unwrap_or_default();
        if platforms.is_empty() {
            return;
        }
        let heard = HeardFleet {
            home_kind: status.home_kind.unwrap_or_default(),
            outpost: status.outpost.unwrap_or_default(),
            platforms,
        };
        let (path, Ok(data)) = (self.heard_fleet_path(), golang::json(&heard)) else {
            return;
        };
        let kept = files::run(move |fs| {
            if fs.read(&path).is_ok_and(|kept| kept == data.as_bytes()) {
                return Ok(());
            }
            replace_file(fs, &path, &data)
        });
        if let Err(err) = kept.await {
            self.logf(&format!("record the fleet the home answered: {err}"));
        }
    }

    async fn answer_stage_fleet(self: Arc<Self>, m: StageFleetMessage) -> Response {
        match self.stage_fleet(m).await {
            Ok(result) => Response {
                ok: true,
                stage_fleet_result: Some(result),
                ..Response::default()
            },
            Err(error) => Response {
                error: Some(error),
                ..Response::default()
            },
        }
    }

    /// Puts a pushed build on the outposts of this home.
    async fn stage_fleet(
        self: &Arc<Self>,
        m: StageFleetMessage,
    ) -> Result<StageFleetResult, String> {
        let nothing = StageFleetResult {
            missing_platforms: None,
            run: None,
        };
        let target: Build =
            gojson::parse(m.build.as_bytes()).map_err(|err| format!("build: {err}"))?;
        if target == self.bridge_identity().build {
            return Ok(nothing);
        }
        let without = m.without_outposts.unwrap_or_default();
        let missing = self
            .missing_outpost_platforms(self.life.ctx(), &target, &without, &m.from_machine)
            .await;
        if !missing.is_empty() {
            return Ok(StageFleetResult {
                missing_platforms: Some(missing),
                ..nothing
            });
        }
        let mut superseded = None;
        let created = {
            let _starting = self.home.updates.runs.lock().await;
            if let Some(latest) = self.latest_update_run().await.filter(UpdateRun::open) {
                if latest.install_kind != KIND_FLEET {
                    let id = latest.id;
                    return Err(format!("an update of this home is under way (run {id})"));
                }
                if latest.target_build == target.to_string() {
                    if latest.phase != APPLYING {
                        return Err(format!(
                            "the outposts are still staging for {} in run {}",
                            m.from_name, latest.id
                        ));
                    }
                    return Ok(StageFleetResult {
                        run: Some(shown_run(latest)),
                        ..nothing
                    });
                }
                let outcome = format!(
                    "{} pushed build {} before this home switched to {}",
                    m.from_name,
                    target.version,
                    version_of(&latest.target_build)
                );
                let finished = self.record_update_finished(&latest, FAILED, &outcome).await;
                superseded = Some((latest, outcome, finished));
            }
            self.create_fleet_run(&target).await
        };
        if let Some((run, outcome, finished)) = superseded {
            self.tell_update_finished(&run, &outcome, finished).await;
        }
        let run = created?;
        let own = self.bridge_identity();
        let home = UpdateRunOutpost {
            id: self.store.machine_id().into(),
            name: own.name,
            role: UPDATE_ROLE_HOME.into(),
            state: UPDATE_OUTPOST_STAGED.into(),
            build: own.build.to_string(),
            detail: format!(
                "staged by {}; it restarts on the build at that machine's next dial",
                m.from_name
            ),
            ..UpdateRunOutpost::default()
        };
        self.set_update_row(&run, home).await;
        let app = UpdateRunOutpost {
            id: m.from_machine.clone(),
            name: m.from_name,
            role: UPDATE_ROLE_APP_MACHINE.into(),
            state: UPDATE_OUTPOST_STAGED.into(),
            ..UpdateRunOutpost::default()
        };
        self.set_update_row(&run, app).await;
        self.set_update_phase(&run, STAGING).await;
        let (limited, _limit) = self.life.ctx().with_timeout(build_timeout_from_env());
        let failed = self
            .stage_outposts(&limited, &run, &target, &without, &m.from_machine)
            .await;
        if !failed.is_empty() {
            let cause = format!("could not stage {}. Nothing switched", failed.join("; "));
            self.fail_update_run(&run, &cause).await;
            return Err(cause);
        }
        self.set_update_phase(&run, APPLYING).await;
        Ok(StageFleetResult {
            run: self.latest_update_run().await.map(shown_run),
            ..nothing
        })
    }

    async fn create_fleet_run(&self, target: &Build) -> Result<UpdateRun, String> {
        let mut run = self.create_update_run(KIND_FLEET).await?;
        run.target_build = target.to_string();
        let kept = self.store.set_update_run_target(&run.id, &run.target_build);
        kept.await.map_err(|err| err.to_string())?;
        self.attach_pending_requests(&run.id, Vec::new()).await?;
        Ok(run)
    }

    async fn supply_outpost_build(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: SupplyOutpostBuildMessage,
    ) -> Result<Value, PartError> {
        if !self.dials_home() {
            let why = "this machine does not dial its home, so it cannot send builds to it";
            return Err(why.into());
        }
        let own = self.bridge_identity().build;
        let binaries = self
            .outpost_binaries(&ctx, &own, &m.platform, &mut |_| {})
            .await?;
        let remote = self.home_ssh(&self.enrollment_status().dial);
        remote.put_cache(&ctx, &binaries, &own, &m.platform).await?;
        Ok(json!({}))
    }

    /// Has the machine that holds the source of a build send its programs here.
    pub async fn source_binaries(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        cache: &str,
        source: &Source,
        platform: &str,
        phase: &mut (dyn FnMut(&str) + Send),
    ) -> Result<Binaries, Arc<dyn std::error::Error + Send + Sync>> {
        phase("building");
        let asked = SupplyOutpostBuildMessage {
            host: source.machine_id.clone(),
            platform: platform.into(),
            ..SupplyOutpostBuildMessage::new()
        };
        let sent: Result<Value, PartError> = self.call(ctx, asked).await;
        let name = &source.name;
        if let Err(err) = sent {
            return Err(Arc::new(Fault::new(
                NO_BUILD,
                format!(
                    "{name} holds the source of this build and could not send its {platform} binaries: {err}"
                ),
            )));
        }
        let (cache, build) = (cache.to_string(), source.build.clone());
        let wanted = platform.to_string();
        let kept = files::run(move |fs| cached(fs, &cache, &build, &wanted)).await;
        kept.ok_or_else(|| {
            let why = format!("{name} sent an incomplete {platform} build");
            Arc::new(Fault::new(NO_BUILD, why)) as _
        })
    }
}

fn staging(row: &UpdateRunOutpost, detail: &str) -> UpdateRunOutpost {
    UpdateRunOutpost {
        state: UPDATE_OUTPOST_STAGING.into(),
        detail: detail.into(),
        ..row.clone()
    }
}

fn home_row(home: &Identity) -> UpdateRunOutpost {
    UpdateRunOutpost {
        id: home.machine_id.clone(),
        name: home.name.clone(),
        role: UPDATE_ROLE_HOME.into(),
        build: home.build.to_string(),
        ..UpdateRunOutpost::default()
    }
}

fn shows_home_on(run: &UpdateRun, build: &str) -> bool {
    let home = run.outposts.iter().find(|row| row.role == UPDATE_ROLE_HOME);
    home.is_some_and(|row| row.build == build)
}

/// What to run or open on this machine to reach the home's build, or nothing when only its changed worktree has it.
fn catch_up_action(home: &Build) -> String {
    let own = buildinfo::get();
    if own.channel != "source" {
        return release_page_url(&own.release_source, &home.version);
    }
    let Some(commit) = home.source_fingerprint.strip_prefix("git:") else {
        return String::new();
    };
    let command = format!("git checkout {commit} && make install");
    match own.repository_path.as_str() {
        "" => command,
        repository => format!("cd {repository} && {command}"),
    }
}
