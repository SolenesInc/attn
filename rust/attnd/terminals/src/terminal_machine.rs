//! What a terminal's own machine does for the home.

use std::sync::Arc;

use attn_harness::harness::{RunEnd, RunEndReason};
use attn_protocol::{
    GetKittyImageMessage, GetScreenSnapshotMessage, GetScreenSnapshotResultMessage, SessionID,
    TerminalBlock, TerminalKillMessage, TerminalLine, TerminalPointerActivityMessage,
    TerminalReadTextMessage, TerminalRemoveMessage, TerminalText, TerminalThemeMessage,
    TerminalWaitBlockMessage, TerminalWaitResult, TerminalWriteMessage,
};
use attn_rt::CancelCtx;
use attn_rt::receive::PartError;
use attn_session_monitor::is_composer_keystroke;
use attn_terminals::pty::{TerminalTheme, TextBlock, TextLine, WaitBlockParams};
use attn_terminals::ptybackend;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;

use crate::kitty::KittyImagePart;
use crate::prelude::*;
use crate::terminal_end::parse_signal;
use attnd_base::daemon::route::Nothing;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.commands.machine(false, Daemon::kill_terminal);
    f.commands.machine(false, Daemon::remove_terminal);
    f.commands.machine(false, Daemon::terminal_exited);
    f.commands.machine(false, Daemon::type_into_terminal);
    f.commands.machine(true, Daemon::terminal_text);
    f.commands.machine(true, Daemon::wait_terminal_block);
    f.commands.machine(false, Daemon::theme_terminals);
    f.commands.machine(true, Daemon::screen_snapshot);
    f.commands.machine(true, Daemon::kitty_image);
    f.commands.machine(false, Daemon::resize_terminal);
    f.commands.machine(false, Daemon::note_pointer_activity);
}

fn terminal_block(block: TextBlock) -> TerminalBlock {
    TerminalBlock {
        id: block.id.to_string(),
        command: block.command,
        exit_code: block.exit_code.map(i64::from),
        output: block.output,
    }
}

fn terminal_line(line: TextLine) -> TerminalLine {
    TerminalLine {
        id: line.id as i64,
        exit_code: line.exit_code.map(i64::from),
        duration_ms: line.duration_ms as i64,
        output: line.output,
    }
}

fn block_id(field: &str, given: Option<&str>) -> Result<Option<u64>, PartError> {
    let read = given.map(str::parse).transpose();
    read.map_err(|_| format!("block rule: {field} must be an unsigned integer").into())
}

#[methods]
impl Daemon {
    async fn type_into_terminal(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: TerminalWriteMessage,
    ) -> Result<Nothing, PartError> {
        let data = m.data.as_bytes();
        if is_composer_keystroke(&m.source, data)
            && let Some(session) = self.terminals.showing(m.terminal_id.as_str())
            && let Some(monitor) = self.session_monitor(&session)
        {
            monitor.hold_auto_settle().await;
        }
        let written = self.write_terminal_pty(&ctx, m.terminal_id.as_str(), data, &m.source);
        written.await?;
        Ok(Nothing {})
    }

    async fn terminal_text(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: TerminalReadTextMessage,
    ) -> Result<TerminalText, PartError> {
        let read = self
            .backend
            .read_text(&ctx, m.terminal_id.as_str(), m.mode.as_str(), m.lines);
        let read = read.await?;
        Ok(TerminalText {
            text: read.text,
            block: read.block.map(terminal_block),
            at_prompt: read.at_prompt,
            integration_seen: read.integration_seen,
            last_block_id: read.last_block_id.to_string(),
            prompt_block_id: read.prompt_block_id.to_string(),
            last_line_id: Some(read.last_line_id as i64),
            prompts: Some(read.prompts as i64),
        })
    }

    async fn wait_terminal_block(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: TerminalWaitBlockMessage,
    ) -> Result<TerminalWaitResult, PartError> {
        let params = WaitBlockParams {
            until: m.until.as_str().to_owned(),
            first_prompt: m.first_prompt.unwrap_or_default(),
            after_line_id: m.after_line_id.unwrap_or_default() as u64,
            past_prompts: m.past_prompts.unwrap_or_default() as u64,
            tail_lines: m.tail_lines.unwrap_or_default() as u64,
            after_block_id: block_id("after_block_id", m.after_block_id.as_deref())?,
            past_prompt_block_id: block_id(
                "past_prompt_block_id",
                m.past_prompt_block_id.as_deref(),
            )?,
        };
        let waited = self
            .backend
            .wait_block(&ctx, m.terminal_id.as_str(), &params);
        let result = waited.await?;
        Ok(TerminalWaitResult {
            block: result.block.map(terminal_block),
            line: result.line.map(terminal_line),
            refused: Some(result.refused),
            exited: Some(result.exited),
            exit_code: result.exit_code.map(i64::from),
        })
    }

    async fn theme_terminals(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: TerminalThemeMessage,
    ) -> Result<Nothing, PartError> {
        let mut theme = TerminalTheme {
            foreground: m.foreground,
            background: m.background,
            cursor: m.cursor,
            ..TerminalTheme::default()
        };
        for (color, given) in theme.ansi_palette.iter_mut().zip(m.ansi_palette) {
            *color = given;
        }
        *self.terminals.theme.lock() = theme.clone();
        for terminal in self.backend.terminal_ids() {
            if let Err(err) = self.backend.set_theme(&ctx, &terminal, &theme).await {
                self.logf(&format!(
                    "set_terminal_theme: SetTheme failed for {terminal}: {err}"
                ));
            }
        }
        Ok(Nothing {})
    }

    async fn screen_snapshot(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: GetScreenSnapshotMessage,
    ) -> Result<GetScreenSnapshotResultMessage, PartError> {
        let info = self.backend.screen_snapshot(&ctx, m.id.as_str()).await?;
        let mut result = GetScreenSnapshotResultMessage {
            event: "get_screen_snapshot_result".into(),
            success: true,
            last_seq: Some(info.last_seq.into()),
            cols: Some(info.cols.into()),
            rows: Some(info.rows.into()),
            running: Some(info.running),
            ..GetScreenSnapshotResultMessage::default()
        };
        let (mut bytes, mut cols, mut rows) = (0, 0, 0);
        let have_screen = info.screen.is_some();
        if let Some(screen) = info.screen {
            (bytes, cols, rows) = (screen.payload.len(), screen.cols, screen.rows);
            result.screen_snapshot = Some(BASE64_STANDARD.encode(screen.payload));
            (result.screen_cols, result.screen_rows) = (Some(cols.into()), Some(rows.into()));
        }
        self.logf(&format!(
            "PTY screen snapshot: id={} running={} last_seq={} snapshot_bytes={bytes} screen={cols}x{rows} have_screen={have_screen}",
            m.id, info.running, info.last_seq
        ));
        result.id = m.id;
        Ok(result)
    }

    async fn kitty_image(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: GetKittyImageMessage,
    ) -> Result<KittyImagePart, PartError> {
        let image = self
            .backend
            .kitty_image(&ctx, m.id.as_str(), m.image_id as u32);
        Ok(image.await?.into())
    }

    async fn note_pointer_activity(
        self: Arc<Self>,
        _: CancelCtx,
        m: TerminalPointerActivityMessage,
    ) -> Result<Nothing, PartError> {
        let shown = self.terminals.showing(m.id.as_str());
        if let Some(monitor) = shown.and_then(|session| self.session_monitor(&session)) {
            monitor.note_activity();
            monitor.hold_auto_settle().await;
        }
        Ok(Nothing {})
    }

    async fn kill_terminal(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: TerminalKillMessage,
    ) -> Result<Nothing, PartError> {
        let (terminal, stop) = (m.terminal_id.as_str(), m.stop.unwrap_or_default());
        let ending = m.ending_session_id.as_ref().map_or("", SessionID::as_str);
        let shown = self.terminals.showing(terminal).unwrap_or_default();
        let monitor = self.session_monitor(&shown);
        let driver = monitor.as_ref().map(|monitor| monitor.run_record());
        if stop {
            self.terminals.note_stop(terminal);
        }
        if !ending.is_empty() {
            self.terminals.note_ending(terminal, ending);
        }
        let signal = parse_signal(&m.signal);
        let killed = self.backend.kill(&ctx, terminal, signal).await;
        let Err(err) = killed else {
            return Ok(Nothing {});
        };
        if !ending.is_empty() && err.gone() {
            return Ok(Nothing {});
        }
        if stop {
            self.terminals.take_stop(terminal);
        }
        if !ending.is_empty() {
            self.terminals.forget_ending(terminal);
        }
        if stop
            && err.is(ptybackend::Kind::SessionNotFound)
            && let (Some(monitor), Some(driver)) = (monitor, driver)
            && monitor.retire_run(&driver.id).await
        {
            let adapter = self.session_adapter(&shown).await;
            let end = RunEnd {
                session: SessionID::new(shown),
                terminal: attn_protocol::TerminalID::new(terminal),
                owner: driver.owner,
                run: driver.id,
                reason: RunEndReason::Killed,
                exit_code: None,
                signal: m.signal,
            };
            self.run_ended(&*adapter, end).await;
        }
        Err(err.into())
    }

    pub async fn remove_terminal(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: TerminalRemoveMessage,
    ) -> Result<Nothing, PartError> {
        let registry = self.monitor_registry();
        registry
            .drop_pending_conversations(m.terminal_id.as_str())
            .await;
        match self.backend.remove(&ctx, m.terminal_id.as_str()).await {
            Err(err) if !err.gone() => Err(err.into()),
            _ => Ok(Nothing {}),
        }
    }

    pub async fn remove_exited_runtime(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
        lifecycle: &str,
    ) -> Result<(), ptybackend::Error> {
        let removed = self.backend.remove_runtime(ctx, terminal, lifecycle).await;
        if self.backend.runtime_lifecycle(terminal).is_none() {
            let registry = self.monitor_registry();
            registry.drop_pending_conversations(terminal).await;
        }
        match removed {
            Err(err) if !err.gone() => Err(err),
            _ => Ok(()),
        }
    }
}
