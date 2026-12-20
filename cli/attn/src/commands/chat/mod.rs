mod help_generated;
mod table_generated;

use super::{Run, Stop, print_stdout};
use crate::client::Reply;
use crate::command::{self, Command, Family, Parsed};
use attn_protocol::ChatPlaceResult;

struct Chat;

pub fn run(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    if args.is_empty() {
        eprint!("{}", help_generated::GROUP_HELP);
        return Err(Stop(2));
    }
    command::run_group(run, &Chat, args)
}

impl Family for Chat {
    fn group(&self) -> &'static str {
        "chat"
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
        format!("attn chat {verb}: daemon error: {message}")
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
        let placed: ChatPlaceResult = command::decode(run, self, cmd, &result)?;
        print_stdout(&placed.id);
        print_stdout("\n");
        Ok(())
    }
}
