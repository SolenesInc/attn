mod help_generated;
mod table_generated;

use super::{Run, Stop, print_stdout};
use crate::client::Reply;
use crate::command::{self, Command, Family, Parsed};
use attn_protocol::NotebookEditResult;

struct Notebook;

pub fn run(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    if args.first().is_some_and(|verb| !verb.starts_with('-')) {
        super::warn_if_stale(run.paths);
    }
    command::run_group(run, &Notebook, args)
}

impl Family for Notebook {
    fn group(&self) -> &'static str {
        "notebook"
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

    fn present(
        &self,
        run: &mut Run<'_>,
        cmd: &Command,
        _parsed: &Parsed,
        reply: &Reply,
    ) -> Result<(), Stop> {
        let result = command::result(reply);
        let edited: NotebookEditResult = command::decode(run, self, cmd, &result)?;
        if edited.outcome == "suggested" {
            print_stdout(&format!(
                "suggested in {}; the user accepts or dismisses it in the note\n",
                edited.rel_path
            ));
        } else {
            print_stdout(&format!("applied to {}\n", edited.rel_path));
        }
        Ok(())
    }
}
