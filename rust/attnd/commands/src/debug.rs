use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;

use attn::go::flag::{Flag, FlagDefault, FlagSet};
use attn_foundation::config;
use attn_rt::golang::filepath;
use attn_rt::golang::text::PathError;
use attn_rt::{clock, golang};

use crate::analytics::{
    OnFlagError, UNKNOWN_COMMAND, exit, parse_flags, record_usage_error, set_command_path,
};
use crate::debug_read::{
    cutoff, filter_kind, filter_since, grep_lines, print_lines, read_lines, tail_lines,
};
use crate::{debug_attention, is_help_arg};
use attnd_base::commands::disk;
use attnd_base::commands::output::write_stdout;
use attnd_base::{errprint, errprintln, outprint, outprintln};

const HELP: &str = r#"usage: attn debug <command>

commands:
  ls
        list the instance's debug artifacts: files under the frontend's debug
        directory (name, size, mtime) and the daemon.log path/size
  incidents [--tail N] [--grep PATTERN] [--json]
        print lines from terminal-incidents.jsonl (auto-captured render bugs)
  diagnostics [--tail N] [--grep PATTERN] [--json]
        print lines from terminal-diagnostics.jsonl (lifecycle stream)
  input [--tail N] [--grep PATTERN] [--json]
        print terminal input decisions, focus/composition state and PTY receipts;
        export with: attn debug input --tail 0 > attn-input-dump.jsonl
  attention [--tail N] [--since DUR] [--session ID] [--json]
        print the attention supervisor's decision log: each verdict with its
        checkpoint, decider and reason, and what the user did next; --json
        prints the raw lines, which hold the facts the supervisor judged
  daemon-log [--tail N] [--since DUR] [--grep PATTERN]
        print lines from the instance's daemon.log; --since takes a Go
        duration (e.g. 10m, 1h) and filters to lines timestamped within it

flags:
  --tail N        only the last N lines (default 50; 0 means no limit)
  --grep PATTERN  only lines matching this Go regexp
  --json          accepted as a no-op alias on incidents/diagnostics: the
                  JSONL files already hold one machine-readable JSON object
                  per line, so both commands always print raw lines verbatim

All commands honor the active ATTN_INSTANCE, the same as the rest of the CLI.
"#;

const INCIDENTS_FILE: &str = "terminal-incidents.jsonl";

const DIAGNOSTICS_FILE: &str = "terminal-diagnostics.jsonl";

pub fn run(args: &[String]) {
    let Some((word, rest)) = args.split_first().filter(|(word, _)| !is_help_arg(word)) else {
        return outprint!("{HELP}");
    };
    let run: fn(&[String]) = match word.as_str() {
        "ls" => ls,
        "incidents" => |args| jsonl(INCIDENTS_FILE, "debug incidents", "", args),
        "diagnostics" => |args| jsonl(DIAGNOSTICS_FILE, "debug diagnostics", "", args),
        "input" => |args| jsonl(DIAGNOSTICS_FILE, "debug input", "input", args),
        "attention" => debug_attention::run,
        "daemon-log" => daemon_log,
        _ => {
            record_usage_error("debug", UNKNOWN_COMMAND);
            errprintln!("debug: unknown command {}", golang::quote(word));
            errprint!("{HELP}");
            exit(2);
        }
    };
    set_command_path(&format!("debug {word}"));
    if rest.iter().any(|arg| is_help_arg(arg)) {
        return outprint!("{HELP}");
    }
    run(rest);
}

pub(super) const TAIL: Flag<'_> = Flag {
    name: "tail",
    default: FlagDefault::Int(50),
    usage: "",
};

pub(super) const fn text_flag(name: &str) -> Flag<'_> {
    Flag {
        name,
        default: FlagDefault::String(""),
        usage: "",
    }
}

pub(super) const JSON: Flag<'_> = Flag {
    name: "json",
    default: FlagDefault::Bool(false),
    usage: "",
};

/// The flags of a command that takes nothing else.
pub(super) fn only_flags<'a>(command: &'a str, flags: &[Flag<'a>], args: &[String]) -> FlagSet<'a> {
    let flags = known_flags(command, flags, args);
    if !flags.args().is_empty() {
        let args = flags.args().join(" ");
        errprintln!("{command}: unexpected arguments: [{args}]");
        exit(2);
    }
    flags
}

fn known_flags<'a>(command: &'a str, flags: &[Flag<'a>], args: &[String]) -> FlagSet<'a> {
    let mut flags = FlagSet::new(command, flags);
    if let Err(err) = parse_flags(&mut flags, args, OnFlagError::Return) {
        errprintln!("{command}: {err}");
        exit(2);
    }
    flags
}

fn ls(args: &[String]) {
    known_flags("debug ls", &[], args);
    let failed = |op, path: &str, err| -> ! {
        errprintln!("debug ls: {}", PathError::new(op, path, err));
        exit(1);
    };

    let dir = filepath::join(&[&config::app_local_data_dir(), "debug"]);
    outprintln!("frontend debug dir: {dir}");
    match disk(|fs| fs.read_dir(&dir)) {
        Err(err) if err.kind() == ErrorKind::NotFound => outprintln!("  (no such directory)"),
        Err(err) => failed("open", &dir, err),
        Ok(entries) if entries.is_empty() => outprintln!("  (empty)"),
        Ok(entries) => {
            for entry in entries {
                let info = disk(|fs| fs.symlink_metadata(entry.path()));
                let Some(info) = info.ok().filter(|info| !info.is_dir()) else {
                    continue;
                };
                let name = entry.file_name();
                let width = golang::tolerant_text(name.as_bytes()).chars().count();
                let mut line = [b"  ", name.as_bytes()].concat();
                line.resize(line.len() + 32usize.saturating_sub(width), b' ');
                let modified = info.modified().map(golang::rfc3339_local);
                let rest = format!(
                    " {:>10} bytes  {}\n",
                    info.size(),
                    modified.unwrap_or_default()
                );
                line.extend(rest.bytes());
                write_stdout(&line);
            }
        }
    }

    let log = config::log_path();
    outprintln!("daemon.log: {log}");
    match disk(|fs| fs.metadata(&log)) {
        Ok(info) => {
            let modified = info.modified().map(golang::rfc3339_local);
            outprintln!("  {} bytes  {}", info.size(), modified.unwrap_or_default());
        }
        Err(err) if err.kind() == ErrorKind::NotFound => outprintln!("  (no such file)"),
        Err(err) => failed("stat", &log, err),
    }
}

fn jsonl(file: &str, command: &str, kind: &str, args: &[String]) {
    let flags = only_flags(command, &[TAIL, text_flag("grep"), JSON], args);
    let mut lines = read_lines(&filepath::join(&[
        &config::app_local_data_dir(),
        "debug",
        file,
    ]));
    if !kind.is_empty() {
        filter_kind(&mut lines, kind);
    }
    grep_lines(command, &mut lines, flags.string("grep"));
    print_lines(tail_lines(&lines, flags.int("tail")));
}

fn daemon_log(args: &[String]) {
    let command = "debug daemon-log";
    let flags = only_flags(
        command,
        &[TAIL, text_flag("grep"), text_flag("since")],
        args,
    );
    let mut lines = read_lines(&config::log_path());
    if let Some(cutoff) = cutoff(command, flags.string("since"), clock::process().wall()) {
        filter_since(&mut lines, cutoff);
    }
    grep_lines(command, &mut lines, flags.string("grep"));
    print_lines(tail_lines(&lines, flags.int("tail")));
}
