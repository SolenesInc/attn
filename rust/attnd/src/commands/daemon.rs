use attnd_base::commands::output::{write_stderr, write_stdout};
use attnd_base::errprint;
use attnd_commands::analytics::{
    UNKNOWN_COMMAND, exit, leave_invocation_unrecorded, record_usage_error, set_command_path,
};
use attnd_commands::daemon::{HELP, STOP_TERMINALS_FLAG, ensure, refuse_args, stop};
use attnd_commands::{InstanceChecks, check_instance};

pub fn run(args: &[String]) {
    let Some(command) = args.first() else {
        leave_invocation_unrecorded();
        std::process::exit(super::run_daemon::run_daemon());
    };
    check_instance(InstanceChecks::InstanceAndRouting);
    let rest = &args[1..];
    match command.as_str() {
        "ensure" => {
            set_command_path("daemon ensure");
            refuse_args("ensure", rest);
            ensure();
        }
        "stop" => {
            set_command_path("daemon stop");
            let end_terminals = rest == [STOP_TERMINALS_FLAG];
            if !end_terminals {
                refuse_args("stop", rest);
            }
            stop(end_terminals);
        }
        "help" | "-h" | "--help" => write_stdout(HELP.as_bytes()),
        _ => {
            record_usage_error("daemon", UNKNOWN_COMMAND);
            errprint!(
                "unknown daemon subcommand {} (expected: ensure, stop)\n\n",
                attn_rt::golang::quote(command)
            );
            write_stderr(HELP.as_bytes());
            exit(1);
        }
    }
}
