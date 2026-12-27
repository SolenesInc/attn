//! What agents and attn itself do with a shell's terminal: type into it, read it, and wait for its prompt.

use std::sync::Arc;
use std::time::{Duration, Instant};

use attn_foundation::command::{HandlerError, Refusal};
use attn_foundation::who::Address;
use attn_garden::inbox::{Item, NOTICE};
use attn_protocol::{
    TerminalReadTextMessage, TerminalText, TerminalWaitBlockMessage, TerminalWaitResult,
    TerminalWriteMessage,
};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, CtxError, pausepoint};
use attn_store::TerminalOpenCommand;
use attn_terminals::without_control_characters;
use attn_transcript::prompts::render_text;

use crate::daemon::{Daemon, Features, Nothing, Step};
use crate::pausepoints;

pub const FIRST_PROMPT_TRIPWIRE: Duration = Duration::from_secs(30);
const TYPED_COMMAND_FINISH_TRIPWIRE: Duration = Duration::from_secs(5);
const BLOCK_UNREPORTED: &str = "0";
const FIRST_PROMPT_RECEIPT: &str = "first prompt measured at 9-176 ms across fish, zsh and bash";
/// A shell turns bracketed paste on after its first prompt mark, once its prompt is drawn: 44 ms later behind a
/// starship prompt in attn's checkout (slowest of 15 runs, 2026-11-27). Starship gives a slow prompt module up to 500 ms.
const BRACKETED_PASTE_GRACE: Duration = Duration::from_secs(2);
const BRACKETED_PASTE_GRACE_TIMER: &str = "bracketed-paste-grace";

/// A command that attn typed into a shell, by the blocks the shell had before.
#[derive(Clone, PartialEq)]
pub struct TypedCommand {
    last_block_id: String,
    prompt_block_id: String,
    typed_at: Instant,
}

impl TypedCommand {
    pub fn finished_when(&self) -> TerminalWaitBlockMessage {
        let mut wait = TerminalWaitBlockMessage {
            until: "prompt".into(),
            ..TerminalWaitBlockMessage::new()
        };
        if self.prompt_block_id == BLOCK_UNREPORTED {
            wait.after_block_id = Some(self.last_block_id.clone());
        } else {
            wait.past_prompt_block_id = Some(self.prompt_block_id.clone());
        }
        wait
    }

    pub fn may_still_finish(&self) -> bool {
        self.typed_at.elapsed() <= TYPED_COMMAND_FINISH_TRIPWIRE
    }
}

pub fn refusal(code: &str, message: String) -> HandlerError {
    Refusal {
        code: code.into(),
        message,
        ..Refusal::default()
    }
    .into()
}

fn command_notice(opener: &str, terminal: &str, text: String) -> Item {
    Item {
        id: format!("terminal-command-not-typed/{terminal}"),
        to: Address::session(opener.to_string()),
        kind: NOTICE.into(),
        source: "terminal".into(),
        text,
        key: String::new(),
        hint: String::new(),
        notice: None,
    }
}

fn not_typed_notice(opener: &str, terminal: &str, failure: &str) -> Item {
    let values = [("terminal", terminal), ("failure", failure)];
    let text = render_text("terminal", "command-not-typed", &values);
    command_notice(opener, terminal, text)
}

fn cut_by_restart_notice(command: &TerminalOpenCommand) -> Item {
    let TerminalOpenCommand {
        terminal,
        opener,
        command: line,
        submitting,
    } = command;
    if !submitting {
        let failure = format!("the daemon restarted before attn typed {line}");
        return not_typed_notice(opener, terminal, &failure);
    }
    let values = [("terminal", &**terminal), ("command", line)];
    let text = render_text("terminal", "command-may-have-run", &values);
    command_notice(opener, terminal, text)
}

pub fn register(f: &mut Features) {
    f.step(Step::NoticeCommandsCutByRestart, |d, _| async move {
        d.notice_commands_cut_by_restart().await;
        Ok(())
    });
}

/// The text as the keys that type it.
pub fn typed_shell_input(text: &str, reads_pastes: bool) -> String {
    let kept = without_control_characters(text).replace('\r', "");
    if reads_pastes {
        return format!("\x1b[200~{kept}\x1b[201~");
    }
    let mut typed = String::with_capacity(kept.len());
    for c in kept.chars() {
        if matches!(c, '\n' | '\t') {
            typed.push('\x16');
        }
        typed.push(c);
    }
    typed
}

impl Daemon {
    /// Runs `write` once the shell drew its first prompt.
    pub async fn at_first_prompt(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
        session: &str,
        write: impl AsyncFnOnce(&CancelCtx) -> Result<(), HandlerError>,
    ) -> Result<(), HandlerError> {
        let (ctx, _limit) = ctx.with_timeout(FIRST_PROMPT_TRIPWIRE);
        let mut done = self.wait_for_first_prompt(&ctx, terminal).await;
        if done.is_ok() && ctx.err().is_none() {
            done = write(&ctx).await;
        }
        match (ctx.err(), done) {
            (Some(CtxError::DeadlineExceeded), _) => Err(refusal(
                "limit",
                format!(
                    "first prompt wait exceeded limit=30s; {FIRST_PROMPT_RECEIPT}. Terminal {session} stays open; nothing was typed. Use `{{attn terminal send {session}}}` to continue"
                ),
            )),
            (_, Err(err)) => {
                Err(format!("opened terminal {session}, but command was not typed: {err}").into())
            }
            (Some(err), Ok(())) => Err(err.into()),
            (None, Ok(())) => Ok(()),
        }
    }

    pub async fn wait_for_first_prompt(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
    ) -> Result<(), HandlerError> {
        let wait = TerminalWaitBlockMessage {
            terminal_id: terminal.into(),
            until: "prompt".into(),
            first_prompt: Some(true),
            ..TerminalWaitBlockMessage::new()
        };
        let waited: Result<TerminalWaitResult, PartError> = self.call(ctx, wait).await;
        match waited {
            Ok(result) if result.exited == Some(true) => Err(format!(
                "terminal {terminal} exited before its first prompt (exit code {})",
                result.exit_code.unwrap_or_default()
            )
            .into()),
            _ if ctx.err() == Some(CtxError::DeadlineExceeded) => Err(format!("first prompt wait exceeded limit=30s; {FIRST_PROMPT_RECEIPT}; terminal {terminal}: nothing was typed").into()),
            Ok(_) => Ok(()),
            Err(err) => Err(err),
        }
    }

    pub async fn shell_reads_pastes(self: &Arc<Self>, ctx: &CancelCtx, terminal: &str) -> bool {
        let grace = self.answering_within(ctx, BRACKETED_PASTE_GRACE_TIMER, BRACKETED_PASTE_GRACE);
        let wait = TerminalWaitBlockMessage {
            terminal_id: terminal.into(),
            until: "bracketed_paste".into(),
            ..TerminalWaitBlockMessage::new()
        };
        let waited: Result<TerminalWaitResult, _> = self.call(&grace.ctx, wait).await;
        waited.is_ok_and(|result| result.exited != Some(true))
    }

    pub async fn read_terminal_screen(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
    ) -> Result<TerminalText, PartError> {
        let read = TerminalReadTextMessage {
            terminal_id: terminal.into(),
            mode: "screen".into(),
            ..TerminalReadTextMessage::new()
        };
        self.call(ctx, read).await
    }

    pub async fn write_terminal(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
        data: String,
    ) -> Result<(), PartError> {
        let write = TerminalWriteMessage {
            terminal_id: terminal.into(),
            data,
            source: "agent".into(),
            ..TerminalWriteMessage::new()
        };
        let written: Result<Nothing, _> = self.call(ctx, write).await;
        written.map(drop)
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "it limits a command in a real shell"
    )]
    pub async fn type_input(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
        before: &TerminalText,
        data: String,
    ) -> Result<(), HandlerError> {
        self.write_terminal(ctx, terminal, data).await?;
        if before.integration_seen {
            let typed = TypedCommand {
                last_block_id: before.last_block_id.clone(),
                prompt_block_id: before.prompt_block_id.clone(),
                typed_at: Instant::now(),
            };
            self.terminals.typed.lock().insert(terminal.into(), typed);
        }
        Ok(())
    }

    /// Gives the block that was the last before. `kept` says that the store keeps the command, which is marked before the
    /// first key.
    pub async fn type_first_command(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
        session: &str,
        line: &str,
        kept: bool,
    ) -> Result<String, HandlerError> {
        let mut last = String::new();
        let typed = self.at_first_prompt(ctx, terminal, session, async |ctx: &CancelCtx| {
            let screen = self.read_terminal_screen(ctx, terminal).await?;
            if kept {
                pausepoint::at(pausepoints::TERMINAL_OPEN_COMMAND_AT_PROMPT).await;
                let at = self.clock.wall();
                self.store
                    .mark_terminal_open_command_submitting(terminal, session, at)
                    .await?;
            }
            self.type_input(ctx, terminal, &screen, format!("{line}\r"))
                .await?;
            last = screen.last_block_id;
            Ok(())
        });
        typed.await?;
        Ok(last)
    }

    /// Types the command that the store keeps, and tells its opener when that fails.
    pub fn type_opened_command(
        self: &Arc<Self>,
        opener: String,
        terminal: String,
        session: String,
        line: String,
    ) {
        let d = self.clone();
        self.life.go("type the command of an opened terminal", async move {
            let ctx = d.life.ctx();
            let typed = d.type_first_command(ctx, &terminal, &session, &line, true);
            match typed.await {
                Ok(_) => {
                    pausepoint::at(pausepoints::TERMINAL_OPEN_COMMAND_TYPED).await;
                    if let Err(err) = d.store.forget_terminal_open_command(&terminal).await {
                        d.logf(&format!("terminal open: command for {terminal} typed; forgetting it: {err}"));
                    }
                }
                Err(err) if ctx.err().is_some() => d.logf(&format!("terminal open: command for {terminal} not typed across daemon stop; the next start tells {opener}: {err}")),
                Err(err) => d.notice_command_not_typed(&opener, &terminal, &err.to_string()).await,
            }
        });
    }

    async fn notice_command_not_typed(&self, opener: &str, terminal: &str, failure: &str) {
        let notice = not_typed_notice(opener, terminal, failure);
        let (to, id, before_save) = (notice.to.clone(), notice.id.clone(), self.clock.wall());
        let told = self
            .store
            .notice_terminal_open_command_not_typed(terminal, notice, before_save);
        if let Err(err) = told.await {
            return self.logf(&format!("terminal open: command for {terminal} not typed ({failure}); telling {opener}: {err}"));
        }
        self.deliver_saved_inbox(&to, &id, before_save).await;
    }

    /// Tells the openers of the commands that the last run of the daemon did not type.
    pub async fn notice_commands_cut_by_restart(&self) {
        let pending = match self.store.terminal_open_commands().await {
            Ok(pending) => pending,
            Err(err) => {
                return self.logf(&format!(
                    "terminal open: reading the commands the last run did not type: {err}"
                ));
            }
        };
        for command in pending {
            let (notice, at) = (cut_by_restart_notice(&command), self.clock.wall());
            let told =
                self.store
                    .notice_terminal_open_command_not_typed(&command.terminal, notice, at);
            if let Err(err) = told.await {
                self.logf(&format!(
                    "terminal open: command for {} cut by a restart; telling {}: {err}",
                    command.terminal, command.opener
                ));
            }
        }
    }

    /// Refuses a shell that marks no commands, as nothing says when it takes one.
    pub async fn require_command_marks(self: &Arc<Self>, host: &str) -> Result<(), HandlerError> {
        let shell = self.terminal_shell(host).await?;
        if shell.integration_expected {
            return Ok(());
        }
        Err(format!("OSC 133 rule: shell {} is known to provide no command marks (or ATTN_NO_SHELL_INTEGRATION is set); open with a command needs its first prompt. No terminal was opened; use open without a command and send instead", shell.shell).into())
    }

    /// What a started shell gets at its first prompt: a command that runs, or a text that waits there.
    pub async fn type_as_started(self: &Arc<Self>, session: &str, command: &str, text: &str) {
        let terminal = self.primary_terminal(session).await;
        let (d, session) = (self.clone(), session.to_string());
        let (command, text) = (command.to_string(), text.to_string());
        if !command.is_empty() {
            self.life
                .go("type the command of a started shell", async move {
                    let ctx = d.life.ctx();
                    let typed = d.type_first_command(ctx, &terminal, &session, &command, false);
                    if let Err(err) = typed.await {
                        d.logf(&format!(
                            "spawned shell: command for {terminal} not typed: {err}"
                        ));
                    }
                });
        } else if !text.is_empty() {
            self.life.go("type the text of a typed shell", async move {
                let typed = d.at_first_prompt(
                    d.life.ctx(),
                    &terminal,
                    &session,
                    async |ctx: &CancelCtx| {
                        let pastes = d.shell_reads_pastes(ctx, &terminal).await;
                        let input = typed_shell_input(&text, pastes);
                        d.write_terminal(ctx, &terminal, input).await
                    },
                );
                if let Err(err) = typed.await {
                    d.logf(&format!(
                        "typed shell: text for {terminal} not typed: {err}"
                    ));
                }
            });
        }
    }

    /// The command that attn typed into the shell last. A shell without command marks has none.
    pub fn typed_command_of(&self, terminal: &str, shell: &TerminalText) -> Option<TypedCommand> {
        let mut typed = self.terminals.typed.lock();
        if !shell.integration_seen {
            typed.remove(terminal);
        }
        typed.get(terminal).cloned()
    }

    fn forget_typed_command(&self, terminal: &str, of: &TypedCommand) {
        let mut typed = self.terminals.typed.lock();
        if typed.get(terminal) == Some(of) {
            typed.remove(terminal);
        }
    }

    pub async fn await_typed_command_finish(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
        typed: &TypedCommand,
    ) -> Result<(), HandlerError> {
        let left = TYPED_COMMAND_FINISH_TRIPWIRE.saturating_sub(typed.typed_at.elapsed());
        let (finishing, _limit) = ctx.with_timeout(left);
        let mut wait = typed.finished_when();
        wait.terminal_id = terminal.into();
        let waited: Result<TerminalWaitResult, _> = self.call(&finishing, wait).await;
        match waited {
            Ok(_) => self.forget_typed_command(terminal, typed),
            Err(err) if typed.may_still_finish() => return Err(err),
            Err(_) => {}
        }
        Ok(())
    }

    pub fn typed_command_unfinished(&self, terminal: &str, shell: &TerminalText) -> bool {
        let Some(typed) = self.typed_command_of(terminal, shell) else {
            return false;
        };
        let unfinished = shell.last_block_id == typed.last_block_id
            && shell.prompt_block_id == typed.prompt_block_id
            && typed.may_still_finish();
        if !unfinished {
            self.forget_typed_command(terminal, &typed);
        }
        unfinished
    }
}
