use std::collections::BTreeMap;
use std::fmt;
use std::sync::LazyLock;
use std::time::Duration;

use attn_foundation::filetypes;
use attn_rt::golang::text::PathError;
use attn_rt::golang::{duration_string, filepath, parse_duration_nanos, quote};
use regex::Regex;

use super::data::SaveError;
use super::folder::Files;
use super::problem::{Problem, bad_manifest, in_manifest};
use super::types::{Field, Type, TypeKind, parse_args, parse_type};
use crate::toml_read::{self, Data as Toml, Decoder, Failed};

pub const MANIFEST_NAME: &str = "module.toml";

pub const BASELINE_API: i64 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApiRange {
    pub oldest: i64,
    pub newest: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApiFit {
    Supported,
    TooOld,
    TooNew,
}

impl ApiRange {
    pub const BASELINE: ApiRange = ApiRange {
        oldest: BASELINE_API,
        newest: BASELINE_API,
    };

    pub const fn new(oldest: i64, newest: i64) -> ApiRange {
        assert!(oldest >= BASELINE_API && oldest <= newest);
        ApiRange { oldest, newest }
    }

    pub const fn check(self, target: i64) -> ApiFit {
        if target < self.oldest {
            ApiFit::TooOld
        } else if target > self.newest {
            ApiFit::TooNew
        } else {
            ApiFit::Supported
        }
    }

    pub fn label(self) -> String {
        if self.oldest == self.newest {
            format!("{}", self.oldest)
        } else {
            format!("{} to {}", self.oldest, self.newest)
        }
    }
}

macro_rules! words {
    ($(#[$doc:meta])* $name:ident { $($variant:ident = $word:literal,)+ }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name {
            $($variant,)+
        }

        impl $name {
            pub fn text(self) -> &'static str {
                match self {
                    $($name::$variant => $word,)+
                }
            }

            pub fn named(word: &str) -> Option<$name> {
                match word {
                    $($word => Some($name::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

words!(Place {
    Tile = "tile",
    Sidebar = "sidebar",
    TitleBar = "title-bar",
    Shelf = "shelf",
    Chat = "chat",
    Dialog = "dialog",
});

words!(
    /// Where a title-bar screen stands in the title bar.
    At {
        Start = "start",
        Middle = "middle",
        End = "end",
    }
);

words!(
    /// When a program runs: kept running, for each call of its commands, or, for one that runs every so often, only
    /// while a screen of its module is shown.
    When {
        Always = "always",
        OnCall = "on-call",
        Shown = "shown",
    }
);

#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    pub name: String,
    pub title: String,
    pub api: i64,
    pub api_line: i64,
    pub screens: Vec<Screen>,
    pub data: Vec<DataName>,
    pub programs: Vec<Program>,
    pub commands: Vec<Command>,
    pub events: Vec<Event>,
}

impl Default for Manifest {
    fn default() -> Manifest {
        Manifest {
            name: String::new(),
            title: String::new(),
            api: BASELINE_API,
            api_line: 0,
            screens: Vec::new(),
            data: Vec::new(),
            programs: Vec::new(),
            commands: Vec::new(),
            events: Vec::new(),
        }
    }
}

/// Draws in a place with its Luau script, or draws the surface its module keeps under the data name `surface`.
#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    pub name: String,
    pub title: String,
    pub script: String,
    pub surface: String,
    pub place: Place,
    pub at: Option<At>,
    pub opens: Vec<String>,
    pub subject: Option<Type>,
}

impl Screen {
    /// A sidebar screen opens in a tile too.
    pub fn opens_in_a_tile(&self) -> bool {
        matches!(self.place, Place::Tile | Place::Sidebar)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DataName {
    pub name: String,
    pub saved: bool,
    /// Whether each key of its value is saved in a file of its own.
    pub split: bool,
    pub list: Option<ItemList>,
}

/// The fields of each item that name it and hold when it was last used.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ItemList {
    pub title: String,
    pub newest: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Program {
    pub name: String,
    pub run: Vec<String>,
    pub when: Option<When>,
    pub every: Duration,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandWhere {
    Home,
    Subject,
    Arg(String),
}

impl CommandWhere {
    pub fn text(&self) -> String {
        match self {
            CommandWhere::Home => "home".into(),
            CommandWhere::Subject => "subject".into(),
            CommandWhere::Arg(field) => format!("args.{field}"),
        }
    }
}

/// What carries a command out: the module's program, a screen that the app opens, or the data that takes its arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CarriedOutBy {
    Program(String),
    Screen(String),
    Data(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub name: String,
    pub line: i64,
    pub title: String,
    pub description: String,
    pub search: Vec<String>,
    pub icon: String,
    pub read_only: bool,
    pub by: Option<CarriedOutBy>,
    pub where_runs: Option<CommandWhere>,
    pub args: Option<Type>,
    pub result: Option<Type>,
    /// The words that ask the person for the one argument, empty when the palette asks for none.
    pub ask: String,
    pub new: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Event {
    pub name: String,
    pub value: Option<Type>,
}

impl Manifest {
    pub fn scripts(&self) -> Vec<String> {
        let scripts = self.screens.iter().map(|screen| &screen.script);
        scripts
            .filter(|script| !script.is_empty())
            .cloned()
            .collect()
    }

    /// Whether a screen draws the data name as its surface, which then changes only through a program's surface lines.
    pub fn surface(&self, name: &str) -> bool {
        self.screens.iter().any(|screen| screen.surface == name)
    }

    pub fn data_named(&self, name: &str) -> Option<&DataName> {
        self.data.iter().find(|data| data.name == name)
    }

    pub fn program_named(&self, name: &str) -> Option<&Program> {
        self.programs.iter().find(|program| program.name == name)
    }

    /// The commands that the app offers, in the order that `module.toml` declares them.
    pub fn commands_for_person(&self) -> Vec<&Command> {
        let offered = |command: &&Command| {
            !command.title.is_empty()
                && command.by.is_some()
                && (command.asked().is_some() || command.runs_without_args())
        };
        let mut commands: Vec<&Command> = self.commands.iter().filter(offered).collect();
        commands.sort_by_key(|command| command.line);
        commands
    }

    pub fn command_named(&self, name: &str) -> Option<&Command> {
        self.commands.iter().find(|command| command.name == name)
    }

    pub fn event_named(&self, name: &str) -> Option<&Event> {
        self.events.iter().find(|event| event.name == name)
    }

    pub fn check_api(&self, supported: ApiRange) -> Result<(), Refusal> {
        let module = &self.title;
        let text = match supported.check(self.api) {
            ApiFit::Supported => return Ok(()),
            ApiFit::TooNew => format!(
                "{module} needs module API {}, but this attn supports {}: update attn on the home's machine.",
                self.api,
                supported.label()
            ),
            ApiFit::TooOld if self.api_line == 0 => format!(
                "{module} needs module API 1 (no api line means 1), but this attn supports {}: update {module}.",
                supported.label()
            ),
            ApiFit::TooOld => format!(
                "{module} needs module API {}, but this attn supports {}: update {module}.",
                self.api,
                supported.label()
            ),
        };
        let problem = Problem {
            file: MANIFEST_NAME.into(),
            line: self.api_line,
            text,
        };
        Err(super::problem::refused_for(
            codes::UNSUPPORTED_API,
            "",
            "; ",
            vec![problem],
        ))
    }

    pub(crate) fn refuse_commands_that_nothing_carries_out(&self) -> Result<(), Refusal> {
        let problems: Vec<Problem> = self
            .commands
            .iter()
            .filter_map(|command| {
                let Some(by) = &command.by else {
                    return Some(format!(
                        "command.{0}: set program, screen, or data. Choose one to carry the command out, or remove [command.{0}]",
                        command.name
                    )).map(|text| at_line(command.line, text));
                };
                let CarriedOutBy::Program(program) = by else {
                    return None;
                };
                let program = self.program_named(program)?;
                (!program.every.is_zero()).then(|| {
                    at_line(command.line, format!(
                        "command.{}: program {} runs every {} and takes no calls; give it when = \"on-call\" to start it for each call, or when = \"always\"",
                        command.name,
                        quote(&program.name),
                        duration_string(program.every),
                    ))
                })
            })
            .collect();
        match problems.is_empty() {
            true => Ok(()),
            false => Err(bad_manifest(problems)),
        }
    }
}

impl Command {
    pub fn program(&self) -> Option<&str> {
        match &self.by {
            Some(CarriedOutBy::Program(program)) => Some(program),
            _ => None,
        }
    }

    pub fn screen(&self) -> Option<&str> {
        match &self.by {
            Some(CarriedOutBy::Screen(screen)) => Some(screen),
            _ => None,
        }
    }

    pub fn data(&self) -> Option<&str> {
        match &self.by {
            Some(CarriedOutBy::Data(data)) => Some(data),
            _ => None,
        }
    }

    /// The argument that the palette asks the person for.
    pub fn asked(&self) -> Option<&Field> {
        let args = self.args.as_ref().filter(|_| !self.ask.is_empty())?;
        args.fields.first()
    }

    fn asks_for_text(&self) -> bool {
        self.asked()
            .is_some_and(|field| field.field_type.is_written_text())
    }

    fn runs_without_args(&self) -> bool {
        let needed = |args: &Type| args.fields.iter().any(|field| !field.optional);
        !self.args.as_ref().is_some_and(needed)
    }
}

impl Event {
    pub fn check_value(&self, value: Option<&[u8]>) -> Result<(), Error> {
        let message = match (&self.value, value) {
            (None, None) => return Ok(()),
            (None, Some(_)) => "module.toml declares no value for it".into(),
            (Some(wanted), None) => format!("value is missing; it must be {}", wanted.noun()),
            (Some(wanted), Some(value)) => return wanted.check_json("value", value),
        };
        Err(refused(codes::BAD_VALUE, message).into())
    }
}

static NAME_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("^[a-z][a-z0-9-]{0,63}$").expect("the pattern of a name"));

pub fn valid_name(name: &str) -> bool {
    NAME_PATTERN.is_match(name)
}

/// The root of attn's own data in every screen's store, so no module takes it.
pub const RESERVED_NAME: &str = "attn";

#[derive(Default)]
struct RawManifest {
    name: String,
    title: String,
    api: Option<(i64, i64)>,
    screen: BTreeMap<String, RawScreen>,
    data: BTreeMap<String, RawData>,
    program: BTreeMap<String, RawProgram>,
    command: BTreeMap<String, RawCommand>,
    event: BTreeMap<String, RawEvent>,
}

#[derive(Default)]
struct RawScreen {
    title: String,
    script: String,
    surface: String,
    place: String,
    at: String,
    opens: Vec<String>,
    subject: Option<Toml>,
}

#[derive(Default)]
struct RawData {
    saved: bool,
    split: bool,
    list: Option<RawList>,
}

#[derive(Default)]
struct RawList {
    line: i64,
    title: String,
    newest: String,
}

/// A text without the space around it, and the line that writes it.
#[derive(Default)]
struct Written {
    text: String,
    line: i64,
}

impl Written {
    fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

fn written(decoder: &Decoder, data: &Toml) -> Result<Written, Failed> {
    Ok(Written {
        text: decoder.string(data)?.trim().to_owned(),
        line: decoder.line(),
    })
}

#[derive(Default)]
struct RawProgram {
    run: Option<Vec<String>>,
    when: String,
    every: String,
}

#[derive(Default)]
struct RawCommand {
    line: i64,
    title: String,
    description: String,
    search: Vec<String>,
    icon: String,
    read_only: bool,
    program: Written,
    screen: Written,
    data: Written,
    ask: Written,
    new: Written,
    where_runs: String,
    args: Option<(Toml, i64)>,
    result: Option<Toml>,
}

#[derive(Default)]
struct RawEvent {
    value: Option<Toml>,
}

fn entries<T>(
    decoder: &mut Decoder,
    data: &Toml,
    into: &mut BTreeMap<String, T>,
    go_type: &str,
    names: &[&'static str],
    at_line: impl Fn(i64) -> T,
    mut field: impl FnMut(&mut Decoder, &mut T, &str, &Toml) -> Result<(), Failed>,
) -> Result<(), Failed> {
    decoder.map(data, |decoder, key, data| {
        let mut entry = at_line(decoder.line());
        decoder.fields(data, go_type, names, |decoder, name, data| {
            field(decoder, &mut entry, name, data)
        })?;
        into.insert(key.to_owned(), entry);
        Ok(())
    })
}

fn decode_manifest(decoder: &mut Decoder, root: &toml_read::Table) -> Result<RawManifest, Failed> {
    let mut raw = RawManifest::default();
    let names = [
        "name", "title", "api", "screen", "data", "program", "command", "event",
    ];
    decoder.table_fields(root, &names, &mut |decoder, name, data| {
        match name {
            "name" => raw.name = decoder.string(data)?,
            "title" => raw.title = decoder.string(data)?,
            "api" => raw.api = Some((decoder.integer(data)?, decoder.line())),
            "screen" => entries(
                decoder,
                data,
                &mut raw.screen,
                "modules.rawScreen",
                &[
                    "title", "script", "surface", "place", "at", "opens", "subject",
                ],
                |_| RawScreen::default(),
                |decoder, screen, name, data| {
                    match name {
                        "title" => screen.title = decoder.string(data)?,
                        "script" => screen.script = decoder.string(data)?,
                        "surface" => screen.surface = decoder.string(data)?,
                        "place" => screen.place = decoder.string(data)?,
                        "at" => screen.at = decoder.string(data)?,
                        "opens" => screen.opens = decoder.strings(data)?,
                        _ => screen.subject = Some(data.copy()),
                    }
                    Ok(())
                },
            )?,
            "data" => entries(
                decoder,
                data,
                &mut raw.data,
                "modules.rawData",
                &["saved", "split", "list"],
                |_| RawData::default(),
                |decoder, held, name, data| {
                    match name {
                        "saved" => held.saved = decoder.bool(data)?,
                        "split" => held.split = decoder.bool(data)?,
                        _ => held.list = Some(decode_list(decoder, data)?),
                    }
                    Ok(())
                },
            )?,
            "program" => entries(
                decoder,
                data,
                &mut raw.program,
                "modules.rawProgram",
                &["run", "when", "every"],
                |_| RawProgram::default(),
                |decoder, program, name, data| {
                    match name {
                        "run" => program.run = Some(decoder.strings(data)?),
                        "when" => program.when = decoder.string(data)?,
                        _ => program.every = decoder.string(data)?,
                    }
                    Ok(())
                },
            )?,
            "command" => entries(
                decoder,
                data,
                &mut raw.command,
                "modules.rawCommand",
                &[
                    "title",
                    "description",
                    "search",
                    "icon",
                    "program",
                    "screen",
                    "data",
                    "ask",
                    "new",
                    "read_only",
                    "where",
                    "args",
                    "result",
                ],
                |line| RawCommand {
                    line,
                    ..RawCommand::default()
                },
                |decoder, command, name, data| {
                    match name {
                        "title" => command.title = decoder.string(data)?,
                        "description" => command.description = decoder.string(data)?,
                        "search" => command.search = decoder.strings(data)?,
                        "icon" => command.icon = decoder.string(data)?,
                        "program" => command.program = written(decoder, data)?,
                        "screen" => command.screen = written(decoder, data)?,
                        "data" => command.data = written(decoder, data)?,
                        "ask" => command.ask = written(decoder, data)?,
                        "new" => command.new = written(decoder, data)?,
                        "read_only" => command.read_only = decoder.bool(data)?,
                        "where" => command.where_runs = decoder.string(data)?,
                        "args" => command.args = Some((data.copy(), decoder.line())),
                        _ => command.result = Some(data.copy()),
                    }
                    Ok(())
                },
            )?,
            _ => entries(
                decoder,
                data,
                &mut raw.event,
                "modules.rawEvent",
                &["value"],
                |_| RawEvent::default(),
                |_, event, _, data| {
                    event.value = Some(data.copy());
                    Ok(())
                },
            )?,
        }
        Ok(())
    })?;
    Ok(raw)
}

fn decode_list(decoder: &mut Decoder, data: &Toml) -> Result<RawList, Failed> {
    let mut list = RawList {
        line: decoder.line(),
        ..RawList::default()
    };
    let names = ["title", "newest"];
    decoder.fields(data, "modules.rawList", &names, |decoder, name, data| {
        match name {
            "title" => list.title = decoder.string(data)?,
            _ => list.newest = decoder.string(data)?,
        }
        Ok(())
    })?;
    Ok(list)
}

fn at_line(line: i64, text: String) -> Problem {
    Problem {
        file: MANIFEST_NAME.into(),
        line,
        text,
    }
}

fn unknown_key(decoder: &Decoder, key: &[String]) -> String {
    let (name, table) = key.split_last().expect("a key has a name");
    let place = if table.is_empty() {
        String::new()
    } else {
        format!(" in [{}]", toml_read::key_text(table))
    };
    let valid = match decoder.names_at(table) {
        Some(names) => format!(" (valid: {})", names.join(", ")),
        None => String::new(),
    };
    format!("unknown key {}{place}{valid}", quote(name))
}

/// Reads module.toml for the module named `name`, whose folder holds `files`.
pub fn parse_manifest(name: &str, files: &Files) -> Result<Manifest, Error> {
    let Some(content) = files.get(MANIFEST_NAME) else {
        let problems = in_manifest(vec!["the module's folder has none".into()]);
        return Err(bad_manifest(problems).into());
    };
    let parsed = parsed(content).map_err(|failed| bad_manifest(vec![bad_toml(failed)]))?;
    let mut decoder = Decoder::default();
    let raw = decode_manifest(&mut decoder, &parsed.root)
        .map_err(|failed| bad_manifest(vec![bad_toml(failed)]))?;
    let mut problems: Vec<String> = decoder
        .undecoded(&parsed)
        .filter(|key| !inside_type(key))
        .map(|key| unknown_key(&decoder, key))
        .collect();
    let mut manifest = Manifest {
        name: raw.name.trim().to_owned(),
        title: raw.title.trim().to_owned(),
        ..Manifest::default()
    };
    if manifest.name.is_empty() {
        problems.push("name is required".into());
    } else if manifest.name == RESERVED_NAME {
        problems.push(format!(
            "name {} is where screens read attn's own data; name the module otherwise",
            quote(RESERVED_NAME)
        ));
    } else if manifest.name != name {
        problems.push(format!(
            "name is {}, but the folder is {}",
            quote(&manifest.name),
            quote(name)
        ));
    }
    if manifest.title.is_empty() {
        problems.push("title is required".into());
    }
    let mut placed_problems = Vec::new();
    if let Some((api, line)) = raw.api {
        if api < BASELINE_API {
            placed_problems.push(at_line(line, format!("api must be 1 or higher, not {api}")));
        } else {
            manifest.api = api;
            manifest.api_line = line;
        }
    }
    parse_screens(&raw, files, &mut manifest, &mut problems);
    parse_data(&raw, &mut manifest, &mut problems, &mut placed_problems);
    parse_programs(&raw, &mut manifest, &mut problems);
    parse_commands(&raw, &mut manifest, &mut problems, &mut placed_problems);
    parse_events(&raw, &mut manifest, &mut problems);
    let mut all_problems = in_manifest(problems);
    all_problems.extend(placed_problems);
    match all_problems.is_empty() {
        true => Ok(manifest),
        false => Err(bad_manifest(all_problems).into()),
    }
}

pub(super) fn parsed(content: &[u8]) -> Result<toml_read::Parsed, Failed> {
    match std::str::from_utf8(content) {
        Ok(text) => toml_read::parse(text),
        Err(err) => {
            let before = &content[..err.valid_up_to()];
            Err(Failed {
                line: 1 + before.iter().filter(|byte| **byte == b'\n').count(),
                text: format!(": invalid UTF-8 byte: 0x{:02x}", content[err.valid_up_to()]),
            })
        }
    }
}

fn parse_screens(
    raw: &RawManifest,
    files: &Files,
    manifest: &mut Manifest,
    problems: &mut Vec<String>,
) {
    for (key, screen) in &raw.screen {
        let at = format!("screen.{key}");
        problems.extend(bad_key(&at, key));
        let surface = screen.surface.trim();
        let script = match screen.script.trim() {
            "" => String::new(),
            script => filepath::clean(script),
        };
        if !surface.is_empty() && !script.is_empty() {
            problems.push(format!("{at}: give script or surface, not both"));
        } else if !surface.is_empty() {
            if !raw.data.contains_key(surface) {
                problems.push(format!(
                    "{at}: surface {} is not a [data] the module declares",
                    quote(surface)
                ));
            }
        } else if script.is_empty() {
            problems.push(format!(
                "{at}: script or surface is required: a .luau file, or the [data] a program draws"
            ));
        } else if !script.ends_with(".luau") {
            problems.push(format!(
                "{at}: script {} is not a .luau file",
                quote(&screen.script)
            ));
        } else if !files.contains_key(&script) {
            problems.push(format!(
                "{at}: script {} is not in the module's folder",
                quote(&screen.script)
            ));
        }
        let place_word = screen.place.trim();
        let place = Place::named(place_word);
        if place.is_none() {
            problems.push(format!(
                "{at}: place {} is not tile, sidebar, title-bar, shelf, chat or dialog",
                quote(&screen.place)
            ));
        }
        let spot = screen.at.trim();
        let mut stands = None;
        if place != Some(Place::TitleBar) {
            if !spot.is_empty() {
                problems.push(format!(
                    "{at}: at is for a title-bar screen, not a {place_word} one"
                ));
            }
        } else if spot.is_empty() {
            stands = Some(At::End);
        } else {
            stands = At::named(spot);
            if stands.is_none() {
                problems.push(format!(
                    "{at}: at {} is not start, middle or end",
                    quote(&screen.at)
                ));
            }
        }
        let (opens, bad) = parse_opens(&at, place, &screen.opens);
        problems.extend(bad);
        let mut subject = None;
        if let Some(raw_subject) = &screen.subject {
            let (parsed, bad) = parse_type(&format!("{at}: subject"), raw_subject);
            let valid = bad.is_empty();
            problems.extend(bad);
            if valid && !opens.is_empty() && parsed.kind != TypeKind::File {
                problems.push(format!(
                    "{at}: opens already sets subject = \"file\". Remove subject or remove opens"
                ));
            }
            subject = Some(parsed);
        } else if !opens.is_empty() {
            subject = Some(Type::file());
        }
        manifest.screens.push(Screen {
            name: key.clone(),
            title: screen.title.trim().to_owned(),
            script,
            surface: surface.to_owned(),
            place: place.unwrap_or(Place::Tile),
            at: stands,
            opens,
            subject,
        });
    }
}

fn parse_data(
    raw: &RawManifest,
    manifest: &mut Manifest,
    problems: &mut Vec<String>,
    placed: &mut Vec<Problem>,
) {
    for (key, data) in &raw.data {
        let at = format!("data.{key}");
        problems.extend(bad_key(&at, key));
        if data.split && !data.saved {
            problems.push(format!("{at}: split = true needs saved = true"));
        }
        let list = data.list.as_ref().map(|list| ItemList {
            title: list.title.trim().to_owned(),
            newest: list.newest.trim().to_owned(),
        });
        if let (Some(raw), Some(list)) = (&data.list, &list)
            && list.title.is_empty()
        {
            placed.push(at_line(
                raw.line,
                format!(
                    "{at}: list requires title. Set title to the item field that holds its display name, such as list = {{ title = \"name\" }}"
                ),
            ));
        }
        manifest.data.push(DataName {
            name: key.clone(),
            saved: data.saved,
            split: data.split,
            list,
        });
    }
}

fn parse_programs(raw: &RawManifest, manifest: &mut Manifest, problems: &mut Vec<String>) {
    for (key, program) in &raw.program {
        let at = format!("program.{key}");
        problems.extend(bad_key(&at, key));
        let run = program.run.clone().unwrap_or_default();
        if run.first().is_none_or(|command| command.trim().is_empty()) {
            problems.push(format!(
                "{at}: run is required, as the command and its arguments"
            ));
        }
        let (word, every) = (program.when.trim(), program.every.trim());
        let when = When::named(word);
        if when.is_none() && !word.is_empty() {
            problems.push(format!(
                "{at}: when {} is not always, on-call or shown",
                quote(&program.when)
            ));
        }
        let mut interval = Duration::ZERO;
        if !every.is_empty() && matches!(when, Some(When::Always | When::OnCall)) {
            problems.push(format!(
                "{at}: give when = {} or every, not both",
                quote(word)
            ));
        } else if !every.is_empty() {
            match parse_duration_nanos(every) {
                Ok(nanos) if nanos > 0 => interval = Duration::from_nanos(nanos.unsigned_abs()),
                _ => problems.push(format!(
                    "{at}: every {} is not a duration such as 1m",
                    quote(&program.every)
                )),
            }
        } else if word.is_empty() {
            problems.push(format!(
                "{at}: give when = \"always\", when = \"on-call\" or every, such as every = \"1m\""
            ));
        } else if when == Some(When::Shown) {
            problems.push(format!(
                "{at}: when = \"shown\" needs every, such as every = \"1m\""
            ));
        }
        manifest.programs.push(Program {
            name: key.clone(),
            run,
            when,
            every: interval,
        });
    }
}

fn parse_commands(
    raw: &RawManifest,
    manifest: &mut Manifest,
    problems: &mut Vec<String>,
    placed: &mut Vec<Problem>,
) {
    for (key, command) in &raw.command {
        let at = format!("command.{key}");
        problems.extend(bad_key(&at, key));
        let mut args_valid = true;
        let args = command.args.as_ref().map(|(raw, _)| {
            let (args, bad) = parse_args(&at, raw);
            args_valid = bad.is_empty();
            problems.extend(bad);
            args
        });
        let by = parse_carried_out_by(&at, raw, command, manifest, problems, placed);
        if args_valid {
            placed.extend(bad_palette_args(&at, command, args.as_ref(), manifest));
        }
        let result = command.result.as_ref().map(|raw| {
            let (result, bad) = parse_type(&format!("{at}: result"), raw);
            problems.extend(bad);
            result
        });
        let where_runs = parse_where(
            &at,
            command.where_runs.trim(),
            args.as_ref(),
            args_valid,
            problems,
        );
        let search = command.search.iter().map(|word| word.trim().to_owned());
        manifest.commands.push(Command {
            name: key.clone(),
            line: command.line,
            title: command.title.trim().to_owned(),
            description: command.description.trim().to_owned(),
            search: search.filter(|word| !word.is_empty()).collect(),
            icon: command.icon.trim().to_owned(),
            read_only: command.read_only && command.data.is_empty(),
            by,
            where_runs,
            args,
            result,
            ask: command.ask.text.clone(),
            new: command.new.text.clone(),
        });
    }
    for (key, command) in &raw.command {
        let new = &command.new;
        let makes_one = |made: &Command| made.asks_for_text();
        if !new.is_empty() && !manifest.command_named(&new.text).is_some_and(makes_one) {
            placed.push(at_line(
                new.line,
                format!(
                    "command.{key}: new {} does not name a command of this module that asks for a \"string\" argument. Give [command.{}] an ask prompt and a \"string\" argument, or remove new",
                    quote(&new.text),
                    new.text
                ),
            ));
        }
    }
}

fn parse_carried_out_by(
    at: &str,
    raw: &RawManifest,
    command: &RawCommand,
    manifest: &Manifest,
    problems: &mut Vec<String>,
    placed: &mut Vec<Problem>,
) -> Option<CarriedOutBy> {
    let RawCommand {
        program,
        screen,
        data,
        ..
    } = command;
    let given = [program, screen, data].into_iter();
    let given: Vec<&Written> = given.filter(|target| !target.is_empty()).collect();
    if let [_, .., last] = given.as_slice() {
        placed.push(at_line(
            last.line,
            format!(
                "{at}: set only one of program, screen, or data. Keep one and remove the others"
            ),
        ));
    }
    if !program.is_empty() {
        let declared = raw.program.get(&program.text);
        if declared.is_none_or(|program| program.run.is_none()) {
            problems.push(format!(
                "{at}: program {} is not declared",
                quote(&program.text)
            ));
        }
    }
    if !screen.is_empty() {
        placed.extend(
            bad_opened_screen(at, &screen.text, manifest).map(|text| at_line(screen.line, text)),
        );
    }
    if !data.is_empty() {
        placed
            .extend(bad_saved_data(at, &data.text, manifest).map(|text| at_line(data.line, text)));
    }
    if !program.is_empty() {
        return Some(CarriedOutBy::Program(program.text.clone()));
    }
    if !screen.is_empty() {
        return Some(CarriedOutBy::Screen(screen.text.clone()));
    }
    (!data.is_empty()).then(|| CarriedOutBy::Data(data.text.clone()))
}

fn bad_opened_screen(at: &str, name: &str, manifest: &Manifest) -> Option<String> {
    let quoted = quote(name);
    let Some(screen) = manifest.screens.iter().find(|screen| screen.name == name) else {
        return Some(format!(
            "{at}: screen {quoted} is not declared. Declare [screen.{name}] or set screen to an existing screen"
        ));
    };
    if !screen.opens_in_a_tile() {
        return Some(format!(
            "{at}: screen {quoted} has place = \"{}\" and does not open in a tile. Point screen at a tile or sidebar screen, or change place in [screen.{name}]",
            screen.place.text()
        ));
    }
    (!screen.opens.is_empty()).then(|| {
        format!(
            "{at}: screen {quoted} opens files and cannot be opened by a palette command. Point screen at a screen without opens, or remove opens from [screen.{name}]"
        )
    })
}

fn bad_saved_data(at: &str, name: &str, manifest: &Manifest) -> Option<String> {
    let quoted = quote(name);
    if manifest.data_named(name).is_none() {
        return Some(format!(
            "{at}: data {quoted} is not declared. Declare [data.{name}] or set data to one the module declares"
        ));
    }
    manifest.surface(name).then(|| {
        format!(
            "{at}: data {quoted} is a screen's surface and changes only through its program. Point data at a non-surface [data.<name>], or use program instead"
        )
    })
}

fn bad_palette_args(
    at: &str,
    command: &RawCommand,
    args: Option<&Type>,
    manifest: &Manifest,
) -> Vec<Problem> {
    let mut bad = Vec::new();
    let fields = args.map_or(&[][..], |args| &args.fields);
    let line = command.args.as_ref().map_or(0, |(_, line)| *line);
    if !command.data.is_empty() && fields.iter().any(|field| field.name == "at") {
        bad.push(at_line(
            line,
            format!(
                "{at}: args cannot declare \"at\" on a data command because attn sets \"at\" to the save time. Rename the argument"
            ),
        ));
    }
    for field in fields {
        let data = &field.field_type.item_of;
        let listed = |data: &DataName| data.list.is_some();
        if !data.is_empty() && !manifest.data_named(data).is_some_and(listed) {
            bad.push(at_line(
                line,
                format!(
                    "{at}: args.{} uses \"data.{data}\", but [data.{data}] has no list. Add list = {{ title = \"<field>\" }} to [data.{data}]",
                    field.name
                ),
            ));
        }
    }
    if command.ask.is_empty() {
        return bad;
    }
    let refused = match fields {
        [only] if only.field_type.kind == TypeKind::String => return bad,
        [] | [_] => format!(
            "{at}: ask needs args with one \"string\" or \"data.<data>\" argument. Set args to one such argument, or remove ask"
        ),
        several => {
            let names: Vec<String> = several.iter().map(Field::written).collect();
            format!(
                "{at}: ask allows only one argument in args, but args has {}. Keep a single \"string\" or \"data.<data>\" argument, or remove ask and open a screen",
                names.join(", ")
            )
        }
    };
    bad.push(at_line(command.ask.line, refused));
    bad
}

fn parse_where(
    at: &str,
    word: &str,
    args: Option<&Type>,
    args_valid: bool,
    problems: &mut Vec<String>,
) -> Option<CommandWhere> {
    if word.is_empty() {
        return None;
    }
    match word {
        "home" => Some(CommandWhere::Home),
        "subject" => Some(CommandWhere::Subject),
        _ => {
            let Some(field) = word.strip_prefix("args.") else {
                problems.push(format!(
                    "{at}: where {} must be \"home\", \"subject\", or \"args.<field>\"",
                    quote(word)
                ));
                return None;
            };
            if field.is_empty() || field.contains('.') {
                problems.push(format!(
                    "{at}: where {} must be \"home\", \"subject\", or \"args.<field>\"",
                    quote(word)
                ));
                return None;
            }
            if !args_valid {
                return None;
            }
            let declared = args.and_then(|table| table.fields.iter().find(|f| f.name == field));
            match declared {
                None => {
                    problems.push(format!(
                        "{at}: where {} names no field of args",
                        quote(word)
                    ));
                    None
                }
                Some(declared) if !declared.field_type.takes_located() => {
                    problems.push(format!(
                        "{at}: where {} must name a field of args that holds a file or folder",
                        quote(word)
                    ));
                    None
                }
                Some(_) => Some(CommandWhere::Arg(field.to_owned())),
            }
        }
    }
}

fn inside_type(key: &[String]) -> bool {
    match key {
        [first, _, third, _, ..] => {
            first == "command" && (third == "args" || third == "result")
                || first == "event" && third == "value"
                || first == "screen" && third == "subject"
        }
        _ => false,
    }
}

fn parse_events(raw: &RawManifest, manifest: &mut Manifest, problems: &mut Vec<String>) {
    for (key, event) in &raw.event {
        let at = format!("event.{key}");
        problems.extend(bad_key(&at, key));
        let value = event.value.as_ref().map(|declared| {
            let (value, bad) = parse_type(&format!("{at}: value"), declared);
            problems.extend(bad);
            value
        });
        manifest.events.push(Event {
            name: key.clone(),
            value,
        });
    }
}

/// Places the parser's error by the line it names.
pub(super) fn bad_toml(failed: Failed) -> Problem {
    let text = match failed.line {
        0 => failed.text,
        _ => failed.text.trim_start_matches([':', ' ']).to_owned(),
    };
    Problem {
        file: MANIFEST_NAME.into(),
        line: i64::try_from(failed.line).unwrap_or_default(),
        text,
    }
}

fn parse_opens(at: &str, place: Option<Place>, raw: &[String]) -> (Vec<String>, Vec<String>) {
    let (mut file_types, mut problems) = (Vec::<String>::new(), Vec::new());
    if !raw.is_empty() && !matches!(place, Some(Place::Tile | Place::Sidebar)) {
        problems.push(format!("{at}: opens is only for a tile or sidebar screen"));
        return (file_types, problems);
    }
    for file_type in raw {
        if file_type.is_empty() || filetypes::of(&format!("file.{file_type}")) != *file_type {
            problems.push(format!(
                "{at}: opens {} is not a lower-case extension without its dot, such as csv",
                quote(file_type)
            ));
            continue;
        }
        if !file_types.contains(file_type) {
            file_types.push(file_type.clone());
        }
    }
    (file_types, problems)
}

fn bad_key(at: &str, key: &str) -> Option<String> {
    (!valid_name(key)).then(|| {
        format!(
            "{at}: {} is not a name of lowercase letters, digits and dashes",
            quote(key)
        )
    })
}

pub mod codes {
    pub const NOT_FOUND: &str = "not_found";
    pub const BAD_NAME: &str = "bad_name";
    pub const BAD_MANIFEST: &str = "bad_manifest";
    pub const UNSUPPORTED_API: &str = "unsupported_api";
    pub const BAD_SCRIPT: &str = "bad_script";
    pub const BAD_FOLDER: &str = "bad_folder";
    pub const EXISTS: &str = "exists";
    pub const NOTHING_TO_UNDO: &str = "nothing_to_undo";
    pub const NOT_BUILT_IN: &str = "not_built_in";
    pub const BUILT_IN: &str = "built_in";
    pub const NO_CHECKER: &str = "no_checker";
    pub const NOT_DECLARED: &str = "not_declared";
    pub const BAD_PATH: &str = "bad_path";
    pub const BAD_VALUE: &str = "bad_value";
    pub const NOT_ALLOWED: &str = "not_allowed";
    pub const NOT_RUNNING: &str = "not_running";
    pub const TOO_LARGE: &str = "too_large";
    pub const WRONG_KIND: &str = "wrong_kind";
    pub const WRONG_SOURCE: &str = "wrong_source";
    pub const CLONE_FAILED: &str = "clone_failed";
    pub const OFFLINE: &str = "offline";
    pub const NOT_SAVED: &str = "not_saved";
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
    pub problems: Vec<Problem>,
}

impl fmt::Display for Refusal {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(&self.message)
    }
}

impl std::error::Error for Refusal {}

pub(crate) fn refused(code: &'static str, message: impl Into<String>) -> Refusal {
    Refusal {
        code,
        message: message.into(),
        problems: Vec::new(),
    }
}

/// Why a module could not be taken, read or changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Refused(Refusal),
    /// The check was stopped, so nothing is known about the folder.
    Canceled,
    /// A refusal, and what was being done when it came.
    While(String, Refusal),
    /// A module's data that could not be written.
    NotSaved(SaveError),
    Other(String),
}

impl Error {
    pub fn refusal(&self) -> Option<&Refusal> {
        match self {
            Error::Refused(refusal) | Error::While(_, refusal) => Some(refusal),
            _ => None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Refused(refusal) => to.write_str(&refusal.message),
            Error::Canceled => to.write_str("context canceled"),
            Error::While(doing, refusal) => write!(to, "{doing}: {}", refusal.message),
            Error::NotSaved(failed) => to.write_str(&failed.cause),
            Error::Other(message) => to.write_str(message),
        }
    }
}

impl std::error::Error for Error {}

impl From<Refusal> for Error {
    fn from(refusal: Refusal) -> Error {
        Error::Refused(refusal)
    }
}

pub(crate) fn is_missing(err: &PathError) -> bool {
    err.err.kind() == std::io::ErrorKind::NotFound
}

impl From<PathError> for Error {
    fn from(err: PathError) -> Error {
        Error::Other(err.to_string())
    }
}
