//! Whether an outpost needs this home's build, and where the programs for it come from.

use std::sync::Arc;
use std::time::Duration;

use attn_foundation::launchenv::merge_environment;
use attn_foundation::{buildinfo, config};
use attn_harness::harness::environ;
use attn_links::bridge::{Build, Error, Identity, Refusal, State};
use attn_links::outpostbuild;
use attn_links::outpostbuild::Binaries;
use attn_links::outpostssh::{Client, Probe};
use attn_network::enrollment::Home;
use attn_protocol::{
    AddOutpostMessage, OutpostUpdate, RemoveOutpostMessage, RepairOutpostMessage,
    UpdateOutpostMessage,
};
use attn_rt::golang::{duration_string, filepath};
use attn_rt::receive::{Beside, From, Holds, Recovery, Rules, everyone};
use attn_rt::{CancelCtx, files, pausepoint};
use attn_store::Machine;
use tokio::sync::mpsc;

use crate::outposts::{PHASE_CONNECTING, PHASE_DONE, PHASE_FAILED, PHASE_RESTARTING, of_ssh};
use crate::prelude::*;
use crate::reverse_bridge::refuse_reverse;
use attnd_base::daemon::facts::OUTPOST_CHANGED;
use attnd_base::machines::outpost_update::{
    DID_NOT_CONNECT, InstallError, REJOIN_AFTER_LAST_WORD, START_TRIPWIRE, STILL_STARTING,
};
use attnd_base::pausepoints::OUTPOST_UPDATE_SHOWN;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::machines::outposts::Push;

const OUTPOST_REJOIN_TIMER: &str = "outpost-update-rejoin";

const OUTPOST_START_TIMER: &str = "outpost-update-start";

pub fn register(f: &mut Features) {
    const HOME_WIDE: &str = "outposts are home-wide";
    f.commands.app(
        Daemon::add_outpost,
        Beside,
        everyone(HOME_WIDE),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        Daemon::remove_outpost,
        Beside,
        everyone(HOME_WIDE),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        Daemon::repair_outpost,
        Beside,
        everyone(HOME_WIDE),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        Daemon::update_outpost_app,
        Holds,
        everyone(HOME_WIDE),
        Recovery::Served,
        Rules::default(),
    );
}

/// What a look at an outpost says that its next bridge needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Needs {
    pub build: bool,
    pub host: bool,
}

impl Needs {
    /// Refuses an outpost of another home.
    pub fn of(probe: &Probe, own: &Build, home: &Home) -> Result<Needs, Error> {
        let taken = probe.enrollment.check_home(home);
        taken.map_err(|err| Refusal::new("home", err.to_string()))?;
        let build = probe.build.as_ref() != Some(own);
        Ok(Needs {
            build,
            host: !build && probe.host_missing,
        })
    }

    pub fn install(self) -> bool {
        self.build || self.host
    }
}

/// Why a home that does not install by itself leaves the outpost alone.
pub fn wants_update(probe: &Probe, own: &Build, install_path: &str) -> Error {
    let Some(build) = &probe.build else {
        let detail = format!(
            "nothing installed; choose Update in Settings → Machines at the home to install at {install_path}"
        );
        return Refusal::new("install", detail).into();
    };
    let detail = format!(
        "{}; choose Update in Settings → Machines at the home",
        build.against("outpost", own, "home")
    );
    refused_by(build, Refusal::new("build", detail)).into()
}

pub fn failed(probe: &Probe, err: InstallError) -> Error {
    let found = match &probe.build {
        Some(build) => build.version.clone(),
        None => "nothing installed".into(),
    };
    let mut refusal = Refusal::new("install", format!("{found}; install failed: {err}"));
    refusal.err = Some(err);
    match &probe.build {
        Some(build) => refused_by(build, refusal).into(),
        None => refusal.into(),
    }
}

fn refused_by(build: &Build, mut refusal: Refusal) -> Refusal {
    refusal.peer = Some(Identity {
        build: build.clone(),
        ..Identity::default()
    });
    refusal
}

pub fn build_cache() -> String {
    filepath::join(&[&config::data_dir(), "outpost-builds"])
}

/// The programs of a build that this machine has. A test instance may name them.
pub async fn held_binaries(build: &Build, platform: &str) -> Option<Binaries> {
    if !config::instance().is_empty() || !config::env("ATTN_HARNESS_DATA_DIR").is_empty() {
        let attn = config::env("ATTN_HARNESS_OUTPOST_BINARY");
        if !attn.is_empty() {
            return Some(Binaries {
                attnd: filepath::join(&[&filepath::dir(&attn), "attnd"]),
                host: config::env("ATTN_HARNESS_OUTPOST_HOST_BINARY"),
                attn,
            });
        }
    }
    let (build, platform) = (build.clone(), platform.to_string());
    files::run(move |fs| outpostbuild::cached(fs, &build_cache(), &build, &platform)).await
}

/// The word for why the programs of a build could not be had.
fn cause(err: &Error) -> Option<String> {
    let under = err.refusal()?.err.as_deref()?;
    let cause = under.downcast_ref::<outpostbuild::Error>()?.cause();
    (!cause.is_empty()).then(|| cause.into())
}

pub fn own_build() -> Build {
    let own = buildinfo::get();
    Build {
        version: own.version.clone(),
        source_fingerprint: own.source_fingerprint.clone(),
        protocol_version: attn_protocol::PROTOCOL_VERSION.into(),
    }
}

#[methods]
impl Daemon {
    async fn add_outpost(self: Arc<Self>, from: From<Self>, m: AddOutpostMessage) {
        let added = self.add_outpost_at(&m.name, &m.destination).await;
        self.answer_outpost_command(&from, "add_outpost", added);
    }

    async fn remove_outpost(self: Arc<Self>, from: From<Self>, m: RemoveOutpostMessage) {
        let removed = self.remove_outpost_row(&m.id).await;
        self.answer_outpost_command(&from, "remove_outpost", removed);
    }

    async fn repair_outpost(self: Arc<Self>, from: From<Self>, m: RepairOutpostMessage) {
        let repaired = self.repair_outpost_row(&m.id).await;
        self.answer_outpost_command(&from, "repair_outpost", repaired);
    }

    async fn update_outpost_app(self: Arc<Self>, from: From<Self>, m: UpdateOutpostMessage) {
        let started = self.update_outpost_to_this_build(&m.id).await;
        self.answer_outpost_command(&from, "update_outpost", started);
    }

    fn answer_outpost_command(&self, from: &From<Self>, cmd: &str, done: Result<(), String>) {
        if let Err(err) = done {
            self.send_command_error(&from.client, cmd, &err);
        }
    }

    async fn update_outpost_to_this_build(self: &Arc<Self>, id: &str) -> Result<(), String> {
        const NOT_HOME: &str = "this machine is an outpost; update an outpost at its home";
        let outposts = &self.machines.outposts;
        let _action = outposts.actions.lock().await;
        if let Some(refusal) = self.role.refusal(NOT_HOME) {
            return Err(refusal);
        }
        let words = |err: attn_rt::receive::PartError| err.to_string();
        let mut row = self.known_machine(id).await.map_err(words)?;
        if row.reverse() {
            return Err(refuse_reverse(&row, "update"));
        }
        if let Some(joined) = outposts.join_push(&row.id) {
            if joined {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "the state of an update is kept in memory"
                )]
                self.publish_fact(OUTPOST_CHANGED, &row.id).await;
            }
            return Ok(());
        }
        if row.host_key.is_empty() {
            self.stop_outpost_dial(&row.id).await;
            row = self.known_machine(&row.id).await.map_err(words)?;
        }
        self.start_outpost_install(row).await;
        Ok(())
    }

    async fn start_outpost_install(self: &Arc<Self>, row: Machine) {
        let outposts = &self.machines.outposts;
        let Some(push) = outposts.begin_push(self.life.ctx(), &row.id) else {
            return;
        };
        self.set_outpost_update(&push, PHASE_CONNECTING, None).await;
        let (d, installing) = (self.clone(), push.clone());
        let name = format!("installOutpost:{}", row.id);
        let started = self.life.go(&name, async move {
            let done = d.push_outpost(&installing, &row).await;
            d.finish_outpost_push(&installing, done.err().as_ref())
                .await;
            installing.cancel();
        });
        if !started {
            push.cancel();
            push.mark_ended();
        }
    }

    async fn set_outpost_update(&self, push: &Arc<Push>, phase: &str, failure: Option<&Error>) {
        let outcome = failure
            .map(Error::to_string)
            .filter(|text| !text.is_empty());
        let now = OutpostUpdate {
            phase: phase.into(),
            outcome: outcome.clone(),
            cause: failure.and_then(cause),
        };
        let Some(id) = self.machines.outposts.set_push(push, now) else {
            return;
        };
        let reached = outcome.map_or_else(|| phase.into(), |outcome| format!("{phase}: {outcome}"));
        let took = duration_string(Duration::from_millis(push.took().as_millis() as u64));
        self.logf(&format!("outpost {id} update: {reached} after {took}"));
        #[expect(
            clippy::disallowed_methods,
            reason = "the state of an update is kept in memory"
        )]
        self.publish_fact(OUTPOST_CHANGED, &id).await;
    }

    pub async fn finish_outpost_push(&self, push: &Arc<Push>, failure: Option<&Error>) {
        self.machines.outposts.stop_running(push);
        let phase = match failure {
            Some(_) => PHASE_FAILED,
            None => PHASE_DONE,
        };
        self.set_outpost_update(push, phase, failure).await;
        pausepoint::at(OUTPOST_UPDATE_SHOWN).await;
        push.mark_ended();
    }

    /// Looks at the outpost over ssh, and installs this build there when it is needed and `push` allows it.
    pub async fn prepare_outpost(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        row: &Machine,
        push: Option<&Arc<Push>>,
        force: bool,
    ) -> Result<Client, Error> {
        let remote = self.outpost_ssh(row);
        remote.ensure_master(ctx).await.map_err(of_ssh)?;
        let probe = remote
            .probe(ctx)
            .await
            .map_err(|err| match err.failure().is_some() {
                true => of_ssh(err),
                false => Refusal::new("platform", err.to_string()).into(),
            })?;
        self.note_outpost_platform(&row.id, &probe.platform).await;
        let own = own_build();
        let needs = Needs::of(&probe, &own, &self.enrollment_home())?;
        self.note_outpost_host_missing(&row.id, needs.host).await;
        match push {
            Some(push) if force || needs.install() => {
                if let Err(err) = self.install_outpost(ctx, &remote, &probe, push).await {
                    push.install_failed();
                    return Err(failed(&probe, err));
                }
                self.note_outpost_host_missing(&row.id, false).await;
                self.set_outpost_update(push, PHASE_RESTARTING, None).await;
            }
            _ if needs.build => return Err(wants_update(&probe, &own, &remote.install_path())),
            _ => {}
        }
        Ok(remote)
    }

    async fn note_outpost_host_missing(&self, id: &str, missing: bool) {
        if self.machines.outposts.set_host_missing(id, missing) {
            #[expect(
                clippy::disallowed_methods,
                reason = "whether the host is missing is kept in memory"
            )]
            self.publish_fact(OUTPOST_CHANGED, id).await;
        }
    }

    async fn push_outpost(self: &Arc<Self>, push: &Arc<Push>, row: &Machine) -> Result<(), Error> {
        let ctx = &push.ctx;
        if let Err(err) = self.prepare_outpost(ctx, row, Some(push), true).await {
            if row.host_key.is_empty() && ctx.err().is_none() {
                self.start_outpost_dial(row).await;
            }
            return Err(err);
        }
        if let Some(ended) = ctx.err() {
            return Err(ended.into());
        }
        self.reconnect_outpost_on_home_build(ctx, row).await
    }

    pub async fn reconnect_outpost_on_home_build(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        row: &Machine,
    ) -> Result<(), Error> {
        let own = own_build().to_string();
        self.stop_outpost_dial(&row.id).await;
        let dial = self.start_outpost_dial(row).await;
        let silence = || {
            self.clock
                .new_timer(OUTPOST_REJOIN_TIMER, REJOIN_AFTER_LAST_WORD)
        };
        let (mut answers, mut silent) = (0, silence());
        let mut hung = self.clock.new_timer(OUTPOST_START_TIMER, START_TRIPWIRE);
        loop {
            let mut changes = self.machines.outposts.changes();
            let now = dial.view();
            if now.state == State::Connected && now.build == own {
                return Ok(());
            }
            if now.still_starting != answers {
                (answers, silent) = (now.still_starting, silence());
            }
            tokio::select! {
                _ = changes.changed() => {}
                ended = ctx.done() => return Err(ended.into()),
                _ = silent.fired() => {
                    let last = now.last_error.map_or_else(String::new, |err| format!(": {err}"));
                    return Err(Error::new(format!("{DID_NOT_CONNECT}{last}")));
                }
                _ = hung.fired() => return Err(Error::new(STILL_STARTING)),
            }
        }
    }

    pub async fn outpost_binaries(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        build: &Build,
        platform: &str,
        phase: &mut (dyn FnMut(&str) + Send),
    ) -> Result<Binaries, InstallError> {
        if let Some(held) = held_binaries(build, platform).await {
            return Ok(held);
        }
        let (cache, asked) = (build_cache(), build.clone());
        let source =
            files::run(move |fs| outpostbuild::source_of(fs, &config::data_dir(), &asked)).await;
        if let Some(source) = source
            && source.machine_id != self.store.machine_id()
        {
            return self
                .source_binaries(ctx, &cache, &source, platform, phase)
                .await;
        }
        let own = buildinfo::get();
        let request = outpostbuild::Request {
            build: build.clone(),
            channel: own.channel.clone(),
            repository: own.repository_path.clone(),
            release_source: own.release_source.clone(),
            cache,
            platform: platform.into(),
            env: merge_environment(&environ(), &self.latest_login_env().await),
        };
        let acquired = outpostbuild::acquire(ctx, &request, phase).await;
        acquired.map_err(|err| Arc::new(err) as InstallError)
    }

    async fn install_outpost(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        remote: &Client,
        probe: &Probe,
        push: &Arc<Push>,
    ) -> Result<(), InstallError> {
        let (reached, mut phases) = mpsc::unbounded_channel::<String>();
        let installs = async move {
            let mut phase = |name: &str| {
                let _ = reached.send(name.into());
            };
            let own = own_build();
            let binaries = self
                .outpost_binaries(ctx, &own, &probe.platform, &mut phase)
                .await?;
            let ssh = |err| Arc::new(err) as InstallError;
            remote
                .stage(ctx, &binaries, &own, &mut phase)
                .await
                .map_err(ssh)?;
            remote
                .switch(ctx, &binaries, &own, false, None)
                .await
                .map_err(ssh)?;
            let ensure_wont_restart_the_daemon = probe.build.as_ref() == Some(&own);
            if ensure_wont_restart_the_daemon {
                remote.stop_daemon(ctx).await.map_err(ssh)?;
            }
            Ok(())
        };
        let tells = async {
            while let Some(phase) = phases.recv().await {
                self.set_outpost_update(push, &phase, None).await;
            }
        };
        tokio::join!(installs, tells).0
    }

    /// Ends the install on one outpost and forgets it.
    pub async fn cancel_outpost_update(&self, id: &str) {
        if let Some(push) = self.machines.outposts.cancel_push(id) {
            push.ended().await;
        }
    }
}
