mod help_generated;
mod table_generated;

use super::ask;
use super::{Run, Stop, print_compact_line, print_stdout};
use crate::client::Reply;
use crate::command::{self, Command, Family, Parsed};
use attn::go::quote::quote;
use attn_protocol::Ask as OpenAsk;

struct Tell;

pub fn run(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    command::run_group(run, &Tell, args)
}

fn told(ask: &OpenAsk) -> String {
    let about = match ask.seed_id {
        Some(_) => format!(" about {}", ask::seed_name(ask)),
        None => String::new(),
    };
    format!(
        "Told the user in {}{about}: {}. It needs no answer. If the user writes back, attn types it into this conversation.\n",
        ask.id,
        quote(ask.subject.as_bytes())
    )
}

impl Family for Tell {
    fn group(&self) -> &'static str {
        "tell"
    }

    fn flags(&self) -> &'static [&'static str] {
        table_generated::FLAGS
    }

    fn commands(&self) -> &'static [Command] {
        table_generated::COMMANDS
    }

    fn group_help(&self) -> &'static str {
        static HELP: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        HELP.get_or_init(|| {
            format!(
                "{}\nattn {}",
                help_generated::GROUP_HELP,
                help_generated::help("")
            )
        })
    }

    fn help(&self, verb: &str) -> &'static str {
        help_generated::help(verb)
    }

    fn usage(&self, verb: &str) -> &'static str {
        help_generated::usage(verb)
    }

    fn usage_error(&self, verb: &str, message: &str) -> Stop {
        eprintln!("{}: {message}", self.label(verb));
        Stop(2)
    }

    fn refused_line(&self, verb: &str, message: &str) -> String {
        format!("{}: {message}", self.label(verb))
    }

    fn before_send(&self, _cmd: &Command, parsed: &mut Parsed) -> Result<(), Stop> {
        ask::require_session(self, parsed)?;
        ask::fill_markdown(self, parsed)
    }

    fn no_session(&self, _verb: &str, message: &str) -> Stop {
        command::unresolved_session(message)
    }

    fn present_json(
        &self,
        run: &mut Run<'_>,
        cmd: &Command,
        _parsed: &Parsed,
        reply: &Reply,
    ) -> Result<(), Stop> {
        let result = command::result(reply);
        let raw = result
            .raw_field(&[])
            .map_err(|error| run.fail_send(&self.label(cmd.name), &error))?;
        print_compact_line(raw);
        Ok(())
    }

    fn present(
        &self,
        run: &mut Run<'_>,
        cmd: &Command,
        _parsed: &Parsed,
        reply: &Reply,
    ) -> Result<(), Stop> {
        let result = command::result(reply);
        print_stdout(&told(&command::decode(run, self, cmd, &result)?));
        Ok(())
    }
}
