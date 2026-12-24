use std::collections::HashMap;
use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde_json::{Map, Value};

use super::mention::{
    Given, MentionArg, arg_fields, contents_of, flag_arg, is_flag, json_text, mention_args,
    mention_words,
};
use super::{Arg, Catalog, Command};

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("the pattern is valid")
}

static HEADING_LINE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^(#{1,6} .+|[A-Z][A-Z ,]+[A-Z])$"));
static FENCE_LINE: LazyLock<Regex> = LazyLock::new(|| pattern(r"^[\t\n\f\r ]*(`{3,}|~{3,})"));
static SIGNATURE_LINE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^([\t\n\f\r ]*- )`(attn [^`]+)`(: .*)$"));
static BLOCK_COMMAND: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^([\t\n\f\r ]*)(attn .*?)([\t\n\f\r ]{2,}[^\t\n\f\r ].*)?$"));
pub(super) static SHELL_OUTPUT: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\$\((.+)\)$"));
static PLAIN_ATTN: LazyLock<Regex> = LazyLock::new(|| pattern(r"attn( [a-z_][a-z0-9_-]*)+"));
static PLAIN_FLAG: LazyLock<Regex> = LazyLock::new(|| pattern(r"(^|[\t\n\f\r (])--[a-z][a-z-]*"));

const CLI_ONLY_MARK: &str = " (CLI only)";

impl Catalog {
    /// A guide with its commands as a tool caller writes them.
    pub fn teaching_tool_text(&self, text: &str) -> String {
        let mut teaching = Teaching {
            catalog: self,
            parts: Vec::new(),
            family: String::new(),
            section: 0,
        };
        teaching.split(text);
        teaching.family = teaching.most_taught_family();
        let parts = 0..teaching.parts.len();
        parts.map(|i| teaching.render(i)).collect()
    }

    fn only_meaning_of_flag(&self, flag: &str) -> Option<&Command> {
        let mut found = None;
        let mut meaning = None;
        for command in self.commands.iter().filter(|command| command.is_tool()) {
            let Some((a, _)) = flag_arg(command, flag) else {
                continue;
            };
            if *meaning.get_or_insert(&a.name) != &a.name {
                return None;
            }
            found.get_or_insert(command);
        }
        found
    }

    fn flag_only_on_cli(&self, command: &Command, flag: &str) -> bool {
        if let Some((a, _)) = flag_arg(command, flag) {
            return a.cli_only;
        }
        if flag == "--json" {
            return !command.result.is_empty();
        }
        let group = command.name.split(' ').next().unwrap_or_default();
        let flags = self.group(group).map(|group| group.flags.iter());
        flags.is_some_and(|mut flags| {
            flags.any(|f| flag.strip_prefix("--") == Some(f.name.as_str()))
        })
    }

    pub fn signature(&self, command: &Command) -> String {
        let mut args = Vec::new();
        for a in command.args.iter().filter(|a| a.taken_by_tool()) {
            let mut text = a.name.clone();
            if !a.required_by_tool() {
                text.push('?');
            }
            let described = self.arg_type(a);
            let kind = described.kind();
            if !a.values.is_empty() {
                text.push_str(&format!(": {}", a.values.join("|")));
            } else if kind == Some("boolean") {
                text.push_str(": true");
            } else if kind == Some("integer") {
                text.push_str(": int");
            } else if a.list {
                text.push_str(&format!(": [{}]", item_slot(described.schema.as_ref())));
            } else if kind == Some("array") {
                let items = described.keyword("items").and_then(Value::as_object);
                text.push_str(&format!(": [{}]", item_slot(items)));
            } else if kind == Some("object") {
                text.push_str(": {...}");
            }
            args.push(text);
        }
        let mut call = format!("{}()", command.tool_name());
        if !args.is_empty() {
            call = format!("{}({{{}}})", command.tool_name(), args.join(", "));
        }
        if !command.returns.is_empty() {
            call.push_str(" -> ");
            call.push_str(&command.returns);
        }
        call
    }
}

fn item_slot(schema: Option<&Map<String, Value>>) -> &'static str {
    match schema.and_then(|schema| schema.get("type")?.as_str()) {
        Some("string") => "\"…\"",
        Some("object") => "{...}",
        _ => "...",
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Prose,
    Span,
    Signature,
    BlockCommand,
    BlockSummary,
    BlockText,
}

struct Part<'c> {
    kind: Kind,
    text: String,
    section: usize,
    command: Option<&'c Command>,
}

struct Teaching<'c> {
    catalog: &'c Catalog,
    parts: Vec<Part<'c>>,
    family: String,
    section: usize,
}

struct Call {
    calls: Vec<String>,
    leaves_out: Vec<String>,
}

impl Call {
    fn inline(&self) -> String {
        let mut inline = self.calls[0].clone();
        if !self.leaves_out.is_empty() {
            let left_out = self.leaves_out.join(" ");
            inline.push_str(&format!(" (without the CLI-only {left_out})"));
        }
        inline
    }

    fn mention(&self) -> String {
        let mut mention = format!("`{}`", self.calls.join("` or `"));
        if !self.leaves_out.is_empty() {
            let left_out = self.leaves_out.join(" ");
            mention.push_str(&format!(" (without the CLI-only `{left_out}`)"));
        }
        mention
    }
}

impl<'c> Teaching<'c> {
    fn split(&mut self, text: &str) {
        let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
        if text.is_empty() || text.ends_with('\n') {
            lines.push(String::new());
        }
        let mut prose = String::new();
        let mut fence = String::new();
        let mut summary_column = 0;
        let mut i = 0;
        while i < lines.len() {
            let line = lines[i].strip_suffix('\n').unwrap_or(&lines[i]).to_string();
            let opens = FENCE_LINE.captures(&line).filter(|open| {
                fence.is_empty() || open[1].starts_with(&fence) && line.trim() == &open[1]
            });
            if let Some(open) = opens {
                if fence.is_empty() {
                    fence = open[1].to_string();
                    if line.trim() == format!("{fence}sh") {
                        lines[i] = lines[i].replacen("sh", "text", 1);
                    }
                } else {
                    fence.clear();
                }
                self.add_apart(&mut prose, Kind::BlockText, &lines[i], "");
                summary_column = 0;
                i += 1;
                continue;
            }
            let indented = line.starts_with("    ");
            if BLOCK_COMMAND.is_match(&line) && (!fence.is_empty() || indented) {
                while lines[i].trim_end_matches('\n').ends_with('\\') && i + 1 < lines.len() {
                    let next = lines[i + 1].trim_start_matches(' ').to_string();
                    let joined = lines[i].trim_end_matches('\n');
                    let joined = joined.strip_suffix('\\').unwrap_or(joined);
                    lines[i + 1] = format!("{joined}{next}");
                    i += 1;
                }
                let whole = BLOCK_COMMAND.captures(lines[i].trim_end_matches('\n'));
                let command = whole.as_ref().map_or("", |found| group(found, 2));
                self.add_apart(&mut prose, Kind::BlockCommand, &lines[i], command);
                summary_column = whole.as_ref().map_or(0, column_of_summary);
                i += 1;
                continue;
            }
            if fence.is_empty() && summary_column > 0 && leading_spaces(&line) >= summary_column {
                self.add_apart(&mut prose, Kind::BlockSummary, &lines[i], "");
                i += 1;
                continue;
            }
            summary_column = 0;
            let signature = SIGNATURE_LINE.captures(&line);
            let taught = signature
                .as_ref()
                .map(|found| group(found, 2))
                .filter(|command| self.mentioned(command).is_some());
            if !fence.is_empty() || indented && self.in_block(prose.len()) {
                self.add_apart(&mut prose, Kind::BlockText, &lines[i], "");
            } else if let Some(command) = taught {
                self.add_apart(&mut prose, Kind::Signature, &lines[i], command);
            } else {
                if HEADING_LINE.is_match(&line) {
                    self.flush(&mut prose);
                    self.section += 1;
                }
                prose.push_str(&lines[i]);
            }
            i += 1;
        }
        self.flush(&mut prose);
    }

    fn flush(&mut self, prose: &mut String) {
        self.split_spans(prose);
        prose.clear();
    }

    fn add_apart(&mut self, prose: &mut String, kind: Kind, text: &str, command: &str) {
        self.flush(prose);
        let command = self.mentioned(command);
        self.add(kind, text, command);
    }

    fn in_block(&self, unflushed: usize) -> bool {
        let last = self.parts.last().map(|part| part.kind);
        unflushed == 0
            && matches!(
                last,
                Some(Kind::BlockCommand | Kind::BlockSummary | Kind::BlockText)
            )
    }

    fn add(&mut self, kind: Kind, text: &str, command: Option<&'c Command>) {
        if !text.is_empty() {
            self.parts.push(Part {
                kind,
                text: text.to_string(),
                section: self.section,
                command,
            });
        }
    }

    fn split_spans(&mut self, text: &str) {
        let bytes = text.as_bytes();
        let mut start = 0;
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] != b'`' {
                i += 1;
                continue;
            }
            let run = after_ticks(bytes, i);
            let ticks = run - i;
            let Some(end) = closing_ticks(&bytes[run..], ticks) else {
                i = run;
                continue;
            };
            let close = run + end + ticks;
            if ticks == 1 {
                self.add(Kind::Prose, &text[start..i], None);
                let words: Vec<&str> = text[run..run + end].split_whitespace().collect();
                let command = self.mentioned(&words.join(" "));
                self.add(Kind::Span, &text[i..close], command);
                start = close;
            }
            i = close;
        }
        self.add(Kind::Prose, &text[start..], None);
    }

    fn mentioned(&self, line: &str) -> Option<&'c Command> {
        let words = mention_words(line).ok()?;
        if words.len() < 2 || words[0] != "attn" {
            return None;
        }
        let (commands, _) = self.catalog.mentioned_commands(&words[1..])?;
        commands.first().copied()
    }

    fn most_taught_family(&self) -> String {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        let mut order = Vec::new();
        for part in &self.parts {
            let family = self.family_of(part.command);
            if family.is_empty() {
                continue;
            }
            let count = counts.entry(family).or_default();
            if *count == 0 {
                order.push(family);
            }
            *count += 1;
        }
        let mut best = "";
        for family in order {
            if counts[family] > counts.get(best).copied().unwrap_or(0) {
                best = family;
            }
        }
        best.to_string()
    }

    fn family_of(&self, command: Option<&'c Command>) -> &'c str {
        let Some(command) = command else {
            return "";
        };
        if self.catalog.group(&command.name).is_some() {
            return &command.name;
        }
        &command.name[..command.name.rfind(' ').unwrap_or(0)]
    }

    fn render(&self, i: usize) -> String {
        let part = &self.parts[i];
        match part.kind {
            Kind::Signature => {
                let line = part.text.strip_suffix('\n').unwrap_or(&part.text);
                match (part.command, SIGNATURE_LINE.captures(line)) {
                    (Some(command), Some(found)) if command.is_tool() => format!(
                        "{}`{}`{}\n",
                        &found[1],
                        self.catalog.signature(command),
                        &found[3]
                    ),
                    _ => part.text.clone(),
                }
            }
            Kind::BlockCommand => self.render_block(i),
            Kind::BlockSummary => self.plain_text(i, &part.text),
            Kind::Span => {
                let span = part.text.trim_matches('`');
                let words: Vec<&str> = span.split_whitespace().collect();
                self.render_span(i, &words.join(" "))
            }
            Kind::Prose | Kind::BlockText => part.text.clone(),
        }
    }

    fn plain_text(&self, i: usize, text: &str) -> String {
        let text = PLAIN_FLAG.replace_all(text, |found: &Captures<'_>| {
            let matched = &found[0];
            let (before, flag) = matched.split_at(found[1].len());
            let rendered = self.render_flags(self.block_command(i), flag, flag);
            format!("{before}{rendered}")
        });
        PLAIN_ATTN
            .replace_all(&text, |found: &Captures<'_>| {
                let words: Vec<&str> = found[0].split_whitespace().skip(1).collect();
                for n in (1..=words.len()).rev() {
                    let command = self.catalog.command(&words[..n].join(" "));
                    if let Some(command) = command.filter(|command| command.is_tool()) {
                        let call = format!("`{}`", command.call_text(&[]));
                        let mut rendered = vec![call.as_str()];
                        rendered.extend(&words[n..]);
                        return rendered.join(" ");
                    }
                }
                found[0].to_string()
            })
            .into_owned()
    }

    fn block_command(&self, mut i: usize) -> Vec<&'c Command> {
        while i > 0 && self.parts[i].kind == Kind::BlockSummary {
            i -= 1;
        }
        self.parts[i].command.into_iter().collect()
    }

    fn render_block(&self, i: usize) -> String {
        let text = &self.parts[i].text;
        let (text, newline) = match text.strip_suffix('\n') {
            Some(text) => (text, "\n"),
            None => (text.as_str(), ""),
        };
        let Some(found) = BLOCK_COMMAND.captures(text) else {
            return self.parts[i].text.clone();
        };
        let written = group(&found, 2);
        let rendered = self
            .tool_call(written)
            .map_or_else(|| written.to_string(), |call| call.inline());
        let summary = self.plain_text(i, group(&found, 3));
        format!("{}{rendered}{summary}{newline}", group(&found, 1))
    }

    fn render_span(&self, i: usize, span: &str) -> String {
        let literal = &self.parts[i].text;
        if span.starts_with("attn ") {
            return self.render_command(literal, span);
        }
        if let Some((printed, line)) = span.split_once(" attn ") {
            return match self.tool_call(&format!("attn {line}")) {
                Some(call) => format!("`{printed} {}`", call.inline()),
                None => literal.clone(),
            };
        }
        if is_flag(span) {
            let mut commands = self.nearest_commands(i);
            let flag = span.split_whitespace().next().unwrap_or_default();
            commands.extend(self.catalog.only_meaning_of_flag(flag));
            return self.render_flags(commands, literal, span);
        }
        if self.family.is_empty() || !span.contains(' ') {
            return literal.clone();
        }
        match self.tool_call(&format!("attn {} {span}", self.family)) {
            None => literal.clone(),
            Some(call) if !call.leaves_out.is_empty() => format!("{literal}{CLI_ONLY_MARK}"),
            Some(call) => call.mention(),
        }
    }

    fn render_command(&self, literal: &str, span: &str) -> String {
        if let Some(line) = span.strip_suffix(" --help") {
            return self.render_help(literal, line);
        }
        if let Some(call) = self.tool_call(span) {
            return call.mention();
        }
        let name = span.strip_prefix("attn ").unwrap_or(span);
        match self.catalog.group(name) {
            Some(group) if self.catalog.offers(&group.name) => {
                format!("the `{}_*` commands", group.name.replace(' ', "_"))
            }
            _ => literal.to_string(),
        }
    }

    fn render_help(&self, literal: &str, line: &str) -> String {
        let line = line.strip_prefix("attn ").unwrap_or(line);
        let mut words: Vec<&str> = line.split_whitespace().collect();
        let placeholder = words.pop_if(|last| last.starts_with('<'));
        let name = words.join(" ");
        if placeholder.is_none()
            && let Some(command) = self.catalog.command(&name).filter(|c| c.is_tool())
        {
            return help_call(&command.tool_name());
        }
        match self.catalog.group(&name) {
            Some(group) if self.catalog.offers(&group.name) => {
                let family = group.name.replace(' ', "_");
                match placeholder {
                    Some(placeholder) => help_call(&format!("{family}_{placeholder}")),
                    None => help_call(&family),
                }
            }
            _ => literal.to_string(),
        }
    }

    fn render_flags(&self, commands: Vec<&Command>, literal: &str, span: &str) -> String {
        let Ok(words) = mention_words(span) else {
            return literal.to_string();
        };
        let Some(&flag) = words.first() else {
            return literal.to_string();
        };
        for command in commands {
            if self.catalog.flag_only_on_cli(command, flag) {
                return format!("{literal}{CLI_ONLY_MARK}");
            }
            if !command.is_tool() {
                continue;
            }
            match mention_args(self.catalog, command, &words) {
                Ok(args) if !args.is_empty() => return flag_mention(command, &args, &words),
                _ => {}
            }
        }
        literal.to_string()
    }

    /// The commands this one is taught beside, those of its own section first.
    fn nearest_commands(&self, i: usize) -> Vec<&'c Command> {
        let section = self.parts[i].section;
        let around = self.parts[..i].iter().rev().chain(&self.parts[i + 1..]);
        let taught = around.filter_map(|part| Some((part.section, part.command?)));
        let (near, far): (Vec<_>, Vec<_>) = taught.partition(|(of, _)| *of == section);
        near.into_iter()
            .chain(far)
            .map(|(_, command)| command)
            .collect()
    }

    fn tool_call(&self, line: &str) -> Option<Call> {
        let line = without_optional_marks(line);
        let words = mention_words(&line).ok()?;
        if words.len() < 2 || words[0] != "attn" {
            return None;
        }
        let (commands, rest) = self.catalog.mentioned_commands(&words[1..])?;
        if commands.iter().any(|command| !command.is_tool()) {
            return None;
        }
        let first = *commands.first()?;
        let mut given = Vec::new();
        let mut leaves_out = Vec::new();
        for arg in mention_args(self.catalog, first, rest).ok()? {
            if !arg.cli_only {
                given.push(arg);
                continue;
            }
            let held = arg
                .name
                .strip_suffix("_file")
                .and_then(|name| first.args.iter().find(|a| a.name == name));
            match held {
                Some(a) => given.push(self.filled_from_file(a, &arg.value)),
                None => leaves_out.push(arg.written),
            }
        }
        let calls = commands.iter().map(|command| command.call_text(&given));
        Some(Call {
            calls: calls.collect(),
            leaves_out,
        })
    }

    fn filled_from_file(&self, a: &Arg, file: &Given) -> MentionArg {
        MentionArg {
            name: a.name.clone(),
            value: self.catalog.slot(a, &contents_of(&file.as_printed())),
            choice: String::new(),
            written: String::new(),
            cli_only: false,
        }
    }
}

fn group<'t>(found: &Captures<'t>, n: usize) -> &'t str {
    found.get(n).map_or("", |group| group.as_str())
}

fn column_of_summary(block_line: &Captures<'_>) -> usize {
    let [indent, command, summary] = [1, 2, 3].map(|n| group(block_line, n));
    if summary.is_empty() {
        return 0;
    }
    indent.len() + command.chars().count() + leading_spaces(summary)
}

fn leading_spaces(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

fn after_ticks(text: &[u8], from: usize) -> usize {
    from + text[from..].iter().take_while(|&&b| b == b'`').count()
}

fn closing_ticks(text: &[u8], ticks: usize) -> Option<usize> {
    let mut at = 0;
    while at < text.len() {
        if text[at] != b'`' {
            if text[at..].starts_with(b"\n\n") {
                return None;
            }
            at += 1;
            continue;
        }
        let end = after_ticks(text, at);
        if end - at == ticks {
            return Some(at);
        }
        at = end;
    }
    None
}

fn help_call(command: &str) -> String {
    format!("`skill({{command: {}}})`", json_text(command))
}

fn flag_mention(command: &Command, args: &[MentionArg], words: &[&str]) -> String {
    if let [only] = args
        && words.len() == 1
        && only.choice.is_empty()
    {
        return match split_rest(command, &only.name) {
            Some(rest) => format!("`{}` (one line; the rest goes in `{rest}`)", only.name),
            None => format!("`{}`", only.name),
        };
    }
    format!("`{}`", arg_fields(args).join(", "))
}

fn split_rest<'c>(command: &'c Command, name: &str) -> Option<&'c str> {
    let mut args = command.args.iter();
    let is_head = args.any(|a| a.name == name && a.cli == "-m");
    let rest = command.args.iter().find(|a| is_head && a.cli == "-m+");
    rest.map(|a| a.name.as_str())
}

fn without_optional_marks(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(next) = rest.chars().next() {
        if rest.starts_with(">...") {
            out.push('>');
            rest = &rest[4..];
            continue;
        }
        if next != '[' && next != ']' {
            out.push(next);
        }
        rest = &rest[next.len_utf8()..];
    }
    out
}
