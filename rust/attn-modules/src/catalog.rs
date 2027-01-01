//! The commands attn offers, read from the YAML of internal/catalog/content.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::iter;
use std::sync::LazyLock;

use attn_rt::golang::{filepath, quote};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

mod mention;
mod receipt;
mod search;
mod teaching;
mod yaml;

pub use receipt::{Receipt, receipt_of};
pub use search::{
    DEFAULT_SEARCH_LIMIT, MAX_SEARCH_LIMIT, SearchArg, SearchDoc, SearchHit, SearchIndex,
    SearchNext, SearchOptions, SearchResult, nearest_names,
};

/// The files of internal/catalog/content.
pub const CONTENT: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/catalog_content.rs"));

pub const TYPES_FILE: &str = "types.yaml";
pub const SERVER_FILE: &str = "server.yaml";

// Claude Code 2.1.353 cuts the description of a tool in every request at 4,096 characters.
pub const MAX_UPFRONT_CHARS: usize = 4096;

// Measured max group doc across 32 catalog groups after trimming module.yaml: 1,245 chars (vent, 2026-12-21).
// 1,300 catches multi-paragraph group essays without cramping focused overviews.
pub const MAX_GROUP_DOC_CHARS: usize = 1300;

macro_rules! words {
    ($($(#[$doc:meta])* $name:ident),+) => {$(
        $(#[$doc])*
        #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub Cow<'static, str>);

        impl $name {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
    )+};
}

words!(
    /// Where a command runs, as the file words it.
    Runs,
    /// What a command changes, as the file words it.
    Effect
);

impl Runs {
    pub const HOME: Runs = Runs(Cow::Borrowed("home"));
    pub const HERE: Runs = Runs(Cow::Borrowed("here"));
}

impl Effect {
    pub const READ: Effect = Effect(Cow::Borrowed("read"));
    pub const RECORD: Effect = Effect(Cow::Borrowed("record"));
    pub const ACT: Effect = Effect(Cow::Borrowed("act"));
}

const GATES: [&str; 3] = ["any", "own", "full"];

static ERROR_CODE_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9_]*$").expect("the pattern is valid"));

const GRANT_NAMES: [&str; 9] = [
    "read_repo",
    "push_repo",
    "push_workflows",
    "push_default_branch",
    "use_host",
    "net_read",
    "net_write",
    "steer",
    "approve",
];

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Catalog {
    pub server: Server,
    pub types: BTreeMap<String, Type>,
    pub groups: Vec<Group>,
    pub commands: Vec<Command>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Server {
    pub name: String,
    pub description: String,
    pub intro: String,
    pub leads: Vec<String>,
    #[serde(rename = "do")]
    pub act: ScriptTool,
    pub record: ScriptTool,
    pub read: ScriptTool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<Error>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ScriptTool {
    pub title: String,
    pub text: String,
    pub script: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Type {
    #[serde(rename = "json")]
    pub schema: Option<Map<String, Value>>,
    pub doc: String,
    pub placeholder: String,
    pub clears: bool,
    pub needs_doc: bool,
}

static NO_TYPE: Type = Type {
    schema: None,
    doc: String::new(),
    placeholder: String::new(),
    clears: false,
    needs_doc: false,
};

impl Type {
    pub fn keyword(&self, name: &str) -> Option<&Value> {
        self.schema.as_ref()?.get(name)
    }

    pub fn kind(&self) -> Option<&str> {
        self.keyword("type")?.as_str()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Group {
    pub name: String,
    pub summary: String,
    pub usage: String,
    pub doc: String,
    pub flags: Vec<Flag>,
    pub sections: Vec<Section>,
    pub reference: Option<Reference>,
    pub map: Option<FamilyMap>,
    pub setting: String,
    pub file: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct FamilyMap {
    pub setting: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub chat_only: bool,
    pub lead: String,
    pub rows: Vec<MapRow>,
    pub notes: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct MapRow {
    pub need: String,
    pub tools: Vec<String>,
    pub references: Vec<String>,
    pub guides: Vec<String>,
    pub cli_extra: Vec<String>,
    pub cli_note: String,
    pub family: String,
    pub setting: String,
}

impl MapRow {
    fn reading(&self) -> String {
        let mut names = self.references.clone();
        names.extend(self.guides.iter().map(|topic| format!("guide {topic}")));
        names.join(", ")
    }

    fn line(&self, commands: &str) -> String {
        let mut line = format!("- {}: {commands}", self.need.trim());
        let reading = self.reading();
        if !reading.is_empty() {
            line.push_str(&format!(" ({reading})"));
        }
        line
    }

    pub fn shell_only(&self) -> bool {
        self.tools.is_empty()
    }

    pub fn tool_line(&self) -> String {
        self.line(&self.tools.join(", "))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Flag {
    pub name: String,
    pub placeholder: String,
    pub doc: String,
    pub target: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Section {
    pub title: String,
    pub text: String,
    pub commands: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Reference {
    pub folder: String,
    pub name: String,
    pub title: String,
    pub intro: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Command {
    pub name: String,
    pub summary: String,
    pub tool: bool,
    pub upfront: bool,
    pub runs: Runs,
    pub grant: String,
    pub may_need: Vec<String>,
    pub doc: String,
    pub args: Vec<Arg>,
    pub effect: Effect,
    pub external: bool,
    pub clients_only: bool,
    pub needs_session: bool,
    pub anyone: bool,
    pub caller: String,
    pub runs_without_daemon: bool,
    pub result: String,
    pub returns: String,
    pub receipt: Vec<String>,
    pub picture: String,
    pub errors: Vec<Error>,
    pub examples: Vec<Option<Map<String, Value>>>,
    pub offered: Option<bool>,
    pub reason: String,
    pub usage: String,
    pub hidden: bool,
    pub map: Option<FamilyMap>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub setting: String,
    pub file: String,
    /// Offers the command only to the agents of a bot's chats, as a tool of its own: to its own chat, and all but say and bot_msg to
    /// its routines' chats. No script, map or CLI has such a command.
    pub bots_only: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Error {
    pub code: String,
    pub fix: String,
    pub usage: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Arg {
    pub name: String,
    #[serde(rename = "type")]
    pub type_name: String,
    pub required: bool,
    pub list: bool,
    pub cli: String,
    pub cli_name: String,
    pub stdin: bool,
    pub file: bool,
    pub piped: bool,
    pub cli_only: bool,
    pub values: Vec<String>,
    pub one_of: String,
    pub unless: String,
    #[serde(rename = "maxLength")]
    pub max_length: i64,
    pub placeholder: String,
    pub doc: String,
    pub setting: String,
}

pub const CLI_INTERNAL: &str = "internal";

const CLI_NONE: &str = "none";

impl Arg {
    pub fn internal(&self) -> bool {
        self.cli == CLI_INTERNAL
    }

    pub fn tool_only(&self) -> bool {
        self.cli == CLI_NONE
    }

    fn taken_by_tool(&self) -> bool {
        !self.cli_only && !self.internal()
    }

    fn required_by_tool(&self) -> bool {
        self.required && self.unless.is_empty()
    }

    pub fn after_dashes(&self) -> bool {
        self.cli == "--"
    }

    pub fn flag_words(&self) -> &str {
        match self.cli.strip_suffix("...") {
            Some(name) if name.len() > 2 => name.strip_prefix("--").unwrap_or(""),
            _ => "",
        }
    }
}

impl Command {
    /// The command with the arguments whose setting is on.
    pub fn with(&self, on: impl Fn(&str) -> bool) -> Command {
        let mut offered = self.clone();
        offered
            .args
            .retain(|a| a.setting.is_empty() || on(&a.setting));
        offered
    }

    pub fn tool_name(&self) -> String {
        self.name.replace([' ', '-'], "_")
    }

    pub fn is_offered(&self) -> bool {
        self.offered != Some(false)
    }

    pub fn through_layer(&self) -> bool {
        !self.runs.as_str().is_empty()
    }

    /// Whether every session's agent is offered the command.
    pub fn is_tool(&self) -> bool {
        self.through_layer() && self.is_offered() && !self.is_launch_tool()
    }

    pub fn is_launch_tool(&self) -> bool {
        self.bots_only
    }
}

pub struct TopLevel<'a> {
    pub name: &'a str,
    pub summary: &'a str,
    pub hidden: bool,
    pub group: Option<&'a Group>,
    pub command: Option<&'a Command>,
}

impl<'a> TopLevel<'a> {
    pub fn map(&self) -> Option<&'a FamilyMap> {
        match self.group {
            Some(group) => group.map.as_ref(),
            None => self.command?.map.as_ref(),
        }
    }

    pub fn file(&self) -> &'a str {
        match self.group {
            Some(group) => &group.file,
            None => self.command.map_or("", |command| &command.file),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct IntentLead {
    pub family: String,
    pub setting: String,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct IntentMap {
    pub opening: String,
    pub leads: Vec<IntentLead>,
    pub rows: Vec<MapRow>,
    pub notes: Vec<String>,
}

#[derive(Default)]
struct FamilyFile {
    groups: Vec<Group>,
    commands: Vec<Command>,
}

#[derive(Default)]
struct TypesFile {
    types: BTreeMap<String, Type>,
}

#[derive(Default)]
struct ServerFile {
    server: Server,
}

pub fn builtin() -> Result<Catalog, String> {
    load(CONTENT.iter().copied())
}

/// The catalog that these files describe, or everything that is wrong with them.
pub fn load<'a>(files: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Result<Catalog, String> {
    let files: BTreeMap<&str, &[u8]> = files.into_iter().collect();
    let mut server = ServerFile::default();
    decode(&files, SERVER_FILE, &mut server)?;
    let mut types = TypesFile::default();
    decode(&files, TYPES_FILE, &mut types)?;
    let mut catalog = Catalog {
        server: server.server,
        types: types.types,
        ..Catalog::default()
    };
    let families = files.keys().filter(|name| {
        name.ends_with(".yaml") && !name.contains('/') && ![TYPES_FILE, SERVER_FILE].contains(name)
    });
    for name in families {
        let mut family = FamilyFile::default();
        decode(&files, name, &mut family)?;
        for group in &mut family.groups {
            group.file = name.to_string();
            if !group.setting.is_empty()
                && let Some(map) = &mut group.map
            {
                map.setting = group.setting.clone();
            }
        }
        for command in &mut family.commands {
            command.file = name.to_string();
        }
        catalog.groups.append(&mut family.groups);
        catalog.commands.append(&mut family.commands);
    }
    let problems = catalog.check();
    if !problems.is_empty() {
        return Err(problems.join("\n"));
    }
    Ok(catalog)
}

fn decode(
    files: &BTreeMap<&str, &[u8]>,
    name: &str,
    into: &mut dyn yaml::Decode,
) -> Result<(), String> {
    let data = files
        .get(name)
        .ok_or_else(|| format!("open {name}: file does not exist"))?;
    yaml::decode(data, into).map_err(|err| format!("{name}: {err}"))
}

impl Catalog {
    pub fn command(&self, name: &str) -> Option<&Command> {
        self.commands.iter().find(|command| command.name == name)
    }

    pub fn group(&self, name: &str) -> Option<&Group> {
        self.groups.iter().find(|group| group.name == name)
    }

    pub fn layer_families(&self) -> Vec<&str> {
        let through_layer =
            |name: &str| self.family_commands(name).iter().any(|c| c.through_layer());
        let names = self.top_level().into_iter().map(|top| top.name);
        names.filter(|name| through_layer(name)).collect()
    }

    pub fn family_commands(&self, family: &str) -> Vec<&Command> {
        let mut commands: Vec<&Command> = self.command(family).into_iter().collect();
        commands.extend(self.group_commands(family));
        commands
    }

    pub fn group_commands(&self, group: &str) -> Vec<&Command> {
        let prefix = format!("{group} ");
        let commands = self.commands.iter();
        commands
            .filter(|command| command.name.starts_with(&prefix) && !command.clients_only)
            .collect()
    }

    pub fn setting<'a>(&'a self, command: &'a Command) -> &'a str {
        if !command.setting.is_empty() {
            return &command.setting;
        }
        let family = command.name.split(' ').next().unwrap_or_default();
        self.group(family).map_or("", |group| &group.setting)
    }

    pub fn tool_settings(&self) -> Vec<String> {
        let mut keys = BTreeSet::new();
        for command in self.commands.iter().filter(|command| command.is_tool()) {
            keys.insert(self.setting(command));
            keys.extend(command.args.iter().map(|a| a.setting.as_str()));
        }
        keys.remove("");
        keys.into_iter().map(str::to_string).collect()
    }

    pub fn without_gated_args(&self) -> Catalog {
        let commands = self.commands.iter();
        Catalog {
            server: self.server.clone(),
            types: self.types.clone(),
            groups: self.groups.clone(),
            commands: commands.map(|command| command.with(|_| false)).collect(),
        }
    }

    pub fn top_level(&self) -> Vec<TopLevel<'_>> {
        let groups = self.groups.iter().filter(|g| !g.name.contains(' '));
        let mut out: Vec<TopLevel<'_>> = groups
            .map(|g| TopLevel {
                name: &g.name,
                summary: &g.summary,
                hidden: !g.setting.is_empty(),
                group: Some(g),
                command: None,
            })
            .collect();
        let grouped: HashSet<&str> = self.groups.iter().map(|g| g.name.as_str()).collect();
        let bare = self.commands.iter().filter(|c| {
            !c.name.contains(' ') && !c.is_launch_tool() && !grouped.contains(c.name.as_str())
        });
        out.extend(bare.map(|c| TopLevel {
            name: &c.name,
            summary: &c.summary,
            hidden: c.hidden,
            group: None,
            command: Some(c),
        }));
        out.sort_by(|a, b| a.name.cmp(b.name));
        out
    }

    pub fn arg_type(&self, a: &Arg) -> &Type {
        self.types.get(&a.type_name).unwrap_or(&NO_TYPE)
    }

    fn check(&self) -> Vec<String> {
        let mut problems = Vec::new();
        self.upfront_problems(&mut problems);
        self.type_problems(&mut problems);
        let mut seen = HashSet::new();
        for command in &self.commands {
            if command.name.is_empty() {
                problems.push(format!("{}: a command has no name", command.file));
                continue;
            }
            let at = format!("{}: {}", command.file, command.name);
            let mut add = |problem: String| problems.push(format!("{at}{problem}"));
            if !seen.insert(command.name.as_str()) {
                add(": defined twice".into());
            }
            self.command_problems(command, &mut add);
            self.error_problems(command, &mut add);
            self.arg_problems(command, &mut add);
        }
        for group in &self.groups {
            let at = format!("{}: group {}", group.file, quote(&group.name));
            let mut add = |problem: String| problems.push(format!("{at}: {problem}"));
            self.group_problems(group, &mut add);
        }
        problems.extend(self.map_problems());
        problems
    }

    fn upfront_problems(&self, problems: &mut Vec<String>) {
        let upfront = [
            (
                "attn_do",
                self.do_description(),
                "cut do.text or a command's upfront: true",
            ),
            (
                "attn_record",
                self.record_description(),
                "cut record.text or a command's upfront: true",
            ),
        ];
        for (name, text, cut) in upfront {
            let n = text.chars().count();
            if n > MAX_UPFRONT_CHARS {
                problems.push(format!("{SERVER_FILE}: the description of {name} is {n} characters, over the limit of {MAX_UPFRONT_CHARS} that Claude Code keeps; {cut}"));
            }
        }
        for (name, tool) in [
            ("do", &self.server.act),
            ("record", &self.server.record),
            ("read", &self.server.read),
        ] {
            if tool.title.is_empty() || tool.text.trim().is_empty() || tool.script.is_empty() {
                problems.push(format!(
                    "{SERVER_FILE}: server {name} needs a title, a text and a script"
                ));
            }
        }
        let n = self.read_description().chars().count();
        if n > MAX_UPFRONT_CHARS {
            problems.push(format!("{SERVER_FILE}: the description of attn_read is {n} characters, over the limit of {MAX_UPFRONT_CHARS} that Claude Code keeps; cut read.text"));
        }
        if self.server.intro.trim().is_empty() {
            problems.push(format!("{SERVER_FILE}: server intro is empty"));
        }
        let description = self.server.description.trim();
        if description.is_empty() || description.contains('\n') {
            problems.push(format!(
                "{SERVER_FILE}: server description must be one line"
            ));
        }
        let mut add = |problem: String| problems.push(format!("{SERVER_FILE}{problem}"));
        self.error_list_problems(&self.server.errors, &mut add);
    }

    fn type_problems(&self, problems: &mut Vec<String>) {
        for (name, described) in &self.types {
            let quoted = quote(name);
            let Some(schema) = &described.schema else {
                problems.push(format!("{TYPES_FILE}: type {quoted} has no json schema"));
                continue;
            };
            for problem in schema_problems(schema, "") {
                let using = self.commands_using(name);
                problems.push(format!(
                    "{TYPES_FILE}: type {quoted}, used by {using}: {problem}"
                ));
            }
        }
    }

    fn command_problems(&self, command: &Command, add: &mut impl FnMut(String)) {
        let top = !command.name.contains(' ');
        if let Some((family, _)) = command.name.split_once(' ')
            && self.group(family).is_none()
        {
            add(format!(
                ": no group is named {}; add the group for the family",
                quote(family)
            ));
        }
        match command.runs.as_str() {
            "home" | "here" => {}
            "" => {
                if command.is_offered() {
                    add(": runs is missing; name where the command runs: home or here".into());
                }
                if !command.args.is_empty()
                    || !command.result.is_empty()
                    || !command.errors.is_empty()
                    || !command.grant.is_empty()
                {
                    add(": args, result, errors and grant belong to a command the command layer runs; name where it runs".into());
                }
            }
            runs => add(format!(
                ": runs is {}; accepted values are home and here",
                quote(runs)
            )),
        }
        match command.effect.as_str() {
            "read" | "record" | "act" => {}
            "" => {
                if command.is_offered() {
                    add(
                        ": effect is missing; name what the command changes: read, record or act"
                            .into(),
                    );
                }
            }
            effect => add(format!(
                ": effect is {}; accepted values are read, record and act",
                quote(effect)
            )),
        }
        if !command.usage.is_empty() && command.through_layer() {
            add(
                ": usage is generated from the args of a command the command layer runs; remove it"
                    .into(),
            );
        }
        if command.map.is_some() && (!top || self.group(&command.name).is_some()) {
            add(": map belongs to the family: put it on the group, or on the command only when the command is the whole family".into());
        }
        if command.is_launch_tool()
            && (!top
                || !command.tool
                || !command.through_layer()
                || !command.is_offered()
                || command.map.is_some())
        {
            add(
                ": bots_only is for an offered command of one word with tool: true and no map"
                    .into(),
            );
        }
        if (command.tool || command.upfront) && !command.is_tool() && !command.is_launch_tool() {
            add(": tool and upfront are for an offered command".into());
        }
        if !command.returns.is_empty() && !command.is_tool() {
            add(": returns shows the result's shape in a tool's signature, so it is for an offered command".into());
        }
        if command.tool && command.upfront {
            add(": upfront lists a command in attn_do's or attn_record's description, and a command served as a tool has a description of its own".into());
        }
        if command.is_tool()
            && command.effect == Effect::RECORD
            && !names_word(&self.server.record.text, &command.tool_name())
        {
            add(format!(
                ": {} records, so {SERVER_FILE}'s record.text must name it among the commands that record",
                command.tool_name()
            ));
        }
        if command.clients_only && !(command.external && command.is_tool()) {
            add(": clients_only is for an offered command with external: true".into());
        }
        if command.hidden && command.is_offered() {
            add(": hidden is for a command that is not offered".into());
        }
        let grant = command.grant.as_str();
        let accepted = [&GATES[..], &GRANT_NAMES[..]].concat();
        if command.through_layer() {
            if grant.is_empty() {
                add(format!(
                    ": grant is missing; name the grant the command needs: {}",
                    accepted.join(", ")
                ));
            } else if !accepted.contains(&grant) {
                add(format!(
                    ": grant is {}; accepted values are {}",
                    quote(grant),
                    accepted.join(", ")
                ));
            }
        }
        for need in &command.may_need {
            if !GRANT_NAMES.contains(&need.as_str()) {
                add(format!(
                    ": may_need names {}; accepted values are {}",
                    quote(need),
                    GRANT_NAMES.join(", ")
                ));
            }
        }
        if command.runs_without_daemon && command.runs != Runs::HERE {
            add(": runs_without_daemon needs runs: here; a command that answers with no daemon runs on the caller's machine".into());
        }
        if !command.is_offered() && command.reason.trim().is_empty() {
            add(": offered is false without a reason".into());
        }
        if command.summary.trim().is_empty() {
            add(": summary is missing".into());
        }
        if command.summary.trim().contains('\n') {
            add(": summary is more than one line".into());
        }
        if command.doc.trim().is_empty() && command.through_layer() {
            add(": doc is missing".into());
        }
        if !command.receipt.is_empty()
            && (command.result.is_empty() || command.effect == Effect::READ)
        {
            add(": receipt cuts the result of a command that changes something; a read answers whole".into());
        }
        let too_deep = |path: &String| path.split('.').count() > yaml::MAX_DEPTH;
        if command.receipt.iter().any(too_deep) {
            add(format!(
                ": a receipt path nests deeper than {}",
                yaml::MAX_DEPTH
            ));
        }
    }

    fn error_problems(&self, command: &Command, add: &mut impl FnMut(String)) {
        self.error_list_problems(&command.errors, add);
    }

    fn error_list_problems(&self, errors: &[Error], add: &mut impl FnMut(String)) {
        let mut codes = HashSet::new();
        for error in errors {
            let code = quote(&error.code);
            if !ERROR_CODE_PATTERN.is_match(&error.code) {
                add(format!(
                    ": error code {code} is not a lower_snake_case name"
                ));
            } else if codes.contains(error.code.as_str()) {
                add(format!(": error {code} is listed twice"));
            } else if error.fix.trim().is_empty() {
                add(format!(": error {code} has no fix"));
            }
            for problem in self.mention_problems(&error.fix) {
                add(format!(": error {code}: {problem}"));
            }
            codes.insert(error.code.as_str());
        }
    }

    fn arg_problems(&self, command: &Command, add: &mut impl FnMut(String)) {
        let mut args = HashSet::new();
        for a in &command.args {
            let arg = format!(": arg {}", quote(&a.name));
            if !args.insert(a.name.as_str()) {
                add(format!("{arg}: defined twice"));
            }
            match self.types.get(&a.type_name) {
                None => add(format!(
                    "{arg}: type {} is not in {TYPES_FILE}",
                    quote(&a.type_name)
                )),
                Some(described) if command.upfront && described.needs_doc => add(format!(
                    ": upfront lists commands callers can invoke from their signature alone, but arg {} uses type {} which needs its doc read first",
                    quote(&a.name),
                    quote(&a.type_name)
                )),
                Some(_) => {}
            }
            if a.cli.is_empty() {
                add(format!(
                    "{arg}: cli is missing; name the mapping: pos, rest, words, a flag, --a|--b, -m+, internal or none"
                ));
            }
            let described = self.arg_type(a);
            let items = described.keyword("items").and_then(Value::as_object);
            let required = items.and_then(|items| items.get("required"));
            if a.cli == "words"
                && (described.kind() != Some("array") || required.is_none_or(Value::is_null))
            {
                add(format!(
                    "{arg}: cli words takes an array of objects whose required fields are the words of each item"
                ));
            }
            if (a.after_dashes() || !a.flag_words().is_empty()) && !a.list {
                add(format!(
                    "{arg}: cli {} takes several words, so the arg is a list",
                    quote(&a.cli)
                ));
            }
            if a.cli == "pos"
                && !a.one_of.is_empty()
                && let Some(problem) = self.shared_positional_problem(command, a)
            {
                add(format!("{arg}: {problem}"));
            }
            let waives = |other: &Arg| other.name == a.unless && other.type_name == "bool";
            if !a.unless.is_empty() && !command.args.iter().any(waives) {
                add(format!(
                    "{arg}: unless names {}, which is not a bool arg of this command",
                    quote(&a.unless)
                ));
            }
            if a.cli.contains('|') && a.values.is_empty() {
                add(format!(
                    "{arg}: cli {} maps values to flags, but the arg has no values",
                    quote(&a.cli)
                ));
            }
            if a.internal() && (a.required || a.cli_only) {
                add(format!(
                    "{arg}: cli internal on an arg that is required or cli_only; the CLI fills it alone, and a tool call leaves it out"
                ));
            }
            if a.tool_only() && (a.required || a.cli_only) {
                add(format!(
                    "{arg}: cli none on an arg that is required or cli_only; the CLI must be able to make the call without it"
                ));
            }
            if a.cli_only && a.required {
                add(format!(
                    "{arg}: cli_only on an arg that is required; a tool must be able to make the call without it"
                ));
            }
            if !a.setting.is_empty() && (a.required || command.upfront || command.tool) {
                add(format!(
                    "{arg}: setting on an arg of a command that needs it, or that is served whatever the setting says; an agent must be able to make the call without it"
                ));
            }
        }
        for example in command.examples.iter().flatten() {
            for key in example.keys().filter(|key| !args.contains(key.as_str())) {
                add(format!(
                    ": example names {}, which is not an arg",
                    quote(key)
                ));
            }
        }
    }

    fn group_problems(&self, group: &Group, add: &mut impl FnMut(String)) {
        let summary = group.summary.trim();
        if summary.is_empty() {
            add("summary is missing".into());
        } else if summary.contains('\n') {
            add("summary is more than one line; put the paragraph in doc".into());
        }
        if !group.usage.is_empty() && group.name.contains(' ') {
            add("usage is for a top-level group".into());
        }
        let n = group.doc.trim().chars().count();
        if n > MAX_GROUP_DOC_CHARS {
            add(format!(
                "doc is {n} characters, over the limit of {MAX_GROUP_DOC_CHARS}; keep group docs concise and point to a guide or reference"
            ));
        }
        let mut listed = HashSet::new();
        for section in &group.sections {
            for name in &section.commands {
                if self.command(name).is_none() {
                    add(format!(
                        "section {} names {}, which is not a command",
                        quote(&section.title),
                        quote(name)
                    ));
                }
                if !listed.insert(name.as_str()) {
                    add(format!("{} is in two sections", quote(name)));
                }
            }
        }
        if group.sections.is_empty() {
            return;
        }
        for command in self.group_commands(&group.name) {
            if !listed.contains(command.name.as_str()) {
                add(format!("{} is in no section", quote(&command.name)));
            }
        }
    }

    pub fn tools(&self, family: &str) -> Vec<&Command> {
        let mut commands = self.family_commands(family);
        commands.retain(|command| command.is_tool());
        commands
    }

    pub fn offers(&self, family: &str) -> bool {
        !self.tools(family).is_empty()
    }

    pub fn intent_map(&self, on: impl Fn(&str) -> bool) -> IntentMap {
        self.intent_map_for(on, true)
    }

    pub fn intent_map_for(&self, on: impl Fn(&str) -> bool, is_chat: bool) -> IntentMap {
        let mut intent = IntentMap::default();
        let mut lead_of = BTreeMap::new();
        for top in self.top_level() {
            let Some(family) = top.map() else {
                continue;
            };
            if (!family.setting.is_empty() && !on(&family.setting))
                || (family.chat_only && !is_chat)
            {
                continue;
            }
            let lead = family.lead.trim();
            if !lead.is_empty() {
                lead_of.insert(
                    top.name,
                    IntentLead {
                        family: top.name.to_string(),
                        setting: family.setting.clone(),
                        text: lead.to_string(),
                    },
                );
            }
            let offered = |row: &&MapRow| row.setting.is_empty() || on(&row.setting);
            let rows = family.rows.iter().filter(offered);
            intent.rows.extend(rows.map(|row| MapRow {
                family: top.name.to_string(),
                setting: match row.setting.is_empty() {
                    true => family.setting.clone(),
                    false => row.setting.clone(),
                },
                ..row.clone()
            }));
            let notes = family.notes.trim();
            if !notes.is_empty() {
                intent.notes.push(notes.to_string());
            }
        }
        let leads = self.server.leads.iter();
        intent.leads = leads
            .filter_map(|family| lead_of.get(family.as_str()).cloned())
            .collect();
        let mut opening: Vec<&str> = intent.leads.iter().map(|lead| lead.text.as_str()).collect();
        opening.push(self.server.intro.trim());
        intent.opening = opening.join(" ");
        intent
    }

    pub fn shell_line(&self, row: &MapRow) -> String {
        let tools = row.tools.iter().filter_map(|tool| self.tool_named(tool));
        let mut names: Vec<&str> = tools.map(|command| command.name.as_str()).collect();
        names.extend(row.cli_extra.iter().map(String::as_str));
        let mut line = row.line(&shell_commands(&names));
        let note = row.cli_note.trim();
        if !note.is_empty() {
            line.push_str(". ");
            line.push_str(note);
        }
        line
    }

    pub fn shell_lead(&self, lead: &IntentLead) -> String {
        static TOOL_IN_TEXT: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?:attn's )?`([a-z_]+)(\(\))?`").expect("the pattern is valid")
        });
        TOOL_IN_TEXT
            .replace_all(&lead.text, |found: &regex::Captures<'_>| {
                match self.tool_named(&found[1]) {
                    Some(command) => format!("`attn {}`", command.name),
                    None => found[0].to_string(),
                }
            })
            .into_owned()
    }

    fn tool_named(&self, name: &str) -> Option<&Command> {
        let mut commands = self.commands.iter();
        commands.find(|command| command.is_tool() && command.tool_name() == name)
    }

    pub fn instructions(&self, on: impl Fn(&str) -> bool) -> String {
        self.instructions_for(on, false)
    }

    pub fn instructions_for(&self, on: impl Fn(&str) -> bool, is_chat: bool) -> String {
        let intent = self.intent_map_for(on, is_chat);
        let mut parts = vec![intent.opening];
        let rows = intent.rows.iter().filter(|row| !row.shell_only());
        let lines: Vec<String> = rows.map(MapRow::tool_line).collect();
        if !lines.is_empty() {
            parts.push(lines.join("\n"));
        }
        parts.extend(intent.notes);
        parts.join("\n\n")
    }

    pub fn instruction_settings(&self) -> Vec<String> {
        let maps = self.top_level().into_iter().filter_map(|top| top.map());
        let keys: BTreeSet<&str> = maps
            .flat_map(|map| iter::once(&map.setting).chain(map.rows.iter().map(|row| &row.setting)))
            .map(String::as_str)
            .filter(|key| !key.is_empty())
            .collect();
        keys.into_iter().map(str::to_string).collect()
    }

    pub fn do_description(&self) -> String {
        self.script_description(&self.server.act.text, |effect| *effect == Effect::ACT)
    }

    pub fn record_description(&self) -> String {
        self.script_description(&self.server.record.text, |effect| *effect != Effect::ACT)
    }

    pub fn read_description(&self) -> String {
        self.server.read.text.trim().to_string()
    }

    fn script_description(&self, text: &str, runs: impl Fn(&Effect) -> bool) -> String {
        let mut parts = vec![text.trim().to_string()];
        let upfront = self
            .commands
            .iter()
            .filter(|c| c.upfront && runs(&c.effect));
        parts.extend(upfront.map(|command| self.signature(command)));
        parts.join("\n")
    }

    fn map_problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        for top in self.top_level() {
            let at = format!("{}: family {}: ", top.file(), quote(top.name));
            let mut add = |problem: String| problems.push(format!("{at}{problem}"));
            let tools: HashSet<String> = self
                .tools(top.name)
                .iter()
                .map(|command| command.tool_name())
                .collect();
            let Some(map) = top.map() else {
                if !tools.is_empty() {
                    add("it offers tools but has no map; add map rows that say when to reach for them, because the intent map is how an agent finds a tool".into());
                }
                continue;
            };
            if map.rows.is_empty() {
                add("map has no rows".into());
            }
            if !map.lead.trim().is_empty() && !self.server.leads.iter().any(|l| l == top.name) {
                add(format!(
                    "it has a lead that {SERVER_FILE}'s leads does not name; add the family there, in the order the leads should read"
                ));
            }
            for row in &map.rows {
                let need = quote(&row.need);
                if row.need.trim().is_empty()
                    || row.need.contains('|')
                    || row.need.trim().contains('\n')
                {
                    add("a map row's need must be one line without |".into());
                }
                if row.tools.is_empty() && row.cli_extra.is_empty() {
                    add(format!("map row {need} names no command"));
                }
                if row.cli_note.trim().contains('\n') {
                    add(format!("map row {need}: cli_note is more than one line"));
                }
                for name in &row.cli_extra {
                    let named = format!("map row {need}: cli_extra names {}", quote(name));
                    let family = self.family_commands(top.name);
                    match self.command(name) {
                        Some(command) if family.iter().any(|c| std::ptr::eq(*c, command)) => {
                            if command.hidden {
                                add(format!("{named}, which is hidden"));
                            } else if row.tools.contains(&command.tool_name()) {
                                add(format!("{named}, which tools already names"));
                            }
                        }
                        _ => add(format!("{named}, which is not a command of this family")),
                    }
                }
                for name in row.tools.iter().filter(|name| !tools.contains(*name)) {
                    add(format!(
                        "map row {need} names {}, which is not a tool of this family",
                        quote(name)
                    ));
                }
            }
        }
        problems
    }

    fn commands_using(&self, type_name: &str) -> String {
        let using = self
            .commands
            .iter()
            .filter(|command| command.args.iter().any(|a| a.type_name == type_name));
        let names: Vec<&str> = using.map(|command| command.name.as_str()).collect();
        if names.is_empty() {
            return "no command".to_string();
        }
        names.join(", ")
    }

    /// The other positional that shares a word with this one, and the prefix that decides whose the word is.
    pub fn shared_positional<'a>(
        &'a self,
        command: &'a Command,
        a: &Arg,
    ) -> Option<(&'a str, &'a str)> {
        if a.cli != "pos" || a.one_of.is_empty() {
            return None;
        }
        let prefix = literal_prefix(self.types.get(&a.type_name)?)?;
        let partner = command
            .args
            .iter()
            .find(|other| other.name != a.name && other.one_of == a.one_of && other.cli == "pos")?;
        Some((&partner.name, prefix))
    }

    fn shared_positional_problem(&self, command: &Command, a: &Arg) -> Option<&'static str> {
        let same_choice = command.args.iter().filter(|other| other.one_of == a.one_of);
        let members: Vec<&Arg> = same_choice.collect();
        let positionals = members.iter().filter(|member| member.cli == "pos").count();
        if positionals < 2 {
            return None;
        }
        let shared = members
            .iter()
            .filter(|member| self.shared_positional(command, member).is_some())
            .count();
        let fits = members.len() == 2 && positionals == 2 && shared == 1 && !a.required;
        (!fits).then_some("a positional in a one_of shares the word with one other positional: two optional pos args, and exactly one has a type whose pattern is a literal prefix such as ^s-, which decides whose the word is")
    }
}

fn names_word(text: &str, word: &str) -> bool {
    let joins = |c: char| c.is_ascii_lowercase() || c == '_';
    let mut from = 0;
    while let Some(found) = text[from..].find(word) {
        let start = from + found;
        let before = text[..start].chars().next_back();
        let after = text[start + word.len()..].chars().next();
        if !before.is_some_and(joins) && !after.is_some_and(joins) {
            return true;
        }
        from = start + text[start..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

fn shell_commands(names: &[&str]) -> String {
    fn split(name: &str) -> (&str, &str) {
        name.split_at(name.rfind(' ').map_or(0, |space| space + 1))
    }
    let mut commands = Vec::new();
    for run in names.chunk_by(|a, b| split(a).0 == split(b).0) {
        let parent = split(run[0]).0;
        let verbs: Vec<&str> = run.iter().map(|name| split(name).1).collect();
        let mut verb = verbs.join("|");
        if verbs.len() > 1 {
            verb = format!("<{verb}>");
        }
        commands.push(format!("`attn {parent}{verb}`"));
    }
    commands.join(", ")
}

fn schema_problems(schema: &Map<String, Value>, at: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for (key, value) in schema {
        let here = filepath::join(&[at, key]);
        match value {
            Value::Null => problems.push(format!(
                "schema keyword {} is null; a null keyword makes Claude Code drop every tool of the server, so give it a value or remove it",
                quote(&here)
            )),
            Value::Object(nested) => problems.extend(schema_problems(nested, &here)),
            Value::Array(items) => {
                for (i, item) in items.iter().enumerate() {
                    let Some(nested) = item.as_object() else {
                        continue;
                    };
                    if (key == "anyOf" || key == "oneOf") && nested.is_empty() {
                        problems.push(format!(
                            "schema keyword {} holds an empty object at {i}; an empty-object union makes a harness drop the server",
                            quote(&here)
                        ));
                    }
                    problems.extend(schema_problems(nested, &format!("{here}/{i}")));
                }
            }
            _ => {}
        }
    }
    problems
}

fn literal_prefix(described: &Type) -> Option<&str> {
    let pattern = described.keyword("pattern")?.as_str()?;
    let literal = pattern.strip_prefix('^')?;
    let special = r"\.+*?()[]{}|$^";
    (!literal.is_empty() && !literal.contains(|c| special.contains(c))).then_some(literal)
}
