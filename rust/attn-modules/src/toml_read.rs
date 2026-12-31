//! TOML read as github.com/BurntSushi/toml reads it into Go's structs: keys match a field's name whatever their case, a
//! value of the wrong type is refused in Go's words, and what no field takes is listed in the order of the document.

use std::collections::{HashMap, HashSet};

use attn_markdown::nested::{Nested, deep};
use attn_rt::golang::quote;
use toml_edit::{Document, Item, TableLike, Value};

pub enum Data {
    String(String),
    Integer(i64),
    Float(f64),
    Bool(bool),
    Datetime(String),
    Array(Vec<Data>),
    /// Written as `[[name]]` tables.
    Tables(Vec<Table>),
    Table(Table),
}

/// What a table holds, in the order of the document.
#[derive(Default)]
pub struct Table(pub(crate) Nested<Vec<Entry>>);

pub struct Entry {
    pub name: String,
    pub data: Data,
    line: usize,
}

impl Table {
    pub fn get(&self, name: &str) -> Option<&Data> {
        let entry = self.0.iter().find(|entry| entry.name == name);
        entry.map(|entry| &entry.data)
    }
}

impl Data {
    fn go_type(&self) -> &'static str {
        match self {
            Data::String(_) => "string",
            Data::Integer(_) => "int64",
            Data::Float(_) => "float64",
            Data::Bool(_) => "bool",
            Data::Datetime(_) => "time.Time",
            Data::Array(_) => "[]any",
            Data::Tables(_) => "[]map[string]any",
            Data::Table(_) => "map[string]any",
        }
    }
}

pub struct Parsed {
    pub root: Table,
    /// Each key that the document writes, with where it writes it.
    keys: Vec<(usize, Vec<String>)>,
}

/// Why a document could not be read, as BurntSushi places it. The line is 0 where none is known.
#[derive(Debug)]
pub struct Failed {
    pub line: usize,
    /// What follows `toml: ` and the line.
    pub text: String,
}

impl Failed {
    pub fn go_message(&self) -> String {
        let text = &self.text;
        match self.line {
            0 => format!("toml: {text}"),
            line if text.starts_with(':') => format!("toml: line {line}{text}"),
            line => format!("toml: line {line} {text}"),
        }
    }
}

struct Source<'a> {
    text: &'a str,
    keys: Vec<(usize, Vec<String>)>,
}

impl Source<'_> {
    fn line(&self, at: usize) -> usize {
        1 + self.text[..at.min(self.text.len())].matches('\n').count()
    }

    fn table(&mut self, table: &dyn TableLike, path: &mut Vec<String>) -> Table {
        deep(|| self.entries(table, path))
    }

    fn entries(&mut self, table: &dyn TableLike, path: &mut Vec<String>) -> Table {
        let mut entries: Vec<(usize, Entry)> = Vec::new();
        for (name, item) in table.iter() {
            let key_at = table.key(name).and_then(|key| key.span());
            let item_at = item.span();
            let at = key_at.or(item_at.clone()).map_or(0, |span| span.start);
            path.push(name.to_owned());
            let written = match item {
                Item::Table(table) => !table.is_implicit() && !table.is_dotted(),
                Item::Value(Value::InlineTable(table)) => !table.is_dotted(),
                _ => true,
            };
            let header_at = match item {
                Item::Table(table) => table.span().map_or(at, |span| span.start),
                _ => at,
            };
            if written && !matches!(item, Item::ArrayOfTables(_)) {
                self.keys.push((header_at, path.clone()));
            }
            let data = self.item(item, path);
            path.pop();
            if let Some(data) = data {
                let line = match item {
                    _ if !written => 0,
                    Item::Value(Value::String(_)) => {
                        self.line(item_at.map_or(header_at, |span| span.end))
                    }
                    Item::ArrayOfTables(tables) => {
                        let last = tables.iter().last().and_then(|table| table.span());
                        self.line(last.map_or(header_at, |span| span.start))
                    }
                    _ => self.line(header_at),
                };
                let entry = Entry {
                    name: name.to_owned(),
                    data,
                    line,
                };
                entries.push((header_at, entry));
            }
        }
        entries.sort_by_key(|(at, _)| *at);
        Table(entries.into_iter().map(|(_, entry)| entry).collect())
    }

    fn item(&mut self, item: &Item, path: &mut Vec<String>) -> Option<Data> {
        match item {
            Item::None => None,
            Item::Value(value) => Some(self.value(value, path)),
            Item::Table(table) => Some(Data::Table(self.table(table, path))),
            Item::ArrayOfTables(tables) => {
                let mut read = Vec::new();
                for table in tables {
                    let at = table.span().map_or(0, |span| span.start);
                    self.keys.push((at, path.clone()));
                    read.push(self.table(table, path));
                }
                Some(Data::Tables(read))
            }
        }
    }

    fn value(&mut self, value: &Value, path: &mut Vec<String>) -> Data {
        match value {
            Value::String(text) => Data::String(text.value().clone()),
            Value::Integer(number) => Data::Integer(*number.value()),
            Value::Float(number) => Data::Float(*number.value()),
            Value::Boolean(yes) => Data::Bool(*yes.value()),
            Value::Datetime(when) => Data::Datetime(when.value().to_string()),
            Value::Array(items) => {
                Data::Array(items.iter().map(|item| self.value(item, path)).collect())
            }
            Value::InlineTable(table) => Data::Table(self.table(table, path)),
        }
    }
}

pub fn parse(text: &str) -> Result<Parsed, Failed> {
    let document = Document::parse(text).map_err(|err| {
        let at = err.span().map_or(0, |span| span.start);
        let source = Source {
            text,
            keys: Vec::new(),
        };
        Failed {
            line: source.line(at),
            text: format!(": {}", err.message().replace('\n', ", ")),
        }
    })?;
    let mut source = Source {
        text,
        keys: Vec::new(),
    };
    let root = source.table(document.as_table(), &mut Vec::new());
    let mut keys = source.keys;
    keys.sort_by_key(|(at, _)| *at);
    Ok(Parsed { root, keys })
}

/// A document's bytes, which have to be UTF-8.
pub fn parse_bytes(content: &[u8]) -> Result<Parsed, Failed> {
    match std::str::from_utf8(content) {
        Ok(text) => parse(text),
        Err(err) => {
            let before = &content[..err.valid_up_to()];
            Err(Failed {
                line: 1 + before.iter().filter(|byte| **byte == b'\n').count(),
                text: format!(": invalid UTF-8 byte: 0x{:02x}", content[err.valid_up_to()]),
            })
        }
    }
}

/// A key as BurntSushi writes it: the parts joined by dots, each quoted when it is not a bare key.
pub fn key_text(key: &[String]) -> String {
    let part = |part: &String| {
        let bare = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
        if !part.is_empty() && part.chars().all(bare) {
            return part.clone();
        }
        let mut quoted = String::from("\"");
        for c in part.chars() {
            match c {
                '"' => quoted.push_str("\\\""),
                '\\' => quoted.push_str("\\\\"),
                '\u{8}' => quoted.push_str("\\b"),
                '\t' => quoted.push_str("\\t"),
                '\n' => quoted.push_str("\\n"),
                '\u{c}' => quoted.push_str("\\f"),
                '\r' => quoted.push_str("\\r"),
                c if (c as u32) < 0x20 || c == '\u{7f}' => {
                    quoted.push_str(&format!("\\u{:04x}", c as u32));
                }
                c => quoted.push(c),
            }
        }
        quoted.push('"');
        quoted
    };
    key.iter().map(part).collect::<Vec<_>>().join(".")
}

fn folded(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            '\u{17f}' => 's',
            '\u{212a}' => 'k',
            c => c.to_ascii_lowercase(),
        })
        .collect()
}

/// One reading of a document into fields.
#[derive(Default)]
pub struct Decoder {
    context: Vec<String>,
    line: usize,
    decoded: HashSet<Vec<String>>,
    fields: HashMap<Vec<String>, Vec<&'static str>>,
}

impl Decoder {
    pub fn undecoded<'a>(&self, parsed: &'a Parsed) -> impl Iterator<Item = &'a [String]> {
        let keys = parsed.keys.iter().map(|(_, key)| key.as_slice());
        keys.filter(|key| !self.decoded.contains(*key))
            .collect::<Vec<_>>()
            .into_iter()
    }

    pub fn names_at(&self, path: &[String]) -> Option<&[&'static str]> {
        self.fields.get(path).map(Vec::as_slice)
    }

    pub fn line(&self) -> i64 {
        i64::try_from(self.line).unwrap_or_default()
    }

    fn refuse(&self, what: String) -> Failed {
        let key = quote(&key_text(&self.context));
        match (self.context.is_empty(), self.line) {
            (true, _) => Failed {
                line: 0,
                text: what,
            },
            (false, 0) => Failed {
                line: 0,
                text: format!("(last key {key}): {what}"),
            },
            (false, line) => Failed {
                line,
                text: format!("(last key {key}): {what}"),
            },
        }
    }

    fn bad_type(&self, wanted: &str, found: &Data) -> Failed {
        let found = found.go_type();
        self.refuse(format!(
            "incompatible types: TOML value has type {found}; destination has type {wanted}"
        ))
    }

    fn within<T>(
        &mut self,
        entry: &Entry,
        read: impl FnOnce(&mut Self) -> Result<T, Failed>,
    ) -> Result<T, Failed> {
        self.context.push(entry.name.clone());
        self.decoded.insert(self.context.clone());
        let above = std::mem::replace(&mut self.line, entry.line);
        let read = read(self);
        self.line = above;
        self.context.pop();
        read
    }

    /// Reads a table into a struct of Go's type `go_type`: `field` takes each key that names one of `names`.
    pub fn fields(
        &mut self,
        data: &Data,
        go_type: &str,
        names: &[&'static str],
        mut field: impl FnMut(&mut Self, &'static str, &Data) -> Result<(), Failed>,
    ) -> Result<(), Failed> {
        let Data::Table(table) = data else {
            let found = data.go_type();
            return Err(self.refuse(format!(
                "type mismatch for {go_type}: expected table but found {found}"
            )));
        };
        self.table_fields(table, names, &mut field)
    }

    pub fn table_fields(
        &mut self,
        table: &Table,
        names: &[&'static str],
        field: &mut impl FnMut(&mut Self, &'static str, &Data) -> Result<(), Failed>,
    ) -> Result<(), Failed> {
        self.fields.insert(self.context.clone(), names.to_vec());
        for entry in &table.0 {
            let exact = names.iter().find(|name| **name == entry.name);
            let Some(name) = exact.or_else(|| {
                let folds = |name: &&&str| folded(name) == folded(&entry.name);
                names.iter().find(folds)
            }) else {
                continue;
            };
            self.within(entry, |decoder| field(decoder, name, &entry.data))?;
        }
        Ok(())
    }

    /// Reads a table into a map. A value that is no table leaves the map empty, as in BurntSushi.
    pub fn map(
        &mut self,
        data: &Data,
        mut value: impl FnMut(&mut Self, &str, &Data) -> Result<(), Failed>,
    ) -> Result<(), Failed> {
        let Data::Table(table) = data else {
            return Ok(());
        };
        for entry in &table.0 {
            self.within(entry, |decoder| value(decoder, &entry.name, &entry.data))?;
        }
        Ok(())
    }

    pub fn list(
        &mut self,
        data: &Data,
        mut item: impl FnMut(&mut Self, &Data) -> Result<(), Failed>,
    ) -> Result<(), Failed> {
        match data {
            Data::Array(items) => items.iter().try_for_each(|data| item(self, data)),
            Data::Tables(tables) => tables
                .iter()
                .try_for_each(|table| item(self, &Data::Table(table.copy()))),
            other => Err(self.bad_type("slice", other)),
        }
    }

    pub fn string(&self, data: &Data) -> Result<String, Failed> {
        match data {
            Data::String(text) => Ok(text.clone()),
            other => Err(self.bad_type("string", other)),
        }
    }

    pub fn strings(&mut self, data: &Data) -> Result<Vec<String>, Failed> {
        let mut strings = Vec::new();
        self.list(data, |decoder, item| {
            strings.push(decoder.string(item)?);
            Ok(())
        })?;
        Ok(strings)
    }

    pub fn bool(&self, data: &Data) -> Result<bool, Failed> {
        match data {
            Data::Bool(yes) => Ok(*yes),
            other => Err(self.bad_type("boolean", other)),
        }
    }

    pub fn integer(&self, data: &Data) -> Result<i64, Failed> {
        match data {
            Data::Integer(number) => Ok(*number),
            other => Err(self.bad_type("integer", other)),
        }
    }
}

impl Table {
    fn copy(&self) -> Table {
        deep(|| Table(self.0.iter().map(Entry::copy).collect()))
    }
}

impl Entry {
    fn copy(&self) -> Entry {
        Entry {
            name: self.name.clone(),
            data: self.data.copy(),
            line: self.line,
        }
    }
}

impl Data {
    pub fn copy(&self) -> Data {
        match self {
            Data::String(text) => Data::String(text.clone()),
            Data::Integer(number) => Data::Integer(*number),
            Data::Float(number) => Data::Float(*number),
            Data::Bool(yes) => Data::Bool(*yes),
            Data::Datetime(when) => Data::Datetime(when.clone()),
            Data::Array(items) => Data::Array(items.iter().map(Data::copy).collect()),
            Data::Tables(tables) => Data::Tables(tables.iter().map(Table::copy).collect()),
            Data::Table(table) => Data::Table(table.copy()),
        }
    }
}
