mod help_generated;
mod table_generated;

use super::{Run, Stop, print_stdout};
use crate::client::Reply;
use crate::command::{self, Command, Family, Parsed};
use attn_protocol::DesktopRenameResult;

struct Desktop;

pub fn run(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    if args.is_empty() {
        eprint!("{}", help_generated::GROUP_HELP);
        return Err(Stop(2));
    }
    command::run_group(run, &Desktop, args)
}

impl Family for Desktop {
    fn group(&self) -> &'static str {
        "desktop"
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

    fn refused_line(&self, verb: &str, message: &str) -> String {
        format!("attn desktop {verb}: daemon error: {message}")
    }

    fn no_session(&self, _verb: &str, message: &str) -> Stop {
        command::unresolved_session(message)
    }

    fn present(
        &self,
        run: &mut Run<'_>,
        cmd: &Command,
        _parsed: &Parsed,
        reply: &Reply,
    ) -> Result<(), Stop> {
        let result = command::result(reply);
        let renamed: DesktopRenameResult = command::decode(run, self, cmd, &result)?;
        print_stdout(&format!("{} ({})\n", renamed.desktop, renamed.desktop_id));
        Ok(())
    }
}
