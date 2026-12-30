//! Runs that carry out shell lines themselves, with no agent, session or seed.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use attn_asks::automation::{CommandSpec, WorkRequest};
use attn_foundation::command::{HandlerError, refuse};
use attn_machine::unattended_command::{
    CommandEnd, OUTPUT_KEPT, UnattendedCommand, note_in_output, read_output, run_unattended,
};
use attn_rt::files;
use attn_store::{
    AUTOMATION_CANCEL_REASON_DEFINITION_DELETED, AUTOMATION_CANCEL_REASON_DEFINITION_DISABLED,
    AUTOMATION_CANCEL_REASON_HOME_MOVED, AUTOMATION_CANCEL_REASON_STOPPED,
    AUTOMATION_RUN_STATE_CANCELLED, AUTOMATION_RUN_STATE_DELIVERED, AUTOMATION_RUN_STATE_FAILED,
    AutomationCommandEnd, AutomationRun,
};

use crate::automations_broadcast::automation_changed;
use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::crew::{RunningCommand, StoppedFor};
use attnd_state::daemon::{Daemon, STOPPING};

const OUTPUT_FILE: &str = ".output";

const SAVE_AGAIN: Duration = Duration::from_secs(60);

const INTERRUPTED: &str = "attn quit or restarted while the command ran, so it was ended; it is not started again, and part of its work may be done";

/// What ended a command, before it is known what the run says about it.
pub enum Ending {
    Command(Result<CommandEnd, String>),
    AttnQuits,
}

#[derive(Clone)]
pub struct Told {
    end: AutomationCommandEnd,
    /// The line that attn adds to the output.
    note: Option<String>,
}

fn failed(error: impl Into<String>, exit_code: Option<i64>) -> AutomationCommandEnd {
    AutomationCommandEnd {
        state: AUTOMATION_RUN_STATE_FAILED,
        cancel_reason: "",
        error: error.into(),
        exit_code,
    }
}

fn cancelled(cancel_reason: &'static str) -> AutomationCommandEnd {
    AutomationCommandEnd {
        state: AUTOMATION_RUN_STATE_CANCELLED,
        cancel_reason,
        error: String::new(),
        exit_code: None,
    }
}

impl Ending {
    fn told(self, stopped: Option<StoppedFor>, command: &CommandSpec) -> Told {
        let ended = match self {
            Ending::AttnQuits => return Told::noted(failed(INTERRUPTED, None)),
            Ending::Command(ended) => ended,
        };
        match ended {
            Err(err) => Told::noted(failed(format!("the command did not run: {err}"), None)),
            Ok(CommandEnd::Exited(0)) => Told {
                end: AutomationCommandEnd {
                    state: AUTOMATION_RUN_STATE_DELIVERED,
                    exit_code: Some(0),
                    ..failed("", None)
                },
                note: None,
            },
            Ok(CommandEnd::Exited(code)) => Told {
                note: Some(format!(
                    "exit {code}. The command has no terminal and no input, so a question that it asks, such as for a password, gets no answer"
                )),
                end: failed(format!("exit {code}"), Some(code.into())),
            },
            Ok(CommandEnd::Signalled(signal)) => {
                Told::noted(failed(format!("ended by signal {signal}"), None))
            }
            Ok(CommandEnd::TimedOut) => Told::noted(failed(
                format!("ended at its time limit of {}", command.time_limit),
                None,
            )),
            Ok(CommandEnd::Stopped) => match stopped {
                Some(StoppedFor::HomeMove) => Told::noted(failed(
                    "ended because the home moved to another machine",
                    None,
                )),
                Some(StoppedFor::Removal) => Told {
                    end: cancelled(AUTOMATION_CANCEL_REASON_DEFINITION_DELETED),
                    note: Some("ended because the automation was deleted".into()),
                },
                Some(StoppedFor::Request) | None => Told {
                    end: cancelled(AUTOMATION_CANCEL_REASON_STOPPED),
                    note: Some("stopped on request".into()),
                },
            },
        }
    }
}

impl Told {
    fn noted(end: AutomationCommandEnd) -> Told {
        let note = Some(end.error.clone());
        Told { end, note }
    }
}

#[methods]
impl Daemon {
    /// Starts the command of a run and leaves it running. A run whose command started before and does not run any more was
    /// cut off, and it is not started a second time. The caller holds the automations.
    pub(super) async fn start_command_run(
        self: &Arc<Self>,
        run: &AutomationRun,
        request: &WorkRequest,
        command: &CommandSpec,
    ) -> Result<(), HandlerError> {
        if self.crew.commands.lock().contains_key(&run.id) {
            return Ok(());
        }
        if run.launched_at.is_some() {
            let told = Ending::AttnQuits.told(None, command);
            return self.end_command_run(run, told).await;
        }
        let limit = command.limit()?;
        let now = self.clock.wall();
        self.store.set_automation_run_launched(&run.id, now).await?;
        let running = Arc::new(RunningCommand {
            profile: run.profile_id.clone(),
            ..RunningCommand::default()
        });
        let commands = &self.crew.commands;
        commands.lock().insert(run.id.clone(), running.clone());
        let (d, claimed, command) = (self.clone(), run.clone(), command.clone());
        let dir = request.location.path.clone();
        let started = self.life.go("automationCommand", async move {
            let ending = d
                .carry_out(&claimed.id, &command, dir, limit, &running)
                .await;
            let stopped = running.stopped_for.get().copied();
            d.settle_command_run(&claimed, ending.told(stopped, &command), &running)
                .await;
        });
        if !started {
            self.crew.commands.lock().remove(&run.id);
            return Err(STOPPING.into());
        }
        Ok(())
    }

    async fn carry_out(
        &self,
        run: &str,
        command: &CommandSpec,
        dir: String,
        limit: Duration,
        running: &RunningCommand,
    ) -> Ending {
        let life = self.life.ctx();
        let carried_out = async {
            let env = self.login_env.latest(life).await;
            let command = UnattendedCommand {
                dir,
                env: Some(env).filter(|env| !env.is_empty()),
                run: command.run.clone(),
                limit,
                output: self.command_output_path(run),
            };
            run_unattended(&self.clock, &running.stop, command).await
        };
        tokio::select! {
            ended = carried_out => Ending::Command(ended),
            _ = life.done() => Ending::AttnQuits,
        }
    }

    /// Saves how the command ended, and tries again while the store refuses it, so that no run works forever.
    async fn settle_command_run(&self, run: &AutomationRun, told: Told, running: &RunningCommand) {
        if let Some(note) = &told.note {
            let (path, note) = (self.command_output_path(&run.id), note.clone());
            if let Err(err) = files::run(move |fs| note_in_output(fs, &path, &note)).await {
                self.logf(&format!("automation run {} note output: {err}", run.id));
            }
        }
        let told = Told { note: None, ..told };
        loop {
            let saved = self.end_command_run(run, told.clone()).await;
            running.ended.cancel();
            let Err(err) = saved else {
                break;
            };
            self.logf(&format!("automation run {} save its end: {err}", run.id));
            let mut again = self.clock.new_timer("automation-command-save", SAVE_AGAIN);
            tokio::select! {
                _ = again.fired() => {}
                _ = self.life.done().cancelled() => return,
            }
        }
        self.crew.commands.lock().remove(&run.id);
    }

    async fn end_command_run(&self, run: &AutomationRun, told: Told) -> Result<(), HandlerError> {
        let facts = automation_changed(run.definition_id);
        let ended =
            self.store
                .end_automation_command_run(&run.id, told.end, self.clock.wall(), facts);
        ended.await?;
        self.announce_committed().await;
        Ok(())
    }

    /// Ends the command of a run with all it started, and answers once it has ended. False when it runs no command.
    pub(super) async fn stop_command_run(&self, run: &str, stopped_for: StoppedFor) -> bool {
        let running = self.crew.commands.lock().get(run).cloned();
        let Some(running) = running else {
            return false;
        };
        let _ = running.stopped_for.set(stopped_for);
        running.stop.cancel();
        running.ended.cancelled().await;
        true
    }

    /// Whether the run carries out a command, which was ended when `reason` ends one. A command whose automation is turned
    /// off goes on.
    pub(super) async fn cancel_command_run(&self, run: &str, reason: &str) -> bool {
        let stopped_for = match reason {
            AUTOMATION_CANCEL_REASON_DEFINITION_DISABLED => {
                return self.crew.commands.lock().contains_key(run);
            }
            AUTOMATION_CANCEL_REASON_HOME_MOVED => StoppedFor::HomeMove,
            _ => StoppedFor::Removal,
        };
        self.stop_command_run(run, stopped_for).await
    }

    /// Ends the command that the automation runs now, and answers with its run.
    pub(super) async fn automation_stop(
        &self,
        scope: &str,
        id: i64,
    ) -> Result<AutomationRun, HandlerError> {
        let store = self.store.for_profile(scope);
        let runs = store.automation_runs_with_occurrence_keys(id, 1).await?;
        if let Some(newest) = runs.first().map(|newest| &newest.run)
            && self.stop_command_run(&newest.id, StoppedFor::Request).await
        {
            let ended = store.automation_run(&newest.id).await?;
            return ended.ok_or_else(|| "automation run missing".into());
        }
        Err(refuse(
            "not_running",
            format!("automation {id} runs no command now"),
        )
        .into())
    }

    /// A run and what its command printed. An empty `run` is the newest one.
    pub(super) async fn automation_output(
        &self,
        scope: &str,
        id: i64,
        run: &str,
    ) -> Result<(AutomationRun, String), HandlerError> {
        let store = self.store.for_profile(scope);
        let found = match run {
            "" => {
                let mut runs = store.automation_runs_with_occurrence_keys(id, 1).await?;
                runs.pop().map(|newest| newest.run)
            }
            run => store.automation_run(run).await?,
        };
        let found = found.filter(|run| run.definition_id == id);
        let none = || refuse("no_output", format!("automation {id} has no such run"));
        let found = found.ok_or_else(none)?;
        let path = self.command_output_path(&found.id);
        let read = files::run(move |fs| read_output(fs, &path, OUTPUT_KEPT)).await;
        let printed = read.map_err(|err| format!("read the output of run {}: {err}", found.id))?;
        Ok((found, printed.unwrap_or_default()))
    }

    /// Ends the commands of a profile that is deleted and removes what they printed.
    pub async fn end_commands_of_profile(&self, profile: &str) {
        let of_profile = |(run, command): (&String, &Arc<RunningCommand>)| {
            (command.profile == profile).then(|| run.clone())
        };
        let runs: Vec<String> = {
            let commands = self.crew.commands.lock();
            commands.iter().filter_map(of_profile).collect()
        };
        for run in runs {
            self.stop_command_run(&run, StoppedFor::Removal).await;
        }
        if let Err(err) = self.remove_outputs_without_run().await {
            self.logf(&format!(
                "remove command outputs of profile {profile}: {err}"
            ));
        }
    }

    pub(super) fn command_output_path(&self, run: &str) -> PathBuf {
        let kept = self.data_root.join("automation").join("runs");
        kept.join(format!("{run}{OUTPUT_FILE}"))
    }

    /// Removes the outputs of runs that are gone, such as those of a deleted profile.
    pub(super) async fn remove_outputs_without_run(&self) -> Result<(), HandlerError> {
        let kept = self.data_root.join("automation").join("runs");
        let listed = files::run(move |fs| fs.list(kept).unwrap_or_default()).await;
        for path in listed {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let Some(run) = name.strip_suffix(OUTPUT_FILE) else {
                continue;
            };
            if self
                .store
                .across_profiles("gc orphaned command outputs across profiles")
                .automation_run(run)
                .await?
                .is_none()
            {
                files::run(move |fs| fs.remove_file(path)).await?;
            }
        }
        Ok(())
    }
}
