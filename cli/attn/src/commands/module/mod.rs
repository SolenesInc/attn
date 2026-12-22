mod help_generated;
mod table_generated;

use super::support::format_bytes;
use super::{Run, Stop, print_stdout};
use crate::client::Reply;
use crate::command::{self, Command, Family, Parsed};
use std::fmt::Write as _;

use attn_protocol::{
    ModuleApplyResult, ModuleCommand, ModuleCommandRunResult, ModuleDataChangeResult,
    ModuleDataResult, ModuleFilesResult, ModuleListResult, ModuleListing, ModuleOpenResult,
    ModuleProblem, ModuleProgramListing, ModuleProgramsResult, ModulePullResult, ModulePushResult,
    ModuleRemoveResult, ModuleResult, ModuleScreenShown, ModuleShowResult, ModuleUndoResult,
    ModuleVersion,
};

struct Module;

pub fn run(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    command::run_group(run, &Module, args)
}

impl Family for Module {
    fn group(&self) -> &'static str {
        "module"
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
            "guide" => command::decode::<String>(run, self, cmd, &result)?,
            "ls" => {
                let listed: ModuleListResult = command::decode(run, self, cmd, &result)?;
                table(&listed.modules)
            }
            "show" => {
                let shown: ModuleShowResult = command::decode(run, self, cmd, &result)?;
                shown_module(&shown)
            }
            "apply" => {
                let applied: ModuleApplyResult = command::decode(run, self, cmd, &result)?;
                let module = &applied.module;
                let version = match module.running {
                    0 => "the shipped module".to_string(),
                    version => format!("version {version}"),
                };
                if applied.applied {
                    format!("{}: {version} runs now\n", module.name)
                } else {
                    format!(
                        "{}: the folder is the same as {version}, which runs\n",
                        module.name
                    )
                }
            }
            "pull" => {
                let pulled: ModulePullResult = command::decode(run, self, cmd, &result)?;
                format!(
                    "{}: {} files in {}\nchange them, then: attn module push {}\n",
                    pulled.module, pulled.files, pulled.folder, pulled.folder
                )
            }
            "push" => {
                let pushed: ModulePushResult = command::decode(run, self, cmd, &result)?;
                pushed_module(&pushed)
            }
            "open" => {
                let opened: ModuleOpenResult = command::decode(run, self, cmd, &result)?;
                opened_screen(&opened)
            }
            "undo" | "restore" => {
                let undone: ModuleUndoResult = command::decode(run, self, cmd, &result)?;
                undone_module(&undone)
            }
            "remove" => {
                let removed: ModuleRemoveResult = command::decode(run, self, cmd, &result)?;
                format!("{}: removed\n", removed.module)
            }
            "programs" | "start" | "stop" => {
                let listed: ModuleProgramsResult = command::decode(run, self, cmd, &result)?;
                programs(&listed.programs)
            }
            "files" => {
                let files: ModuleFilesResult = command::decode(run, self, cmd, &result)?;
                format!("{}\n", files.path)
            }
            "run" => {
                let ran: ModuleCommandRunResult = command::decode(run, self, cmd, &result)?;
                let reason = ran.reason.as_deref().unwrap_or("no reason given");
                let outcome = match ran.outcome.as_str() {
                    "ok" => "ok".to_string(),
                    "refused" => format!("refused: {reason}"),
                    _ => format!("unknown: {reason}; it may or may not have happened"),
                };
                let result = ran.result.as_ref().map_or_default(|result| {
                    format!(
                        "{}\n",
                        serde_json::to_string_pretty(result).unwrap_or_default()
                    )
                });
                format!(
                    "{} of {}: {outcome}\nrun: {}\n{result}",
                    ran.command, ran.module, ran.run_id
                )
            }
            "data get" => {
                let read: ModuleDataResult = command::decode(run, self, cmd, &result)?;
                read_data(&read)
            }
            "data put" | "data remove" => {
                let changed: ModuleDataChangeResult = command::decode(run, self, cmd, &result)?;
                changed_data(cmd.name, &changed)
            }
            _ => {
                let changed: ModuleResult = command::decode(run, self, cmd, &result)?;
                let opened = changed.opened.as_ref().map(opened_screen);
                summary(&changed.module) + &opened.unwrap_or_default()
            }
        };
        print_stdout(&out);
        Ok(())
    }
}

fn read_data(read: &ModuleDataResult) -> String {
    match &read.value {
        Some(value) => format!(
            "{}\n",
            serde_json::to_string_pretty(value).unwrap_or_default()
        ),
        None => format!(
            "{}: nothing at {}\n",
            read.module,
            serde_json::to_string(&read.path).unwrap_or_default()
        ),
    }
}

fn changed_data(verb: &str, changed: &ModuleDataChangeResult) -> String {
    let path = serde_json::to_string(&changed.path).unwrap_or_default();
    match (changed.changed, verb) {
        (true, "data put") => format!("{}: {path} set\n", changed.module),
        (true, _) => format!("{}: {path} removed\n", changed.module),
        (false, "data put") => {
            format!("{}: {path} already held that value\n", changed.module)
        }
        (false, _) => format!("{}: nothing at {path} to remove\n", changed.module),
    }
}

fn schedule(every: Option<&str>, when: Option<&str>) -> String {
    match (every, when) {
        (Some(every), Some(when)) => format!("every {every} while {when}"),
        (Some(every), None) => format!("every {every}"),
        (None, when) => when.unwrap_or_default().to_string(),
    }
}

const PROGRAMS_HEADER: [&str; 7] = [
    "MODULE",
    "PROGRAM",
    "RUNS",
    "STATE",
    "PID",
    "RESTARTS",
    "LAST EXIT",
];

fn programs(listed: &[ModuleProgramListing]) -> String {
    if listed.is_empty() {
        return "no module of this profile declares a program\n".to_string();
    }
    let rows = listed
        .iter()
        .map(|program| {
            [
                program.module.clone(),
                program.program.clone(),
                schedule(program.every.as_deref(), program.when.as_deref()),
                program.state.clone(),
                program.pid.map_or_default(|pid| pid.to_string()),
                program.restarts.to_string(),
                program.last_exit.clone().unwrap_or_default(),
            ]
        })
        .collect();
    aligned(PROGRAMS_HEADER, rows)
}

fn runs(module: &ModuleListing) -> String {
    match (module.running, module.built_in, module.plugin.as_deref()) {
        (0, true, _) => "built in".to_string(),
        (0, false, Some(plugin)) => format!("plugin {plugin}"),
        (0, false, None) => "nothing".to_string(),
        (version, _, _) => format!("version {version}"),
    }
}

fn summary(module: &ModuleListing) -> String {
    let mut out = if module.running == 0 && !module.built_in && module.plugin.is_none() {
        format!("{}: no version runs", module.name)
    } else {
        format!("{}: {} runs", module.name, runs(module))
    };
    if module.changed && runs(module) != "nothing" {
        out.push_str("; the folder holds other files");
    }
    out.push('\n');
    if let Some(folder) = &module.folder {
        let _ = writeln!(out, "folder: {folder}");
    }
    for problem in &module.problems {
        let _ = writeln!(out, "problem: {}", placed(problem));
    }
    out
}

fn placed(problem: &ModuleProblem) -> String {
    match (&problem.file, problem.line) {
        (Some(file), Some(line)) => format!("{file}:{line}: {}", problem.text),
        (Some(file), None) => format!("{file}: {}", problem.text),
        (None, _) => problem.text.clone(),
    }
}

fn first_problem(module: &ModuleListing) -> String {
    let Some(first) = module.problems.first() else {
        return String::new();
    };
    let line = placed(first).lines().next().unwrap_or_default().to_string();
    match module.problems.len() - 1 {
        0 => line,
        more => format!("{line} (and {more} more)"),
    }
}

fn undone_module(undone: &ModuleUndoResult) -> String {
    let module = &undone.module;
    let mut out = if undone.ran || !module.problems.is_empty() {
        summary(module)
    } else {
        format!("{}: {} runs already\n", module.name, runs(module))
    };
    if let Some(kept) = undone.kept {
        let _ = writeln!(
            out,
            "kept: the folder's files, as version {kept}; attn module undo {} --to {kept} puts them back",
            module.name
        );
    }
    out
}

fn pushed_module(pushed: &ModulePushResult) -> String {
    let module = &pushed.module;
    let version = match pushed.version {
        0 => "the shipped module".to_string(),
        version => format!("version {version}"),
    };
    let mut out = match (pushed.made, pushed.ran) {
        (true, _) => format!("{module}: {version} runs now\n"),
        (false, true) => format!("{module}: these files are {version}, which runs again\n"),
        (false, false) => format!("{module}: these files are {version}, which runs already\n"),
    };
    if let Some(kept) = pushed.kept {
        let _ = writeln!(
            out,
            "kept: the files the module's folder held, as version {kept}; attn module undo {module} --to {kept} puts them back"
        );
    }
    if !pushed.started.is_empty() {
        let _ = writeln!(out, "started again: {}", pushed.started.join(", "));
    }
    for program in &pushed.waiting {
        let _ = writeln!(
            out,
            "waits for the person: attn module start {module} {program}"
        );
    }
    out
}

fn opened_screen(opened: &ModuleOpenResult) -> String {
    let (screen, desktop) = (&opened.screen, &opened.desktop_id);
    if opened.added {
        format!("put {screen} on desktop {desktop}\n")
    } else {
        format!("desktop {desktop} shows {screen} already\n")
    }
}

fn maker(version: &ModuleVersion) -> String {
    let Some(maker) = &version.made_by else {
        return String::new();
    };
    match (maker.kind.as_str(), maker.session_id.as_deref()) {
        ("folder", _) => " by a save in the folder".to_string(),
        ("agent", Some(session)) => format!(" by agent {session}"),
        (kind, _) => format!(" by the {kind}"),
    }
}

const HEADER: [&str; 8] = [
    "MODULE", "TITLE", "RUNS", "VERSIONS", "STORED", "CHANGED", "FOLDER", "PROBLEM",
];

fn table(modules: &[ModuleListing]) -> String {
    let rows = modules
        .iter()
        .map(|module| {
            [
                module.name.clone(),
                module.title.clone().unwrap_or_default(),
                runs(module),
                module.versions.len().to_string(),
                format_bytes(module.stored_bytes),
                if module.changed { "yes" } else { "" }.to_string(),
                module.folder.clone().unwrap_or_default(),
                first_problem(module),
            ]
        })
        .collect();
    aligned(HEADER, rows)
}

fn shown_screen(screen: &ModuleScreenShown) -> String {
    let mut out = String::new();
    let seen = if screen.shown {
        "a window shows it"
    } else {
        "no window shows it, so its problems and warnings are unknown until one does"
    };
    let draws = match (&screen.script, &screen.surface) {
        (Some(script), _) => script.clone(),
        (None, Some(surface)) => format!("the surface {surface}"),
        (None, None) => String::new(),
    };
    let _ = writeln!(
        out,
        "  {}: {draws} in the {}; {seen}",
        screen.name, screen.place
    );
    for problem in &screen.problems {
        out.push_str("    problem: ");
        if problem.line > 0 {
            let _ = write!(out, "line {}: ", problem.line);
        }
        let _ = writeln!(
            out,
            "{}\n      {}",
            problem.text.replace('\n', "\n      "),
            problem.fix
        );
    }
    if !screen.warnings.is_empty() {
        out.push_str("    warnings:\n");
    }
    for warning in &screen.warnings {
        let _ = writeln!(out, "      {}", warning.replace('\n', "\n      "));
    }
    out
}

fn shown_module(shown: &ModuleShowResult) -> String {
    let module = &shown.module;
    let mut out = String::new();
    let title = module.title.as_deref().unwrap_or(&module.name);
    let _ = writeln!(out, "{title} ({})", module.name);
    out.push_str(&summary(module));
    if !shown.screens.is_empty() {
        out.push_str("\nscreens:\n");
        for screen in &shown.screens {
            out.push_str(&shown_screen(screen));
        }
    }
    if !shown.data.is_empty() {
        out.push_str("\ndata:\n");
        for data in &shown.data {
            let persistence = if data.saved { "saved" } else { "in memory" };
            let _ = writeln!(
                out,
                "  {}: {persistence}, allow {}",
                data.name,
                data.allow.join(", ")
            );
        }
    }
    if !shown.programs.is_empty() {
        out.push_str("\nprograms:\n");
        for program in &shown.programs {
            let when = schedule(program.every.as_deref(), program.when.as_deref());
            let _ = writeln!(
                out,
                "  {}: {} ({when})",
                program.name,
                program.run.join(" ")
            );
        }
    }
    if !shown.commands.is_empty() {
        out.push_str("\ncommands:\n");
        for command in &shown.commands {
            out.push_str(&shown_command(command));
        }
    }
    if !module.versions.is_empty() {
        let _ = writeln!(
            out,
            "\nversions: {}, {} stored",
            module.versions.len(),
            format_bytes(module.stored_bytes)
        );
        for version in &module.versions {
            let mark = match (version.version == module.running, version.ran) {
                (true, _) => "  (runs)",
                (false, true) => "",
                (false, false) => "  (did not run)",
            };
            let _ = writeln!(
                out,
                "  {}: made {}{}{mark}",
                version.version,
                version.applied_at,
                maker(version)
            );
        }
    }
    out
}

fn shown_command(command: &ModuleCommand) -> String {
    let allow = command.allow.join(", ");
    let program = command
        .program
        .as_ref()
        .map_or_default(|program| format!(", by program {program}"));
    let mut out = format!(
        "  {}: {}, allow {allow}{program}\n",
        command.name, command.effect
    );
    if let Some(args) = &command.args {
        let args = serde_json::to_string(args).unwrap_or_default();
        let _ = writeln!(out, "    args: {args}");
    }
    if let Some(result) = &command.result {
        let _ = writeln!(out, "    result: {result}");
    }
    out
}

fn aligned<const N: usize>(header: [&str; N], rows: Vec<[String; N]>) -> String {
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
