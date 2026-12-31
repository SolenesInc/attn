use std::collections::HashMap;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use attn_asks::ask;
use attn_asks::ask::SHELLS;
use attn_foundation::command::HandlerError;
use attn_foundation::launchenv::look_path;
use attn_foundation::protocol::RefusedError;
use attn_garden::inbox::{Item, NOTICE, file_lines};
use attn_machine::login_shell::user_login_shell;
use attn_machine::run::combined_output;
use attn_protocol::go_values::{REFUSAL_INVALID_INPUT, REFUSAL_WRONG_STATE};
use attn_protocol::{
    Ask, AskCommand, AskCommandCheckMessage, AskCommandCheckResult, AskCommandRun,
    AskCommandRunState, Attachment, SessionID, SpawnSessionMessage, TerminalText,
    TerminalWaitBlockMessage, TerminalWaitResult,
};
use attn_rt::bus::Event;
use attn_rt::golang::{filepath, quote};
use attn_rt::receive::PartError;
use attn_rt::{BoxFuture, CancelCtx, files};
use attn_store::Kind;
use attn_transcript::prompts::render_text;
use attn_transcript::transcript::redact_text;
use serde_json::json;
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::prelude::*;
use attnd_base::agents::inbox_from::ASK_COMMAND_SOURCE;
use attnd_base::asks::ask_command_runs::AskCommandOpen;
use attnd_base::asks::reading::some_text;
use attnd_base::daemon::facts::ASK_COMMAND_ENDED;
use attnd_base::terminals::terminal_commands::typed_shell_input;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

/// The first screens of gh, npm and docker sign-ins and of ssh-keygen (spike s-7qqgjf, 2026-12-07) hold at most 8 lines
/// and 311 bytes. A wrangler sign-in's OAuth link is one 377-byte line, so 20 such lines are 7.5 KiB.
const TAIL_LINES: i64 = 20;

const TAIL_BYTES: usize = 16 << 10;

/// bash 5.3, zsh 5.9 and fish 4.9 read a line in at most 2.9 ms on oma (10 runs each, 2026-12-08). On an outpost the check
/// also waits for the bridge.
const CHECK_TRIPWIRE: Duration = Duration::from_secs(30);

const RESTARTED: &str = "attn restarted while it ran";

const LINES_NOT_ENTERED: &str = "The shell there has no bracketed paste, so it would mark each line of the block as a command of its own and attn could not tell how the block ends; attn typed its lines without pressing Enter, and the user runs them. Write the block on one line, or name shell=zsh or shell=fish, to have it run and reported";

pub fn register(f: &mut Features) {
    f.commands.machine(true, Daemon::check_ask_command);
    f.step(Step::EndRunningAskCommandRuns, |d, _| async move {
        let ended = (d.store)
            .end_running_ask_command_runs(d.recovery_began(), RESTARTED)
            .await;
        if let Err(err) = ended {
            d.logf(&format!(
                "ask commands: ending the runs no daemon watches: {err}"
            ));
        }
        Ok(())
    });
}

fn refuse<T>(code: &'static str, why: String) -> Result<T, HandlerError> {
    Err(RefusedError::new(code, format!("placement rule: {why}")).into())
}

fn last_bytes(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.into();
    }
    format!("…{}", &text[text.ceil_char_boundary(text.len() - limit)..])
}

fn quote_lines(text: &str) -> String {
    let quoted =
        (text.split('\n')).map(|line| format!("> {line}").trim_end_matches(' ').to_string());
    quoted.collect::<Vec<_>>().join("\n")
}

fn shell_name(open: &AskCommandOpen) -> String {
    match (&open.command.shell[..], &open.shell[..]) {
        ("", "") => "its shell".into(),
        ("", shell) => filepath::base(shell).into(),
        (named, _) => named.into(),
    }
}

#[methods]
impl Daemon {
    /// The block of an ask that a session is opened for, or None when it is opened for something else. The message gets the
    /// block's machine and folder.
    pub async fn prepare_ask_command(
        self: &Arc<Self>,
        m: &mut SpawnSessionMessage,
    ) -> Result<Option<AskCommandOpen>, HandlerError> {
        let Some(place) = &m.placement else {
            return Ok(None);
        };
        let Some(index) = place.ask_command else {
            return Ok(None);
        };
        let id = place.ask_id.as_deref().unwrap_or_default().trim();
        if id.is_empty() {
            return refuse(
                REFUSAL_INVALID_INPUT,
                "ask_command names a block of the ask that ask_id names; name ask_id".into(),
            );
        }
        if m.host.as_deref().is_some_and(|host| !host.is_empty()) || !m.cwd.is_empty() {
            return refuse(
                REFUSAL_INVALID_INPUT,
                format!(
                    "block {index} of ask {id} runs on its own machine, in its own folder; name no host or cwd beside ask_command"
                ),
            );
        }
        let not_open = || {
            refuse(
                REFUSAL_WRONG_STATE,
                format!("ask {id} is not open, so its blocks do not run"),
            )
        };
        let stored = match self
            .store
            .across_profiles("shown_in checks the caller's profile before running")
            .get_open_ask(id)
            .await
        {
            Err(err) if err.is(Kind::AskNotOpen) => return not_open(),
            stored => stored?,
        };
        let shown = self.read_ask(stored).await?;
        if !shown.shown_in(m.profile_id.as_str()) {
            return not_open();
        }
        let wire = shown.wire;
        let commands = files::run(move |_| ask::commands(&wire)).await;
        let count = commands.len();
        let at = usize::try_from(index).ok().and_then(|at| at.checked_sub(1));
        let Some(command) = at.and_then(|at| commands.into_iter().nth(at)) else {
            return refuse(
                REFUSAL_INVALID_INPUT,
                format!("ask {id} has {count} command blocks, so it has no block {index}"),
            );
        };
        let typed = m.typed.as_deref().unwrap_or_default();
        if !typed.is_empty() && typed != command.text {
            return refuse(
                REFUSAL_WRONG_STATE,
                format!(
                    "block {index} of ask {id} does not read as the block you opened; show the ask again"
                ),
            );
        }
        let mut open = AskCommandOpen {
            stored: shown.stored,
            command,
            shell: String::new(),
            refused: String::new(),
            open_shell: String::new(),
        };
        m.typed = None;
        let command = &open.command;
        let runs = self.store.ask_command_runs(id).await?;
        let runs = runs.iter().filter(|run| run.command == index);
        if let Some(last) = runs.max_by_key(|run| run.run)
            && self.session_live(last.session_id.as_str()).await
        {
            open.open_shell = last.session_id.as_str().into();
            return Ok(Some(open));
        }
        let (ctx, _done) = self.life.ctx().with_timeout(CHECK_TRIPWIRE);
        let asked = AskCommandCheckMessage {
            host: some_text(&command.host),
            shell: some_text(&command.shell),
            text: command.text.clone(),
            ..AskCommandCheckMessage::new()
        };
        let check: AskCommandCheckResult = match self.call(&ctx, asked).await {
            Ok(check) => check,
            Err(err) => {
                let why = format!("attn could not run it there: {err}.");
                let machine = self.machine_names_by_host().await.remove(&command.host);
                self.tell_ask_command_unseen(&open, &machine.unwrap_or_default(), &why)
                    .await;
                return Err(format!("block {index} of ask {id}: {err}").into());
            }
        };
        open.refused = check.refused.unwrap_or_default();
        if !command.shell.is_empty() {
            open.shell = check.shell;
        }
        m.host = some_text(&command.host);
        m.cwd = command.folder.clone();
        Ok(Some(open))
    }

    /// Whether the shell of the block, or the user's own, reads its text without a complaint.
    async fn check_ask_command(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: AskCommandCheckMessage,
    ) -> Result<AskCommandCheckResult, PartError> {
        let shell = match m.shell.as_deref().unwrap_or_default() {
            "" => files::outside(|fs| user_login_shell(fs)).await,
            named => self.find_shell(&ctx, named).await?,
        };
        let mut result = AskCommandCheckResult {
            shell,
            ..AskCommandCheckResult::default()
        };
        let read_only = match filepath::base(&result.shell) {
            "fish" => "--no-execute",
            "bash" | "zsh" => "-n",
            _ => return Ok(result),
        };
        let ran = combined_output(&ctx, &result.shell, &[read_only, "-c", &m.text]).await;
        match ran.ended {
            Err(_) if ran.started => result.refused = Some(ran.output.trim().into()),
            ended => ended?,
        }
        Ok(result)
    }

    async fn find_shell(&self, ctx: &CancelCtx, name: &str) -> Result<String, HandlerError> {
        if !SHELLS.contains(&name) {
            return Err(format!("attn runs a block in bash, zsh or fish, not {name}").into());
        }
        let env = self.launch_env(ctx).await?;
        let named = name.to_string();
        let found = files::outside(move |fs| {
            let paths = env.iter().filter_map(|entry| entry.strip_prefix("PATH="));
            let mut folders = paths.flat_map(filepath::split_list);
            folders.find_map(|folder| look_path(fs, &filepath::join(&[folder, &named])))
        });
        let missing = || format!("{name} is not installed on this machine").into();
        found.await.ok_or_else(missing)
    }

    /// Types the block into the session that was opened for it, and tells the ask's agent how it ended. Returns once the run is
    /// stored. The run goes on when the caller stops waiting.
    pub fn run_ask_command(self: &Arc<Self>, session: &str, open: AskCommandOpen) -> BoxFuture<()> {
        let (d, session) = (self.clone(), session.to_string());
        let (stored, is_stored) = oneshot::channel();
        self.life.go("run an ask's command block", async move {
            let terminal = d.primary_terminal(&session).await;
            let command = &open.command;
            let machine = d.machine_names_by_host().await.remove(&command.host);
            let run = attn_store::AskCommandRun {
                ask_id: open.stored.id.clone(),
                command: command.index as i64,
                run: 0,
                session_id: SessionID::new(&session),
                host: command.host.clone(),
                state: AskCommandRunState::default(),
                exit_code: None,
                duration_ms: None,
                why: String::new(),
                started_at: Some(d.clock.wall()),
            };
            let run = match d.store.start_ask_command_run(run).await {
                Ok(run) => run,
                Err(err) => {
                    return d.logf(&format!(
                        "ask commands: block {} of ask {} not run: {err}",
                        command.index, open.stored.id
                    ));
                }
            };
            let _ = stored.send(());
            let machine = machine.unwrap_or_default();
            d.watch_ask_command(&session, terminal.as_str(), open, run, &machine)
                .await;
        });
        Box::pin(async move {
            let _ = is_stored.await;
        })
    }

    async fn watch_ask_command(
        self: &Arc<Self>,
        session: &str,
        terminal: &str,
        mut open: AskCommandOpen,
        mut run: attn_store::AskCommandRun,
        machine: &str,
    ) {
        let ctx = self.life.ctx();
        let mut unpasted = false;
        let mut before = TerminalText::default();
        let typed = self.at_first_prompt(ctx, terminal, session, async |ctx: &CancelCtx| {
            let reads_pastes = self.shell_reads_pastes(ctx, terminal).await;
            let mut input = typed_shell_input(&open.command.text, reads_pastes);
            if open.refused.is_empty() && !reads_pastes && open.command.text.contains('\n') {
                open.refused = LINES_NOT_ENTERED.into();
                unpasted = true;
            }
            if open.refused.is_empty() {
                before = self.read_terminal_screen(ctx, terminal).await?;
                input.push('\r');
            }
            self.write_terminal(ctx, terminal, input).await
        });
        let typed = typed.await;
        if ctx.err().is_some() {
            return;
        }
        if !open.refused.is_empty() {
            run.state = AskCommandRunState::Refused;
            run.why = open.refused.clone();
            return self
                .end_ask_command_run(&open, run, machine, "", unpasted)
                .await;
        }
        run.state = AskCommandRunState::NotEnded;
        if let Err(err) = typed {
            run.why = err.to_string();
            return self
                .end_ask_command_run(&open, run, machine, "", false)
                .await;
        }
        let after = before.last_line_id.unwrap_or_default();
        let wait = TerminalWaitBlockMessage {
            terminal_id: attn_protocol::TerminalID::new(terminal),
            until: attn_protocol::TerminalWaitUntil::Line,
            after_line_id: Some(after),
            past_prompts: before.prompts,
            tail_lines: Some(if open.command.tail { TAIL_LINES } else { 0 }),
            ..TerminalWaitBlockMessage::new()
        };
        let waited = self.call::<_, TerminalWaitResult>(ctx, wait).await;
        if ctx.err().is_some() {
            return;
        }
        let mut output = String::new();
        match waited {
            Err(err) => run.why = err.to_string(),
            Ok(result) if result.exited == Some(true) => {
                run.why = "its shell ended before the line did".into();
            }
            Ok(result) if result.refused == Some(true) => {
                run.why = "the shell drew its prompt again and marked no command start, so attn cannot tell whether the line ran".into();
            }
            Ok(result) => match result.line {
                Some(line) => {
                    run.state = AskCommandRunState::Ended;
                    run.duration_ms = Some(line.duration_ms);
                    run.exit_code = line.exit_code.filter(|_| line.id == after + 1);
                    output = line.output.unwrap_or_default();
                }
                None => run.state = AskCommandRunState::Running,
            },
        }
        self.end_ask_command_run(&open, run, machine, &output, false)
            .await;
    }

    async fn end_ask_command_run(
        self: &Arc<Self>,
        open: &AskCommandOpen,
        run: attn_store::AskCommandRun,
        machine: &str,
        output: &str,
        unpasted: bool,
    ) {
        let notice = self
            .ask_command_run_notice(open, &run, machine, output, unpasted)
            .await;
        if self.life.ctx().err().is_some() {
            return;
        }
        let payload = json!({"command": run.command, "run": run.run, "machine": machine, "state": run.state, "exit_code": run.exit_code, "duration_ms": run.duration_ms});
        let ended = Event::with_payload(ASK_COMMAND_ENDED, &run.ask_id, &payload);
        let named = format!(
            "run {} of block {} of ask {}",
            run.run, run.command, run.ask_id
        );
        let before_save = self.clock.now();
        let saved =
            self.store
                .end_ask_command_run(run, notice.clone(), self.clock.wall(), vec![ended]);
        match saved.await {
            Err(err) => return self.logf(&format!("ask commands: ending {named}: {err}")),
            Ok(true) => {
                if let Some(notice) = &notice {
                    self.deliver_saved_inbox(&notice.to, &notice.id, before_save)
                        .await;
                }
            }
            Ok(false) => {}
        }
        self.announce_committed().await;
    }

    /// What the ask's agent reads about the run, or None once the ask is closed.
    async fn ask_command_run_notice(
        self: &Arc<Self>,
        open: &AskCommandOpen,
        run: &attn_store::AskCommandRun,
        machine: &str,
        output: &str,
        unpasted: bool,
    ) -> Option<Item> {
        self.store
            .across_profiles("checks whether the ask is still open before reporting output")
            .get_open_ask(&run.ask_id)
            .await
            .ok()?;
        let mut values: Vec<(&str, String)> = vec![
            ("subject", quote(&open.stored.subject)),
            ("ask_id", open.stored.id.clone()),
            ("block", run.command.to_string()),
            ("machine", machine.into()),
        ];
        let event = match run.state {
            AskCommandRunState::Ended => {
                let took = run.duration_ms.unwrap_or_default();
                values.push(("folder", open.command.folder.clone()));
                values.push(("status", ask::run_status(run.exit_code)));
                values.push(("duration", ask::run_duration(took)));
                if run.run > 1 {
                    values.push(("run", run.run.to_string()));
                }
                let tail = output.trim_end_matches(['\n', ' ']);
                if !tail.is_empty() {
                    let redacted = redact_text(tail);
                    if redacted != tail {
                        values.push(("redacted", "true".into()));
                    }
                    values.push(("tail", quote_lines(&last_bytes(&redacted, TAIL_BYTES))));
                }
                if !open.command.file.is_empty() {
                    values.push(("path", open.command.file.clone()));
                    values.push(match self.carry_run_file(open, run).await {
                        Ok(file) => ("file", file_lines(&[file]).trim_end_matches('\n').into()),
                        Err(why) => ("file_missing", why),
                    });
                }
                "command-ended"
            }
            AskCommandRunState::Refused => {
                values.push((
                    "why",
                    match unpasted {
                        true => format!("{}.", run.why),
                        false => {
                            let refused = quote_lines(&run.why);
                            format!("{} refused it:\n\n{refused}", shell_name(open))
                        }
                    },
                ));
                "command-refused"
            }
            AskCommandRunState::Running
            | AskCommandRunState::NotEnded
            | AskCommandRunState::Unrecognized(_) => {
                values.push(("why", format!("attn did not see it end: {}.", run.why)));
                "command-unseen"
            }
        };
        let values: Vec<_> = (values.iter())
            .map(|(name, value)| (*name, &value[..]))
            .collect();
        let text = render_text("ask", event, &values);
        Some(self.ask_agent_notice(&open.stored, text).await)
    }

    async fn carry_run_file(
        self: &Arc<Self>,
        open: &AskCommandOpen,
        run: &attn_store::AskCommandRun,
    ) -> Result<Attachment, String> {
        match run.exit_code {
            None => return Err("attn could not tell whether the line exited 0.".into()),
            Some(0) => {}
            Some(_) => return Err("the line did not exit 0.".into()),
        }
        let carried = async {
            let shown = self.read_ask(open.stored.clone()).await?;
            self.carry_ask_command_file(self.life.ctx(), open, &shown.profile)
                .await
        };
        carried.await.map_err(|err| format!("{err}."))
    }

    fn tell_ask_command_unseen<'a>(
        &'a self,
        open: &'a AskCommandOpen,
        machine: &'a str,
        why: &'a str,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            let stored = &open.stored;
            let text = render_text(
                "ask",
                "command-unseen",
                &[
                    ("subject", &quote(&stored.subject)),
                    ("ask_id", &stored.id),
                    ("block", &open.command.index.to_string()),
                    ("machine", machine),
                    ("why", why),
                ],
            );
            let notice = self.ask_agent_notice(stored, text).await;
            if let Err(err) = self.send_to_inbox(notice).await {
                self.logf(&format!(
                    "ask commands: telling {} about ask {}: {err}",
                    stored.to, stored.id
                ));
            }
        })
    }

    async fn ask_agent_notice(&self, stored: &attn_store::Ask, text: String) -> Item {
        Item {
            id: Uuid::new_v4().to_string(),
            to: self.reply_address(stored).await,
            kind: NOTICE.into(),
            source: format!("{ASK_COMMAND_SOURCE}{}", stored.id),
            text,
            key: String::new(),
            hint: String::new(),
            notice: None,
        }
    }

    /// The ask with its command blocks, and the runs of each.
    pub async fn with_ask_commands(&self, wire: Ask) -> Ask {
        let (mut wire, commands) = files::run(move |_| {
            let commands = ask::commands(&wire);
            (wire, commands)
        })
        .await;
        if commands.is_empty() {
            return wire;
        }
        let runs = self.store.ask_command_runs(&wire.id).await;
        let runs = runs.unwrap_or_else(|err| {
            self.logf(&format!(
                "ask commands: reading the runs of ask {}: {err}",
                wire.id
            ));
            Vec::new()
        });
        let names = match runs.is_empty() {
            true => HashMap::new(),
            false => self.machine_names_by_host().await,
        };
        let shown = commands.into_iter().map(|command| {
            let index = command.index as i64;
            let runs = runs.iter().filter(|run| run.command == index);
            let runs = runs.map(|run| AskCommandRun {
                run: run.run,
                machine: names.get(&run.host).cloned().unwrap_or_default(),
                state: run.state.clone(),
                exit_code: run.exit_code,
                duration_ms: run.duration_ms,
                why: some_text(&run.why),
            });
            AskCommand {
                index,
                shell: some_text(&command.shell),
                file: some_text(&command.file),
                tail: command.tail.then_some(true),
                runs: Some(runs.collect::<Vec<_>>()).filter(|runs| !runs.is_empty()),
            }
        });
        wire.commands = Some(shown.collect());
        wire
    }
}
