use std::collections::BTreeMap;
use std::fmt;
use std::sync::LazyLock;
use std::time::Duration;

use attn_foundation::filetypes;
use attn_rt::golang::text::PathError;
use attn_rt::golang::{duration_string, filepath, parse_duration_nanos, quote};
use regex::Regex;

use super::folder::Files;
use super::problem::{Problem, bad_manifest, in_manifest};
use super::types::{Type, TypeKind, parse_type};
use crate::toml_read::{self, Data as Toml, Decoder, Failed};

pub const MANIFEST_NAME: &str = "module.toml";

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
});

words!(
    /// Where a title-bar screen stands in the title bar.
    At {
        Start = "start",
        Middle = "middle",
        End = "end",
    }
);

words!(Effect {
    Read = "read",
    Record = "record",
    Act = "act",
});

words!(Caller {
    Person = "person",
    Agent = "agent",
});

words!(
    /// When a program runs: kept running, for each call of its commands, or, for one that runs every so often, only
    /// while a screen of its module is shown.
    When {
        Always = "always",
        OnCall = "on-call",
        Shown = "shown",
    }
);

words!(
    /// Where a data name lives, when not at the home.
    DataIn {
        Window = "window",
        Machine = "machine",
    }
);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Manifest {
    pub name: String,
    pub title: String,
    pub screens: Vec<Screen>,
    pub data: Vec<DataName>,
    pub programs: Vec<Program>,
    pub commands: Vec<Command>,
    pub events: Vec<Event>,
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
    /// It opens a file on another machine than the home, and is told which machine.
    pub remote_files: bool,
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
    /// None for data at the home.
    pub held_in: Option<DataIn>,
    pub saved: bool,
    pub allow: Vec<Caller>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Program {
    pub name: String,
    pub run: Vec<String>,
    pub when: Option<When>,
    pub every: Duration,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub name: String,
    pub title: String,
    pub effect: Effect,
    pub allow: Vec<Caller>,
    pub program: String,
    pub args: Option<Type>,
    pub result: Option<Type>,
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

    /// The data name when the home holds it.
    pub fn home_data(&self, name: &str) -> Option<&DataName> {
        self.data_named(name).filter(|data| data.held_in.is_none())
    }

    pub fn program_named(&self, name: &str) -> Option<&Program> {
        self.programs.iter().find(|program| program.name == name)
    }

    pub fn commands_for_person(&self) -> Vec<&Command> {
        let offered = |command: &&Command| {
            !command.title.is_empty()
                && !command.program.is_empty()
                && command.allow.contains(&Caller::Person)
                && command.runs_without_args()
        };
        self.commands.iter().filter(offered).collect()
    }

    pub fn command_named(&self, name: &str) -> Option<&Command> {
        self.commands.iter().find(|command| command.name == name)
    }

    pub fn event_named(&self, name: &str) -> Option<&Event> {
        self.events.iter().find(|event| event.name == name)
    }

    pub(crate) fn refuse_calls_to_timed_programs(&self) -> Result<(), Refusal> {
        let problems: Vec<String> = self
            .commands
            .iter()
            .filter_map(|command| {
                let program = self.program_named(&command.program)?;
                (!program.every.is_zero()).then(|| {
                    format!(
                        "command.{}: program {} runs every {} and takes no calls; give it when = \"on-call\" to start it for each call, or when = \"always\"",
                        command.name,
                        quote(&program.name),
                        duration_string(program.every),
                    )
                })
            })
            .collect();
        match problems.is_empty() {
            true => Ok(()),
            false => Err(bad_manifest(in_manifest(problems))),
        }
    }
}

impl Command {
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
    remote_files: bool,
}

#[derive(Default)]
struct RawData {
    held_in: Option<String>,
    saved: bool,
    allow: Option<Vec<String>>,
}

#[derive(Default)]
struct RawProgram {
    run: Option<Vec<String>>,
    when: String,
    every: String,
}

#[derive(Default)]
struct RawCommand {
    title: String,
    effect: String,
    allow: Vec<String>,
    program: String,
    args: Option<Toml>,
    result: Option<Toml>,
}

#[derive(Default)]
struct RawEvent {
    value: Option<Toml>,
}

fn entries<T: Default>(
    decoder: &mut Decoder,
    data: &Toml,
    into: &mut BTreeMap<String, T>,
    go_type: &str,
    names: &[&'static str],
    mut field: impl FnMut(&mut Decoder, &mut T, &str, &Toml) -> Result<(), Failed>,
) -> Result<(), Failed> {
    decoder.map(data, |decoder, key, data| {
        let mut entry = T::default();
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
        "name", "title", "screen", "data", "program", "command", "event",
    ];
    decoder.table_fields(root, &names, &mut |decoder, name, data| {
        match name {
            "name" => raw.name = decoder.string(data)?,
            "title" => raw.title = decoder.string(data)?,
            "screen" => entries(
                decoder,
                data,
                &mut raw.screen,
                "modules.rawScreen",
                &[
                    "title",
                    "script",
                    "surface",
                    "place",
                    "at",
                    "opens",
                    "remote_files",
                ],
                |decoder, screen, name, data| {
                    match name {
                        "title" => screen.title = decoder.string(data)?,
                        "script" => screen.script = decoder.string(data)?,
                        "surface" => screen.surface = decoder.string(data)?,
                        "place" => screen.place = decoder.string(data)?,
                        "at" => screen.at = decoder.string(data)?,
                        "opens" => screen.opens = decoder.strings(data)?,
                        _ => screen.remote_files = decoder.bool(data)?,
                    }
                    Ok(())
                },
            )?,
            "data" => entries(
                decoder,
                data,
                &mut raw.data,
                "modules.rawData",
                &["in", "saved", "allow"],
                |decoder, held, name, data| {
                    match name {
                        "in" => held.held_in = Some(decoder.string(data)?),
                        "saved" => held.saved = decoder.bool(data)?,
                        _ => held.allow = Some(decoder.strings(data)?),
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
                &["title", "effect", "allow", "program", "args", "result"],
                |decoder, command, name, data| {
                    match name {
                        "title" => command.title = decoder.string(data)?,
                        "effect" => command.effect = decoder.string(data)?,
                        "allow" => command.allow = decoder.strings(data)?,
                        "program" => command.program = decoder.string(data)?,
                        "args" => command.args = Some(data.copy()),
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
        .map(|key| {
            format!(
                "{} is not a key module.toml takes",
                toml_read::key_text(key)
            )
        })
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
    parse_screens(&raw, files, &mut manifest, &mut problems);
    parse_data(&raw, &parsed.root, &mut manifest, &mut problems);
    parse_programs(&raw, &mut manifest, &mut problems);
    parse_commands(&raw, &mut manifest, &mut problems);
    parse_events(&raw, &mut manifest, &mut problems);
    match problems.is_empty() {
        true => Ok(manifest),
        false => Err(bad_manifest(in_manifest(problems)).into()),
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
            match raw.data.get(surface) {
                None => problems.push(format!(
                    "{at}: surface {} is not a [data] the module declares",
                    quote(surface)
                )),
                Some(RawData {
                    held_in: Some(held_in),
                    ..
                }) => problems.push(format!(
                    "{at}: surface {} is data with in = {}, and a program draws a surface only in data at the home",
                    quote(surface),
                    quote(held_in)
                )),
                Some(_) => {}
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
                "{at}: place {} is not tile, sidebar, title-bar, shelf or chat",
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
        if screen.remote_files && screen.opens.is_empty() {
            problems.push(format!(
                "{at}: remote_files is only for a screen with opens"
            ));
        }
        manifest.screens.push(Screen {
            name: key.clone(),
            title: screen.title.trim().to_owned(),
            script,
            surface: surface.to_owned(),
            place: place.unwrap_or(Place::Tile),
            at: stands,
            opens,
            remote_files: screen.remote_files,
        });
    }
}

fn parse_data(
    raw: &RawManifest,
    root: &toml_read::Table,
    manifest: &mut Manifest,
    problems: &mut Vec<String>,
) {
    for (key, data) in &raw.data {
        let at = format!("data.{key}");
        problems.extend(bad_key(&at, key));
        if let Some(written) = &data.held_in {
            let held_in = DataIn::named(written.trim());
            if held_in.is_none() {
                problems.push(format!(
                    "{at}: in {} is not window or machine; leave in out for data at the home",
                    quote(written)
                ));
            }
            for home_only in ["saved", "allow"] {
                if defines(root, &["data", key, home_only]) {
                    problems.push(format!(
                        "{at}: {home_only} is for data at the home; leave it out with in = {}",
                        quote(written)
                    ));
                }
            }
            manifest.data.push(DataName {
                name: key.clone(),
                held_in,
                ..DataName::default()
            });
            continue;
        }
        let mut allow = vec![Caller::Person];
        if let Some(written) = &data.allow {
            let (callers, bad) = parse_callers(&at, written);
            allow = callers;
            problems.extend(bad);
        }
        manifest.data.push(DataName {
            name: key.clone(),
            held_in: None,
            saved: data.saved,
            allow,
        });
    }
}

fn defines(root: &toml_read::Table, key: &[&str]) -> bool {
    let Some((last, above)) = key.split_last() else {
        return false;
    };
    let table = above
        .iter()
        .try_fold(root, |table, name| match table.get(name) {
            Some(Toml::Table(table)) => Some(table),
            _ => None,
        });
    table.is_some_and(|table| table.get(last).is_some())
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

fn parse_commands(raw: &RawManifest, manifest: &mut Manifest, problems: &mut Vec<String>) {
    for (key, command) in &raw.command {
        let at = format!("command.{key}");
        problems.extend(bad_key(&at, key));
        let effect = Effect::named(command.effect.trim());
        if effect.is_none() {
            problems.push(format!(
                "{at}: effect {} is not read, record or act",
                quote(&command.effect)
            ));
        }
        if command.allow.is_empty() {
            problems.push(format!(
                "{at}: allow is required, such as allow = [\"person\"]"
            ));
        }
        let (allow, bad) = parse_callers(&at, &command.allow);
        problems.extend(bad);
        let program = command.program.trim().to_owned();
        let declared = raw.program.get(&program);
        if !program.is_empty() && declared.is_none_or(|program| program.run.is_none()) {
            problems.push(format!("{at}: program {} is not declared", quote(&program)));
        }
        let args = command.args.as_ref().map(|raw| {
            let (args, mut bad) = parse_type(&format!("{at}: args"), raw);
            if bad.is_empty() && args.kind != TypeKind::Table {
                bad = vec![format!(
                    "{at}: args is a table of names to types, such as args = {{ path = \"string\" }}"
                )];
            }
            problems.extend(bad);
            args
        });
        let result = command.result.as_ref().map(|raw| {
            let (result, bad) = parse_type(&format!("{at}: result"), raw);
            problems.extend(bad);
            problems.extend(no_file(&format!("{at}: result"), &result));
            result
        });
        manifest.commands.push(Command {
            name: key.clone(),
            title: command.title.trim().to_owned(),
            effect: effect.unwrap_or(Effect::Act),
            allow,
            program,
            args,
            result,
        });
    }
}

fn no_file(at: &str, declared: &Type) -> Option<String> {
    let refused = format!("{at}: \"file\" is only for a command's args");
    declared.takes_files().then_some(refused)
}

fn inside_type(key: &[String]) -> bool {
    match key {
        [first, _, third, _, ..] => {
            first == "command" && (third == "args" || third == "result")
                || first == "event" && third == "value"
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
            problems.extend(no_file(&format!("{at}: value"), &value));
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

fn parse_callers(at: &str, raw: &[String]) -> (Vec<Caller>, Vec<String>) {
    let (mut callers, mut problems) = (Vec::new(), Vec::new());
    for allow in raw {
        match Caller::named(allow.trim()) {
            Some(caller) => callers.push(caller),
            None => problems.push(format!(
                "{at}: allow {} is not person or agent",
                quote(allow)
            )),
        }
    }
    (callers, problems)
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
    pub const STALE_PULL: &str = "stale_pull";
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
