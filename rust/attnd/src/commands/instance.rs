//! `attnd instance`: what an instance is made of, and what stops, removes or marks one.

mod app;
mod clean;
mod list;
mod origin;
mod scheme;

use attn_documents::notebook;
use attn_foundation::config;
use attn_network::desktopentry;
use attn_rt::golang::quote;

pub use app::AppAt;
pub use clean::{refuse_copy, running_terminal_runtimes, stop_terminals};

use super::analytics::{UNKNOWN_COMMAND, UNKNOWN_FLAG, exit, record_usage_error, set_command_path};
use super::output::{write_stderr, write_stdout};
use super::{disk, errprint, errprintln, outprint, outprintln};
use crate::isolation;

const HELP: &str = r#"attn instance — inspect and resolve attn instances

An instance fully isolates attn's runtime: data dir, socket, websocket port,
installed app (a macOS bundle, a directory tree elsewhere), the app's local data
dir, and bundle identifier. ATTN_INSTANCE selects it for every entrypoint (CLI,
daemon, real-app harness, build).

Usage:
  attn instance                 status of the active instance (ATTN_INSTANCE)
  attn instance status          same
  attn instance resolve         resolved resources as JSON
  attn instance resolve --field wsPort      print one resolved value
  attn instance resolve --instance agent7   resolve a different instance
  attn instance claim-port      give the instance a WebSocket port no other instance holds, keep it, and print it (--instance <name> for another)
  attn instance register-scheme Linux only: claim <scheme>:// for this instance's app in the desktop database
  attn instance clean <name>    reap workers + plugin drivers, stop daemon, quit app, remove its app, app local data, data dir, default Notebook folder, socket dirs in /tmp, and scheme handler
  attn instance clean <name> --keep-app
                                the same, but keep the installed app and scheme handler
  attn instance stop-app        quit the active instance's app (--instance <name> for another)
  attn instance list            every instance with data and/or an installed app
  attn instance list --json     same, machine-readable, with origin and what is running
  attn instance set-origin <name> [--worktree <dir>]
                                record the worktree an instance was installed from
  attn instance env <name>      alias of: attn instance-env <name>

Instance names must match [a-z0-9][a-z0-9-]{0,15}. "dev" is the development
sibling (port 29849, ~/.attn-dev). `clean` and `stop-app` refuse the default
(production) instance unless given --force.
"#;

pub fn run(args: &[String]) {
    let Some(command) = args.first() else {
        return status();
    };
    let rest = &args[1..];
    let run: fn(&[String]) = match command.as_str() {
        "status" => |_| status(),
        "clean" => clean::run,
        "claim-port" => claim_port,
        "stop-app" => app::run_stop,
        "register-scheme" => scheme::run_register,
        "set-origin" => origin::run_set,
        "list" => list::run,
        "help" | "-h" | "--help" => return print_help(),
        _ => {
            record_usage_error("instance", UNKNOWN_COMMAND);
            errprint!("unknown instance subcommand {}\n\n", quote(command));
            write_stderr(HELP.as_bytes());
            exit(1);
        }
    };
    set_command_path(&format!("instance {command}"));
    run(rest);
}

fn print_help() {
    write_stdout(HELP.as_bytes());
}

fn fatal(message: &str) -> ! {
    errprintln!("attn instance: {message}");
    exit(1)
}

fn unknown_flag(command: &str, flag: &str) -> String {
    record_usage_error(&format!("instance {command}"), UNKNOWN_FLAG);
    format!("unknown flag {}", quote(flag))
}

/// Where everything of one instance is.
struct Instance {
    /// Empty for the default instance.
    name: String,
    label: String,
    data_dir: String,
    socket: String,
    ws_port: String,
    bundle_id: String,
    app_name: String,
    app_path: String,
    app_executable: String,
    app_local_data: String,
    app_lock: String,
    deep_link_scheme: String,
    /// Only Linux has one.
    desktop_entry: Option<String>,
    mock_github_port: String,
    /// The default instance's is the user's own, and nothing here may name it.
    notebook: Option<String>,
}

impl Instance {
    fn named(name: &str) -> Instance {
        let app_name = config::app_name_for_instance(name);
        let notebook_home = config::user_home_dir().filter(|_| !name.is_empty());
        Instance {
            name: name.into(),
            label: if name.is_empty() { "default" } else { name }.into(),
            data_dir: config::data_dir_for_instance(name),
            socket: config::socket_path_for_instance(name),
            ws_port: disk(|fs| config::ws_port_for_instance(fs, name)),
            bundle_id: config::bundle_identifier_for_instance(name),
            app_path: config::app_path_for_instance(name),
            app_executable: disk(|fs| config::app_executable_for_instance(fs, name)),
            app_local_data: config::app_local_data_dir_for_instance(name),
            app_lock: config::app_lock_path_for_instance(name),
            deep_link_scheme: config::deep_link_scheme_for_instance(name),
            desktop_entry: cfg!(target_os = "linux").then(|| desktopentry::path(&app_name)),
            mock_github_port: config::mock_github_port_for_instance(name),
            notebook: notebook_home.map(|home| notebook::default_root(&home, name)),
            app_name,
        }
    }

    /// Whether this program was built for this instance, so that what the instance keeps outside its data folder is its own.
    fn is_own_build(&self) -> bool {
        isolation::is_built_for(&self.name)
    }

    fn refuse_real_data(&self) -> Result<(), String> {
        disk(|fs| isolation::refuse_real_folders(fs, std::slice::from_ref(&self.data_dir)))
    }

    /// For a command that stops, removes or registers the app as well.
    fn refuse_real(&self) -> Result<(), String> {
        self.refuse_real_data()?;
        if self.is_own_build() {
            return Ok(());
        }
        let mut places = vec![self.app_path.clone(), self.app_local_data.clone()];
        places.extend(self.desktop_entry.clone());
        disk(|fs| isolation::refuse_app_folders(fs, &places))
    }
}

fn exists(path: &str) -> bool {
    disk(|fs| fs.metadata(path).is_ok())
}

fn status() {
    let instance = Instance::named(&config::instance());
    let or = |path: &str, yes, no| if exists(path) { yes } else { no };
    outprint!("attn instance: {}\n\n", instance.label);
    outprintln!("  data dir   {}", instance.data_dir);
    let daemon = or(
        &instance.socket,
        "daemon socket present",
        "no daemon socket",
    );
    outprintln!("  socket     {}  ({daemon})", instance.socket);
    outprintln!("  ws port    {}", instance.ws_port);
    outprintln!("  bundle id  {}", instance.bundle_id);
    let app = or(&instance.app_path, "installed", "not installed");
    outprintln!("  app        {}  ({app})", instance.app_path);
    let app_data = or(&instance.app_local_data, "present", "none");
    outprintln!("  app data   {}  ({app_data})", instance.app_local_data);
    outprintln!("  scheme     {}", instance.deep_link_scheme);
    if let Some(entry) = &instance.desktop_entry {
        let handler = or(entry, "registered", "not registered");
        outprintln!("  handler    {entry}  ({handler})");
    }
    outprint!("  mock gh    {}\n\n", instance.mock_github_port);

    if let Err(err) = disk(|fs| config::validate_instance_routing(fs)) {
        outprint!("CONFLICT — every other attn command refuses to run here:\n{err}\n\n");
    }

    outprintln!(
        "Switch:   attn instance-env <name> | source   (fish: attn instance-env --fish <name> | source)"
    );
    outprintln!("Resolve:  attn instance resolve --json         (single value: --field wsPort)");
    outprintln!("List:     attn instance list");
}

/// The instance that `--instance` names, or the active one. None once help was asked for and printed.
fn instance_from_flag(command: &str, args: &[String]) -> Option<String> {
    let mut named = config::instance();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--instance" => {
                let Some(name) = args.next() else {
                    fatal("--instance requires a value");
                };
                named = config::normalize_instance_name(name).unwrap_or_else(|err| fatal(&err));
            }
            "-h" | "--help" => {
                print_help();
                return None;
            }
            _ => fatal(&unknown_flag(command, arg)),
        }
    }
    Some(named)
}

fn claim_port(args: &[String]) {
    let Some(name) = instance_from_flag("claim-port", args) else {
        return;
    };
    let claimed = Instance::named(&name)
        .refuse_real_data()
        .and_then(|()| disk(|fs| config::claim_ws_port_for_instance(fs, &name)));
    match claimed {
        Ok(port) => outprintln!("{port}"),
        Err(err) => fatal(&err),
    }
}
