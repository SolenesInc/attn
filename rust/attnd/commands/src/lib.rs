pub mod analytics;
pub mod bridge;
pub mod bus;
mod client;
pub mod daemon;
pub mod db;
pub mod debug;
mod debug_attention;
mod debug_read;
mod deeplink;
pub mod doc;
mod identity;
pub mod instance;
pub mod outpost_install;
pub mod plugin;
pub mod pr;
mod pr_cursor;
pub mod preflight;
mod prelude;
pub mod probe_tui;
pub mod prompts;
pub mod run_command;
pub mod run_daemon;
pub mod run_script;
pub mod surface_plain;
pub mod update;
pub mod update_apply;
pub mod version;
pub mod vision_check;

use attn_foundation::config;
use attn_rt::golang;
use attn_rt::golang::text::os_error;
use serde::Serialize;

use crate::analytics::exit;
use attnd_base::commands::disk;
use attnd_base::commands::output::try_write_stdout;
use attnd_base::errprintln;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InstanceChecks {
    InstanceAndRouting,
    InstanceOnly,
    Nothing,
}

pub struct Command {
    pub names: &'static [&'static str],
    pub run: fn(&[String]),
    pub help: Option<fn()>,
    pub banner: bool,
    pub checks: InstanceChecks,
    pub unrecorded: bool,
}

impl Command {
    pub const fn help(mut self, help: fn()) -> Command {
        self.help = Some(help);
        self
    }

    pub const fn banner(mut self) -> Command {
        self.banner = true;
        self
    }

    pub const fn checks(mut self, checks: InstanceChecks) -> Command {
        self.checks = checks;
        self
    }

    pub const fn unrecorded(mut self) -> Command {
        self.unrecorded = true;
        self
    }
}

pub fn open_app(args: &[String]) {
    print_instance_banner();
    deeplink::open_app(args);
}

pub fn print_instance_banner() {
    #[expect(clippy::disallowed_methods, reason = "a command prints its banner")]
    disk(|fs| config::print_instance_banner(fs, std::io::stderr()));
}

pub fn check_instance(checks: InstanceChecks) {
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

pub fn is_help_arg(arg: &str) -> bool {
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
pub fn print_json(value: &impl Serialize) {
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
