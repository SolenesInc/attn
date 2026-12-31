//! The part of a launch that starts the terminal on the session's machine.

use std::sync::Arc;

use attn_foundation::config;
use attn_foundation::launchenv::merge_environment;
use attn_git::checkout;
use attn_git::checkout::{LocalPath, Ready};
use attn_harness::Error;
use attn_harness::harness::{Ending, Lifetime, environ};
use attn_machine::login_shell::user_login_shell;
use attn_protocol::{
    ChatStartMessage, CopyRow, Session, TerminalShellMessage, TerminalShellResult,
    TerminalStartMessage,
};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, files, pausepoint};
use attn_session_monitor::agent_launch::{AgentLaunch, decode_agent_launch};
use attn_terminals::pty;
use attn_terminals::ptybackend::SpawnOptions;

use crate::prelude::*;
use attnd_base::daemon::route::Nothing;
use attnd_base::pausepoints;
use attnd_base::terminals::terminal_start::{MachineLaunch, with_lifecycle_id};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.commands.machine(false, Daemon::terminal_start);
    f.commands.machine(false, Daemon::chat_start);
    f.commands.machine(true, Daemon::login_shell);
}

fn apply_branch_info(session: &mut Session, info: attn_git::git::BranchInfo) {
    let named = |name: String, field: &mut Option<String>| {
        if !name.is_empty() {
            *field = Some(name);
        }
    };
    named(info.branch, &mut session.branch);
    named(info.main_repo, &mut session.main_repo);
    named(info.repository, &mut session.repository);
    named(info.origin, &mut session.repository_origin);
    if info.is_worktree {
        session.is_worktree = Some(true);
    }
}

#[methods]
impl Daemon {
    pub fn decode_launch(&self, launch: &str) -> Result<SpawnOptions, Error> {
        let decoded: SpawnOptions =
            serde_json::from_str(launch).map_err(|err| format!("decode terminal launch: {err}"))?;
        Ok(SpawnOptions {
            theme: self.terminals.theme(),
            ..decoded
        })
    }

    async fn terminal_start(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: TerminalStartMessage,
    ) -> Result<Nothing, PartError> {
        let start = MachineLaunch {
            launch: m.launch,
            agent: m.agent,
            host_name: m.host_name,
            copy: m.copy,
        };
        self.start_on_machine(&ctx, m.session, m.terminal_id.as_str(), start)
            .await?;
        Ok(Nothing {})
    }

    async fn chat_start(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatStartMessage,
    ) -> Result<Nothing, PartError> {
        let start = MachineLaunch {
            launch: m.launch,
            agent: m.agent,
            host_name: m.host_name,
            copy: m.copy,
        };
        self.start_on_machine(&ctx, m.session, "", start).await?;
        Ok(Nothing {})
    }

    async fn login_shell(
        self: Arc<Self>,
        ctx: CancelCtx,
        _: TerminalShellMessage,
    ) -> Result<TerminalShellResult, PartError> {
        let login_env = self.login_env.latest(&ctx).await;
        if let Some(err) = ctx.err() {
            return Err(format!("stopped waiting for the login environment: {err}").into());
        }
        let env = merge_environment(&environ(), &login_env);
        Ok(files::run(move |fs| {
            let shell = user_login_shell(fs);
            TerminalShellResult {
                integration_expected: pty::shell_integration_expected(fs, &shell, &env),
                shell,
                home: config::user_home_dir().unwrap_or_default(),
            }
        })
        .await)
    }

    /// Starts the session's terminal, or its chat when the terminal is empty. A launch that fails before it reached the
    /// harness is ended here.
    pub async fn start_on_machine(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: Session,
        terminal: &str,
        start: MachineLaunch,
    ) -> Result<(), Error> {
        pausepoint::at(pausepoints::TERMINAL_STARTING).await;
        let options = self.decode_launch(&start.launch)?;
        let agent = decode_agent_launch(start.agent.as_deref())?;
        let id = session.id.clone();
        let cwd = options.cwd.clone();
        let mut started = false;
        let launched = async {
            let checkouts = &self.repositories.checkouts;
            let key = self.shared_checkout_key(ctx, &cwd).await;
            let _lease = checkouts.acquire_shared(ctx, key).await?;
            if !terminal.is_empty() || !cwd.is_empty() {
                self.require_finished_checkout(&cwd).await?;
            }
            let ready = async |dir: Ready| {
                started = true;
                let starting = self
                    .start_ready_on_machine(ctx, session, terminal, start, options, agent, &dir);
                Box::pin(starting).await
            };
            match terminal.is_empty() {
                #[expect(clippy::disallowed_methods, reason = "a chat's harness owns its folder, and one with a live agent never uses it")]
                true => ready(Ready::chat(&cwd)).await,
                false => checkout::with_ready(&cwd, ready).await,
            }
        }
        .await;
        if !started {
            self.abort_launch(id.as_str()).await;
        }
        launched
    }

    #[expect(clippy::too_many_arguments, reason = "each is one part of the launch")]
    async fn start_ready_on_machine(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        mut session: Session,
        terminal: &str,
        start: MachineLaunch,
        mut options: SpawnOptions,
        agent: Option<AgentLaunch>,
        dir: &Ready,
    ) -> Result<(), Error> {
        options.cwd = dir.path().into();
        options.login_shell_env = self.launch_env(ctx).await?;
        let started_at = self.clock.wall();
        let bound_before = !terminal.is_empty() && self.terminals.showing(terminal).is_some();
        let copied = match start.copy.filter(|copy| !copy.is_empty()) {
            Some(copy) => {
                let added = agent.as_ref().is_some_and(|agent| agent.added_terminal);
                self.take_launch_copy(session.id.as_str(), copy, added)
                    .await?;
                true
            }
            None => false,
        };
        pausepoint::at(pausepoints::TERMINAL_COPY_APPLIED).await;
        options.host_name = start.host_name.unwrap_or_default();
        options.id = terminal.into();
        if !terminal.is_empty() {
            self.expect_terminal(terminal, session.id.as_str()).await;
        }
        let agent = agent.as_ref();
        let launched = self
            .start_expected(ctx, &mut session, terminal, options.clone(), agent, dir)
            .await;
        if let Some(agent) = agent
            && agent.previous_lifetime == Some(Lifetime::InServer)
            && agent.lifetime != Some(Lifetime::InServer)
        {
            let (d, name, profile) = (self.clone(), options.agent, agent.profile.clone());
            self.life.go("linkReleasedAfterLaunch", async move {
                d.harness_released(&name, &profile).await;
            });
        }
        if launched.is_err() && !terminal.is_empty() {
            self.terminals.unexpect(terminal);
            if copied
                && !bound_before
                && let Err(err) = self.store.remove_terminal_tile(terminal, "").await
            {
                self.logf(&format!(
                    "unbind terminal {terminal} after its launch failed: {err}"
                ));
            }
            self.kick_monitor_terminals();
        }
        if launched.is_ok() && copied {
            self.clear_exit_screen_before(session.id.as_str(), started_at)
                .await;
        }
        launched
    }

    /// What the home sends with a launch is the session as this machine is to keep it.
    async fn take_launch_copy(
        self: &Arc<Self>,
        session: &str,
        copy: Vec<CopyRow>,
        adds_terminal: bool,
    ) -> Result<(), Error> {
        let home = self.home_bridge().ok_or("home bridge is not connected")?;
        let launching = if adds_terminal { "" } else { session };
        self.apply_outpost_copy(home.ctx(), &home.peer().home_id, copy, launching)
            .await?;
        if !adds_terminal {
            self.forget_monitor(session).await;
        }
        Ok(())
    }

    async fn start_expected(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &mut Session,
        terminal: &str,
        mut options: SpawnOptions,
        agent: Option<&AgentLaunch>,
        dir: &Ready,
    ) -> Result<(), Error> {
        let dir_here = LocalPath::saved_here(
            &session.directory,
            "start_on_machine runs on the session's machine",
        );
        if let Ok(info) = self.branch_at_launch(ctx, dir_here.as_str()).await {
            apply_branch_info(session, info);
        }
        self.seed_agent_monitor(session, &options, agent).await;
        let id = session.id.as_str();
        self.prepare_machine_agent(ctx, id, dir, &mut options, agent, false)
            .await?;
        pausepoint::at(pausepoints::AGENT_LAUNCH_ACTIVATING).await;
        let monitor = self.session_monitor(id);
        let activated = match &monitor {
            Some(monitor) => monitor.activate_launch().await,
            None => Ok(Default::default()),
        };
        let run = match activated {
            Ok(launch) => launch.activated.id,
            Err(err) => {
                self.abort_launch(id).await;
                if let Some(agent) = agent.filter(|_| terminal.is_empty())
                    && (agent.fresh_cost
                        || self
                            .store
                            .across_profiles(
                                "checks whether an aborted launch still has an open session",
                            )
                            .session(id)
                            .await
                            .is_none())
                {
                    let ending = Ending {
                        session: attn_protocol::SessionID::new(id),
                        profile: agent.profile.clone(),
                        released: String::new(),
                        keeps_log: !agent.fresh_cost,
                    };
                    let adapter = self.harnesses().adapter_of(&options.agent, agent.kind);
                    adapter.end(self.life.ctx(), ending).await;
                }
                return Err(err);
            }
        };
        let running = match agent {
            _ if terminal.is_empty() => Ok(()),
            Some(agent) if agent.added_terminal => {
                self.start_terminal_runtime(ctx, dir, options).await
            }
            _ => self.spawn_session_runtime(ctx, id, dir, options).await,
        };
        if let Err(err) = running {
            if let Some(monitor) = &monitor {
                monitor.forget_initial_prompt();
                if !run.is_empty() {
                    monitor.end_run().await;
                }
            }
            self.abort_launch(id).await;
            return Err(err);
        }
        self.agent_started(id, agent).await;
        if !terminal.is_empty() {
            self.monitors.index.views_changed.send_replace(());
        }
        if terminal.is_empty()
            && let Some(monitor) = &monitor
        {
            monitor.finish_launch(&run).await;
        }
        Ok(())
    }

    pub async fn spawn_session_runtime(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        dir: &Ready,
        options: SpawnOptions,
    ) -> Result<(), Error> {
        self.start_terminal_runtime(ctx, dir, options).await?;
        if let Some(monitor) = self.session_monitor(session) {
            monitor.reset_input().await;
        }
        Ok(())
    }

    pub async fn start_terminal_runtime(
        &self,
        ctx: &CancelCtx,
        dir: &Ready,
        options: SpawnOptions,
    ) -> Result<(), Error> {
        let mut options = with_lifecycle_id(options);
        options.daemon_env = self.run_env(&options.lifecycle_id).await;
        self.spawn_terminal(ctx, dir, options).await
    }

    /// Lets reports of the terminal find its session before the store has it.
    pub async fn expect_terminal(self: &Arc<Self>, terminal: &str, session: &str) {
        if self.terminals.showing(terminal).is_none() {
            let copied = self.copied_session(session).await;
            self.terminals.expect(terminal, session, copied);
            self.kick_monitor_terminals();
        }
    }
}
