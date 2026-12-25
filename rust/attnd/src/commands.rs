//! The commands of attnd's own program, which attn, the app, the installer and an outpost's home run beside the daemon. One
//! module for each file of cmd/attnd.

mod analytics;
mod bridge;
mod bus;
mod daemon;
mod db;
mod debug;
mod debug_attention;
mod debug_read;
mod deeplink;
mod doc;
mod identity;
mod instance;
mod outpost_install;
pub mod output;
mod plugin;
mod pr;
mod pr_cursor;
mod preflight;
mod probe_tui;
mod prompts;
mod run_command;
mod run_script;
mod surface_plain;
mod update;
mod update_apply;
mod version;
mod vision_check;

use std::process::Stdio;

use attn_foundation::config;
use attn_machine::run::{Ran, combined_output, start_error};
use attn_machine::supervise::exit_of;
use attn_rt::files::{self, Outside};
use attn_rt::golang::text::os_error;
use attn_rt::process::std_command;
use attn_rt::{CancelCtx, golang};
use serde::Serialize;

use analytics::{exit, leave_invocation_unrecorded, set_command_path};
use output::{errprint, errprintln, outprint, outprintln, try_write_stdout};

use crate::isolation;

#[derive(Clone, Copy, PartialEq, Eq)]
enum InstanceChecks {
    InstanceAndRouting,
    InstanceOnly,
    Nothing,
}

/// Whether a command may run where a real attn instance keeps its data. This program is not released, so what reads or
/// writes an instance refuses there.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RealFolder {
    Refused,
    /// It opens nothing of an instance, or checks the instance that it is given by itself.
    Allowed,
}

struct Command {
    names: &'static [&'static str],
    run: fn(&[String]),
    help: Option<fn()>,
    banner: bool,
    checks: InstanceChecks,
    unrecorded: bool,
    real_folder: RealFolder,
}

const fn command(names: &'static [&'static str], run: fn(&[String])) -> Command {
    Command {
        names,
        run,
        help: None,
        banner: false,
        checks: InstanceChecks::InstanceAndRouting,
        unrecorded: false,
        real_folder: RealFolder::Refused,
    }
}

impl Command {
    const fn help(mut self, help: fn()) -> Command {
        self.help = Some(help);
        self
    }

    const fn banner(mut self) -> Command {
        self.banner = true;
        self
    }

    const fn checks(mut self, checks: InstanceChecks) -> Command {
        self.checks = checks;
        self
    }

    const fn unrecorded(mut self) -> Command {
        self.unrecorded = true;
        self
    }

    const fn in_real_folders(mut self) -> Command {
        self.real_folder = RealFolder::Allowed;
        self
    }
}

const COMMANDS: &[Command] = &[
    command(&["pr"], pr::run),
    command(&["preflight"], preflight::run).banner(),
    command(&["update"], update::run)
        .banner()
        .help(|| outprintln!("{}", update::USAGE)),
    command(&["plugin"], plugin::run)
        .banner()
        .help(|| outprint!("{}", plugin::USAGE)),
    command(&["debug"], debug::run).banner(),
    command(&["db"], db::run).banner(),
    command(&["bus"], bus::run).banner(),
    command(&["doc"], doc::run).banner(),
    command(&["vision-check"], vision_check::run).help(|| outprintln!("{}", vision_check::USAGE)),
    command(&["daemon"], daemon::run)
        .banner()
        .checks(InstanceChecks::Nothing)
        .in_real_folders(),
    command(&["instance"], instance::run)
        .checks(InstanceChecks::InstanceOnly)
        .in_real_folders(),
    command(&["prompts"], prompts::run).in_real_folders(),
    command(&["version"], version::run)
        .checks(InstanceChecks::Nothing)
        .in_real_folders(),
    command(&["--version"], version::bare)
        .checks(InstanceChecks::Nothing)
        .in_real_folders(),
    command(&["profile", "profile-env"], |_| {})
        .checks(InstanceChecks::Nothing)
        .in_real_folders(),
    command(&["--check-schema"], db::check_schema)
        .checks(InstanceChecks::Nothing)
        .unrecorded()
        .in_real_folders(),
    command(&["--protocol-version"], version::protocol_version)
        .checks(InstanceChecks::Nothing)
        .unrecorded()
        .in_real_folders(),
    command(&["--build-info-json"], version::build_info_json)
        .checks(InstanceChecks::Nothing)
        .unrecorded()
        .in_real_folders(),
    command(&["_outpost-install"], outpost_install::install),
    command(&["_outpost-switch"], outpost_install::switch),
    command(&["_outpost-cache-put"], outpost_install::cache_put),
    command(&["_update-apply"], update_apply::run)
        .checks(InstanceChecks::Nothing)
        .unrecorded(),
    command(&["_bridge"], bridge::run).unrecorded(),
    command(&["_reverse-bridge"], bridge::run_reverse).unrecorded(),
    command(&["_built-for"], version::built_for)
        .checks(InstanceChecks::Nothing)
        .unrecorded()
        .in_real_folders(),
    command(&["_probe-tui"], probe_tui::run).in_real_folders(),
    command(&["_run-command"], run_command::run)
        .checks(InstanceChecks::Nothing)
        .unrecorded()
        .in_real_folders(),
    command(&["_surface-plain"], surface_plain::run)
        .checks(InstanceChecks::Nothing)
        .unrecorded()
        .in_real_folders(),
    command(&[attn_script::COMMAND], run_script::run)
        .checks(InstanceChecks::Nothing)
        .unrecorded()
        .in_real_folders(),
];

/// Runs the command that `args`, the words after the program's name, ask for.
pub fn run(args: &[String]) -> ! {
    dispatch(args);
    exit(0)
}

fn dispatch(args: &[String]) {
    let Some(name) = args.first() else {
        check_instance(InstanceChecks::InstanceAndRouting);
        return open_app(args);
    };
    let Some(command) = COMMANDS
        .iter()
        .find(|command| command.names.contains(&name.as_str()))
    else {
        check_instance(InstanceChecks::InstanceAndRouting);
        if name.starts_with('-') {
            return open_app(args);
        }
        errprintln!("attnd: unknown command {}", golang::quote(name));
        exit(1);
    };
    check_instance(command.checks);
    set_command_path(match command.names {
        ["--version"] => "version",
        _ => name,
    });
    if command.unrecorded {
        leave_invocation_unrecorded();
    }
    let rest = &args[1..];
    if let (Some(help), [arg]) = (command.help, rest)
        && is_help_arg(arg)
    {
        return help();
    }
    if command.names.contains(&"profile") {
        errprintln!("{}", renamed_profile_command(args));
        exit(2);
    }
    if command.real_folder == RealFolder::Refused {
        refuse_real_folder();
    }
    if command.banner {
        print_instance_banner();
    }
    (command.run)(rest);
}

fn open_app(args: &[String]) {
    refuse_real_folder();
    print_instance_banner();
    deeplink::open_app(args);
}

fn print_instance_banner() {
    disk(|fs| config::print_instance_banner(fs, std::io::stderr()));
}

fn check_instance(checks: InstanceChecks) {
    if checks == InstanceChecks::Nothing {
        return;
    }
    let routing = |()| match checks {
        InstanceChecks::InstanceAndRouting => disk(|fs| config::validate_instance_routing(fs)),
        _ => Ok(()),
    };
    if let Err(err) = config::validate_instance().and_then(routing) {
        errprintln!("{err}");
        exit(1);
    }
}

fn refuse_real_folder() {
    if let Err(err) = isolation::check_command() {
        errprintln!("{err}");
        exit(1);
    }
}

fn renamed_profile_command(args: &[String]) -> String {
    let command = args[0].replacen("profile", "instance", 1);
    let words = args[1..].iter().map(|arg| match arg.as_str() {
        "--profile" => "--instance",
        other => other,
    });
    let replacement: Vec<&str> = std::iter::once(command.as_str()).chain(words).collect();
    format!(
        "attn {} was renamed to attn {command}. Run: attn {}",
        args[0],
        replacement.join(" ")
    )
}

fn is_help_arg(arg: &str) -> bool {
    arg == "-h" || arg == "--help"
}

fn short_sha(sha: &str) -> &str {
    sha.get(..8).unwrap_or(sha)
}

fn instance_suffix(instance: &str) -> String {
    match instance {
        "" => String::new(),
        _ => format!(" INSTANCE={instance}"),
    }
}

/// Go's json.Encoder with two spaces.
fn print_json(value: &impl Serialize) {
    if let Err(err) = try_print_json(value) {
        errprintln!("error encoding json: {err}");
        exit(1);
    }
}

/// `print_json` for a command that has its own words for what goes wrong.
fn try_print_json(value: &impl Serialize) -> Result<(), String> {
    let json = golang::json_indent(value).map_err(|err| err.to_string())?;
    try_write_stdout((json + "\n").as_bytes()).map_err(|err| stdout_error(&err))
}

fn stdout_error(err: &std::io::Error) -> String {
    format!("write /dev/stdout: {}", os_error(err))
}

fn stdin_error(err: &std::io::Error) -> String {
    match err.raw_os_error() {
        Some(_) => format!("read /dev/stdin: {}", os_error(err)),
        None => os_error(err),
    }
}

/// Files on the calling thread, which is this program's first and may wait for a disk. Work inside a runtime that also has
/// something else to do calls attn_rt::files::run.
#[allow(clippy::disallowed_methods)]
pub fn disk<T>(work: impl FnOnce(&Outside) -> T) -> T {
    files::here(work)
}

/// Starts a runtime of one thread for a command that calls something async. Most commands need none.
fn block_on<T>(work: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap_or_else(|err| panic!("start the runtime: {err}"))
        .block_on(work)
}

/// Go's exec.Command(...).Run(), with nothing connected.
fn run_tool(name: &str, args: &[&str]) -> Result<(), String> {
    let mut tool = std_command(name);
    tool.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = tool.spawn().map_err(|err| start_error(name, &err))?;
    match exit_of(&child.wait()).error {
        ended if ended.is_empty() => Ok(()),
        ended => Err(ended),
    }
}

/// Go's exec.Command(...).CombinedOutput().
fn tool_output(name: &str, args: &[&str]) -> Ran {
    block_on(combined_output(&CancelCtx::background(), name, args))
}
