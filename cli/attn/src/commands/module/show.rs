use crate::commands::support::{format_bytes, short_stamp};
use attn::go::quote::quote;
use attn_protocol::session_id::short;
use attn_protocol::{
    ModuleCommand, ModuleData, ModuleListing, ModuleProblem, ModuleProgram, ModuleScreenShown,
    ModuleShowResult, ModuleVersion, ScreenProblem,
};
use serde_json::{Map, Value};
use std::fmt::Write as _;

use super::{Column, format_source_compact, format_source_full, schedule_words, table_lines};

const NOTHING: &str = "—";
const VERSIONS_LISTED_WHOLE: usize = 6;
const NEWEST_VERSIONS: usize = 5;

pub fn shown_module(shown: &ModuleShowResult) -> String {
    let module = &shown.module;
    let any_screen_located = shown.screens.iter().any(|screen| {
        screen.opens.as_ref().is_some_and(|opens| !opens.is_empty())
            || screen.subject.as_ref().is_some_and(type_takes_located)
    });
    let sections = [
        header(module),
        problems(&module.problems, &shown.screens),
        section("Screens", &shown.screens, screens),
        section("Programs", &shown.programs, programs),
        section("Commands", &shown.commands, |items| {
            commands(items, any_screen_located)
        }),
        section("Data", &shown.data, data),
        section("Versions", &module.versions, |all| {
            versions(all, module.running)
        }),
    ];
    let filled: Vec<String> = sections.into_iter().filter(|s| !s.is_empty()).collect();
    filled.join("\n")
}

fn section<T>(heading: &str, items: &[T], lines: impl Fn(&[T]) -> Vec<String>) -> String {
    if items.is_empty() {
        return String::new();
    }
    let mut out = format!("{heading}\n");
    for line in lines(items).iter().flat_map(|line| line.split('\n')) {
        let _ = writeln!(out, "{}", format!("  {line}").trim_end());
    }
    out
}

fn what_runs(module: &ModuleListing) -> Option<String> {
    match (module.running, module.built_in, module.plugin.as_deref()) {
        (0, true, _) => Some("built-in".to_owned()),
        (0, false, Some(plugin)) => Some(format!("plugin {plugin}")),
        (0, false, None) => None,
        (version, _, _) => Some(format!("version {version}")),
    }
}

fn header(module: &ModuleListing) -> String {
    let title = module.title.as_ref().filter(|title| **title != module.name);
    let runs = what_runs(module);
    let mut fields = vec![(
        "Module",
        title.map_or_else(
            || module.name.clone(),
            |title| format!("{title} ({})", module.name),
        ),
    )];
    fields.push(("Running", runs.unwrap_or_else(|| "none".to_owned())));
    fields.push(("Source", format_source_full(module.source.as_ref())));
    if !module.versions.is_empty() {
        fields.push(("Versions", module.versions.len().to_string()));
        fields.push(("Stored", format_bytes(module.stored_bytes)));
    }
    let widest = fields.iter().map(|(label, _)| label.len()).max();
    let width = widest.unwrap_or_default() + 3;
    fields
        .iter()
        .fold(String::new(), |mut out, (label, value)| {
            let _ = writeln!(out, "{:<width$}{value}", format!("{label}:"));
            out
        })
}

fn problems(of_module: &[ModuleProblem], screens: &[ModuleScreenShown]) -> String {
    let of_screens = screens.iter().flat_map(|screen| {
        let problems = screen.problems.iter();
        problems.map(|problem| screen_problem(&screen.name, problem))
    });
    let mut lines: Vec<String> = of_module.iter().map(module_problem).collect();
    lines.extend(of_screens);
    let heading = if lines.is_empty() {
        "Warnings"
    } else {
        "Problems"
    };
    lines.extend(screens.iter().flat_map(|screen| {
        let warnings = screen.warnings.iter();
        warnings.map(|warning| format!("Screen {} (warning): {}", screen.name, hung(warning, 2)))
    }));
    section(heading, &lines, <[String]>::to_vec)
}

fn hung(text: &str, indent: usize) -> String {
    text.replace('\n', &format!("\n{}", " ".repeat(indent)))
}

fn module_problem(problem: &ModuleProblem) -> String {
    match (&problem.file, problem.line) {
        (Some(file), Some(line)) => format!("Module ({file}:{line}): {}", hung(&problem.text, 2)),
        (Some(file), None) => format!("Module ({file}): {}", hung(&problem.text, 2)),
        (None, _) => format!("Module: {}", hung(&problem.text, 2)),
    }
}

fn screen_problem(screen: &str, problem: &ScreenProblem) -> String {
    let line = match problem.line {
        0 => String::new(),
        line => format!(" (line {line})"),
    };
    format!("Screen {screen}{line}: {}", hung(&problem.text, 2))
}

fn column<T>(header: &'static str, items: &[T], cell: impl Fn(&T) -> String) -> Column {
    (header, items.iter().map(cell).collect())
}

fn optional_column<T>(
    header: &'static str,
    items: &[T],
    empty: &str,
    cell: impl Fn(&T) -> Option<String>,
) -> Option<Column> {
    let cells: Vec<Option<String>> = items.iter().map(cell).collect();
    cells.iter().any(Option::is_some).then(|| {
        let cells = cells.into_iter();
        let filled = cells.map(|cell| cell.unwrap_or_else(|| empty.to_owned()));
        (header, filled.collect())
    })
}

fn screens(screens: &[ModuleScreenShown]) -> Vec<String> {
    let columns = [
        Some(column("SCREEN", screens, |screen| screen.name.clone())),
        optional_column("TITLE", screens, NOTHING, |screen| {
            let title = screen.title.clone();
            title.filter(|title| !title.eq_ignore_ascii_case(&screen.name))
        }),
        Some(column("WHERE", screens, place)),
        optional_column("OPENS", screens, NOTHING, |screen| {
            if let Some(types) = screen.opens.as_ref().filter(|types| !types.is_empty()) {
                let dotted: Vec<String> = types.iter().map(|of| format!(".{of}")).collect();
                return Some(dotted.join(", "));
            }
            screen.subject.as_ref().map(type_words)
        }),
        Some(column("DRAWN BY", screens, drawn_by)),
        Some(column("STATUS", screens, screen_status)),
    ];
    table_lines(columns.into_iter().flatten().collect())
}

fn place(screen: &ModuleScreenShown) -> String {
    match (&screen.place, screen.at.as_ref()) {
        (attn_protocol::ModulePlace::TitleBar, Some(attn_protocol::ModuleAt::Start)) => {
            "title bar (left)"
        }
        (attn_protocol::ModulePlace::TitleBar, Some(attn_protocol::ModuleAt::Middle)) => {
            "title bar (middle)"
        }
        (attn_protocol::ModulePlace::TitleBar, _) => "title bar (right)",
        (attn_protocol::ModulePlace::Shelf, _) => "title bar shelf",
        (attn_protocol::ModulePlace::Chat, _) => "chat card",
        (attn_protocol::ModulePlace::Dialog, _) => "dialogs",
        (place, _) => place.as_str(),
    }
    .to_owned()
}

fn drawn_by(screen: &ModuleScreenShown) -> String {
    match (&screen.script, &screen.surface) {
        (Some(script), _) => script.clone(),
        (None, Some(data)) => format!("surface (data: {data})"),
        (None, None) => String::new(),
    }
}

fn screen_status(screen: &ModuleScreenShown) -> String {
    if !screen.shown {
        return "not shown (errors unknown)".to_owned();
    }
    let counts = [
        (screen.problems.len(), "problem"),
        (screen.warnings.len(), "warning"),
    ];
    let counted: Vec<String> = counts
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, noun)| format!("{count} {noun}{}", if count == 1 { "" } else { "s" }))
        .collect();
    if counted.is_empty() {
        "shown".to_owned()
    } else {
        format!("shown ({})", counted.join(", "))
    }
}

fn programs(programs: &[ModuleProgram]) -> Vec<String> {
    table_lines(vec![
        column("PROGRAM", programs, |program| program.name.clone()),
        column("SCHEDULE", programs, schedule),
        column("RUN", programs, |program| {
            let words: Vec<String> = program.run.iter().map(|word| run_word(word)).collect();
            words.join(" ")
        }),
    ])
}

fn schedule(program: &ModuleProgram) -> String {
    schedule_words(program.every.as_deref(), program.when.as_ref())
}

fn run_word(word: &str) -> String {
    let plain = !word.is_empty() && !word.contains(|c: char| c.is_whitespace() || c == '"');
    if plain {
        word.to_owned()
    } else {
        quote(word.as_bytes())
    }
}

fn type_takes_located(of: &Value) -> bool {
    match of {
        Value::String(name) => matches!(name.as_str(), "file" | "folder"),
        Value::Array(items) => items.iter().any(type_takes_located),
        Value::Object(fields) => fields.values().any(type_takes_located),
        _ => false,
    }
}

fn runs_on(command: &ModuleCommand, any_screen_located: bool) -> String {
    if command.program.is_none() {
        return NOTHING.to_owned();
    }
    match command.r#where.as_deref() {
        Some("home") => "home".to_owned(),
        Some("subject") => "where the tile's file is".to_owned(),
        Some(other) => format!("where {other} is"),
        None => {
            let args_located = command
                .args
                .as_ref()
                .is_some_and(|args| args.values().any(type_takes_located));
            if args_located || any_screen_located {
                "where its files are".to_owned()
            } else {
                "home".to_owned()
            }
        }
    }
}

fn commands(commands: &[ModuleCommand], any_screen_located: bool) -> Vec<String> {
    let columns = [
        Some(column("COMMAND", commands, |command| command.name.clone())),
        Some(column("RUN BY", commands, |command| {
            let screen = command.screen.as_ref().map(|name| format!("screen {name}"));
            let data = command.data.as_ref().map(|name| format!("data {name}"));
            let program = command.program.clone();
            (program.or(screen).or(data)).unwrap_or_else(|| NOTHING.to_owned())
        })),
        Some(column("RUNS ON", commands, |command| {
            runs_on(command, any_screen_located)
        })),
        optional_column("READ-ONLY", commands, "", |command| {
            command.read_only.then(|| "yes".to_owned())
        }),
        optional_column("PALETTE", commands, NOTHING, |command| {
            command.title.clone().filter(|title| !title.is_empty())
        }),
    ];
    let mut rows = table_lines(columns.into_iter().flatten().collect()).into_iter();
    let mut lines: Vec<String> = rows.next().into_iter().collect();
    for (row, command) in rows.zip(commands) {
        lines.push(row);
        if let Some(args) = &command.args {
            let args = Value::Object(args.clone().into_iter().collect());
            lines.extend(declared("Args", "none", &args));
        }
        if let Some(result) = &command.result {
            lines.extend(declared("Returns", "empty object", result));
        }
    }
    lines
}

fn declared(label: &str, empty: &str, of: &Value) -> Vec<String> {
    let head = match of {
        Value::Object(fields) if fields.is_empty() => format!("  {label}: {empty}"),
        Value::Object(_) => format!("  {label}:"),
        _ => format!("  {label}: {}", type_words(of)),
    };
    let mut lines = vec![head];
    lines.extend(field_lines(of, 4));
    lines
}

fn type_words(of: &Value) -> String {
    match of {
        Value::String(name) => name.clone(),
        Value::Array(items) if items.len() == 1 => format!("list of {}", type_words(&items[0])),
        Value::Object(fields) if fields.is_empty() => "empty object".to_owned(),
        Value::Object(_) => "object".to_owned(),
        _ => of.to_string(),
    }
}

fn fields_inside(of: &Value) -> Option<&Map<String, Value>> {
    match of {
        Value::Object(fields) => Some(fields),
        Value::Array(items) if items.len() == 1 => fields_inside(&items[0]),
        _ => None,
    }
}

fn field_lines(of: &Value, indent: usize) -> Vec<String> {
    let mut fields: Vec<(bool, &str, &Value)> = fields_inside(of)
        .into_iter()
        .flatten()
        .map(|(key, of)| match key.strip_suffix('?') {
            Some(name) => (true, name, of),
            None => (false, key.as_str(), of),
        })
        .collect();
    fields.sort_by_key(|(optional, name, _)| (*optional, *name));
    let widest = fields.iter().map(|(_, name, _)| name.chars().count()).max();
    let width = widest.unwrap_or_default();
    let mut lines = Vec::new();
    for (optional, name, of) in fields {
        let words = type_words(of);
        let mark = if optional { " (optional)" } else { "" };
        lines.push(format!("{:indent$}{name:<width$}   {words}{mark}", ""));
        lines.extend(field_lines(of, indent + 2));
    }
    lines
}

fn data(data: &[ModuleData]) -> Vec<String> {
    table_lines(vec![
        column("NAME", data, |data| data.name.clone()),
        column("STORAGE", data, |data| {
            if data.saved {
                "saved across restarts"
            } else {
                "cleared on restart"
            }
            .to_owned()
        }),
    ])
}

fn versions(versions: &[ModuleVersion], running: i64) -> Vec<String> {
    let newest_first: Vec<&ModuleVersion> = versions.iter().rev().collect();
    let listed = match newest_first.len() {
        count if count > VERSIONS_LISTED_WHOLE => NEWEST_VERSIONS,
        count => count,
    };
    let (listed, older) = newest_first.split_at(listed);
    let mut lines = table_lines(vec![
        column("VERSION", listed, |version| version.version.to_string()),
        column("SAVED", listed, |version| short_stamp(&version.applied_at)),
        column("BY", listed, |version| maker(version)),
        column("SOURCE", listed, |version| {
            format_source_compact(version.source.as_ref(), NOTHING)
        }),
        column("STATUS", listed, |version| {
            if version.version == running {
                "running"
            } else {
                ""
            }
            .to_owned()
        }),
    ]);
    if !older.is_empty() {
        let runs = older.iter().any(|version| version.version == running);
        let running = if runs {
            format!(" (running: version {running})")
        } else {
            String::new()
        };
        lines.push(format!("... {} older{running}", older.len()));
    }
    lines
}

fn maker(version: &ModuleVersion) -> String {
    let Some(maker) = &version.made_by else {
        return NOTHING.to_owned();
    };
    match (&maker.kind, maker.session_id.as_deref()) {
        (attn_protocol::ModuleMakerKind::Agent, Some(session)) => {
            format!("agent {}", short(session))
        }
        (kind, _) => kind.as_str().to_owned(),
    }
}
