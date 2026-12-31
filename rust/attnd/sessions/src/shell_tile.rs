//! A command that runs in a shell tile of its own, where the user sees it.

use std::sync::Arc;

use attn_harness::Error;
use attn_harness::harness::{NoShellMarksError, ShellExitError, ShellTile};
use attn_protocol::{
    ProfileID, SpawnSessionMessage, TerminalShellMessage, TerminalShellResult,
    TerminalWaitBlockMessage, TerminalWaitResult,
};
use attn_rt::CancelCtx;
use uuid::Uuid;

use crate::prelude::*;
use attnd_base::sessions::session_profile::LaunchPlacement;
use attnd_base::sessions::spawn_pipeline::SpawnPolicy;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Gives the session of the shell. It refuses a shell that would not mark where a command ends.
    pub async fn open_shell_tile(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        tile: ShellTile<'_>,
    ) -> Result<String, Error> {
        let asked = TerminalShellMessage {
            host: tile.host.into(),
            ..TerminalShellMessage::default()
        };
        let shell: TerminalShellResult = self.call(ctx, asked).await?;
        if !shell.integration_expected {
            return Err(NoShellMarksError { shell: shell.shell }.into());
        }
        let session = Uuid::new_v4().to_string();
        let spawn = SpawnSessionMessage {
            id: attn_protocol::SessionID::new(&session),
            profile_id: ProfileID::new(tile.profile),
            agent: "shell".into(),
            host: (!tile.host.is_empty()).then(|| tile.host.into()),
            cwd: shell.home,
            cols: 80,
            rows: 24,
            label: Some(tile.label.into()),
            ..SpawnSessionMessage::default()
        };
        let policy = SpawnPolicy {
            launch_placement: Some(LaunchPlacement {
                desktop_id: tile.desktop.into(),
                direction: "vertical".into(),
                ..LaunchPlacement::default()
            }),
            user_started: true,
            ..SpawnPolicy::default()
        };
        match Box::pin(self.run_spawn_pipeline(spawn, policy, None)).await {
            Ok(_) => Ok(session),
            Err(err) => Err(format!("open a terminal tile for {}: {err}", tile.label).into()),
        }
    }

    pub async fn run_in_opened_tile(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        label: &str,
        command: &str,
    ) -> Result<(), Error> {
        let terminal = self.primary_terminal(session).await;
        let last = self.type_first_command(ctx, terminal.as_str(), session, command, false);
        let wait = TerminalWaitBlockMessage {
            after_block_id: Some(last.await?),
            terminal_id: terminal,
            until: attn_protocol::TerminalWaitUntil::Prompt,
            ..TerminalWaitBlockMessage::new()
        };
        let finished: Result<TerminalWaitResult, _> = self.call(ctx, wait).await;
        let finished = finished.map_err(|err| format!("wait for {label}: {err}"))?;
        if finished.exited == Some(true) {
            return Err(format!("the tile closed before {label} finished").into());
        }
        match finished.block.and_then(|block| block.exit_code) {
            None | Some(0) => Ok(()),
            Some(code) => Err(ShellExitError { code: code as i32 }.into()),
        }
    }
}
