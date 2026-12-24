use std::sync::LazyLock;

use attn_foundation::protocol::{COMMAND_MENTION, cli_text};
use attn_rt::golang::quote;
use regex::{Captures, Regex};
use serde_json::Value;

use super::teaching::SHELL_OUTPUT;
use super::{Arg, Catalog, Command};

static ARG_MENTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{([a-z_]+)\}").expect("the pattern is valid"));

static PLAIN_COMMAND: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"attn( [a-z_][a-z0-9_-]*)+").expect("the pattern is valid"));

impl Catalog {
    /// The text with each command it mentions as a tool caller writes it.
    pub fn tool_text(&self, text: &str) -> String {
        let text = COMMAND_MENTION.replace_all(text, |found: &Captures<'_>| {
            let line = &found[2];
            if found[1].is_empty() != found[3].is_empty() {
                return cli_text(&found[0]).into_owned();
            }
            self.tool_mention(line)
                .unwrap_or_else(|_| shell_command(line))
        });
        ARG_MENTION.replace_all(&text, "$1").into_owned()
    }

    pub fn mention_problems(&self, text: &str) -> Vec<String> {
        let mut problems = Vec::new();
        if let Some(plain) = self.plain_command(text) {
            problems.push(format!("names {plain} in plain words; write it as {{{plain} ...}} so each surface renders it"));
        }
        for found in COMMAND_MENTION.captures_iter(text) {
            if let Err(err) = self.tool_mention(&found[2]) {
                problems.push(err);
            }
        }
        problems
    }

    /// A command that the text names without marking it.
    pub fn plain_command(&self, text: &str) -> Option<String> {
        let text = COMMAND_MENTION.replace_all(text, "");
        for found in PLAIN_COMMAND.find_iter(&text) {
            let words: Vec<&str> = found.as_str().split_whitespace().skip(1).collect();
            for n in (1..=words.len()).rev() {
                let name = words[..n].join(" ");
                if self.command(&name).is_some() {
                    return Some(format!("attn {name}"));
                }
            }
        }
        None
    }

    pub fn tool_mention(&self, line: &str) -> Result<String, String> {
        let words = mention_words(line)?;
        if words.len() < 2 || words[0] != "attn" {
            return Err(format!(
                "{} does not start with attn and a command",
                quote(line)
            ));
        }
        let Some((commands, rest)) = self.mentioned_commands(&words[1..]) else {
            if self.group(words[1]).is_some() {
                return Ok(shell_command(line));
            }
            return Err(format!("{} names no catalog command", quote(line)));
        };
        if let [only] = commands[..]
            && !only.is_tool()
            && only.args.is_empty()
        {
            return Ok(shell_command(line));
        }
        let args = mention_args(self, commands[0], rest)
            .map_err(|err| format!("{}: {err}", quote(line)))?;
        if args.iter().any(|arg| arg.cli_only) || commands.iter().any(|c| !c.is_tool()) {
            return Ok(shell_command(line));
        }
        let mut calls: Vec<String> = commands
            .iter()
            .map(|command| format!("`{}`", command.call_text(&args)))
            .collect();
        let last = calls.pop().unwrap_or_default();
        if calls.is_empty() {
            return Ok(last);
        }
        Ok(format!("{} or {last}", calls.join(", ")))
    }

    pub(super) fn mentioned_commands<'a, 'w>(
        &self,
        words: &'a [&'w str],
    ) -> Option<(Vec<&Command>, &'a [&'w str])> {
        for n in (1..=words.len()).rev() {
            let head = words[..n - 1].join(" ");
            let commands: Option<Vec<&Command>> = words[n - 1]
                .split('|')
                .map(|verb| self.command(format!("{head} {verb}").trim()))
                .collect();
            if let Some(commands) = commands {
                return Some((commands, &words[n..]));
            }
        }
        None
    }

    fn takes_object(&self, a: &Arg) -> bool {
        self.arg_type(a).kind() == Some("object")
    }

    fn takes_integer(&self, a: &Arg) -> bool {
        self.arg_type(a).kind() == Some("integer")
    }

    pub(super) fn slot(&self, a: &Arg, content: &str) -> Given {
        if self.takes_object(a) {
            return Given::Slot(format!("<{content}, a JSON object>"));
        }
        Given::Text(format!("<{content}>"))
    }
}

impl Command {
    pub(super) fn call_text(&self, args: &[MentionArg]) -> String {
        let partial = leaves_out_required(self, args);
        if args.is_empty() && partial {
            return self.tool_name();
        }
        let mut fields = arg_fields(args);
        if partial {
            fields.push("…".to_string());
        }
        if fields.is_empty() {
            return format!("{}()", self.tool_name());
        }
        format!("{}({{{}}})", self.tool_name(), fields.join(", "))
    }
}

fn leaves_out_required(command: &Command, given: &[MentionArg]) -> bool {
    let mut args = command.args.iter();
    args.any(|a| a.required_by_tool() && !given.iter().any(|arg| arg.name == a.name))
}

fn shell_command(line: &str) -> String {
    format!("the shell command `{line}`")
}

/// What a command line gives an argument.
#[derive(Clone)]
pub(super) enum Given {
    Text(String),
    /// Written as null while it is empty.
    Words(Vec<String>),
    True,
    Number(i64),
    /// Stands for a value that is not text, and is written as it is.
    Slot(String),
}

impl Given {
    pub(super) fn as_printed(&self) -> String {
        match self {
            Given::Text(text) | Given::Slot(text) => text.clone(),
            Given::Words(words) => format!("[{}]", words.join(" ")),
            Given::True => "true".to_string(),
            Given::Number(n) => n.to_string(),
        }
    }

    fn json_text(&self) -> String {
        match self {
            Given::Slot(slot) => slot.clone(),
            Given::Text(text) => json_text(text),
            Given::Words(words) if words.is_empty() => "null".to_string(),
            Given::Words(words) => {
                let words: Vec<String> = words.iter().map(|word| json_text(word)).collect();
                format!("[{}]", words.join(","))
            }
            Given::True => "true".to_string(),
            Given::Number(n) => n.to_string(),
        }
    }
}

pub(super) struct MentionArg {
    pub(super) name: String,
    pub(super) value: Given,
    pub(super) choice: String,
    pub(super) written: String,
    pub(super) cli_only: bool,
}

impl MentionArg {
    fn add_repeat(&mut self, command: &Command, again: MentionArg) -> Result<(), String> {
        let (Given::Words(list), Given::Words(more)) = (&mut self.value, again.value) else {
            return Err(format!("{} takes {} once", command.name, self.name));
        };
        list.extend(more);
        self.written.push(' ');
        self.written.push_str(&again.written);
        Ok(())
    }
}

pub(super) fn mention_args(
    catalog: &Catalog,
    command: &Command,
    words: &[&str],
) -> Result<Vec<MentionArg>, String> {
    let positional: Vec<&Arg> = command
        .args
        .iter()
        .filter(|a| ["pos", "rest", "words"].contains(&a.cli.as_str()))
        .collect();
    let mut positional = &positional[..];
    let mut out: Vec<MentionArg> = Vec::new();
    let mut add = |a: &Arg, value: Given, choice: &str, written: &[&str]| {
        let given = MentionArg {
            name: a.name.clone(),
            value,
            choice: choice.to_string(),
            written: written.join(" "),
            cli_only: a.cli_only,
        };
        match out.iter_mut().find(|arg| arg.name == a.name) {
            Some(arg) => arg.add_repeat(command, given),
            None => {
                out.push(given);
                Ok(())
            }
        }
    };
    let (words, stdin) = without_redirect(words);
    let mut i = 0;
    while i < words.len() {
        let (start, word) = (i, words[i]);
        let next_is_value = |i: usize| i + 1 < words.len() && !is_flag(words[i + 1]);
        if word == "--json" && !command.result.is_empty() {
            i += 1;
            continue;
        }
        if is_flag(word) {
            let Some((a, choice)) = flag_arg(command, word) else {
                return Err(format!("{} takes no {word}", command.name));
            };
            let value = if !choice.is_empty() {
                Given::Text(choice.to_string())
            } else if catalog.arg_type(a).kind() == Some("boolean") {
                Given::True
            } else if !a.flag_words().is_empty() {
                let mut list = Vec::new();
                while next_is_value(i) {
                    i += 1;
                    list.push(words[i].to_string());
                }
                Given::Words(list)
            } else if next_is_value(i) {
                i += 1;
                if words[i] == "-" && a.stdin {
                    match stdin {
                        "" => catalog.slot(a, "text"),
                        file => catalog.slot(a, &contents_of(file)),
                    }
                } else {
                    mention_value(catalog, a, words[i])
                }
            } else if catalog.takes_object(a) {
                Given::Slot("{…}".to_string())
            } else if catalog.takes_integer(a) {
                Given::Slot("…".to_string())
            } else {
                Given::Text("…".to_string())
            };
            add(a, value, choice, &words[start..=i])?;
            i += 1;
            continue;
        }
        if positional.is_empty() {
            return Err(format!(
                "{} takes no more positional words, got {}",
                command.name,
                quote(word)
            ));
        }
        let count = positional_words(&words[i..]);
        positional = skip_unfilled(catalog, command, positional, word, count);
        let a = positional[0];
        positional = &positional[1..];
        if a.cli == "pos" {
            add(a, mention_value(catalog, a, word), "", &words[start..=i])?;
            i += 1;
            continue;
        }
        let list = &words[i..i + count];
        i += count;
        let value = if !a.list && catalog.arg_type(a).kind() != Some("array") {
            Given::Text(list.join(" "))
        } else {
            Given::Words(list.iter().map(|word| word.to_string()).collect())
        };
        add(a, value, "", &words[start..i])?;
    }
    Ok(out)
}

pub(super) fn arg_fields(args: &[MentionArg]) -> Vec<String> {
    let fields = args.iter();
    fields
        .map(|arg| format!("{}: {}", arg.name, arg.value.json_text()))
        .collect()
}

fn without_redirect<'a, 'w>(words: &'a [&'w str]) -> (&'a [&'w str], &'w str) {
    match words {
        [rest @ .., "<", file] => (rest, file),
        _ => (words, ""),
    }
}

fn positional_words(words: &[&str]) -> usize {
    words.iter().take_while(|word| !is_flag(word)).count()
}

fn skip_unfilled<'a, 'c>(
    catalog: &Catalog,
    command: &Command,
    positional: &'a [&'c Arg],
    word: &str,
    words: usize,
) -> &'a [&'c Arg] {
    let first = positional[0];
    match catalog.shared_positional(command, first) {
        Some((partner, prefix)) if !names_seed(word, prefix) => {
            return positional_named(positional, partner);
        }
        None if positional.len() > 1 => {
            if let Some((_, prefix)) = catalog.shared_positional(command, positional[1])
                && names_seed(word, prefix)
            {
                return &positional[1..];
            }
        }
        _ => {}
    }
    let required = positional.iter().filter(|a| a.required).count();
    if !first.required && required > 0 && words <= required {
        return &positional[1..];
    }
    positional
}

fn positional_named<'a, 'c>(positional: &'a [&'c Arg], name: &str) -> &'a [&'c Arg] {
    let at = positional.iter().position(|a| a.name == name);
    &positional[at.unwrap_or(0)..]
}

fn names_seed(word: &str, prefix: &str) -> bool {
    word.starts_with(prefix) || ["<plot>", "<seed>", "<seed-id>"].contains(&word)
}

pub(super) fn contents_of(file: &str) -> String {
    format!("the contents of {file}")
}

pub(super) fn is_flag(word: &str) -> bool {
    word.starts_with('-') && word != "-"
}

pub(super) fn flag_arg<'c>(command: &'c Command, flag: &str) -> Option<(&'c Arg, &'c str)> {
    for a in &command.args {
        let mut cli = a.cli.strip_suffix("...").unwrap_or(&a.cli);
        if cli == "-m+" {
            cli = "-m";
        }
        if !cli.starts_with('-') {
            continue;
        }
        if let Some(at) = cli.split('|').position(|choice| choice == flag) {
            let choice = if cli.contains('|') { &a.values[at] } else { "" };
            return Some((a, choice));
        }
    }
    None
}

fn mention_value(catalog: &Catalog, a: &Arg, word: &str) -> Given {
    if let Some(output) = SHELL_OUTPUT.captures(word) {
        return catalog.slot(a, &format!("the output of {}", &output[1]));
    }
    if a.file && word != "-" {
        return catalog.slot(a, &contents_of(word));
    }
    if catalog.takes_object(a) {
        return catalog.slot(a, "text");
    }
    if catalog.takes_integer(a) {
        return match word.parse() {
            Ok(n) => Given::Number(n),
            Err(_) => Given::Slot(word.to_string()),
        };
    }
    if a.list {
        return Given::Words(vec![word.to_string()]);
    }
    Given::Text(word.to_string())
}

/// Go's encoding of a string, without its escapes for HTML.
pub(super) fn json_text(text: &str) -> String {
    let mut encoded = Value::from(text).to_string();
    for separator in [0x2028, 0x2029] {
        if let Some(separator) = char::from_u32(separator) {
            let escaped = format!("\\u{:04x}", u32::from(separator));
            encoded = encoded.replace(separator, &escaped);
        }
    }
    encoded
}

pub(super) fn mention_words(line: &str) -> Result<Vec<&str>, String> {
    let bytes = line.as_bytes();
    let find = |from: usize, wanted: u8| {
        let found = bytes[from..].iter().position(|&b| b == wanted);
        found.map(|at| from + at)
    };
    let mut words = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b' ' => i += 1,
            quoted @ (b'"' | b'\'') => {
                let end = find(i + 1, quoted)
                    .ok_or_else(|| format!("{} has an unclosed quote", quote(line)))?;
                words.push(&line[i + 1..end]);
                i = end + 1;
            }
            b'<' if bytes.get(i + 1).is_some_and(|&next| next != b' ') => {
                let start = i;
                while i < bytes.len() && bytes[i] != b' ' {
                    if bytes[i] != b'<' {
                        i += 1;
                        continue;
                    }
                    let end = find(i, b'>')
                        .ok_or_else(|| format!("{} has an unclosed <placeholder>", quote(line)))?;
                    i = end + 1;
                }
                words.push(&line[start..i]);
            }
            _ => {
                let end = find(i, b' ').unwrap_or(bytes.len());
                words.push(&line[i..end]);
                i = end;
            }
        }
    }
    Ok(words)
}
