//! Replaces the program of a terminal on the terminal's own machine.

use std::sync::Arc;

use attn_git::checkout::{self, Ready};
use attn_harness::Error;
use attn_harness::harness::{RunEnd, RunEndReason, TerminalEvent};
use attn_protocol::{TerminalLaunchMessage, TerminalLaunchResult, TerminalRestartMessage};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, pausepoint};
use attn_terminals::ptybackend::{ExitInfo, SpawnOptions};

use super::terminal_end::TerminalEnds;
use super::terminal_start::with_lifecycle_id;
use crate::daemon::{Daemon, Features, Nothing};
use crate::pausepoints;
use crate::sessions::{decode_agent_launch, reviewer_in_loop};

pub fn register(f: &mut Features) {
    f.commands.machine(false, Daemon::restart_terminal);
    f.commands.machine(false, Daemon::read_terminal_launch);
}

/// Held while the program of a terminal is replaced. The end of the one before means nothing for the session.
struct Replacing {
    d: Arc<Daemon>,
    terminal: String,
    _ends: TerminalEnds,
}

impl Drop for Replacing {
    fn drop(&mut self) {
        self.d.terminals.forget_replaced(&self.terminal);
    }
}

impl Daemon {
    async fn replace_runtime(self: &Arc<Self>, session: &str, terminal: &str) -> Replacing {
        let ends = self.lock_terminal_ends(session).await;
        if let Some(current) = self.backend.runtime_lifecycle(terminal) {
            self.terminals.note_replaced(terminal, current);
        }
        Replacing {
            d: self.clone(),
            terminal: terminal.into(),
            _ends: ends,
        }
    }

    async fn restart_terminal(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: TerminalRestartMessage,
    ) -> Result<Nothing, PartError> {
        let options = self.decode_launch(&m.launch)?;
        let agent = decode_agent_launch(m.agent.as_deref())?;
        let cwd = options.cwd.clone();
        let mut started = false;
        let restarted = async {
            let key = self.shared_checkout_key(&ctx, &cwd).await;
            let _lease = self
                .repositories
                .checkouts
                .acquire_shared(&ctx, key)
                .await?;
            self.require_finished_checkout(&cwd).await?;
            let ready = async |dir: Ready| {
                started = true;
                let mut options = options.clone();
                self.prepare_machine_agent(
                    &ctx,
                    &m.session_id,
                    &dir,
                    &mut options,
                    agent.as_ref(),
                    true,
                )
                .await?;
                Box::pin(self.restart_prepared_terminal(&ctx, &m, options, Ok(()))).await
            };
            checkout::with_ready(&cwd, ready).await
        }
        .await;
        if !started {
            Box::pin(self.restart_prepared_terminal(&ctx, &m, options, restarted)).await?;
            return Ok(Nothing {});
        }
        restarted.map(|()| Nothing {})
    }

    async fn restart_prepared_terminal(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        m: &TerminalRestartMessage,
        options: SpawnOptions,
        ready: Result<(), Error>,
    ) -> Result<(), Error> {
        let mut activated = false;
        let restarted = self
            .replace_program(ctx, m, options, ready, &mut activated)
            .await;
        if !activated {
            self.abort_launch(&m.session_id).await;
        }
        restarted
    }

    async fn replace_program(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        m: &TerminalRestartMessage,
        mut options: SpawnOptions,
        ready: Result<(), Error>,
        activated: &mut bool,
    ) -> Result<(), Error> {
        let (terminal, id) = (&*m.terminal_id, &*m.session_id);
        options.login_shell_env = self.launch_env(ctx).await?;
        options.host_name = m.host_name.clone().unwrap_or_default();
        self.require_launchable_host(ctx).await?;
        if let Some(monitor) = self.session_monitor(id) {
            monitor.fence_input().await;
        }
        let replacing = self.replace_runtime(id, terminal).await;
        options = with_lifecycle_id(options);
        pausepoint::at(pausepoints::TERMINAL_RUNTIME_ENDING).await;
        if let Err(err) = self.backend.kill(ctx, terminal, libc::SIGTERM).await {
            self.logf(&format!(
                "reload: kill returned error for {id} (continuing): {err}"
            ));
        }
        if let Err(err) = self.backend.remove(ctx, terminal).await {
            self.logf(&format!(
                "reload: remove returned error for {id} (continuing): {err}"
            ));
        }
        self.terminal_event(terminal, TerminalEvent::Restarting)
            .await;
        let registry = self.monitor_registry();
        registry.drop_pending_conversations(terminal).await;
        self.sync_monitor_conversation(id).await;
        options.daemon_env = self.run_env(&options.lifecycle_id).await;
        if let Some(monitor) = self.session_monitor(id) {
            monitor.harness_starting(&options.agent).await;
        }
        let ended = ExitInfo {
            id: terminal.into(),
            exit_code: 1,
            lifecycle_id: options.lifecycle_id.clone(),
            ..ExitInfo::default()
        };
        let in_loop = reviewer_in_loop(&options);
        let running = match ready {
            Ok(()) => self.spawn_terminal(ctx, options).await,
            Err(err) => Err(err),
        };
        if let Err(err) = running {
            drop(replacing);
            self.logf(&format!(
                "reload: respawn failed for {id}: {err}; finalizing as exited"
            ));
            self.note_relaunch_failed(id, &err.to_string());
            let d = self.clone();
            self.life.go("handleFailedTerminalRestart", async move {
                d.handle_pty_exit(ended).await;
            });
            return Err(format!("respawn failed for {id}: {err}").into());
        }
        let monitor = self.session_monitor(id);
        let activation = match &monitor {
            Some(monitor) => monitor.activate_launch().await,
            None => Ok(Default::default()),
        };
        let launch = match activation {
            Ok(launch) => launch,
            Err(err) => {
                let lifecycle = ended.lifecycle_id.clone();
                self.terminals.note_replaced(terminal, lifecycle);
                _ = self.backend.kill(ctx, terminal, libc::SIGTERM).await;
                _ = self.backend.remove(ctx, terminal).await;
                drop(replacing);
                self.end_run(id, RunEndReason::ReloadFailed, None, "").await;
                let d = self.clone();
                self.life.go("handleFailedLaunchActivation", async move {
                    d.handle_pty_exit(ended).await;
                });
                return Err(format!("activate the reloaded run for {id}: {err}").into());
            }
        };
        *activated = true;
        let (run, previous) = (launch.activated, launch.previous);
        if !run.id.is_empty() && !previous.id.is_empty() && previous.id != run.id {
            let end = RunEnd {
                session: id.into(),
                terminal: self.primary_terminal(id).await,
                owner: previous.owner,
                run: previous.id,
                reason: RunEndReason::Reloaded,
                exit_code: None,
                signal: String::new(),
            };
            self.run_ended(&*self.session_adapter(id).await, end).await;
        }
        drop(replacing);
        if let Some(monitor) = self.session_monitor(id) {
            monitor.reset_input().await;
            monitor.record_reviewer(in_loop).await;
        }
        Ok(())
    }

    async fn read_terminal_launch(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: TerminalLaunchMessage,
    ) -> Result<TerminalLaunchResult, PartError> {
        let terminal = &*m.terminal_id;
        let mut launch = TerminalLaunchResult {
            lifecycle_id: self.backend.runtime_lifecycle(terminal),
            ..TerminalLaunchResult::default()
        };
        if let Ok(info) = self.backend.session_info(&ctx, terminal).await {
            launch.cols = Some(i64::from(info.cols)).filter(|cols| *cols > 0);
            launch.rows = Some(i64::from(info.rows)).filter(|rows| *rows > 0);
        }
        match self.backend.session_launch_params(terminal).await {
            Err(err) => {
                let read = Some(format!("read launch params: {err}"));
                match err.gone() {
                    true => launch.unrecorded = read,
                    false => launch.read_error = read,
                }
            }
            Ok(params) if !params.recorded => {
                launch.unrecorded =
                    Some("launch params not recorded (pre-reload worker)".to_string());
            }
            Ok(params) => {
                let encoded = serde_json::to_string(&params);
                launch.params =
                    Some(encoded.map_err(|err| format!("encode launch params: {err}"))?);
            }
        }
        Ok(launch)
    }
}
