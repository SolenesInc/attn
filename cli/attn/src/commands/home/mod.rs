mod help_generated;
mod table_generated;

use super::support::{
    client, format_bytes, has_help_flag, parse_at_most, parse_interspersed, parse_or_exit,
};
use super::{Run, Stop, print_json, print_stdout};
use crate::client::{Reply, SendError};
use crate::command::{self, Command, Family, Parsed};
use attn::go::flag::{Flag, FlagDefault, FlagError, FlagSet};
use attn::go::json;
use attn_protocol::{
    HomeFixResult, HomeMove, HomeMoveAgent, HomeMoveMessage, HomeMoveProgress,
    HomeMoveRollbackMessage, HomeMoveStatusMessage, HomePath, HomePathsResult,
};
use serde::Serialize;
use std::collections::HashMap;
use std::fmt::Write;
use std::io::IsTerminal;

struct Home;

pub fn run(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    let verb = args.first().map_or("", String::as_str);
    let action: fn(&mut Run<'_>, &[String]) -> Result<(), Stop> = match verb {
        "move" => move_home,
        "status" => status,
        "rollback" => rollback,
        _ => return command::run_group(run, &Home, args),
    };
    run.path = format!("home {verb}");
    let rest = &args[1..];
    if has_help_flag(rest) {
        print_stdout(help_generated::help(verb));
        return Ok(());
    }
    action(run, rest)
}

impl Family for Home {
    fn group(&self) -> &'static str {
        "home"
    }

    fn flags(&self) -> &'static [&'static str] {
        table_generated::FLAGS
    }

    fn commands(&self) -> &'static [Command] {
        table_generated::COMMANDS
    }

    fn group_help(&self) -> &'static str {
        help_generated::GROUP_HELP
    }

    fn help(&self, verb: &str) -> &'static str {
        help_generated::help(verb)
    }

    fn usage(&self, verb: &str) -> &'static str {
        help_generated::usage(verb)
    }

    fn present(
        &self,
        run: &mut Run<'_>,
        cmd: &Command,
        _parsed: &Parsed,
        reply: &Reply,
    ) -> Result<(), Stop> {
        if cmd.name == "fix" {
            let fixed: HomeFixResult = command::decode(run, self, cmd, &command::result(reply))?;
            print_stdout(&fix_said(&fixed));
            return Ok(());
        }
        let result: HomePathsResult = command::decode(run, self, cmd, &command::result(reply))?;
        if result.paths.is_empty() {
            print_stdout("every path the home's records name exists on this machine\n");
            return Ok(());
        }
        let mut out = String::new();
        for path in &result.paths {
            fix_row(&mut out, "", path);
        }
        if let Some(seed) = &result.fix_seed {
            let _ = writeln!(
                out,
                "seed {seed} hands these to an agent: attn seed show {seed}"
            );
        }
        print_stdout(&out);
        Ok(())
    }
}

/// What attn home fix says it did with the fix seed.
fn fix_said(fixed: &HomeFixResult) -> String {
    let seed = format!("{} ({})", fixed.seed, fixed.step_slug);
    let said = match (&fixed.session_id, fixed.open) {
        (_, true) => format!(
            "{} is already open, and {} is fixing the paths: attn seed show {}",
            fixed.seed, fixed.tender, fixed.seed
        ),
        (Some(session), false) => {
            format!("started a new agent on the home, session {session}, with seed {seed}")
        }
        (None, false) => format!("gave seed {seed} to {}", fixed.tender),
    };
    format!("{said}\nattn home paths lists what is left\n")
}

fn json_flag() -> Flag<'static> {
    Flag {
        name: "json",
        default: FlagDefault::Bool(false),
        usage: "print the move as JSON",
    }
}

fn move_home(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    let mut flags = FlagSet::new(
        "home move",
        &[
            json_flag(),
            Flag {
                name: "check",
                default: FlagDefault::Bool(false),
                usage: "only run the checks",
            },
            Flag {
                name: "via",
                default: FlagDefault::String(""),
                usage: "the ssh destination by which the new home reaches this machine",
            },
        ],
    );
    let positionals = match parse_interspersed(run, &mut flags, args) {
        Ok(positionals) => positionals,
        Err(error) => {
            eprint!("{}", flags.output());
            return Err(Stop(u8::from(error != FlagError::Help) * 2));
        }
    };
    let [machine] = positionals.as_slice() else {
        eprintln!("usage: attn home move [--check] [--via <ssh-destination>] [--json] <machine>");
        return Err(Stop(2));
    };
    let via = flags.string("via").to_string();
    let message = HomeMoveMessage {
        machine: machine.clone(),
        check: flags.bool("check").then_some(true),
        via: (!via.is_empty()).then_some(via),
        ..HomeMoveMessage::new()
    };
    let answer = follow_move(run, &message, machine)?;
    report(&flags, &answer)
}

/// Sends the move and prints each step to stderr as it begins, with the copy's bytes, until the
/// move's answer comes.
fn follow_move(run: &mut Run<'_>, message: &HomeMoveMessage, to: &str) -> Result<HomeMove, Stop> {
    let mut steps = Steps {
        to,
        live: std::io::stderr().is_terminal(),
        copied: None,
        agents: HashMap::new(),
    };
    let answer = client(run).open_stream(message).and_then(|mut stream| {
        loop {
            let reply = stream.next_reply()?;
            if !reply.present("home_move_progress") {
                break reply.value::<HomeMove>("home_move");
            }
            steps.show(&reply.value::<HomeMoveProgress>("home_move_progress")?);
        }
    });
    steps.end();
    answer.map_err(|error| failed(run, &error))
}

/// A move's steps on stderr. The copy's bytes update in place on a terminal; elsewhere they print
/// once, when the copy ends.
struct Steps<'a> {
    to: &'a str,
    live: bool,
    copied: Option<String>,
    agents: HashMap<attn_protocol::SessionID, attn_protocol::HomeMoveAgentState>,
}

impl Steps<'_> {
    fn show(&mut self, progress: &HomeMoveProgress) {
        if let Some(waiting) = &progress.waiting {
            for agent in waiting {
                if self.agents.get(&agent.session_id) != Some(&agent.state) {
                    self.agents
                        .insert(agent.session_id.clone(), agent.state.clone());
                    eprintln!("  {}: {}", agent.name, waiting_state(agent));
                }
            }
            return;
        }
        if let (Some(bytes), Some(total)) = (progress.bytes, progress.total) {
            let line = format!("  {} of {}", format_bytes(bytes), format_bytes(total));
            if self.live {
                eprint!("\r{line}\x1b[K");
            }
            self.copied = Some(line);
            return;
        }
        self.end();
        match progress.step.as_str() {
            "wrap-up" => eprintln!("Wrap up the home's agents"),
            "fence" => eprintln!("Stop changes"),
            "copy" => eprintln!("Copy to {}", self.to),
            "build" => eprintln!("Build database"),
            "commit" => eprintln!("Switch roles"),
            other => eprintln!("{other}"),
        }
    }

    fn end(&mut self) {
        if let Some(line) = self.copied.take() {
            if self.live {
                eprintln!();
            } else {
                eprintln!("{line}");
            }
        }
    }
}

fn failed(run: &mut Run<'_>, error: &SendError) -> Stop {
    run.record_send_error(error);
    eprintln!("{}: {error}", run.path);
    Stop(1)
}

fn status(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    let mut flags = FlagSet::new("home status", &[json_flag()]);
    parse_or_exit(run, &mut flags, args)?;
    let answer = call(run, &HomeMoveStatusMessage::new())?;
    report(&flags, &answer)
}

fn rollback(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    let mut flags = FlagSet::new("home rollback", &[json_flag()]);
    parse_at_most(run, &mut flags, args, 0)?;
    let answer = call(run, &HomeMoveRollbackMessage::new())?;
    report(&flags, &answer)
}

fn call<T: Serialize>(run: &mut Run<'_>, message: &T) -> Result<HomeMove, Stop> {
    client(run)
        .call(message)
        .and_then(|reply| reply.value::<HomeMove>("home_move"))
        .map_err(|error| failed(run, &error))
}

fn report(flags: &FlagSet, answer: &HomeMove) -> Result<(), Stop> {
    if flags.bool("json") {
        if let Ok(compact) = json::encode(answer) {
            print_json(&compact);
        }
    } else {
        print_stdout(&describe(answer));
    }
    let failed = answer.error.is_some() || answer.step == "refused";
    if failed { Err(Stop(1)) } else { Ok(()) }
}

fn describe(answer: &HomeMove) -> String {
    let mut out = String::new();
    let from = answer.from.as_deref().unwrap_or("");
    let to = answer.to.as_deref().unwrap_or("");
    let _ = match answer.id.as_deref() {
        Some(id) => writeln!(out, "move {id} from {from} to {to}: {}", answer.step),
        None if answer.step == "none" => writeln!(out, "no move on this machine"),
        None => writeln!(out, "move from {from} to {to}: {}", answer.step),
    };
    for check in &answer.checks {
        let mark = if check.ok { "ok" } else { "refused" };
        let _ = match check.detail.as_deref() {
            Some(detail) => writeln!(out, "  {mark:<8}{}: {detail}", check.name),
            None => writeln!(out, "  {mark:<8}{}", check.name),
        };
    }
    let group = |state: &str| -> Vec<&HomePath> {
        answer
            .paths
            .iter()
            .filter(|path| path.state == state)
            .collect()
    };
    let (follows, same, missing) = (group("follows"), group("same"), group("missing"));
    if !follows.is_empty() {
        let _ = writeln!(out, "paths that follow to {to}'s copy of the Notebook:");
        for path in follows {
            let moved = path.to.as_deref().unwrap_or("");
            let _ = writeln!(out, "  {}  {} -> {moved}", label(path), path.path);
        }
    }
    if !same.is_empty() {
        let _ = writeln!(out, "paths {to} has unchanged:");
        for path in same {
            let _ = writeln!(out, "  {}  {}", label(path), path.path);
        }
    }
    if !missing.is_empty() {
        let _ = writeln!(out, "paths that won't work on {to} until you fix them:");
        for path in missing {
            fix_row(&mut out, "  ", path);
        }
    }
    for agent in answer.agents.iter().flatten() {
        let _ = writeln!(out, "  agent   {}: {}", agent.name, checked_state(agent));
    }
    if answer.step == "wrapping-up" {
        let _ = writeln!(
            out,
            "  note    the move waits for your letter: write it and file it with `attn handoff`; the move goes on once you have"
        );
    }
    if answer.sleeps == Some(true) {
        let _ = writeln!(out, "  note    while {to} sleeps, the home is down");
    }
    if answer.waits_for_target == Some(true) {
        let _ = writeln!(
            out,
            "  note    this home runs no background jobs and no phone link until {to} is its outpost again; run `attn home rollback` again to stop waiting"
        );
    }
    if let Some(error) = answer.error.as_deref() {
        let _ = writeln!(out, "error: {error}");
    }
    out
}

fn label(path: &HomePath) -> String {
    format!("{} · {}", path.name, path.field)
}

/// A path that doesn't exist on the home's machine: where it points, the remote it was a clone of,
/// what breaks, and the command that fixes it.
fn fix_row(out: &mut String, indent: &str, path: &HomePath) {
    let _ = match path.remote.as_deref() {
        Some(remote) => writeln!(out, "{indent}{}  {}  ({remote})", label(path), path.path),
        None => writeln!(out, "{indent}{}  {}", label(path), path.path),
    };
    let _ = writeln!(out, "{indent}    {}", path.effect);
    let _ = writeln!(out, "{indent}    fix: {}", path.fix);
}

/// An agent's state as the wrap-up follows it.
fn waiting_state(agent: &HomeMoveAgent) -> String {
    match &agent.state {
        attn_protocol::HomeMoveAgentState::InSession => {
            "in session; ask it to close with `attn crew close`".to_string()
        }
        attn_protocol::HomeMoveAgentState::WritingLetter => "writing its letter".to_string(),
        attn_protocol::HomeMoveAgentState::Closed => "wrote its letter and closed".to_string(),
        attn_protocol::HomeMoveAgentState::Running => format!(
            "running; the move waits for it to finish, or stop the run with `attn agent close {} -m <why>`",
            agent.session_id
        ),
        attn_protocol::HomeMoveAgentState::Finished => "finished".to_string(),
        attn_protocol::HomeMoveAgentState::Stopped => {
            "stopped; the Chief checks whether it needs resuming".to_string()
        }
        attn_protocol::HomeMoveAgentState::Unrecognized(other) => other.clone(),
    }
}

/// An agent's state as a move's answer names it: what the move does with it, or did.
fn checked_state(agent: &HomeMoveAgent) -> String {
    match &agent.state {
        attn_protocol::HomeMoveAgentState::InSession => {
            "in session; it writes its letter and closes before the move".to_string()
        }
        attn_protocol::HomeMoveAgentState::Running => {
            "running; the move waits for it to finish".to_string()
        }
        _ => waiting_state(agent),
    }
}
