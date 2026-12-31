//! Replaces the program of a terminal on the terminal's own machine.

use std::sync::Arc;

use attn_git::checkout;
use attn_git::checkout::Ready;
use attn_harness::Error;
use attn_harness::harness::{RunEnd, RunEndReason, TerminalEvent};
use attn_protocol::{TerminalLaunchMessage, TerminalLaunchResult, TerminalRestartMessage};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, pausepoint};
use attn_session_monitor::agent_launch::decode_agent_launch;
use attn_terminals::ptybackend::{ExitInfo, SpawnOptions};

use crate::prelude::*;
use attnd_api::terminals::terminal_end::TerminalEnds;
use attnd_base::daemon::route::Nothing;
use attnd_base::pausepoints;
use attnd_base::sessions::agent_machine::reviewer_in_loop;
use attnd_base::terminals::terminal_start::with_lifecycle_id;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.commands.machine(false, Daemon::restart_terminal);
    f.commands.machine(true, Daemon::read_terminal_launch);
}

/// Held while the program of a terminal is replaced. The end of the one before means nothing for the session.
pub struct Replacing {
    d: Arc<Daemon>,
    terminal: String,
    _ends: TerminalEnds,
}

impl Drop for Replacing {
    fn drop(&mut self) {
        self.d.terminals.forget_replaced(&self.terminal);
    }
}

/// A program that did not take the place of the one before.
struct Failed {
    ended: ExitInfo,
    /// Whether it ran before it failed.
    spawned: bool,
}

#[methods]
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
                    m.session_id.as_str(),
                    &dir,
                    &mut options,
                    agent.as_ref(),
                    true,
                )
                .await?;
                Box::pin(self.restart_prepared_terminal(&ctx, &m, options, Ok(dir))).await
            };
            checkout::with_ready(&cwd, ready).await
        }
        .await;
        match restarted {
            Err(unready) if !started => {
                self.restart_prepared_terminal(&ctx, &m, options, Err(unready))
                    .await?
            }
            restarted => restarted?,
        }
        Ok(Nothing {})
    }

    /// An error for `dir` is why the folder cannot take the program. The one before ends then, and none takes its place.
    async fn restart_prepared_terminal(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        m: &TerminalRestartMessage,
        options: SpawnOptions,
        dir: Result<Ready, Error>,
    ) -> Result<(), Error> {
        let mut activated = false;
        let mut failed = None;
        let restarted = self
            .replace_program(ctx, m, options, dir, &mut activated, &mut failed)
            .await;
        if !activated {
            self.abort_launch(m.session_id.as_str()).await;
        }
        if let Some(failed) = failed {
            if failed.spawned {
                self.end_run(m.session_id.as_str(), RunEndReason::ReloadFailed, None, "")
                    .await;
            }
            let d = self.clone();
            self.life.go("handleFailedTerminalRestart", async move {
                d.handle_pty_exit(failed.ended).await;
            });
        }
        restarted
    }

    async fn replace_program(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        m: &TerminalRestartMessage,
        mut options: SpawnOptions,
        dir: Result<Ready, Error>,
        activated: &mut bool,
        failed: &mut Option<Failed>,
    ) -> Result<(), Error> {
        let (terminal, id) = (m.terminal_id.as_str(), m.session_id.as_str());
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
        let spawned = match dir {
            Err(unready) => Err(unready),
            Ok(dir) => self.spawn_terminal(ctx, &dir, options).await,
        };
        if let Err(err) = spawned {
            drop(replacing);
            self.logf(&format!(
                "reload: respawn failed for {id}: {err}; finalizing as exited"
            ));
            self.note_relaunch_failed(id, &err.to_string());
            *failed = Some(Failed {
                ended,
                spawned: false,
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
                *failed = Some(Failed {
                    ended,
                    spawned: true,
                });
                return Err(format!("activate the reloaded run for {id}: {err}").into());
            }
        };
        *activated = true;
        let (run, previous) = (launch.activated, launch.previous);
        if !run.id.is_empty() && !previous.id.is_empty() && previous.id != run.id {
            let end = RunEnd {
                session: attn_protocol::SessionID::new(id),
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
        let terminal = m.terminal_id.as_str();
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
