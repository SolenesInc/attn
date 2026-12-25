//! The outposts of a home in an update: each gets the build before the home restarts, and switches to it after.

use std::sync::Arc;

use attn_links::bridge::{ANSWER_WITHIN, Build};
use attn_links::outpostssh::Probe;
use attn_protocol::{HomeUpdateNoticeMessage, Response, UpdateRun as ShownRun};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, pausepoint};
use attn_store::{
    Machine, UPDATE_OUTPOST_DONE, UPDATE_OUTPOST_FAILED, UPDATE_OUTPOST_SKIPPED,
    UPDATE_OUTPOST_STAGED, UPDATE_OUTPOST_STAGING, UPDATE_OUTPOST_SWITCHING, UPDATE_ROLE_OUTPOST,
    UpdateRun, UpdateRunOutpost,
};
use futures_util::future::join_all;
use serde_json::{Value, json};

use super::home_update::{
    ACTION_UPDATE_OUTPOST, Fault, NO_BUILD, NOT_BACK, REFUSED, UNREACHABLE, failed_row, ssh_fault,
    with_steps,
};
use super::update_run::APPLYING;
use super::update_status::status_response;
use crate::daemon::{Daemon, Features};
use crate::pausepoints;

const LEFT_OUT: &str = "Left out of this update.";
const NOT_PAIRED: &str = "Not paired yet.";
const DIALS_HERE: &str = "It dials this home; update attn on that machine.";

pub fn register(f: &mut Features) {
    f.commands
        .machine(false, Daemon::receive_home_update_notice);
}

/// What a home that is about to restart said of it.
#[derive(Default)]
pub struct Notice {
    run: String,
    target: String,
}

pub(super) fn is_outpost_row(row: &UpdateRunOutpost) -> bool {
    row.role.is_empty() || row.role == UPDATE_ROLE_OUTPOST
}

fn row_of(machine: &Machine, state: &str) -> UpdateRunOutpost {
    UpdateRunOutpost {
        id: machine.id.clone(),
        name: machine.name.clone(),
        role: UPDATE_ROLE_OUTPOST.into(),
        state: state.into(),
        ..UpdateRunOutpost::default()
    }
}

fn left_out(machine: &Machine, detail: &str) -> UpdateRunOutpost {
    UpdateRunOutpost {
        detail: detail.into(),
        action: ACTION_UPDATE_OUTPOST.into(),
        ..row_of(machine, UPDATE_OUTPOST_SKIPPED)
    }
}

fn failed(machine: &Machine, build: String, fault: &Fault) -> UpdateRunOutpost {
    let row = UpdateRunOutpost {
        build,
        ..row_of(machine, "")
    };
    UpdateRunOutpost {
        action: ACTION_UPDATE_OUTPOST.into(),
        ..failed_row(row, fault)
    }
}

fn probed_build(probe: &Probe) -> String {
    probe
        .build
        .as_ref()
        .map(Build::to_string)
        .unwrap_or_default()
}

/// Why an outpost did not get the build.
enum Missed {
    /// It does not answer, so the update goes on without it.
    Away(String),
    /// With the build that it runs.
    Failed(String, Fault),
}

impl Daemon {
    /// Puts the build beside the installed one on each outpost, and says which could not take it.
    pub(super) async fn stage_outposts(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        run: &UpdateRun,
        target: &Build,
        without: &[String],
        app_machine: &str,
    ) -> Vec<String> {
        if !self.role.active() {
            return Vec::new();
        }
        let machines = match self.store.list_outposts().await {
            Ok(machines) => machines,
            Err(err) => return vec![format!("the outposts: {err}")],
        };
        let mut staging = Vec::new();
        for machine in &machines {
            if machine.id == app_machine {
                continue;
            }
            let shown = if without.contains(&machine.id) || without.contains(&machine.name) {
                left_out(machine, LEFT_OUT)
            } else if machine.host_key.is_empty() {
                left_out(machine, NOT_PAIRED)
            } else if machine.reverse() {
                UpdateRunOutpost {
                    detail: DIALS_HERE.into(),
                    ..row_of(machine, UPDATE_OUTPOST_SKIPPED)
                }
            } else {
                staging.push(machine);
                UpdateRunOutpost {
                    detail: "connecting".into(),
                    ..row_of(machine, UPDATE_OUTPOST_STAGING)
                }
            };
            self.set_update_row(run, shown).await;
        }
        let staged = join_all(staging.into_iter().map(|machine| async move {
            let work = format!("stageOutpost:{}", machine.id);
            let staged = self.stage_in_run(ctx, run, machine, target);
            let staged = self.life.run(&work, staged).await;
            let stopping = || Some("attn on this machine is stopping".into());
            let failure: Option<String> = staged.unwrap_or_else(stopping);
            failure.map(|failure| format!("{}: {failure}", machine.name))
        }));
        staged.await.into_iter().flatten().collect()
    }

    async fn stage_in_run(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        run: &UpdateRun,
        machine: &Machine,
        target: &Build,
    ) -> Option<String> {
        let (row, failure) = match self.stage_outpost(ctx, run, machine, target).await {
            Ok(()) => (row_of(machine, UPDATE_OUTPOST_STAGED), None),
            Err(Missed::Away(why)) => {
                let row = UpdateRunOutpost {
                    reason: UNREACHABLE.into(),
                    ..left_out(machine, &format!("Unreachable: {why}"))
                };
                (row, None)
            }
            Err(Missed::Failed(build, fault)) => {
                (failed(machine, build, &fault), Some(fault.to_string()))
            }
        };
        self.set_update_row(run, row).await;
        failure
    }

    async fn stage_outpost(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        run: &UpdateRun,
        machine: &Machine,
        target: &Build,
    ) -> Result<(), Missed> {
        let remote = self.outpost_ssh(machine);
        let connected = remote.ensure_master(ctx).await;
        connected.map_err(|err| Missed::Away(err.to_string()))?;
        let probe = remote.probe(ctx).await.map_err(|err| match err.failure() {
            Some(_) => Missed::Away(err.to_string()),
            None => Missed::Failed(String::new(), Fault::new(REFUSED, err)),
        })?;
        self.note_outpost_platform(&machine.id, &probe.platform)
            .await;
        let failed = |fault| Missed::Failed(probed_build(&probe), fault);
        let paired = probe.enrollment.check_home(&self.enrollment_home());
        paired.map_err(|err| failed(Fault::new(REFUSED, err)))?;
        if probe.build.as_ref() == Some(target) && !probe.host_missing {
            return Ok(());
        }
        let (remote, platform) = (&remote, &probe.platform);
        let staged = with_steps(
            |steps| async move {
                let binaries = self
                    .outpost_binaries(ctx, target, platform, &mut steps.teller())
                    .await
                    .map_err(|err| Fault::new(NO_BUILD, err))?;
                remote
                    .stage(ctx, &binaries, target, &mut steps.teller())
                    .await
                    .map_err(ssh_fault)
            },
            |step| async move {
                let row = UpdateRunOutpost {
                    detail: step,
                    ..row_of(machine, UPDATE_OUTPOST_STAGING)
                };
                self.set_update_row(run, row).await;
            },
        );
        staged.await.map_err(failed)
    }

    pub(super) async fn notice_outposts(self: &Arc<Self>, run: &UpdateRun, target: &str) {
        self.send_outpost_notices(run, target).await;
    }

    pub(super) async fn withdraw_outpost_notices(self: &Arc<Self>, run: &UpdateRun) {
        self.send_outpost_notices(run, "").await;
    }

    async fn send_outpost_notices(self: &Arc<Self>, run: &UpdateRun, target: &str) {
        let Some(latest) = self.latest_update_run().await else {
            return;
        };
        for outpost in latest.outposts {
            if !is_outpost_row(&outpost) || outpost.state != UPDATE_OUTPOST_STAGED {
                continue;
            }
            let notice = HomeUpdateNoticeMessage {
                host: outpost.id,
                run: run.id.clone(),
                target_build: target.into(),
                ..HomeUpdateNoticeMessage::new()
            };
            let (ctx, _limit) = self.life.ctx().with_timeout(ANSWER_WITHIN);
            let told: Result<Value, PartError> = self.call(&ctx, notice).await;
            if let Err(err) = told {
                self.logf(&format!(
                    "update run {}: notice to {}: {err}",
                    run.id, outpost.name
                ));
            }
        }
    }

    async fn receive_home_update_notice(
        self: Arc<Self>,
        _: CancelCtx,
        m: HomeUpdateNoticeMessage,
    ) -> Result<Value, PartError> {
        *self.home.updates.notice.lock() = Notice {
            run: m.run,
            target: m.target_build,
        };
        Ok(json!({}))
    }

    #[expect(
        dead_code,
        reason = "the bridge from an outpost to its home is not converted"
    )]
    pub fn clear_home_update_notice(&self) {
        *self.home.updates.notice.lock() = Notice::default();
    }

    /// Why the home does not answer, when it said that it restarts for an update.
    pub fn home_update_notice_text(&self, home: &str) -> Option<String> {
        let notice = self.home.updates.notice.lock();
        let target = Some(&notice.target).filter(|target| !target.is_empty())?;
        Some(format!(
            "{home} is restarting to update attn to {target}; try again in a moment"
        ))
    }

    pub(super) fn update_status_from_notice(&self) -> Option<Response> {
        let run = {
            let notice = self.home.updates.notice.lock();
            let target = Some(&notice.target).filter(|target| !target.is_empty())?;
            ShownRun {
                id: notice.run.clone(),
                target_build: target.clone(),
                phase: APPLYING.into(),
                requesters: Vec::new(),
                outposts: Vec::new(),
                created_at: None,
                install_kind: String::new(),
                log_path: String::new(),
                outcome: None,
            }
        };
        let mut status = self.update_status();
        status.run = Some(run);
        Some(status_response(status))
    }

    /// Restarts each outpost that has the build on it, and says for the outcome of the run who did not make it.
    pub(super) async fn switch_outposts(self: &Arc<Self>, run: &UpdateRun) -> String {
        let Some(latest) = self.latest_update_run().await else {
            return String::new();
        };
        let mut switching = Vec::new();
        for outpost in latest.outposts {
            let ready = [UPDATE_OUTPOST_STAGED, UPDATE_OUTPOST_SWITCHING];
            if !is_outpost_row(&outpost) || !ready.contains(&outpost.state.as_str()) {
                continue;
            }
            match self.known_machine(&outpost.id).await {
                Ok(machine) => switching.push(machine),
                Err(err) => self.logf(&format!("update run {}: {err}", run.id)),
            }
        }
        join_all(switching.iter().map(|machine| async move {
            let work = format!("switchOutpost:{}", machine.id);
            self.life.run(&work, self.switch_in_run(run, machine)).await
        }))
        .await;
        let finished = self.latest_update_run().await;
        finished.map_or(String::new(), |run| left_behind(&run))
    }

    async fn switch_in_run(self: &Arc<Self>, run: &UpdateRun, machine: &Machine) {
        let switching = row_of(machine, UPDATE_OUTPOST_SWITCHING);
        self.set_update_row(run, switching).await;
        let row = match self.switch_outpost(self.life.ctx(), machine).await {
            Ok(()) => UpdateRunOutpost {
                build: self.bridge_identity().build.to_string(),
                ..row_of(machine, UPDATE_OUTPOST_DONE)
            },
            Err((build, fault)) => failed(machine, build, &fault),
        };
        self.set_update_row(run, row).await;
    }

    /// A failure comes with the build that the outpost runs.
    async fn switch_outpost(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        machine: &Machine,
    ) -> Result<(), (String, Fault)> {
        let remote = self.outpost_ssh(machine);
        let connected = remote.ensure_master(ctx).await;
        connected.map_err(|err| (String::new(), Fault::new(UNREACHABLE, err)))?;
        let probe = remote.probe(ctx).await;
        let probe = probe.map_err(|err| (String::new(), ssh_fault(err)))?;
        let own = self.bridge_identity().build;
        if probe.build.as_ref() != Some(&own) || probe.host_missing {
            let failed = |fault| (probed_build(&probe), fault);
            let binaries = self
                .outpost_binaries(ctx, &own, &probe.platform, &mut |_| {})
                .await
                .map_err(|err| failed(Fault::new(NO_BUILD, err)))?;
            let switched = remote.switch(ctx, &binaries, &own, true, None).await;
            switched.map_err(|err| failed(ssh_fault(err)))?;
            pausepoint::at(pausepoints::OUTPOST_UPDATE_SWITCHED).await;
        }
        let back = self.reconnect_outpost_on_home_build(ctx, machine).await;
        back.map_err(|err| (own.to_string(), Fault::new(NOT_BACK, err)))
    }
}

fn left_behind(run: &UpdateRun) -> String {
    let (mut skipped, mut failed, mut not_back) = (Vec::new(), Vec::new(), Vec::new());
    for outpost in run.outposts.iter().filter(|row| is_outpost_row(row)) {
        let told = format!("{}: {}", outpost.name, outpost.detail);
        match outpost.state.as_str() {
            UPDATE_OUTPOST_SKIPPED => skipped.push(outpost.name.clone()),
            UPDATE_OUTPOST_FAILED if outpost.reason == NOT_BACK => not_back.push(told),
            UPDATE_OUTPOST_FAILED => failed.push(told),
            _ => {}
        }
    }
    let mut summary = String::new();
    if !skipped.is_empty() {
        summary += &format!(
            " Skipped {}; use Update outposts when they are back.",
            skipped.join(", ")
        );
    }
    if !failed.is_empty() {
        summary += &format!(" Could not switch {}.", failed.join("; "));
    }
    if !not_back.is_empty() {
        summary += &format!(
            " Switched and not connected again, so the build each runs is unconfirmed: {}.",
            not_back.join("; ")
        );
    }
    summary
}
