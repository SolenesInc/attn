mod help_generated;
mod show;
mod table_generated;

use super::support::format_bytes;
use super::{Run, Stop, print_stdout};
use crate::client::Reply;
use crate::command::{self, Command, Family, Parsed};
use std::fmt::Write as _;

use attn_protocol::{
    ModuleCommandOutcome, ModuleCommandRunResult, ModuleDataChangeResult, ModuleDataResult,
    ModuleFilesResult, ModuleForkResult, ModuleInstallResult, ModuleListResult, ModuleListing,
    ModuleNewResult, ModuleOpenResult, ModuleOrigin, ModuleOriginKind, ModuleProblem,
    ModuleProgramListing, ModuleProgramWhen, ModuleProgramsResult, ModuleRemoveResult,
    ModuleShowResult, ModuleUndoResult,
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
                show::shown_module(&shown)
            }
            "new" => {
                let made: ModuleNewResult = command::decode(run, self, cmd, &result)?;
                let unit = if made.files == 1 { "file" } else { "files" };
                format!(
                    "{}: created {} {unit} in {}\nnext: attn module install {}\n",
                    made.module, made.files, made.folder, made.folder
                )
            }
            "fork" => {
                let forked: ModuleForkResult = command::decode(run, self, cmd, &result)?;
                let unit = if forked.files == 1 { "file" } else { "files" };
                format!(
                    "{}: forked {} {unit} to {}\nnext: edit them, then run attn module install {}\n",
                    forked.module, forked.files, forked.folder, forked.folder
                )
            }
            "install" => {
                let installed: ModuleInstallResult = command::decode(run, self, cmd, &result)?;
                installed_module(&installed)
            }
            "update" => {
                let updated: ModuleInstallResult = command::decode(run, self, cmd, &result)?;
                refreshed_module(&updated, "updated to version")
            }
            "reload" => {
                let reloaded: ModuleInstallResult = command::decode(run, self, cmd, &result)?;
                refreshed_module(&reloaded, "reloaded version")
            }
            "open" => {
                let opened: ModuleOpenResult = command::decode(run, self, cmd, &result)?;
                opened_screen(&opened)
            }
            "undo" => {
                let undone: ModuleUndoResult = command::decode(run, self, cmd, &result)?;
                undone_module(&undone)
            }
            "restore" => {
                let restored: ModuleUndoResult = command::decode(run, self, cmd, &result)?;
                restored_module(&restored)
            }
            "remove" => {
                let removed: ModuleRemoveResult = command::decode(run, self, cmd, &result)?;
                removed_module(&removed)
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
                let outcome = match ran.outcome {
                    ModuleCommandOutcome::Ok => "ok".to_string(),
                    ModuleCommandOutcome::Refused => format!("refused: {reason}"),
                    ModuleCommandOutcome::Unknown | ModuleCommandOutcome::Unrecognized(_) => {
                        format!("unknown: {reason}; it may or may not have happened")
                    }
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
            other => unreachable!("module {other} has no renderer"),
        };
        print_stdout(&out);
        Ok(())
    }
}

fn collapse_home(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let home = home.trim_end_matches('/');
    if !home.is_empty() {
        if path == home {
            return "~".to_owned();
        }
        if let Some(rest) = path.strip_prefix(home)
            && rest.starts_with('/')
        {
            return format!("~{rest}");
        }
    }
    path.to_owned()
}

fn short_commit(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

pub(super) fn format_source_compact(origin: Option<&ModuleOrigin>, none: &str) -> String {
    let Some(origin) = origin else {
        return none.to_owned();
    };
    match origin.kind {
        ModuleOriginKind::BuiltIn => "built-in".to_owned(),
        ModuleOriginKind::Plugin => {
            format!("plugin {}", origin.plugin.as_deref().unwrap_or_default())
        }
        ModuleOriginKind::Git => origin.url.clone().unwrap_or_default(),
        ModuleOriginKind::Folder => format!(
            "{}:{}",
            origin.machine.as_deref().unwrap_or_default(),
            collapse_home(origin.path.as_deref().unwrap_or_default())
        ),
        ModuleOriginKind::Unrecognized(_) => none.to_owned(),
    }
}

pub(super) fn format_source_full(origin: Option<&ModuleOrigin>) -> String {
    let Some(origin) = origin else {
        return "none".to_owned();
    };
    match origin.kind {
        ModuleOriginKind::BuiltIn => "built-in".to_owned(),
        ModuleOriginKind::Plugin => {
            format!("plugin {}", origin.plugin.as_deref().unwrap_or_default())
        }
        ModuleOriginKind::Git => {
            let url = origin.url.as_deref().unwrap_or_default();
            let git_ref = origin.r#ref.as_deref().filter(|s| !s.is_empty());
            let commit = origin
                .commit
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(short_commit);
            match (git_ref, commit) {
                (Some(r), Some(c)) => format!("{url} ({r}, {c})"),
                (None, Some(c)) => format!("{url} ({c})"),
                (Some(r), None) => format!("{url} ({r})"),
                (None, None) => url.to_owned(),
            }
        }
        ModuleOriginKind::Folder => format!(
            "{}:{}",
            origin.machine.as_deref().unwrap_or_default(),
            collapse_home(origin.path.as_deref().unwrap_or_default())
        ),
        ModuleOriginKind::Unrecognized(_) => "none".to_owned(),
    }
}

fn same_source_target(a: &ModuleOrigin, b: &ModuleOrigin) -> bool {
    if a.kind != b.kind {
        return false;
    }
    match a.kind {
        ModuleOriginKind::BuiltIn => true,
        ModuleOriginKind::Plugin => a.plugin == b.plugin,
        ModuleOriginKind::Folder => a.machine == b.machine && a.path == b.path,
        ModuleOriginKind::Git => a.url == b.url && a.r#ref == b.r#ref,
        ModuleOriginKind::Unrecognized(_) => false,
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

pub(super) fn schedule_words(every: Option<&str>, when: Option<&ModuleProgramWhen>) -> String {
    match (every, when) {
        (Some(every), Some(ModuleProgramWhen::Shown)) => {
            format!("every {} while a screen is shown", short_duration(every))
        }
        (Some(every), _) => format!("every {}", short_duration(every)),
        (None, Some(ModuleProgramWhen::Always)) => "stays running".to_owned(),
        (None, Some(ModuleProgramWhen::OnCall)) => "when a command runs".to_owned(),
        (None, when) => when.map_or_default(ModuleProgramWhen::as_str).to_owned(),
    }
}

fn short_duration(every: &str) -> String {
    let minutes = every.strip_suffix("m0s").map(|rest| format!("{rest}m"));
    let every = minutes.unwrap_or_else(|| every.to_owned());
    let hours = every.strip_suffix("h0m").map(|rest| format!("{rest}h"));
    hours.unwrap_or(every)
}

const PROGRAMS_HEADER: [&str; 9] = [
    "MODULE",
    "PROGRAM",
    "MACHINE",
    "SCHEDULE",
    "STATE",
    "PID",
    "RESTARTS",
    "LAST EXIT",
    "LOG",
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
                program.machine.clone().unwrap_or("home".into()),
                schedule_words(program.every.as_deref(), program.when.as_ref()),
                program.state.to_string(),
                program.pid.map_or_default(|pid| pid.to_string()),
                program.restarts.to_string(),
                program.last_exit.clone().unwrap_or_default(),
                program.log.clone(),
            ]
        })
        .collect();
    aligned(PROGRAMS_HEADER, rows)
}

fn runs(module: &ModuleListing) -> String {
    match (module.running, module.built_in, module.plugin.as_deref()) {
        (0, true, _) => "built-in".to_string(),
        (0, false, Some(plugin)) => format!("plugin {plugin}"),
        (0, false, None) => "none".to_string(),
        (version, _, _) => format!("version {version}"),
    }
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

fn append_program_lines(out: &mut String, module: &str, started: &[String], waiting: &[String]) {
    if !started.is_empty() {
        let _ = writeln!(out, "started: {}", started.join(", "));
    }
    for program in waiting {
        let _ = writeln!(
            out,
            "not running: {program} (run attn module start {module} {program})"
        );
    }
}

fn installed_module(installed: &ModuleInstallResult) -> String {
    let module = &installed.module;
    let source = format_source_full(Some(&installed.source));
    let version = installed.version;
    let mut out = if !installed.made && !installed.ran {
        format!("{module}: version {version} from {source} is already running\n")
    } else if installed.made && installed.previous_source.is_none() {
        format!("{module}: installed version {version} from {source}\n")
    } else if installed.made {
        format!("{module}: version {version} now runs from {source}\n")
    } else {
        format!("{module}: version {version} runs again from {source}\n")
    };
    if let Some(prev) = &installed.previous_source
        && !same_source_target(prev, &installed.source)
    {
        let prev = format_source_full(Some(prev));
        let _ = writeln!(
            out,
            "replaced: {prev} (run attn module undo {module} to switch back)"
        );
    }
    append_program_lines(&mut out, module, &installed.started, &installed.waiting);
    if version == 1
        && installed.previous_source.is_none()
        && installed.made
        && installed.has_tile_screen == Some(true)
    {
        if installed.source.kind == ModuleOriginKind::Folder {
            let _ = writeln!(
                out,
                "next: run attn module open {module} to show it, and attn module reload {module} after edits"
            );
        } else {
            let _ = writeln!(out, "next: run attn module open {module} to show it");
        }
    }
    out
}

fn refreshed_module(refreshed: &ModuleInstallResult, updated_verb: &str) -> String {
    let module = &refreshed.module;
    let source = format_source_full(Some(&refreshed.source));
    let version = refreshed.version;
    if !refreshed.ran {
        return format!("{module}: already up to date at version {version} from {source}\n");
    }
    let mut out = format!("{module}: {updated_verb} {version} from {source}\n");
    append_program_lines(&mut out, module, &refreshed.started, &refreshed.waiting);
    out
}

fn undone_module(undone: &ModuleUndoResult) -> String {
    let module = &undone.module;
    let mut out = if undone.ran {
        match (module.running, module.built_in, module.plugin.as_deref()) {
            (0, true, _) => format!("{}: built-in now runs\n", module.name),
            (0, false, Some(plugin)) => format!("{}: plugin {plugin} now runs\n", module.name),
            (0, false, None) => format!("{}: no version runs\n", module.name),
            (version, _, _) => match module.source.as_ref() {
                Some(source) => format!(
                    "{}: version {version} now runs from {}\n",
                    module.name,
                    format_source_full(Some(source))
                ),
                None => format!(
                    "{}: version {version} now runs (no recorded source)\n",
                    module.name
                ),
            },
        }
    } else {
        match (module.running, module.built_in, module.plugin.as_deref()) {
            (0, true, _) => format!("{}: built-in is already running\n", module.name),
            (0, false, Some(plugin)) => {
                format!("{}: plugin {plugin} is already running\n", module.name)
            }
            (0, false, None) => format!("{}: no version runs\n", module.name),
            (version, _, _) => format!("{}: version {version} is already running\n", module.name),
        }
    };
    for problem in &module.problems {
        let _ = writeln!(out, "problem: {}", placed(problem));
    }
    out
}

fn restored_module(restored: &ModuleUndoResult) -> String {
    let module = &restored.module;
    let mut out = match (
        restored.ran,
        module.running,
        module.built_in,
        module.plugin.as_deref(),
    ) {
        (true, 0, true, _) => format!("{}: restored to built-in\n", module.name),
        (false, 0, true, _) => format!("{}: built-in is already running\n", module.name),
        (true, 0, false, Some(plugin)) => format!("{}: restored to plugin {plugin}\n", module.name),
        (false, 0, false, Some(plugin)) => {
            format!("{}: plugin {plugin} is already running\n", module.name)
        }
        (true, version, _, _) => format!(
            "{}: restored to version {version} from {}\nnext: run attn module update {} to fetch newer commits\n",
            module.name,
            format_source_full(module.source.as_ref()),
            module.name
        ),
        (false, version, _, _) => format!(
            "{}: version {version} from {} is already running\nnext: run attn module update {} to fetch newer commits\n",
            module.name,
            format_source_full(module.source.as_ref()),
            module.name
        ),
    };
    for problem in &module.problems {
        let _ = writeln!(out, "problem: {}", placed(problem));
    }
    out
}

fn removed_module(removed: &ModuleRemoveResult) -> String {
    let mut out = format!("{}: removed\n", removed.module);
    if let Some(source) = &removed.source
        && source.kind == ModuleOriginKind::Folder
    {
        let _ = writeln!(
            out,
            "its files stay in {}",
            format_source_compact(Some(source), "")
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

const HEADER: [&str; 7] = [
    "MODULE", "TITLE", "RUNS", "VERSIONS", "STORED", "SOURCE", "PROBLEM",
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
                format_source_compact(module.source.as_ref(), "none"),
                first_problem(module),
            ]
        })
        .collect();
    aligned(HEADER, rows)
}

type Column = (&'static str, Vec<String>);

fn aligned<const N: usize>(header: [&'static str; N], rows: Vec<[String; N]>) -> String {
    let mut columns = header.map(|name| (name, Vec::new()));
    for row in rows {
        for ((_, cells), cell) in columns.iter_mut().zip(row) {
            cells.push(cell);
        }
    }
    let mut out = table_lines(columns.into()).join("\n");
    out.push('\n');
    out
}

fn table_lines(columns: Vec<Column>) -> Vec<String> {
    let rows = columns.first().map_or(0, |(_, cells)| cells.len());
    let mut lines = vec![Vec::new(); rows + 1];
    for (header, cells) in columns {
        let widths = cells.iter().map(|cell| cell.chars().count());
        let width = widths.max().unwrap_or_default().max(header.len());
        let column = std::iter::once(header).chain(cells.iter().map(String::as_str));
        for (line, cell) in lines.iter_mut().zip(column) {
            line.push(format!("{cell:<width$}"));
        }
    }
    let lines = lines.iter().map(|cells| cells.join("   "));
    lines.map(|line| line.trim_end().to_owned()).collect()
}
