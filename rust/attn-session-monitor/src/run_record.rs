use std::fmt;
use std::sync::Arc;

use attn_harness::Error;
use attn_rt::BoxFuture;
use attn_terminals::ptybackend::ExitInfo;

use crate::registry::{LaunchGate, Monitor};
use attn_harness::runtime::RunRecord;

/// The launch that a harness goes on with, and the run it replaced.
#[derive(Clone, Debug, Default)]
pub struct ActivatedLaunch {
    /// Empty when no launch waited.
    pub activated: RunRecord,
    pub previous: RunRecord,
}

/// The launch's run could not be saved. The run that was there stays.
#[derive(Debug)]
pub struct LaunchNotRecorded {
    pub previous: RunRecord,
}

impl fmt::Display for LaunchNotRecorded {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str("record the launch's run")
    }
}

impl std::error::Error for LaunchNotRecorded {}

impl Monitor {
    pub async fn begin_run(self: &Arc<Self>, plugin: &str, run: &str, route: &str) -> bool {
        let (previous, view) = {
            let mut locked = self.lock();
            let record = RunRecord {
                owner: plugin.into(),
                id: run.into(),
                route: route.into(),
                note: locked.run_record.note.clone(),
                ..RunRecord::default()
            };
            let previous = std::mem::replace(&mut locked.run_record, record);
            (previous, locked.view())
        };
        if self.publish(view).await {
            return true;
        }
        let view = {
            let mut locked = self.lock();
            if locked.run_record.id == run {
                locked.run_record = previous;
            }
            locked.view()
        };
        self.publish(view).await;
        false
    }

    pub async fn resolve_route(self: &Arc<Self>, plugin: &str, run: &str, route: &str) -> bool {
        let runs = |record: &RunRecord| record.owner == plugin && record.id == run;
        let view = {
            let mut locked = self.lock();
            if !runs(&locked.run_record) || !locked.run_record.route.is_empty() {
                return false;
            }
            locked.run_record.route = route.into();
            locked.view()
        };
        if self.publish(view).await {
            return true;
        }
        let mut locked = self.lock();
        if runs(&locked.run_record) && locked.run_record.route == route {
            locked.run_record.route.clear();
        }
        false
    }

    pub async fn restore_run(self: &Arc<Self>, run: RunRecord) {
        let view = {
            let mut locked = self.lock();
            if !locked.run_record.id.is_empty() {
                return;
            }
            locked.run_record = RunRecord {
                note: std::mem::take(&mut locked.run_record.note),
                path: std::mem::take(&mut locked.run_record.path),
                ..run
            };
            locked.view()
        };
        self.publish(view).await;
    }

    pub async fn end_run(self: &Arc<Self>) -> RunRecord {
        let (ended, view) = {
            let mut locked = self.lock();
            if locked.run_record.id.is_empty() {
                return RunRecord::default();
            }
            let ended = locked.run_record.clone();
            locked.run_record = without_run(&ended);
            (ended, locked.view())
        };
        self.publish(view).await;
        ended
    }

    pub fn run_record(self: &Arc<Self>) -> RunRecord {
        self.lock().run_record.clone()
    }

    pub async fn retire_run(self: &Arc<Self>, run: &str) -> bool {
        let view = {
            let mut locked = self.lock();
            if run.is_empty() || locked.run_record.id != run {
                return false;
            }
            locked.run_record = without_run(&locked.run_record);
            locked.view()
        };
        self.publish(view).await;
        true
    }

    pub async fn report_run_note(
        self: &Arc<Self>,
        run: &str,
        sequence: u64,
        metadata: &str,
    ) -> bool {
        let view = {
            let mut locked = self.lock();
            let record = &mut locked.run_record;
            if run.is_empty() || record.id != run || sequence <= record.sequence {
                return false;
            }
            record.sequence = sequence;
            record.note = metadata.trim().into();
            locked.view()
        };
        self.publish(view).await
    }

    pub async fn report_run_path(self: &Arc<Self>, run: &str, path: &str) -> bool {
        let view = {
            let mut locked = self.lock();
            if run.is_empty() || locked.run_record.id != run {
                return false;
            }
            locked.run_record.path = path.into();
            locked.view()
        };
        self.publish(view).await
    }

    pub fn begin_launch(self: &Arc<Self>, owner: &str, run: &str, route: &str) {
        self.lock().launch_gate = Some(LaunchGate {
            owner: owner.into(),
            run: run.into(),
            route: route.into(),
            replays: Vec::new(),
            exit: None,
        });
    }

    pub async fn activate_launch(self: &Arc<Self>) -> Result<ActivatedLaunch, Error> {
        let (activated, previous) = {
            let locked = self.lock();
            let record = locked.launch_gate.as_ref().map(|gate| RunRecord {
                owner: gate.owner.clone(),
                id: gate.run.clone(),
                route: gate.route.clone(),
                ..RunRecord::default()
            });
            (record, locked.run_record.clone())
        };
        let Some(activated) = activated else {
            return Ok(ActivatedLaunch {
                previous,
                ..ActivatedLaunch::default()
            });
        };
        let RunRecord {
            owner, id, route, ..
        } = &activated;
        if !self.begin_run(owner, id, route).await {
            return Err(LaunchNotRecorded { previous }.into());
        }
        Ok(ActivatedLaunch {
            activated,
            previous,
        })
    }

    /// Runs `while_queued` under the monitor's lock, so it asks no monitor anything.
    pub fn queue_during_launch(
        self: &Arc<Self>,
        plugin: &str,
        run: &str,
        replay: BoxFuture<()>,
        while_queued: impl FnOnce(),
    ) -> bool {
        let mut locked = self.lock();
        let launch = locked.launch_gate.as_mut();
        let Some(launch) = launch.filter(|launch| launch.owner == plugin && launch.run == run)
        else {
            return false;
        };
        launch.replays.push(replay);
        while_queued();
        true
    }

    /// Runs `while_queued` under the monitor's lock, so it asks no monitor anything.
    pub fn queue_exit_during_launch(
        self: &Arc<Self>,
        info: ExitInfo,
        while_queued: impl FnOnce(),
    ) -> bool {
        let mut locked = self.lock();
        let launch = locked.launch_gate.as_mut();
        let exited = |launch: &&mut LaunchGate| {
            !info.lifecycle_id.is_empty() && launch.run == info.lifecycle_id
        };
        let Some(launch) = launch.filter(exited) else {
            return false;
        };
        launch.exit = Some(info);
        while_queued();
        true
    }

    pub fn superseded_exit_during_launch(self: &Arc<Self>, info: &ExitInfo) -> bool {
        let locked = self.lock();
        let launch = locked.launch_gate.as_ref();
        let other = |launch: &LaunchGate| launch.run != info.lifecycle_id;
        !info.lifecycle_id.is_empty() && launch.is_some_and(other)
    }

    /// Replays what the launch held back, and answers with the exit it held back, if any.
    pub async fn finish_launch(self: &Arc<Self>, run: &str) -> Option<ExitInfo> {
        loop {
            let replays = {
                let mut locked = self.lock();
                let launch = locked.launch_gate.as_mut();
                let launch = launch.filter(|launch| launch.run == run)?;
                let replays = std::mem::take(&mut launch.replays);
                if replays.is_empty() {
                    return locked.launch_gate.take()?.exit;
                }
                replays
            };
            for replay in replays {
                replay.await;
            }
        }
    }

    /// The plugin and the run of the launch that it ended.
    pub fn abort_launch(self: &Arc<Self>) -> Option<(String, String)> {
        let launch = self.lock().launch_gate.take()?;
        Some((launch.owner, launch.run))
    }
}

fn without_run(record: &RunRecord) -> RunRecord {
    RunRecord {
        note: record.note.clone(),
        path: record.path.clone(),
        ..RunRecord::default()
    }
}
