//! The terminal commands of agents: list, open, type into, read, wait for, move and close.

use std::sync::Arc;

use attn_foundation::command::{
    Caller, HandlerError, TerminalCloseArgs, TerminalLsArgs, TerminalMoveArgs, TerminalOpenArgs,
    TerminalReadArgs, TerminalRunArgs, TerminalSendArgs, TerminalWaitArgs, Then, refuse, usage,
};
use attn_foundation::who::Party;
use attn_garden::layouttree::{Node, same_column};
use attn_garden::profiles;
use attn_garden::profiles::Desktop;
use attn_protocol::{
    Session, SessionID, SpawnSessionMessage, TerminalCloseResult, TerminalEntry,
    TerminalInputResult, TerminalListResult, TerminalMoveResult, TerminalOpenResult,
    TerminalReadResult, TerminalReadTextMessage, TerminalRunResult, TerminalText,
    TerminalWaitBlockMessage, TerminalWaitResult,
};
use attn_rt::{CancelCtx, CtxError, golang};
use attn_store::{SessionClose, TerminalOpenCommand};
use uuid::Uuid;

use crate::prelude::*;
use attnd_base::sessions::session_profile::{LaunchPlacement, profile_not_found};
use attnd_base::sessions::session_resolve::NotOneSession;
use attnd_base::sessions::spawn_pipeline::SpawnPolicy;
use attnd_base::terminals::terminal_commands::{FIRST_PROMPT_TRIPWIRE, refusal};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const SHELL: &str = "shell";

const SHORT_ID_LENGTH: usize = 8;

const UNKNOWN_KEY: &str = "the keys are C-a through C-z, C-\\, C-], C-^, C-_, Escape, Enter, Tab, Backspace, Space, Up, Down, Left, Right, Home, End, Delete, Insert, PageUp, PageDown and F1 through F12";

pub fn register(f: &mut Features) {
    f.catalog_legacy("terminal ls", |d, _, caller, args| async move {
        d.run_terminal_ls(&caller, args).await
    });
    f.catalog_legacy("terminal open", |d, ctx, caller, args| async move {
        d.run_terminal_open(&ctx, &caller, args).await
    });
    f.catalog_legacy("terminal run", |d, ctx, caller, args| async move {
        d.run_terminal_run(&ctx, &caller, args).await
    });
    f.catalog_legacy("terminal send", |d, ctx, caller, args| async move {
        d.run_terminal_send(&ctx, &caller, args).await
    });
    f.catalog_legacy("terminal read", |d, _, caller, args| async move {
        d.run_terminal_read(&caller, args).await
    });
    f.catalog_legacy("terminal wait", |d, ctx, caller, args| async move {
        d.run_terminal_wait(&ctx, &caller, args).await
    });
    f.catalog_legacy("terminal move", |d, _, caller, args| async move {
        d.run_terminal_move(&caller, args).await
    });
    f.catalog_legacy("terminal close", |d, _, caller, args| async move {
        d.run_terminal_close(&caller, args).await
    });
}

pub struct Target {
    session: Session,
    terminal: String,
}

impl Target {
    fn is_shell(&self) -> bool {
        self.session.agent == SHELL
    }
}

struct Input<'a> {
    target: &'a str,
    desktop: &'a str,
    data: String,
}

/// How a run types its command.
struct Run {
    wait: bool,
    wait_for_shell: bool,
}

fn shell_command(words: &[String]) -> String {
    if let [line] = words {
        return line.clone();
    }
    let quoted = words
        .iter()
        .map(|word| format!("'{}'", word.replace('\'', "'\\''")));
    quoted.collect::<Vec<_>>().join(" ")
}

fn positions(node: &Node, path: &str, out: &mut Vec<(String, String)>) {
    if !node.pane_id.is_empty() {
        let position = path.strip_prefix('/').unwrap_or(path);
        out.push((node.pane_id.clone(), position.into()));
        return;
    }
    let (first, rest) = match &*node.direction {
        "horizontal" => ("top", "bottom"),
        _ => ("left", "right"),
    };
    for (i, child) in node.children.iter().enumerate() {
        let side = if i == 0 { first } else { rest };
        positions(child, &format!("{path}/{side}"), out);
    }
}

fn terminal_deadline(
    ctx: &CancelCtx,
    timeout: &str,
) -> Result<(CancelCtx, impl Sized + use<>), HandlerError> {
    if timeout.is_empty() {
        let (ctx, cancel) = ctx.with_cancel();
        return Ok((ctx, (Some(cancel), None)));
    }
    let limit = golang::parse_duration(&format!("{timeout}s")).filter(|limit| !limit.is_zero());
    let limit = limit.ok_or_else(|| {
        let given = golang::quote(timeout);
        usage(format!("{{timeout}} must be positive seconds; got {given}"))
    })?;
    let (ctx, done) = ctx.with_timeout(limit);
    Ok((ctx, (None, Some(done))))
}

fn timed_out(ctx: &CancelCtx, err: HandlerError) -> HandlerError {
    match ctx.deadline() {
        Some(at) if at <= attn_rt::realtime::now() => {
            refuse("timeout", "context deadline exceeded").into()
        }
        _ => err,
    }
}

fn ended(ctx: &CancelCtx) -> Result<(), HandlerError> {
    ctx.err().map_or(Ok(()), |err: CtxError| Err(err.into()))
}

fn key_bytes(keys: &[String]) -> Result<String, HandlerError> {
    let mut out = String::new();
    for key in keys {
        let lower = key.to_lowercase();
        let named = match &*lower {
            "escape" => "\x1b",
            "enter" => "\r",
            "tab" => "\t",
            "backspace" => "\x7f",
            "space" => " ",
            "up" => "\x1b[A",
            "down" => "\x1b[B",
            "right" => "\x1b[C",
            "left" => "\x1b[D",
            "home" => "\x1b[H",
            "end" => "\x1b[F",
            "insert" => "\x1b[2~",
            "delete" => "\x1b[3~",
            "pageup" => "\x1b[5~",
            "pagedown" => "\x1b[6~",
            "f1" => "\x1bOP",
            "f2" => "\x1bOQ",
            "f3" => "\x1bOR",
            "f4" => "\x1bOS",
            "f5" => "\x1b[15~",
            "f6" => "\x1b[17~",
            "f7" => "\x1b[18~",
            "f8" => "\x1b[19~",
            "f9" => "\x1b[20~",
            "f10" => "\x1b[21~",
            "f11" => "\x1b[23~",
            "f12" => "\x1b[24~",
            _ => {
                let control = match lower.as_bytes() {
                    [b'c', b'-', control @ (b'a'..=b'z' | b'\\'..=b'_')] => control & 31,
                    _ => {
                        let key = golang::quote(key);
                        return Err(refuse(
                            "unknown_key",
                            format!("unknown key {key}; {UNKNOWN_KEY}"),
                        )
                        .into());
                    }
                };
                out.push(char::from(control));
                continue;
            }
        };
        out.push_str(named);
    }
    Ok(out)
}

#[methods]
impl Daemon {
    async fn terminal_caller(&self, session: &str) -> Result<Session, HandlerError> {
        let caller = self
            .store
            .across_profiles("resolves the calling session and its profile")
            .session(session.trim())
            .await;
        caller.ok_or_else(|| "caller rule: attn terminal requires a live calling agent; run it inside an attn agent session".into())
    }

    async fn terminal_target(&self, caller: &Session, named: &str) -> Result<Target, HandlerError> {
        let named = named.trim();
        let store = self.store.for_profile(caller.profile_id.as_str());
        let mut matches = Vec::new();
        for binding in self.terminals.bindings() {
            let Some(session) = store.session(binding.session_id.as_str()).await else {
                continue;
            };
            let terminal = binding.terminal_id;
            if terminal.as_str() == named {
                return Ok(Target {
                    session,
                    terminal: terminal.into_inner(),
                });
            }
            if !named.is_empty() && terminal.as_str().starts_with(named) {
                matches.push(Target {
                    session,
                    terminal: terminal.into_inner(),
                });
            }
        }
        if matches.len() > 1 {
            let ids: Vec<&str> = matches.iter().map(|target| &*target.terminal).collect();
            return Err(format!(
                "target rule: {} matches terminals {}; use a longer terminal id",
                golang::quote(named),
                ids.join(", ")
            )
            .into());
        }
        if let Some(only) = matches.pop() {
            return Ok(only);
        }
        let session = self.terminal_session(caller, named).await?;
        let session = session.ok_or_else(|| refusal("not_found", format!("target rule: terminal {} not found in the caller's profile; `{{attn terminal ls --all}}` lists its terminals", golang::quote(named))))?;
        let mut terminals = self.terminals.of(session.id.as_str());
        if terminals.is_empty() {
            return Err(refusal(
                "invalid_input",
                format!(
                    "target rule: session {} shows in no terminal; a chat has none. `{{attn tile move}}` moves a chat, and `{{attn agent msg}}` and `{{attn agent peek}}` reach one",
                    session.id
                ),
            ));
        }
        if terminals.len() != 1 {
            return Err(refusal(
                "invalid_input",
                format!(
                    "target rule: session {} shows in {} terminals ({}); pass one terminal id from `{{attn terminal ls --all}}`",
                    session.id,
                    terminals.len(),
                    terminals.join(", ")
                ),
            ));
        }
        let terminal = terminals.remove(0);
        Ok(Target { session, terminal })
    }

    /// The session that an id, a crew member's name or a label names. None when nothing goes by it.
    async fn terminal_session(
        &self,
        caller: &Session,
        named: &str,
    ) -> Result<Option<Session>, HandlerError> {
        let profile = caller.profile_id.as_str();
        let store = self.store.for_profile(profile);
        let mut found = match self.resolve_live_session(named, profile).await {
            Err(NotOneSession::Ambiguous) => {
                return Err(refusal(
                    "invalid_input",
                    format!(
                        "target rule: {} matches multiple sessions; use a terminal id from `{{attn terminal ls --all}}`",
                        golang::quote(named)
                    ),
                ));
            }
            found => found.ok(),
        };
        if found.is_none() {
            if let Some(member) = self.crew_member_in(profile, named).await? {
                return Ok(store.session(member.binding_session.as_str()).await);
            }
            found = match self.live_session_named(named, profile).await {
                Err(NotOneSession::SeveralNamed(sessions)) => {
                    let several =
                        attnd_base::sessions::session_resolve::several_named(named, &sessions);
                    return Err(refusal("invalid_input", format!("target rule: {several}")));
                }
                found => found.ok(),
            };
        }
        match found {
            Some(found) => Ok(store.session(&found.id).await),
            None => Ok(None),
        }
    }

    async fn terminal_desktop(
        &self,
        caller: &Session,
        named: &str,
    ) -> Result<Desktop, HandlerError> {
        let store = self.store.for_profile(caller.profile_id.as_str());
        let (profile, desktops) = store.arrangement().await?;
        if !named.is_empty() {
            return Ok(profiles::resolve_desktop_ref(&profile, &desktops, named)?.clone());
        }
        let shows = |desktop: &Desktop| {
            desktop
                .panes
                .iter()
                .any(|pane| pane.session_id == caller.id)
        };
        let mut shown = desktops.into_iter().filter(shows);
        let found = shown
            .next()
            .ok_or("desktop rule: caller has no tile; pass --desktop <ref>")?;
        if shown.next().is_some() {
            return Err(
                "desktop rule: caller has terminals on several desktops; pass --desktop <ref>"
                    .into(),
            );
        }
        Ok(found)
    }

    async fn terminal_act(
        &self,
        caller: &Session,
        target: &Target,
        desktop: &str,
        action: &str,
    ) -> Result<(), HandlerError> {
        let terminal = &*target.terminal;
        let store = self.store.for_profile(caller.profile_id.as_str());
        let (_, desktops) = store.arrangement().await?;
        let shows =
            |desktop: &&Desktop| desktop.panes.iter().any(|pane| pane.runtime_id == terminal);
        let Some(placed) = desktops.iter().rfind(shows) else {
            let held = self.terminals.holder(terminal);
            return Err(match held.holds() {
                true => format!("terminal rule: terminal {terminal} is {held}, not on a desktop"),
                false => format!("terminal rule: terminal {terminal} has no tile"),
            }
            .into());
        };
        if self.terminal_desktop(caller, desktop).await?.id != placed.id {
            return Err(format!("desktop rule: terminal {terminal} is on another desktop; pass --desktop {} to act there", placed.id).into());
        }
        self.may_act_on_terminal(caller, target, action).await
    }

    async fn may_act_on_terminal(
        &self,
        caller: &Session,
        target: &Target,
        action: &str,
    ) -> Result<(), HandlerError> {
        if target.is_shell() {
            return Ok(());
        }
        self.require_act_on_session(caller.id.as_str(), &target.session, action)
            .await
    }

    async fn run_terminal_ls(
        self: &Arc<Self>,
        caller: &Caller,
        a: TerminalLsArgs,
    ) -> Result<Then, HandlerError> {
        let caller = self.terminal_caller(&caller.session).await?;
        if a.all && !a.desktop.is_empty() {
            return Err(usage("choose {all} or {desktop}").into());
        }
        let store = self.store.for_profile(caller.profile_id.as_str());
        let (_, desktops) = store.arrangement().await?;
        let only = match a.all {
            true => None,
            false => Some(self.terminal_desktop(&caller, &a.desktop).await?.id),
        };
        let mut terminals = Vec::new();
        for desktop in desktops {
            if only.as_ref().is_some_and(|only| *only != desktop.id) {
                continue;
            }
            let mut places = Vec::new();
            positions(&desktop.tree, "", &mut places);
            for pane in &desktop.panes {
                if pane.runtime_id.is_empty() {
                    continue;
                }
                let Some(session) = store.session(pane.session_id.as_str()).await else {
                    continue;
                };
                let session = self.session_for_broadcast(session).await;
                let place = places.iter().find(|(id, _)| *id == pane.pane_id);
                let terminal = &pane.runtime_id;
                let short = terminal.get(..SHORT_ID_LENGTH).unwrap_or(terminal);
                terminals.push(TerminalEntry {
                    terminal_id: attn_protocol::TerminalID::new(terminal),
                    short_id: short.into(),
                    name: self.session_display_name(&session),
                    desktop_id: desktop.id.clone(),
                    desktop_label: desktop.name.clone(),
                    position: Some(place.map(|(_, at)| at.clone()).unwrap_or_default()),
                    session_id: session.id,
                    agent: session.agent,
                    state: session.state,
                    opened_by: session.parent_session_id,
                });
            }
        }
        Then::answer(&TerminalListResult { terminals })
    }

    async fn run_terminal_open(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        a: TerminalOpenArgs,
    ) -> Result<Then, HandlerError> {
        let caller = self.terminal_caller(&caller.session).await?;
        let asked = Some(&*a.host).filter(|host| !host.is_empty());
        let host = self.resolve_caller_host(caller.id.as_str(), asked).await?;
        let line = shell_command(&a.command);
        if !line.is_empty() {
            self.require_command_marks(&host).await?;
        }
        let store = self.store.for_profile(caller.profile_id.as_str());
        let desktop = if a.desktop.is_empty() {
            self.terminal_desktop(&caller, "").await?
        } else {
            let profile = self.live_launch_profile(caller.profile_id.as_str()).await?;
            let id = self.resolve_desktop_target(&profile, &a.desktop).await?;
            match store.get_desktop(&id).await {
                Ok(desktop) => desktop,
                Err(err) if profile_not_found(&err) => Desktop {
                    id,
                    ..Desktop::default()
                },
                Err(err) => return Err(err.into()),
            }
        };
        let mut anchor = desktop.active_pane_id.clone();
        if a.desktop.is_empty() {
            let mut own = desktop
                .panes
                .iter()
                .filter(|pane| pane.session_id == caller.id);
            if let Some(pane) = own.next() {
                anchor = pane.pane_id.clone();
            }
            if own.next().is_some() {
                return Err("placement rule: caller has several terminal tiles; pass --desktop <ref> to open on that desktop".into());
            }
        }
        if a.down
            && let Some(pane) = self.last_opened_below(&caller, &desktop, &anchor).await
        {
            anchor = pane;
        }
        let cwd = if !a.cwd.is_empty() {
            a.cwd
        } else if host
            != self
                .machine_for(caller.host.as_deref().unwrap_or_default())
                .id()
        {
            "~".into()
        } else {
            caller.directory.as_unverified_str().into()
        };
        let session = SessionID::new(Uuid::new_v4().to_string());
        let spawn = SpawnSessionMessage {
            id: session.clone(),
            profile_id: caller.profile_id.clone(),
            agent: SHELL.into(),
            host: self.store.wire_host(&host),
            cwd,
            cols: 80,
            rows: 24,
            ..SpawnSessionMessage::new()
        };
        let policy = SpawnPolicy {
            launch_placement: Some(LaunchPlacement {
                desktop_id: desktop.id,
                anchor_pane_id: anchor,
                direction: if a.down { "horizontal" } else { "vertical" }.into(),
                ..LaunchPlacement::default()
            }),
            parent_session_id: caller.id.as_str().to_owned(),
            opened_by_agent: self.agent_opening_from(&caller).await,
            ..SpawnPolicy::default()
        };
        let placed = Box::pin(self.run_spawn_pipeline(spawn, policy, None)).await?;
        let terminal = self.primary_terminal(session.as_str()).await;
        if !line.is_empty() && a.wait_for_shell {
            self.type_first_command(ctx, terminal.as_str(), session.as_str(), &line, false)
                .await?;
        } else if !line.is_empty() {
            let command = TerminalOpenCommand {
                terminal: terminal.clone(),
                opener: caller.id.clone(),
                command: line.clone(),
                submitting: false,
            };
            let kept = self
                .store
                .record_terminal_open_command(command, self.clock.wall());
            kept.await.map_err(|err| format!("opened terminal {terminal}, but could not keep its command, so nothing will be typed: {err}"))?;
            self.type_opened_command(
                caller.id.into_inner(),
                terminal.as_str().to_owned(),
                session.as_str().to_owned(),
                line,
            );
        }
        Then::answer(&TerminalOpenResult {
            terminal_id: terminal,
            session_id: session,
            desktop_id: placed.desktop_id,
            pane_id: placed.pane_id,
        })
    }

    /// Empty for a terminal of the user.
    async fn agent_opening_from(&self, caller: &Session) -> SessionID {
        if caller.agent != SHELL {
            return caller.id.clone();
        }
        let of_agents = self.store.terminals_of_agents().await;
        of_agents.get(&caller.id).cloned().unwrap_or_default()
    }

    /// The tile of the shell that the caller opened last in the column of the anchor.
    async fn last_opened_below(
        &self,
        caller: &Session,
        desktop: &Desktop,
        anchor: &str,
    ) -> Option<String> {
        let store = self.store.for_profile(caller.profile_id.as_str());
        let mut newest = None;
        for pane in &desktop.panes {
            if !same_column(&desktop.tree, anchor, &pane.pane_id) {
                continue;
            }
            let Some(session) = store.session(pane.session_id.as_str()).await else {
                continue;
            };
            let opened =
                session.agent == SHELL && session.parent_session_id.as_ref() == Some(&caller.id);
            if !opened || !self.session_live(session.id.as_str()).await {
                continue;
            }
            let at = self.store.session_launched_at(session.id.as_str()).await;
            if newest.as_ref().is_none_or(|(newest, _)| at > *newest) {
                newest = Some((at, pane.pane_id.clone()));
            }
        }
        newest.map(|(_, pane)| pane)
    }

    async fn input_terminal(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Session,
        input: Input<'_>,
        run: Option<Run>,
    ) -> Result<(TerminalInputResult, Target), HandlerError> {
        let target = self.terminal_target(caller, input.target).await?;
        self.terminal_act(caller, &target, input.desktop, "type into")
            .await?;
        let terminal = &*target.terminal;
        let mut state = TerminalText::default();
        let mut last_block_id = None;
        if let Some(run) = run {
            if !target.is_shell() {
                return Err(
                    "run rule: run requires a shell; use send to type into an agent".into(),
                );
            }
            ended(ctx)?;
            state = self.ready_for_command(ctx, terminal, &run).await?;
            last_block_id = Some(state.last_block_id.clone());
        }
        ended(ctx)?;
        self.type_input(ctx, terminal, &state, input.data).await?;
        let result = TerminalInputResult {
            terminal_id: attn_protocol::TerminalID::new(terminal),
            last_block_id,
        };
        Ok((result, target))
    }

    /// The shell's screen once it can take a command.
    async fn ready_for_command(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
        run: &Run,
    ) -> Result<TerminalText, HandlerError> {
        let mut state = self.read_terminal_screen(ctx, terminal).await?;
        if let Some(typed) = self.typed_command_of(terminal, &state)
            && run.wait_for_shell
        {
            self.await_typed_command_finish(ctx, terminal, &typed)
                .await?;
            ended(ctx)?;
            state = self.read_terminal_screen(ctx, terminal).await?;
        }
        if !state.integration_seen && run.wait {
            let (prompt, _limit) = ctx.with_timeout(FIRST_PROMPT_TRIPWIRE);
            self.wait_for_first_prompt(&prompt, terminal).await?;
            state = self.read_terminal_screen(&prompt, terminal).await?;
        }
        if self.typed_command_unfinished(terminal, &state) {
            return Err("prompt rule: the command attn typed into this shell has not finished; read the terminal, and run again once it shows its prompt".into());
        }
        if !state.at_prompt {
            return Err(
                "prompt rule: shell is busy; use send to type into its running program".into(),
            );
        }
        Ok(state)
    }

    async fn run_terminal_run(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        a: TerminalRunArgs,
    ) -> Result<Then, HandlerError> {
        let caller = self.terminal_caller(&caller.session).await?;
        let (ctx, _done) = terminal_deadline(ctx, &a.timeout)?;
        let input = Input {
            target: &a.terminal,
            desktop: &a.desktop,
            data: a.command + "\r",
        };
        let run = Run {
            wait: a.wait,
            wait_for_shell: a.wait_for_shell,
        };
        let typed = self.input_terminal(&ctx, &caller, input, Some(run)).await;
        let (typed, target) = typed.map_err(|err| timed_out(&ctx, err))?;
        if !a.wait {
            return Then::answer(&TerminalRunResult {
                terminal_id: Some(typed.terminal_id),
                last_block_id: typed.last_block_id,
                ..TerminalRunResult::default()
            });
        }
        let wait = TerminalWaitBlockMessage {
            until: attn_protocol::TerminalWaitUntil::Prompt,
            after_block_id: typed.last_block_id,
            ..TerminalWaitBlockMessage::new()
        };
        let waited = self.wait_terminal(&ctx, &target, wait).await;
        let waited = waited.map_err(|err| timed_out(&ctx, err))?;
        Then::answer(&TerminalRunResult {
            block: waited.block,
            exited: waited.exited,
            exit_code: waited.exit_code,
            ..TerminalRunResult::default()
        })
    }

    async fn run_terminal_send(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        a: TerminalSendArgs,
    ) -> Result<Then, HandlerError> {
        let caller = self.terminal_caller(&caller.session).await?;
        let data = match (a.text, &*a.keys) {
            (Some(text), []) => text,
            (None, [_, ..]) => key_bytes(&a.keys)?,
            _ => return Err(usage("send needs exactly one of {text} or {keys}").into()),
        };
        let input = Input {
            target: &a.terminal,
            desktop: &a.desktop,
            data,
        };
        let (typed, _) = self.input_terminal(ctx, &caller, input, None).await?;
        Then::answer(&typed)
    }

    async fn run_terminal_read(
        self: &Arc<Self>,
        caller: &Caller,
        a: TerminalReadArgs,
    ) -> Result<Then, HandlerError> {
        let caller = self.terminal_caller(&caller.session).await?;
        let mode = match &*a.mode {
            "" => attn_protocol::TerminalReadMode::Screen,
            _ => attn_protocol::TerminalReadMode::from_wire(a.mode),
        };
        if let Some(lines) = a.lines {
            if lines < 1 {
                return Err(usage(format!("{{lines}} must be positive; got {lines}")).into());
            }
            if mode != attn_protocol::TerminalReadMode::Scrollback {
                return Err(usage("{lines} reads the scrollback only").into());
            }
        }
        let read = TerminalReadTextMessage {
            terminal_id: attn_protocol::TerminalID::new(
                self.terminal_target(&caller, &a.terminal).await?.terminal,
            ),
            mode,
            lines: a.lines.unwrap_or_default(),
            ..TerminalReadTextMessage::new()
        };
        let read: TerminalText = self.call(&CancelCtx::background(), read).await?;
        Then::answer(&TerminalReadResult {
            text: read.text,
            block: read.block,
        })
    }

    async fn run_terminal_wait(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        a: TerminalWaitArgs,
    ) -> Result<Then, HandlerError> {
        let caller = self.terminal_caller(&caller.session).await?;
        let until = match attn_protocol::TerminalWaitUntil::parse_known(&a.until) {
            Some(
                until @ (attn_protocol::TerminalWaitUntil::Prompt
                | attn_protocol::TerminalWaitUntil::Exit),
            ) => until,
            _ => return Err(usage("{until} must be prompt or exit").into()),
        };
        let (ctx, _done) = terminal_deadline(ctx, &a.timeout)?;
        let target = self.terminal_target(&caller, &a.terminal).await?;
        let typed = self.terminals.typed.lock().get(&target.terminal).cloned();
        let wait = match typed.filter(|typed| {
            until == attn_protocol::TerminalWaitUntil::Prompt && typed.may_still_finish()
        }) {
            Some(typed) => typed.finished_when(),
            None => TerminalWaitBlockMessage {
                until,
                ..TerminalWaitBlockMessage::new()
            },
        };
        let waited = self.wait_terminal(&ctx, &target, wait).await;
        let mut waited = waited.map_err(|err| timed_out(&ctx, err))?;
        waited.block = None;
        Then::answer(&waited)
    }

    async fn wait_terminal(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        target: &Target,
        mut wait: TerminalWaitBlockMessage,
    ) -> Result<TerminalWaitResult, HandlerError> {
        if wait.until == attn_protocol::TerminalWaitUntil::Prompt && !target.is_shell() {
            return Err("prompt rule: wait --until prompt requires a shell; use wait --until exit for an agent".into());
        }
        wait.terminal_id = attn_protocol::TerminalID::new(&target.terminal);
        let waited: Result<TerminalWaitResult, HandlerError> = self.call(ctx, wait).await;
        let session = &target.session;
        if waited.is_err()
            && ctx.err().is_none()
            && self.terminals.of(session.id.as_str()) == [&*target.terminal]
        {
            let store = self.store.for_profile(session.profile_id.as_str());
            if let Some(exit) = store.session_exit(session.id.as_str()).await {
                return Ok(TerminalWaitResult {
                    exited: Some(true),
                    exit_code: Some(exit.code),
                    ..TerminalWaitResult::default()
                });
            }
        }
        waited
    }

    async fn run_terminal_move(
        self: &Arc<Self>,
        caller: &Caller,
        a: TerminalMoveArgs,
    ) -> Result<Then, HandlerError> {
        let caller = self.terminal_caller(&caller.session).await?;
        let named = match &*a.terminal {
            "" => caller.id.as_str(),
            named => named,
        };
        let target = self.terminal_target(&caller, named).await?;
        self.may_act_on_terminal(&caller, &target, "move").await?;
        let Target { session, terminal } = target;
        let profile = self.live_launch_profile(session.profile_id.as_str()).await;
        let profile = profile.map_err(|err| format!("session {}: {err}", session.id))?;
        let desktop = self.resolve_desktop_target(&profile, &a.desktop).await?;
        let moved = self
            .store
            .move_terminal_to_desktop(&terminal, session.id.as_str(), &desktop, &session.label)
            .await?;
        let from = moved.leaf_move.source.id;
        let mut result = TerminalMoveResult {
            terminal_id: attn_protocol::TerminalID::new(terminal),
            session_id: session.id,
            desktop_id: moved.leaf_move.target.id,
            pane_id: moved.leaf_move.final_leaf_id,
            desktop_created: moved.created.then_some(true),
            ..TerminalMoveResult::default()
        };
        if moved.placed {
            self.publish_arrangement_changed(profile.id.as_str()).await;
        } else if from.is_empty() {
            result.unchanged = Some(true);
        } else {
            result.from_desktop_id = Some(from);
            self.publish_arrangement(profile.id.as_str(), &moved.leaf_move.moved)
                .await;
        }
        Then::answer(&result)
    }

    async fn run_terminal_close(
        self: &Arc<Self>,
        caller: &Caller,
        a: TerminalCloseArgs,
    ) -> Result<Then, HandlerError> {
        let caller = self.terminal_caller(&caller.session).await?;
        let target = self.terminal_target(&caller, &a.terminal).await?;
        if !target.is_shell() {
            return Err(refusal("invalid_input", "close rule: terminal close only closes shells; use `{attn agent close}` for an agent".into()));
        }
        self.terminal_act(&caller, &target, &a.desktop, "close")
            .await?;
        let closed = SessionClose {
            by: Some(Party::session(caller.id.as_str()).actor()),
            reason: "shell closed by attn terminal close".into(),
            ..SessionClose::default()
        };
        let closing = self.begin_session_close(target.session.id.as_str(), closed, None);
        let teardown = closing.await?;
        let d = self.clone();
        let finish = async move { drop(d.finish_session_close(teardown).await) };
        Ok(Then {
            after: Some(Box::pin(finish)),
            ..Then::answer::<HandlerError>(&TerminalCloseResult {
                terminal_id: attn_protocol::TerminalID::new(target.terminal),
            })?
        })
    }
}
