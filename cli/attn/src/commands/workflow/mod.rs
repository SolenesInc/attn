mod help_generated;
mod table_generated;

use super::{Run, Stop, print_stdout};
use crate::client::Reply;
use crate::command::{self, Command, Family, Parsed};
use serde_json::Value as Json;

struct Workflow;

pub fn run(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    if args.is_empty() {
        eprint!("{}", help_generated::GROUP_HELP);
        return Err(Stop(2));
    }
    command::run_group(run, &Workflow, args)
}

impl Family for Workflow {
    fn group(&self) -> &'static str {
        "workflow"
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

    fn before_send(&self, _cmd: &Command, parsed: &mut Parsed) -> Result<(), Stop> {
        if !parsed.json {
            parsed.args.insert("render".to_string(), Json::from(true));
        }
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
        let text: String = result
            .value("text")
            .map_err(|error| run.fail_send(&self.label(cmd.name), &error))?;
        print_stdout(&text);
        Ok(())
    }
}
