mod help_generated;
mod table_generated;

use super::{Run, Stop, print_stdout};
use crate::client::Reply;
use crate::command::{self, Command, Family, Parsed};
use std::fmt::Write as _;

use attn_protocol::{
    Bot as BotRecord, BotFact, BotListResult, BotMemoryChangeResult, BotMemoryListResult,
    BotMemorySearchResult, BotRemoveResult, BotSkillListResult, BotSkillRevertResult,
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
            "memory ls" => {
                let listed: BotMemoryListResult = command::decode(run, self, cmd, &result)?;
                memory(&listed)
            }
            "memory search" => {
                let found: BotMemorySearchResult = command::decode(run, self, cmd, &result)?;
                found_facts(&found)
            }
            "memory save" | "memory doubt" | "memory remove" | "memory revert" => {
                let changed: BotMemoryChangeResult = command::decode(run, self, cmd, &result)?;
                let gone = if changed.removed { "removed: " } else { "" };
                let mut out = format!(
                    "{}. {gone}{} (version {})\n",
                    changed.fact, changed.text, changed.version
                );
                for (at, fact) in changed.similar.iter().flatten().enumerate() {
                    if at == 0 {
                        out.push_str("\nsimilar:\n");
                    }
                    let _ = writeln!(out, "{fact}");
                }
                out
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
        let _ = writeln!(out, "did not start: {why}\nto try again: message the bot");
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

fn memory(listed: &BotMemoryListResult) -> String {
    let mut out = String::new();
    for fact in &listed.facts {
        write_fact(&mut out, fact);
    }
    if out.is_empty() {
        out.push_str("nothing remembered\n");
    }
    for (at, fact) in listed.removed.iter().flatten().enumerate() {
        if at == 0 {
            out.push_str("\nremoved:\n");
        }
        write_fact(&mut out, fact);
    }
    out
}

fn found_facts(found: &BotMemorySearchResult) -> String {
    let mut out = String::new();
    for fact in &found.facts {
        let _ = writeln!(out, "{fact}");
    }
    let (shown, matched) = (found.facts.len(), found.matched);
    if usize::try_from(matched) != Ok(shown) {
        let _ = writeln!(out, "\n{shown} of {matched} that match");
    } else if shown == 0 {
        out.push_str("no fact matches\n");
    }
    out
}

fn write_fact(out: &mut String, fact: &BotFact) {
    let Some(newest) = fact.versions.first() else {
        return;
    };
    let _ = writeln!(out, "{}. {}", fact.fact, newest.text);
    let _ = match &newest.quote {
        Some(quote) => writeln!(out, "   said: \u{201c}{}\u{201d} {}", quote.words, quote.at),
        None => writeln!(out, "   written by the user {}", newest.saved_at),
    };
    if let Some(doubt) = &newest.doubt {
        let _ = writeln!(
            out,
            "   not sure, said later: \u{201c}{}\u{201d} {}",
            doubt.words, doubt.at
        );
    }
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
                bot.session_id.as_str().to_owned(),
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
