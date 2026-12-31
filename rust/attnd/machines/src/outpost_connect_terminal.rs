//! The terminal in which a person answers what ssh asks before an outpost can be dialed.

use std::collections::HashMap;
use std::sync::Arc;

use attn_foundation::launchenv::look_path;
use attn_foundation::protocol::RefusedError;
use attn_foundation::who::Actor;
use attn_harness::Error;
use attn_protocol::go_values::REFUSAL_WRONG_STATE;
use attn_protocol::{ConnectOutpostInTerminalMessage, ProfileID, SessionID, SpawnSessionMessage};
use attn_rt::files;
use attn_rt::golang::quote;
use attn_rt::receive::{Beside, From, Recovery, Rules, everyone};
use attn_session_monitor::Exit;
use attn_store::{Machine, SessionClose, StoreError, TerminalCommand};
use uuid::Uuid;

use crate::prelude::*;
use crate::reverse_bridge::refuse_reverse;
use attnd_base::daemon::ephemeral_fact::EphemeralFact;
use attnd_base::daemon::profile_action::ProfileActionOutcome;
use attnd_base::sessions::session_profile::{LaunchPlacement, Placed};
use attnd_base::sessions::spawn_pipeline::SpawnPolicy;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;
use attnd_state::daemon::websocket::WsClient;

const CUT: i32 = -1;

const SHELL: &str = "shell";

const AT_ITS_HOME: &str =
    "this machine is an outpost; connect to an outpost in a terminal at its home";

/// An outpost that a person may connect to in a terminal.
pub struct Target {
    row: Machine,
    /// The terminal in which somebody connects already.
    command: Option<SessionID>,
    /// Whether ssh refused in a way that a person can answer.
    connectable: bool,
}

fn store_error(err: Error) -> StoreError {
    match err.downcast::<StoreError>() {
        Ok(err) => *err,
        Err(err) => err.to_string().into(),
    }
}

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::handle_connect_outpost_in_terminal,
        Beside,
        everyone("outpost setup terminal is home-wide"),
        Recovery::Refused,
        Rules::default(),
    );
    f.step(Step::ReconcileOutpostCommandTerminals, |d, _| async move {
        d.reconcile_outpost_command_terminals().await;
        Ok(())
    });
}

#[methods]
impl Daemon {
    async fn handle_connect_outpost_in_terminal(
        self: Arc<Self>,
        from: From<Self>,
        m: ConnectOutpostInTerminalMessage,
    ) {
        let client = &from.client;
        self.run_profile_action(client, &m.cmd, &m.request_id, async {
            let placed = self.connect_outpost_in_terminal(client, &m.id).await;
            let placed = placed.map_err(store_error)?;
            let store = self.client_store(client);
            Ok(ProfileActionOutcome {
                desktops: vec![store.get_desktop(&placed.desktop_id).await?],
                pane_id: placed.pane_id,
                arranges: true,
                ..ProfileActionOutcome::default()
            })
        })
        .await;
    }

    async fn connect_outpost_in_terminal(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        id: &str,
    ) -> Result<Placed, Error> {
        let _action = self.machines.outposts.actions.lock().await;
        let target = self.outpost_command_target(id).await?;
        if target.row.reverse() {
            return Err(refuse_reverse(&target.row, "open ssh to").into());
        }
        if let Some(command) = &target.command {
            return self.show_outpost_command(client, command.as_str()).await;
        }
        let message = SpawnSessionMessage {
            id: SessionID::new(Uuid::new_v4().to_string()),
            profile_id: ProfileID::new(client.selected_profile()),
            agent: SHELL.into(),
            label: Some(format!("Connect to {}", target.row.name)),
            cwd: "~".into(),
            cols: 80,
            rows: 24,
            ..SpawnSessionMessage::default()
        };
        let policy = SpawnPolicy {
            user_started: true,
            launch_placement: Some(LaunchPlacement::vertical()),
            ..SpawnPolicy::default()
        };
        self.launch_outpost_command(&target, message, policy).await
    }

    /// Brings the client to the terminal in which somebody connects already.
    async fn show_outpost_command(
        &self,
        client: &WsClient,
        session: &str,
    ) -> Result<Placed, Error> {
        let store = self.client_store(client);
        if store.session(session).await.is_none() {
            let elsewhere =
                "this outpost already has a connection terminal open in another profile";
            return Err(elsewhere.into());
        }
        let placement = store.session_placement(session).await?;
        let placement = placement.ok_or("connection terminal has no tile")?;
        let (desktop, pane) = (&placement.desktop_id, &placement.pane_id);
        store.set_current_desktop(desktop).await?;
        store.set_active_tile(desktop, pane).await?;
        self.publish_arrangement_changed(&client.selected_profile())
            .await;
        Ok(Placed {
            session: session.into(),
            desktop_id: placement.desktop_id,
            pane_id: placement.pane_id,
            ..Placed::default()
        })
    }

    /// Runs ssh again in the connection terminal that ran it before.
    pub async fn retry_outpost_command(
        self: &Arc<Self>,
        message: SpawnSessionMessage,
        policy: SpawnPolicy,
    ) -> Result<(), Error> {
        let _action = self.machines.outposts.actions.lock().await;
        let outpost = policy.command.as_ref().map(|command| &*command.outpost_id);
        let target = self.outpost_command_target(outpost.unwrap_or_default());
        let target = target.await?;
        match &target.command {
            Some(command) if *command == message.id => {
                Err("ssh in this terminal is still finishing; try again in a moment".into())
            }
            Some(_) => Err(format!(
                "outpost {} already has another connection terminal open; answer ssh there",
                target.row.name
            )
            .into()),
            None => self
                .launch_outpost_command(&target, message, policy)
                .await
                .map(drop),
        }
    }

    async fn outpost_command_target(&self, id: &str) -> Result<Target, Error> {
        if !self.role.active() {
            return Err(match self.role.idle_reason() {
                Some(idle) => RefusedError::new(REFUSAL_WRONG_STATE, idle).into(),
                None => AT_ITS_HOME.into(),
            });
        }
        let row = self.known_machine(id).await?;
        let dial = self.machines.outposts.dial(id).map(|dial| dial.view());
        Ok(Target {
            row,
            connectable: dial.as_ref().is_some_and(|dial| dial.connectable),
            command: dial.and_then(|dial| dial.command),
        })
    }

    /// Starts ssh in a terminal, between two dials: the next one waits for the terminal to end.
    async fn launch_outpost_command(
        self: &Arc<Self>,
        target: &Target,
        message: SpawnSessionMessage,
        mut policy: SpawnPolicy,
    ) -> Result<Placed, Error> {
        let row = &target.row;
        if !target.connectable {
            let nothing = format!(
                "outpost {} has no ssh refusal to answer in a terminal",
                row.name
            );
            return Err(nothing.into());
        }
        let mut argv = self.outpost_ssh(row).master_command();
        let program = argv[0].clone();
        let found = files::outside(move |fs| look_path(fs, &program)).await;
        argv[0] = found.ok_or_else(|| {
            format!(
                "exec: {}: executable file not found in $PATH",
                quote(&argv[0])
            )
        })?;
        policy.command = Some(TerminalCommand {
            argv,
            outpost_id: row.id.clone(),
        });
        self.stop_outpost_dial(&row.id).await;
        let placed = self.run_spawn_pipeline(message, policy, None).await;
        self.start_outpost_dial(row).await;
        let placed = placed?;
        self.publish_ephemeral(EphemeralFact::OutpostChanged { id: row.id.clone() })
            .await;
        Ok(placed)
    }

    pub async fn release_outpost_command(&self, session: &SessionID, id: &str, code: i32) {
        let outposts = &self.machines.outposts;
        let _commands = outposts.commands.lock().await;
        outposts.release_command(session, id, code);
    }

    /// Tells the dial that waits for a connection terminal how that ended. False for any other session.
    pub async fn finish_command_terminal(&self, session: &str, exit: &Exit) -> bool {
        let intent = self.store.launch_intent(session).await;
        let Some(command) = intent.and_then(|intent| intent.command) else {
            return false;
        };
        let cut = exit.stopped || !exit.signal.is_empty();
        let code = if cut { CUT } else { exit.code as i32 };
        self.release_outpost_command(&SessionID::new(session), &command.outpost_id, code)
            .await;
        true
    }

    pub async fn close_outpost_command(self: &Arc<Self>, id: &str) {
        let commands = match self.store.unfinished_outpost_terminals(id).await {
            Ok(commands) => commands,
            Err(err) => return self.logf(&format!("read outpost connection terminals: {err}")),
        };
        for session in commands {
            let closed = SessionClose {
                by: Some(Actor::ATTN),
                reason: "outpost connection cancelled".into(),
                ..SessionClose::default()
            };
            match self
                .begin_session_close(session.as_str(), closed, None)
                .await
            {
                Ok(Some(teardown)) => {
                    self.terminate_session_async(teardown, libc::SIGTERM)
                        .await
                        .cancelled()
                        .await
                }
                Ok(None) => {}
                Err(err) => self.logf(&format!("close outpost connection terminal: {err}")),
            }
        }
    }

    /// Tells each dial that waits for a terminal which ended while no daemon ran.
    async fn reconcile_outpost_command_terminals(&self) {
        let outposts = &self.machines.outposts;
        let waiting: HashMap<SessionID, String> = outposts
            .dials()
            .into_iter()
            .filter_map(|(id, dial)| Some((dial.view().command?, id)))
            .collect();
        let running = self.backend.terminal_ids();
        let runs = |session: &str| {
            let terminals = self.terminals.of(session);
            terminals.iter().any(|terminal| running.contains(terminal))
        };
        for (session, outpost) in waiting {
            if let Some(exit) = self
                .store
                .across_profiles(
                    "outpost command terminal reconciliation reads session exit across profiles",
                )
                .session_exit(session.as_str())
                .await
            {
                let signalled = exit.signal.is_some_and(|signal| !signal.is_empty());
                let code = if signalled { CUT } else { exit.code as i32 };
                self.release_outpost_command(&session, &outpost, code).await;
            } else if !runs(session.as_str()) {
                self.release_outpost_command(&session, &outpost, CUT).await;
            }
        }
    }
}
