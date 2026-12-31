mod help_generated;
mod table_generated;

use super::crew::launch_desktop_text;
use super::{Run, Stop, print_json, print_stdout};
use crate::client::Reply;
use crate::command::{self, Arg, Command, Family, Parsed};
use attn_protocol::session_id::short;
use attn_protocol::{AutomationDefinitionSummary, AutomationOutputResult, AutomationShowResult};
use serde_json::Value as Json;
use std::fmt::Write as _;

const FAILED_RUN_STATE: &str = "failed";

struct Automation;

pub fn run(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    command::run_group(run, &Automation, args)
}

impl Family for Automation {
    fn group(&self) -> &'static str {
        "automation"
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

    fn before_send(&self, cmd: &Command, parsed: &mut Parsed) -> Result<(), Stop> {
        if cmd.name == "run" {
            parsed.args.insert("wait".to_string(), Json::Bool(true));
        }
        Ok(())
    }

    fn decode_file(&self, _cmd: &Command, arg: &Arg, bytes: &[u8]) -> Result<Json, String> {
        if arg.name == "input" {
            return serde_json::from_slice(bytes)
                .map_err(|error| format!("--input-file is not valid JSON: {error}"));
        }
        Ok(Json::from(String::from_utf8_lossy(bytes).into_owned()))
    }

    fn present(
        &self,
        run: &mut Run<'_>,
        cmd: &Command,
        parsed: &Parsed,
        reply: &Reply,
    ) -> Result<(), Stop> {
        if cmd.name == "output" {
            let printed: AutomationOutputResult = command::result(reply)
                .whole()
                .map_err(|error| run.fail_send("automation output", &error))?;
            print_stdout(&printed.output);
            return Ok(());
        }
        if cmd.name != "show" {
            return self.present_json(run, cmd, parsed, reply);
        }
        let shown: AutomationShowResult = command::result(reply)
            .whole()
            .map_err(|error| run.fail_send("automation show", &error))?;
        print_stdout(&format!(
            "{}{}",
            show_header(&shown.definition),
            shown.spec_yaml
        ));
        Ok(())
    }

    fn present_json(
        &self,
        run: &mut Run<'_>,
        cmd: &Command,
        _parsed: &Parsed,
        reply: &Reply,
    ) -> Result<(), Stop> {
        let result = command::result(reply);
        let label = format!("automation {}", cmd.name);
        let path: &[&str] = match cmd.name {
            "list" => &["definitions"],
            "runs" => &["runs"],
            _ => &[],
        };
        let raw = result
            .raw_field(path)
            .map_err(|error| run.fail_send(&label, &error))?;
        print_json(raw.as_bytes());
        Ok(())
    }
}

fn comment_lines(text: &str) -> String {
    text.replace('\n', "\n# ")
}

fn show_header(definition: &AutomationDefinitionSummary) -> String {
    let changed_by = definition.changed_by.as_ref();
    let target = match (&definition.member, &definition.bot) {
        _ if definition.command.is_some() => format!(
            "# Runs a command, last changed by {}",
            changed_by.map_or("nobody that attn knows of", |by| &by.name)
        ),
        (Some(member), _) => format!("# Messages: {} ({})", member.name, member.r#ref),
        (None, Some(bot)) => format!("# Runs as the bot: {bot}"),
        (None, None) => format!(
            "# Launch desktop: {}",
            launch_desktop_text(definition.launch_desktop.as_ref())
        ),
    };
    let mut out = format!(
        "# Profile: {}\n{target}\n",
        definition.profile_name.as_deref().unwrap_or("")
    );
    if let Some(last) = &definition.last_run {
        let session = last
            .session_id
            .as_ref()
            .map_or("", attn_protocol::SessionID::as_str);
        if !session.is_empty() {
            let _ = write!(out, "# Last run session: {}", short(session));
            let superseded = last
                .automation
                .as_ref()
                .is_some_and(|provenance| provenance.superseded == Some(true));
            if superseded {
                out.push_str(" (superseded; the next occurrence starts a new session)");
            }
            out.push('\n');
        }
        if last.state == FAILED_RUN_STATE {
            let _ = writeln!(
                out,
                "# Last run failed: {}",
                comment_lines(last.last_error.as_deref().unwrap_or(""))
            );
        }
    }
    if let Some(check) = &definition.guard_check {
        let _ = write!(out, "# Guard: {} at {}", check.outcome, check.checked_at);
        match check.detail.as_deref().filter(|detail| !detail.is_empty()) {
            Some(detail) => {
                let _ = write!(out, ": {}", comment_lines(detail));
            }
            None => {
                let _ = write!(
                    out,
                    " ({} checks since the last run)",
                    check.checks_since_run
                );
            }
        }
        out.push('\n');
    }
    out
}
