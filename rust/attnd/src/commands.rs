//! The commands of attnd's own program, which attn, the app, the installer and an outpost's home run beside the daemon.

pub(crate) mod daemon;
pub(crate) mod run_daemon;

use attn_rt::golang;

use attnd_base::{errprintln, outprint, outprintln};
use attnd_commands::analytics::{exit, leave_invocation_unrecorded, set_command_path};
use attnd_commands::{
    Command, InstanceChecks, bridge, bus, check_instance, db, debug, doc, instance, is_help_arg,
    open_app, outpost_install, plugin, pr, preflight, print_instance_banner, probe_tui, prompts,
    run_command, run_script, surface_plain, update, update_apply, version, vision_check,
};

const fn command(names: &'static [&'static str], run: fn(&[String])) -> Command {
    Command {
        names,
        run,
        help: None,
        banner: false,
        checks: InstanceChecks::InstanceAndRouting,
        unrecorded: false,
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
        .checks(InstanceChecks::Nothing),
    command(&["instance"], instance::run).checks(InstanceChecks::InstanceOnly),
    command(&["prompts"], prompts::run),
    command(&["version"], version::run).checks(InstanceChecks::Nothing),
    command(&["--version"], version::bare).checks(InstanceChecks::Nothing),
    command(&["profile", "profile-env"], |_| {}).checks(InstanceChecks::Nothing),
    command(&["--check-schema"], db::check_schema)
        .checks(InstanceChecks::Nothing)
        .unrecorded(),
    command(&["--protocol-version"], version::protocol_version)
        .checks(InstanceChecks::Nothing)
        .unrecorded(),
    command(&["--build-info-json"], version::build_info_json)
        .checks(InstanceChecks::Nothing)
        .unrecorded(),
    command(&["_outpost-install"], outpost_install::install),
    command(&["_outpost-switch"], outpost_install::switch),
    command(&["_outpost-cache-put"], outpost_install::cache_put),
    command(&["_update-apply"], update_apply::run)
        .checks(InstanceChecks::Nothing)
        .unrecorded(),
    command(&["_bridge"], bridge::run).unrecorded(),
    command(&["_reverse-bridge"], bridge::run_reverse).unrecorded(),
    command(&["_probe-tui"], probe_tui::run),
    command(&["_run-command"], run_command::run)
        .checks(InstanceChecks::Nothing)
        .unrecorded(),
    command(&["_surface-plain"], surface_plain::run)
        .checks(InstanceChecks::Nothing)
        .unrecorded(),
    command(&[attn_script::COMMAND], run_script::run)
        .checks(InstanceChecks::Nothing)
        .unrecorded(),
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
    if command.banner {
        print_instance_banner();
    }
    (command.run)(rest);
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
