//! A definition as YAML, read and written as yaml.v3 does with its fields.

use std::collections::HashSet;

use attn_rt::golang::text::{is_digit, is_letter};
use attn_rt::yaml::{self, Decoder, Document, NodeId, Plain, is_break};

use super::{
    CommandSpec, DefinitionSpec, LaunchSpec, LocationSpec, RepositoryFilterSpec, RepositorySource,
    RepositorySources, ScheduleSpec, TriggerSpec,
};

type Read = Result<bool, String>;

pub fn read(document: &Document) -> Result<DefinitionSpec, String> {
    let mut spec = DefinitionSpec::default();
    yaml::read(document, |from, root| definition(from, root, &mut spec))?;
    Ok(spec)
}

/// The names at the top of the document, which is read as a map of anything.
pub fn top_fields(document: Option<&Document>) -> Result<HashSet<String>, String> {
    let mut names = HashSet::new();
    let Some(document) = document else {
        return Ok(names);
    };
    yaml::read(document, |from, root| {
        from.pairs(root, "map[string]interface {}", |from, name, value| {
            names.insert(name.to_owned());
            from.anything(value).map(|_| ())
        })
    })?;
    Ok(names)
}

fn definition(from: &mut Decoder, id: NodeId, to: &mut DefinitionSpec) -> Read {
    from.structure(id, "automation.DefinitionSpec", |from, name, value| {
        match name {
            "api_version" => from.text(value, &mut to.api_version)?,
            "id" => from.int(value, &mut to.id)?,
            "name" => from.text(value, &mut to.name)?,
            "join_queue" => from.flag(value, &mut to.join_queue)?,
            "trigger" => trigger(from, value, &mut to.trigger)?,
            "member" => from.text(value, &mut to.member)?,
            "bot" => from.text(value, &mut to.bot)?,
            "command" => {
                let mut read = to.command.take().unwrap_or_default();
                let given = command(from, value, &mut read)?;
                to.command = given.then_some(read);
                given
            }
            "prompt" => from.text(value, &mut to.prompt)?,
            "launch" => launch(from, value, &mut to.launch)?,
            "location" => location(from, value, &mut to.location)?,
            _ => return Ok(false),
        };
        Ok(true)
    })
}

fn trigger(from: &mut Decoder, id: NodeId, to: &mut TriggerSpec) -> Read {
    from.structure(id, "automation.TriggerSpec", |from, name, value| {
        match name {
            "type" => from.text(value, &mut to.kind)?,
            "repositories" => repositories(from, value, &mut to.repositories)?,
            "schedule" => {
                let mut read = to.schedule.take().unwrap_or_default();
                let given = schedule(from, value, &mut read)?;
                to.schedule = given.then_some(read);
                given
            }
            "guard" => from.text(value, &mut to.guard)?,
            "continuity" => from.text(value, &mut to.continuity)?,
            "catch_up" => from.text(value, &mut to.catch_up)?,
            _ => return Ok(false),
        };
        Ok(true)
    })
}

fn schedule(from: &mut Decoder, id: NodeId, to: &mut ScheduleSpec) -> Read {
    from.structure(id, "automation.ScheduleSpec", |from, name, value| {
        match name {
            "cron" => from.text(value, &mut to.cron)?,
            "at" => from.text(value, &mut to.at)?,
            "time_zone" => from.text(value, &mut to.time_zone)?,
            _ => return Ok(false),
        };
        Ok(true)
    })
}

fn repositories(from: &mut Decoder, id: NodeId, to: &mut RepositoryFilterSpec) -> Read {
    from.structure(
        id,
        "automation.RepositoryFilterSpec",
        |from, name, value| {
            match name {
                "mode" => from.text(value, &mut to.mode)?,
                "include" => from.texts(value, &mut to.include)?,
                "exclude" => from.texts(value, &mut to.exclude)?,
                _ => return Ok(false),
            };
            Ok(true)
        },
    )
}

fn command(from: &mut Decoder, id: NodeId, to: &mut CommandSpec) -> Read {
    from.structure(id, "automation.CommandSpec", |from, name, value| {
        match name {
            "run" => from.text(value, &mut to.run)?,
            "time_limit" => from.text(value, &mut to.time_limit)?,
            _ => return Ok(false),
        };
        Ok(true)
    })
}

fn launch(from: &mut Decoder, id: NodeId, to: &mut LaunchSpec) -> Read {
    from.structure(id, "automation.LaunchSpec", |from, name, value| {
        match name {
            "driver" => from.text(value, &mut to.driver)?,
            "model" => from.text(value, &mut to.model)?,
            "effort" => from.text(value, &mut to.effort)?,
            "advisor" => from.text(value, &mut to.advisor)?,
            "executable" => from.text(value, &mut to.executable)?,
            _ => return Ok(false),
        };
        Ok(true)
    })
}

fn location(from: &mut Decoder, id: NodeId, to: &mut LocationSpec) -> Read {
    from.structure(id, "automation.LocationSpec", |from, name, value| {
        match name {
            "type" => from.text(value, &mut to.kind)?,
            "path" => from.text(value, &mut to.path)?,
            "repository_sources" => sources(from, value, &mut to.repository_sources)?,
            _ => return Ok(false),
        };
        Ok(true)
    })
}

fn sources(from: &mut Decoder, id: NodeId, to: &mut RepositorySources) -> Read {
    from.structure(id, "automation.RepositorySources", |from, name, value| {
        match name {
            "default" => source(from, value, &mut to.default)?,
            "overrides" => {
                let name = "map[string]automation.RepositorySource";
                from.pairs(value, name, |from, identity, value| {
                    let mut read = RepositorySource::default();
                    source(from, value, &mut read)?;
                    to.overrides.insert(identity.to_owned(), read);
                    Ok(())
                })?
            }
            _ => return Ok(false),
        };
        Ok(true)
    })
}

fn source(from: &mut Decoder, id: NodeId, to: &mut RepositorySource) -> Read {
    from.structure(id, "automation.RepositorySource", |from, name, value| {
        match name {
            "type" => from.text(value, &mut to.kind)?,
            "path" => from.text(value, &mut to.path)?,
            _ => return Ok(false),
        };
        Ok(true)
    })
}

pub fn write(spec: &DefinitionSpec) -> String {
    let mut to = Writer::default();
    to.text("api_version", &spec.api_version);
    if spec.id != 0 {
        to.plain("id", &spec.id.to_string());
    }
    to.text("name", &spec.name);
    if let Some(join) = spec.join_queue {
        to.plain("join_queue", &join.to_string());
    }
    to.nested("trigger", |to| {
        let trigger = &spec.trigger;
        to.text("type", &trigger.kind);
        let filter = &trigger.repositories;
        if *filter != RepositoryFilterSpec::default() {
            to.nested("repositories", |to| {
                to.given("mode", &filter.mode);
                to.list("include", &filter.include);
                to.list("exclude", &filter.exclude);
            });
        }
        if let Some(schedule) = &trigger.schedule {
            to.nested("schedule", |to| {
                to.given("cron", &schedule.cron);
                to.given("at", &schedule.at);
                to.given("time_zone", &schedule.time_zone);
            });
        }
        to.given("guard", &trigger.guard);
        to.given("continuity", &trigger.continuity);
        to.given("catch_up", &trigger.catch_up);
    });
    to.given("member", &spec.member);
    to.given("bot", &spec.bot);
    match &spec.command {
        Some(command) => to.nested("command", |to| {
            to.text("run", &command.run);
            to.given("time_limit", &command.time_limit);
        }),
        None => to.text("prompt", &spec.prompt),
    }
    if spec.launch != LaunchSpec::default() {
        to.nested("launch", |to| {
            to.text("driver", &spec.launch.driver);
            to.given("model", &spec.launch.model);
            to.given("effort", &spec.launch.effort);
            to.given("advisor", &spec.launch.advisor);
            to.given("executable", &spec.launch.executable);
        });
    }
    if spec.location != LocationSpec::default() {
        to.nested("location", |to| {
            to.text("type", &spec.location.kind);
            to.given("path", &spec.location.path);
            let sources = &spec.location.repository_sources;
            if *sources == RepositorySources::default() {
                return;
            }
            to.nested("repository_sources", |to| {
                to.nested("default", |to| to.source(&sources.default));
                if sources.overrides.is_empty() {
                    return;
                }
                let mut overrides: Vec<_> = sources.overrides.iter().collect();
                overrides.sort_by(|(a, _), (b, _)| natural(a, b));
                to.nested("overrides", |to| {
                    for (identity, source) in overrides {
                        to.nested(identity, |to| to.source(source));
                    }
                });
            });
        });
    }
    to.written
}

/// yaml.v3's order of the keys of a map: numbers inside them count as numbers.
fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering::{Greater, Less};
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let digits = |of: &[char], from: usize| of[from..].iter().take_while(|c| is_digit(**c)).count();
    let mut after_digit = false;
    for at in 0..a.len().min(b.len()) {
        let (x, y) = (a[at], b[at]);
        if x == y {
            after_digit = is_digit(x);
            continue;
        }
        match (is_letter(x), is_letter(y)) {
            (true, true) => return x.cmp(&y),
            (false, false) => {}
            (x_is_letter, _) => {
                return if x_is_letter == after_digit {
                    Less
                } else {
                    Greater
                };
            }
        }
        let run = a[..at].iter().rev().take_while(|c| is_digit(**c));
        let counted = (x == '0' || y == '0') && run.into_iter().any(|c| *c != '0');
        let number = |of: &[char], to: usize| {
            let digits = of[at..to].iter();
            digits.fold(i64::from(counted), |sum, digit| {
                let digit = i64::from(u32::from(*digit)) - i64::from(u32::from('0'));
                sum.wrapping_mul(10).wrapping_add(digit)
            })
        };
        let (a_end, b_end) = (at + digits(&a, at), at + digits(&b, at));
        let numbers = number(&a, a_end).cmp(&number(&b, b_end));
        return numbers.then(a_end.cmp(&b_end)).then(x.cmp(&y));
    }
    a.len().cmp(&b.len())
}

const INDENT: usize = 4;

/// libyaml's: it looks no further ahead for the colon.
const LONGEST_SIMPLE_KEY: usize = 128;

#[derive(Default)]
struct Writer {
    written: String,
    level: usize,
    after_long_key: bool,
}

impl Writer {
    fn indent(&mut self) {
        let width = match std::mem::take(&mut self.after_long_key) {
            true => INDENT - 1,
            false => self.level * INDENT,
        };
        self.written.push_str(&" ".repeat(width));
    }

    fn end_line(&mut self) {
        if !self.written.ends_with(is_break) {
            self.written.push('\n');
        }
    }

    fn key(&mut self, key: &str) {
        self.indent();
        let long = key.len() > LONGEST_SIMPLE_KEY || key.contains(is_break);
        if long {
            self.written.push_str("? ");
        }
        self.scalar(key, (self.level + 1) * INDENT);
        if long {
            self.end_line();
            self.indent();
        }
        self.written.push(':');
        self.after_long_key = long;
    }

    fn plain(&mut self, key: &str, value: &str) {
        self.key(key);
        self.written.push(' ');
        self.written.push_str(value);
        self.written.push('\n');
    }

    fn text(&mut self, key: &str, value: &str) {
        self.key(key);
        self.written.push(' ');
        self.scalar(value, (self.level + 1) * INDENT);
        self.end_line();
    }

    fn given(&mut self, key: &str, value: &str) {
        if !value.is_empty() {
            self.text(key, value);
        }
    }

    fn list(&mut self, key: &str, values: &[String]) {
        if values.is_empty() {
            return;
        }
        self.key(key);
        self.written.push('\n');
        self.level += 1;
        for value in values {
            self.indent();
            self.written.push_str("- ");
            self.scalar(value, self.level * INDENT + 2);
            self.end_line();
        }
        self.level -= 1;
    }

    fn nested(&mut self, key: &str, fields: impl FnOnce(&mut Writer)) {
        self.key(key);
        if !self.after_long_key {
            self.written.push('\n');
        }
        let empty = self.written.len();
        self.level += 1;
        fields(self);
        self.level -= 1;
        if self.written.len() == empty {
            self.written.insert_str(empty - 1, " {}");
        }
    }

    fn source(&mut self, source: &RepositorySource) {
        self.text("type", &source.kind);
        self.given("path", &source.path);
    }

    fn scalar(&mut self, value: &str, indent: usize) {
        match style(value) {
            Style::Plain => self.written.push_str(value),
            Style::Single => self.single_quoted(value, indent),
            Style::Double => self.double_quoted(value),
            Style::Literal => self.literal(value, indent),
        }
    }

    fn single_quoted(&mut self, value: &str, indent: usize) {
        self.written.push('\'');
        let mut after_break = false;
        for c in value.chars() {
            if after_break && !is_break(c) {
                self.written.push_str(&" ".repeat(indent));
            }
            after_break = is_break(c);
            self.written.push(c);
            if c == '\'' {
                self.written.push(c);
            }
        }
        self.written.push('\'');
    }

    fn double_quoted(&mut self, value: &str) {
        self.written.push('"');
        for c in value.chars() {
            let escaped = match c {
                '\0' => "0",
                '\x07' => "a",
                '\x08' => "b",
                '\t' => "t",
                '\n' => "n",
                '\x0b' => "v",
                '\x0c' => "f",
                '\r' => "r",
                '\x1b' => "e",
                '"' => "\"",
                '\\' => "\\",
                '\u{85}' => "N",
                '\u{2028}' => "L",
                '\u{2029}' => "P",
                c if is_printable(c) => {
                    self.written.push(c);
                    continue;
                }
                c => {
                    let code = u32::from(c);
                    let code = match code {
                        0..=0xff => format!("\\x{code:02X}"),
                        0x100..=0xffff => format!("\\u{code:04X}"),
                        _ => format!("\\U{code:08X}"),
                    };
                    self.written.push_str(&code);
                    continue;
                }
            };
            self.written.push('\\');
            self.written.push_str(escaped);
        }
        self.written.push('"');
    }

    fn literal(&mut self, value: &str, indent: usize) {
        self.written.push('|');
        if value.starts_with(' ') || value.starts_with(is_break) {
            self.written.push_str(&INDENT.to_string());
        }
        let mut last = value.chars().rev();
        match (last.next().is_some_and(is_break), last.next()) {
            (false, _) => self.written.push('-'),
            (true, before) if before.is_none_or(is_break) => self.written.push('+'),
            _ => {}
        }
        let mut at_start = true;
        for c in value.chars() {
            if is_break(c) {
                self.written.push(c);
                at_start = true;
                continue;
            }
            if at_start {
                self.end_line();
                self.written.push_str(&" ".repeat(indent));
            }
            self.written.push(c);
            at_start = false;
        }
    }
}

enum Style {
    Plain,
    Single,
    Double,
    Literal,
}

/// libyaml's: what a YAML text may hold as it is.
fn is_printable(c: char) -> bool {
    matches!(c, '\n' | ' '..='~' | '\u{a0}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}')
        && c != '\u{feff}'
}

fn style(value: &str) -> Style {
    let means_text =
        yaml::resolve_plain(value) == Plain::Text && !is_base_60(value) && !is_old_bool(value);
    let allowed = Allowed::of(value);
    if value.contains('\n') {
        return match allowed.block {
            true => Style::Literal,
            false => Style::Double,
        };
    }
    match (means_text, allowed.plain, allowed.single) {
        (true, true, _) => Style::Plain,
        (true, false, true) => Style::Single,
        _ => Style::Double,
    }
}

fn is_old_bool(value: &str) -> bool {
    let of = |all: &[&str]| all.contains(&value);
    of(&["y", "Y", "yes", "Yes", "YES", "on", "On", "ON"])
        || of(&["n", "N", "no", "No", "NO", "off", "Off", "OFF"])
}

/// ^[-+]?[0-9][0-9_]*(?::[0-5]?[0-9])+(?:\.[0-9_]*)?$
fn is_base_60(value: &str) -> bool {
    let digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit() || b == b'_');
    let unsigned = value.strip_prefix(['+', '-']).unwrap_or(value);
    let (whole, part) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let mut places = whole.split(':');
    let first = places.next().unwrap_or_default();
    let mut places = places.peekable();
    first.starts_with(|c: char| c.is_ascii_digit())
        && digits(first)
        && digits(part)
        && places.peek().is_some()
        && places.all(|place| match place.as_bytes() {
            [ones] => ones.is_ascii_digit(),
            [tens, ones] => (b'0'..=b'5').contains(tens) && ones.is_ascii_digit(),
            _ => false,
        })
}

struct Allowed {
    plain: bool,
    single: bool,
    block: bool,
}

impl Allowed {
    /// libyaml's analysis of a text outside a list or map on one line.
    fn of(value: &str) -> Allowed {
        if value.is_empty() {
            return Allowed {
                plain: true,
                single: true,
                block: false,
            };
        }
        let mut indicators = value.starts_with("---") || value.starts_with("...");
        let (mut breaks, mut special, mut tabs) = (false, false, false);
        let (mut break_space, mut space_break) = (false, false);
        let mut before: Option<char> = None;
        let mut rest = value.chars().peekable();
        while let Some(c) = rest.next() {
            let blank_after = rest.peek().is_none_or(|c| matches!(c, ' ' | '\t'));
            indicators |= match (c, before) {
                (',' | '[' | ']' | '{' | '}' | '&' | '*' | '!' | '|' | '>', None) => true,
                ('#' | '\'' | '"' | '%' | '@' | '`', None) => true,
                ('?' | '-', None) | (':', _) => blank_after,
                ('#', Some(before)) => matches!(before, ' ' | '\t' | '\0') || is_break(before),
                _ => false,
            };
            tabs |= c == '\t';
            special |= c != '\t' && !is_printable(c);
            breaks |= is_break(c);
            break_space |= c == ' ' && before.is_some_and(is_break);
            space_break |= is_break(c) && before == Some(' ');
            before = Some(c);
        }
        let at_ends = |edge: fn(char) -> bool| value.starts_with(edge) || value.ends_with(edge);
        let padded = at_ends(|c| c == ' ' || is_break(c));
        let hidden = break_space || space_break || tabs || special;
        Allowed {
            plain: !(padded || hidden || breaks || indicators),
            single: !hidden,
            block: !(value.ends_with(' ') || space_break || special),
        }
    }
}
