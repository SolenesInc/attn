mod help_generated;
mod table_generated;

use super::{Run, Stop, print_stdout};
use crate::client::{Client, Reply};
use crate::command::{self, Command, Family, Parsed};
use attn_protocol::{
    SurfaceCloseResult, SurfaceListResult, SurfaceOpenResult, SurfacePressResult,
    SurfaceReadResult, SurfaceShotResult, SurfaceStreamMessage,
};
use std::fmt::Write as _;
use std::io::{self, BufRead, BufReader, Write as _};
use std::net::Shutdown;
use std::process::{Command as ProcessCommand, Stdio};

struct Surface;

pub fn run(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    if let Some(first) = args.first().map(String::as_str)
        && first == "open"
        && !asks_for_help(&args[1..])
    {
        return run_open(run, &args[1..]);
    }
    if let Some(first) = args.first().map(String::as_str)
        && first == "read"
        && !asks_for_help(&args[1..])
        && let Some(path) = offline_read_path(run, &args[1..])
    {
        return run_plain_offline(Some(&path));
    }
    command::run_group(run, &Surface, args)
}

fn asks_for_help(args: &[String]) -> bool {
    args.iter()
        .any(|a| matches!(a.as_str(), "-h" | "--help" | "help"))
}

fn offline_read_path(run: &Run<'_>, args: &[String]) -> Option<String> {
    let client = Client::new(run.paths, "", &run.terminal);
    if client.is_running() {
        return None;
    }
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--path" {
            return args.get(i + 1).cloned();
        }
        if let Some(val) = args[i].strip_prefix("--path=") {
            return Some(val.to_string());
        }
        i += 1;
    }
    None
}

fn run_open(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    let mut path: Option<String> = None;
    let mut title: Option<String> = None;
    let mut id: Option<String> = None;
    let mut profile: Option<String> = None;
    let mut session: Option<String> = None;
    let mut no_focus = false;
    let mut json_out = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--title" => {
                i += 1;
                title = args.get(i).cloned();
            }
            "--id" => {
                i += 1;
                id = args.get(i).cloned();
            }
            "--profile" => {
                i += 1;
                profile = args.get(i).cloned();
            }
            "--session" => {
                i += 1;
                session = args.get(i).cloned();
            }
            "--no-focus" => no_focus = true,
            "--json" => json_out = true,
            arg if arg.starts_with("--title=") => {
                title = Some(arg.trim_start_matches("--title=").to_string());
            }
            arg if arg.starts_with("--id=") => {
                id = Some(arg.trim_start_matches("--id=").to_string());
            }
            arg if arg.starts_with("--profile=") => {
                profile = Some(arg.trim_start_matches("--profile=").to_string());
            }
            arg if arg.starts_with("--session=") => {
                session = Some(arg.trim_start_matches("--session=").to_string());
            }
            "-" => path = Some("-".to_string()),
            arg if arg.starts_with('-') => {
                let mut forwarded = vec!["open".to_string()];
                forwarded.extend_from_slice(args);
                return command::run_group(run, &Surface, &forwarded);
            }
            arg => {
                if path.is_none() {
                    path = Some(arg.to_string());
                } else {
                    let mut forwarded = vec!["open".to_string()];
                    forwarded.extend_from_slice(args);
                    return command::run_group(run, &Surface, &forwarded);
                }
            }
        }
        i += 1;
    }

    let client = Client::new(run.paths, "", &run.terminal);
    let is_stream = matches!(path.as_deref(), None | Some("-"));
    let has_session =
        session.as_deref().is_some_and(|s| !s.trim().is_empty()) || !run.terminal.is_empty();
    if !client.is_running() || (!is_stream && !has_session) {
        let file = path.as_deref().filter(|p| *p != "-");
        return run_plain_offline(file);
    }

    if !is_stream {
        let mut forwarded = vec!["open".to_string()];
        forwarded.extend_from_slice(args);
        return command::run_group(run, &Surface, &forwarded);
    }

    let dir = std::env::current_dir()
        .ok()
        .map(|d| d.display().to_string());
    let msg = SurfaceStreamMessage {
        directory: dir,
        no_focus: no_focus.then_some(true),
        profile_id: profile.map(attn_protocol::ProfileRef::new),
        session_id: session.map(attn_protocol::SessionID::new),
        surface: id,
        title,
        ..SurfaceStreamMessage::new()
    };
    run_stream(run, &client, &msg, json_out)
}

fn run_stream(
    run: &mut Run<'_>,
    client: &Client<'_>,
    msg: &SurfaceStreamMessage,
    json_out: bool,
) -> Result<(), Stop> {
    let conn = client
        .open_duplex(msg)
        .map_err(|error| run.fail_send("attn surface open", &error))?;
    let mut reader = BufReader::new(conn.try_clone().map_err(|e| {
        eprintln!("attn surface open: {e}");
        Stop(1)
    })?);
    let mut ack_line = String::new();
    if let Err(e) = reader.read_line(&mut ack_line) {
        eprintln!("attn surface open: {e}");
        return Err(Stop(1));
    }
    let ack: serde_json::Value = serde_json::from_str(&ack_line).unwrap_or_default();
    if ack.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
        let err = ack
            .get("error")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("daemon refused surface stream");
        eprintln!("attn surface open: {err}");
        return Err(Stop(1));
    }
    if json_out {
        print_stdout(&ack_line);
    }

    let mut writer = conn;
    let stdin_thread = std::thread::spawn(move || {
        let stdin = io::stdin();
        let mut line = String::new();
        let mut handle = stdin.lock();
        loop {
            line.clear();
            match handle.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if writer.write_all(line.as_bytes()).is_err() {
                        break;
                    }
                    let _ = writer.flush();
                }
            }
        }
        let _ = writer.shutdown(Shutdown::Write);
    });

    let stdout = io::stdout();
    let mut out = stdout.lock();
    let mut incoming = String::new();
    loop {
        incoming.clear();
        match reader.read_line(&mut incoming) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if out.write_all(incoming.as_bytes()).is_err() {
                    break;
                }
                let _ = out.flush();
            }
        }
    }
    drop(stdin_thread);
    Ok(())
}

fn run_plain_offline(file: Option<&str>) -> Result<(), Stop> {
    let attnd = crate::route::attnd_beside_this_binary().map_err(|error| {
        eprintln!("attn surface: find attnd beside this executable: {error}");
        Stop(1)
    })?;
    let mut cmd = ProcessCommand::new(&attnd);
    cmd.arg("_surface-plain");
    if let Some(file) = file {
        cmd.arg(file);
    }
    cmd.stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    let status = cmd.status().map_err(|error| {
        eprintln!("attn surface: run attnd: {error}");
        Stop(1)
    })?;
    if status.success() {
        Ok(())
    } else {
        Err(Stop(u8::try_from(status.code().unwrap_or(1)).unwrap_or(1)))
    }
}

impl Family for Surface {
    fn group(&self) -> &'static str {
        "surface"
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
        let result = command::result(reply);
        let out = match cmd.name {
            "guide" => command::decode::<String>(run, self, cmd, &result)?,
            "open" => {
                let opened: SurfaceOpenResult = command::decode(run, self, cmd, &result)?;
                let mut out = format!(
                    "{}  {}  ({} node{})\n",
                    opened.surface,
                    opened.address,
                    opened.nodes,
                    if opened.nodes == 1 { "" } else { "s" }
                );
                if let Some(refused) = &opened.refused {
                    for r in refused {
                        let _ = writeln!(out, "refused: {}", r.reason);
                    }
                }
                out
            }
            "ls" => {
                let listed: SurfaceListResult = command::decode(run, self, cmd, &result)?;
                if listed.surfaces.is_empty() {
                    "no open surfaces in this profile\n".to_string()
                } else {
                    let mut out = String::new();
                    for s in &listed.surfaces {
                        let title = s.title.as_deref().unwrap_or("");
                        let mode = if s.streaming == Some(true) {
                            "  streaming"
                        } else {
                            ""
                        };
                        let _ = writeln!(
                            out,
                            "{}  {}  {}  ({} node{}){mode}",
                            s.surface,
                            title,
                            s.address,
                            s.nodes,
                            if s.nodes == 1 { "" } else { "s" }
                        );
                    }
                    out
                }
            }
            "read" => {
                let read: SurfaceReadResult = command::decode(run, self, cmd, &result)?;
                let mut out = read.plain;
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                if let Some(refused) = &read.refused {
                    for r in refused {
                        let _ = writeln!(out, "refused: {}", r.reason);
                    }
                }
                if let Some(answers) = &read.answers {
                    for (k, v) in answers {
                        let _ = writeln!(out, "answer: {k} = {v}");
                    }
                }
                out
            }
            "shot" => {
                let shot: SurfaceShotResult = command::decode(run, self, cmd, &result)?;
                format!("{} ({}x{})\n", shot.file, shot.width, shot.height)
            }
            "press" => {
                let pressed: SurfacePressResult = command::decode(run, self, cmd, &result)?;
                match pressed.missed.as_deref() {
                    Some(missed) if !missed.is_empty() => {
                        format!("missed: {}\n", missed.join(", "))
                    }
                    _ => "ok\n".to_string(),
                }
            }
            "close" => {
                let closed: SurfaceCloseResult = command::decode(run, self, cmd, &result)?;
                format!("closed {}\n", closed.surface)
            }
            _ => return command::print_result(run, self, cmd, &result),
        };
        print_stdout(&out);
        Ok(())
    }
}
