mod help_generated;
mod table_generated;

use super::{Run, Stop, print_stdout};
use crate::client::Reply;
use crate::command::{self, Command, Family, Parsed};
use std::fmt::Write as _;

use attn_protocol::{
    Bot as BotRecord, BotListResult, BotRemoveResult, BotSkillListResult, BotSkillRevertResult,
};

struct Bot;

pub fn run(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    command::run_group(run, &Bot, args)
}

impl Family for Bot {
    fn group(&self) -> &'static str {
        "bot"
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
                let listed: BotListResult = command::decode(run, self, cmd, &result)?;
                table(&listed.bots)
            }
            "show" | "revert" => {
                let bot: BotRecord = command::decode(run, self, cmd, &result)?;
                shown(&bot)
            }
            "remove" => {
                let removed: BotRemoveResult = command::decode(run, self, cmd, &result)?;
                format!("{}: removed; its bot folder stays\n", removed.bot)
            }
            "skill ls" => {
                let listed: BotSkillListResult = command::decode(run, self, cmd, &result)?;
                skills(&listed)
            }
            "skill revert" => {
                let reverted: BotSkillRevertResult = command::decode(run, self, cmd, &result)?;
                let done = if reverted.removed {
                    "removed"
                } else {
                    "reverted"
                };
                format!(
                    "{}: {done} (version {})\n",
                    reverted.skill, reverted.version
                )
            }
            _ => {
                let bot: BotRecord = command::decode(run, self, cmd, &result)?;
                summary(&bot)
            }
        };
        print_stdout(&out);
        Ok(())
    }
}

fn summary(bot: &BotRecord) -> String {
    let mut out = format!("{} ({})\n", bot.name, bot.id);
    let _ = writeln!(out, "chat: {}", bot.session_id);
    let _ = writeln!(out, "folder: {}", bot.folder);
    if let Some(why) = &bot.start_error {
        let _ = writeln!(
            out,
            "did not start: {why}\nto try again: message the bot, or press Retry in its chat"
        );
    }
    out
}

fn shown(bot: &BotRecord) -> String {
    let mut out = summary(bot);
    if let Some(description) = bot.description.as_deref().filter(|d| !d.is_empty()) {
        let _ = writeln!(out, "description: {description}");
    }
    if bot.instructions.is_empty() {
        out.push_str("instructions: none\n");
    } else {
        let _ = writeln!(
            out,
            "instructions (version {}):\n{}",
            bot.instructions_version,
            bot.instructions.trim_end()
        );
    }
    if let Some(versions) = bot.versions.as_deref().filter(|v| !v.is_empty()) {
        out.push_str("kept versions:\n");
        out.push_str(&aligned(
            VERSIONS_HEADER,
            versions
                .iter()
                .map(|v| [v.title.clone(), v.version.to_string(), v.saved_at.clone()])
                .collect(),
        ));
    }
    out
}

fn skills(listed: &BotSkillListResult) -> String {
    let mut out = String::new();
    for skill in &listed.skills {
        let _ = writeln!(
            out,
            "{} ({})\nwhen to use it: {}\npath: {}",
            skill.title, skill.name, skill.description, skill.path
        );
        if !skill.files.is_empty() {
            let _ = writeln!(out, "other files: {}", skill.files.join(", "));
        }
        out.push('\n');
    }
    for folder in listed.unreadable.iter().flatten() {
        let _ = writeln!(out, "{}: unreadable: {}\n", folder.path, folder.why);
    }
    if out.is_empty() {
        return "no skills\n".into();
    }
    out.truncate(out.trim_end().len() + 1);
    out
}

const VERSIONS_HEADER: [&str; 3] = ["CHANGE", "VERSION", "SAVED"];

const HEADER: [&str; 4] = ["BOT", "ID", "CHAT", "LAST LINE"];

fn table(bots: &[BotRecord]) -> String {
    let rows = bots
        .iter()
        .map(|bot| {
            [
                bot.name.clone(),
                bot.id.clone(),
                bot.session_id.clone(),
                bot.last_line.clone().unwrap_or_default(),
            ]
        })
        .collect();
    aligned(HEADER, rows)
}

pub(super) fn aligned<const N: usize>(header: [&str; N], rows: Vec<[String; N]>) -> String {
    let mut widths = header.map(str::len);
    for row in &rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    let mut out = String::new();
    for cells in std::iter::once(header.map(String::from)).chain(rows) {
        let line: Vec<String> = cells
            .iter()
            .zip(widths)
            .map(|(cell, width)| format!("{cell:<width$}"))
            .collect();
        out.push_str(line.join("   ").trim_end());
        out.push('\n');
    }
    out
}
