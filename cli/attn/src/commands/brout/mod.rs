mod help_generated;
mod table_generated;

use super::{Run, Stop, print_stdout};
use crate::client::Reply;
use crate::command::{self, Arg, Command, Family, Parsed};
use attn_protocol::{BroutDocument, BroutTestResults};
use serde_json::Value as Json;
use std::fmt::Write as _;

struct Brout;

pub fn run(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    command::run_group(run, &Brout, args)
}

fn applied(document: &BroutDocument) -> String {
    let mut out = String::from("applied; the next decision uses it\n");
    let ignored = document.ignored.as_deref().unwrap_or_default();
    if !ignored.is_empty() {
        let fields: Vec<String> = ignored
            .iter()
            .map(|field| {
                if field == "log" {
                    "[log]".to_string()
                } else {
                    field.clone()
                }
            })
            .collect();
        let _ = writeln!(
            out,
            "left out {}, which belong to brout serve",
            fields.join(" and ")
        );
    }
    out
}

fn tested(results: &BroutTestResults) -> String {
    if results.results.is_empty() {
        return "no routing entry to test\n".to_string();
    }
    let width = results
        .results
        .iter()
        .map(|r| r.model.len())
        .max()
        .unwrap_or(0);
    let mut out = String::new();
    for result in &results.results {
        let seconds = f64::from(u32::try_from(result.duration_ms).unwrap_or(u32::MAX)) / 1000.0;
        let outcome = match (&result.error, result.status) {
            (None, status) => format!("answered {status} in {seconds:.2} s"),
            (Some(error), 0) => error.clone(),
            (Some(error), status) => format!("{status}: {error}"),
        };
        let _ = writeln!(out, "{:<width$}  {outcome}", result.model);
    }
    out
}

impl Family for Brout {
    fn group(&self) -> &'static str {
        "brout"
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

    fn decode_file(&self, _cmd: &Command, _arg: &Arg, bytes: &[u8]) -> Result<Json, String> {
        String::from_utf8(bytes.to_vec())
            .map(Json::from)
            .map_err(|_| "the file is not UTF-8 text".to_string())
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
            "show" => {
                let document: BroutDocument = command::decode(run, self, cmd, &result)?;
                document.toml
            }
            "apply" => applied(&command::decode(run, self, cmd, &result)?),
            _ => tested(&command::decode(run, self, cmd, &result)?),
        };
        print_stdout(&out);
        Ok(())
    }
}
