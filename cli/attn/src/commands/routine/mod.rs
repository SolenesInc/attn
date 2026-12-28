mod help_generated;
mod table_generated;

use super::bot::aligned;
use super::{Run, Stop, print_stdout};
use crate::client::Reply;
use crate::command::{self, Command, Family, Parsed};
use std::fmt::Write as _;

use attn_protocol::{Routine as RoutineRecord, RoutineListResult, RoutineRun};

struct Routine;

pub fn run(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    command::run_group(run, &Routine, args)
}

impl Family for Routine {
    fn group(&self) -> &'static str {
        "routine"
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
        let out = match cmd.name {
            "ls" => {
                let listed: RoutineListResult = command::decode(run, self, cmd, &result)?;
                table(&listed.routines)
            }
            "show" => {
                let routine: RoutineRecord = command::decode(run, self, cmd, &result)?;
                shown(&routine)
            }
            "run" => {
                let started: RoutineRun = command::decode(run, self, cmd, &result)?;
                format!("{}\n", run_line(&started))
            }
            "report" => "The bot chat gets your report when this run ends.\n".to_owned(),
            _ => {
                let routine: RoutineRecord = command::decode(run, self, cmd, &result)?;
                summary(&routine)
            }
        };
        print_stdout(&out);
        Ok(())
    }
}

fn ending(run: &RoutineRun) -> &str {
    match run.outcome.as_deref() {
        Some(outcome) => outcome,
        None if run.state == "delivered" => "working",
        None => &run.state,
    }
}

fn run_line(run: &RoutineRun) -> String {
    let mut out = match &*run.state {
        "skipped" => run.at.clone(),
        _ => format!("{}  {}", run.at, ending(run)),
    };
    if let Some(line) = run.line.as_deref().filter(|line| !line.is_empty()) {
        let _ = write!(out, "  {line}");
    }
    out
}

fn summary(routine: &RoutineRecord) -> String {
    let mut out = format!("{} ({})", routine.name, routine.id);
    if routine.removed {
        out.push_str(": removed\n");
        return out;
    }
    let _ = write!(out, "\nwhen: {}\n", routine.when);
    match &routine.next_run_at {
        Some(next) => {
            let _ = writeln!(out, "next run: {next}");
        }
        None if !routine.enabled => out.push_str("next run: none, the routine is off\n"),
        None => out.push_str("next run: none\n"),
    }
    out
}

fn shown(routine: &RoutineRecord) -> String {
    let mut out = summary(routine);
    let _ = writeln!(out, "prompt:\n{}", routine.prompt.trim_end());
    let runs = routine.runs.as_deref().unwrap_or_default();
    if runs.is_empty() {
        out.push_str("runs: none\n");
        return out;
    }
    out.push_str("runs:\n");
    for run in runs {
        let _ = writeln!(out, "  {}", run_line(run));
    }
    out
}

const HEADER: [&str; 6] = ["ROUTINE", "ID", "WHEN", "ON", "NEXT RUN", "LAST RUN"];

fn table(routines: &[RoutineRecord]) -> String {
    let rows = routines
        .iter()
        .map(|routine| {
            [
                routine.name.clone(),
                routine.id.to_string(),
                routine.when.clone(),
                if routine.enabled { "yes" } else { "no" }.to_string(),
                routine.next_run_at.clone().unwrap_or_default(),
                routine
                    .runs
                    .as_deref()
                    .and_then(<[RoutineRun]>::first)
                    .map_or_default(run_line),
            ]
        })
        .collect();
    aligned(HEADER, rows)
}
