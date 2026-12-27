mod help_generated;
mod table_generated;

use super::{Run, Stop, print_stdout};
use crate::client::Reply;
use crate::command::{self, Command, Family, Parsed};
use attn::go::tabwriter;
use attn_protocol::ConnectionsResult;
use std::fmt::Write as _;

struct Connections;

pub fn run(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    command::run_group(run, &Connections, args)
}

impl Family for Connections {
    fn group(&self) -> &'static str {
        "connections"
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
        let result: ConnectionsResult = command::decode(run, self, cmd, &command::result(reply))?;
        let mut table = String::from("AGENT\tPROVIDER\tMACHINE\tSTATE\tPAYER\n");
        for row in result.connections {
            let payer = row.payer.as_deref().unwrap_or("—");
            let _ = writeln!(
                table,
                "{}\t{}\t{}\t{}\t{payer}",
                row.agent, row.provider, row.machine, row.state
            );
        }
        print_stdout(&tabwriter::format(&table));
        Ok(())
    }
}
