use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;
use std::time::Duration;

use attn_foundation::launchcontract::{self, UnattendedLaunchSpec};
use attn_foundation::protocol::RefusedError;
use attn_git::git::{Identity, parse_identity};
use attn_protocol::go_values::REFUSAL_INVALID_INPUT;
use attn_rt::files::Fs;
use attn_rt::gojson::{self, from_json, to_json};
use attn_rt::golang::text::{PathError, to_lower};
use attn_rt::golang::url::Url;
use attn_rt::golang::{self, filepath, quote, zero_if_null};
use attn_rt::yaml;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::number::atoi;

mod cron;
mod definition_yaml;
mod guard;
mod machine_time_zone;
mod schedule;
mod schedule_words;
pub mod zone;

pub use guard::{GuardResult, run_guard};
pub use machine_time_zone::machine_time_zone;
pub use schedule::{
    CompiledSchedule, ScheduleError, ScheduledInput, compile_schedule, scheduled_occurrence_key,
};
pub use zone::Zone;

pub const API_VERSION: &str = "attn.dev/automations/v1alpha1";

pub type Error = Box<dyn std::error::Error + Send + Sync>;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DefinitionSpec {
    pub api_version: String,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub id: i64,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub join_queue: Option<bool>,
    pub trigger: TriggerSpec,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub member: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub bot: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<CommandSpec>,
    pub prompt: String,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub launch: LaunchSpec,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub location: LocationSpec,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TriggerSpec {
    #[serde(rename = "type")]
    pub kind: String,
    pub repositories: RepositoryFilterSpec,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule: Option<ScheduleSpec>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub guard: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub continuity: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub catch_up: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScheduleSpec {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub cron: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub at: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub time_zone: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RepositoryFilterSpec {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mode: String,
    #[serde(deserialize_with = "zero_if_null")]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub include: Vec<String>,
    #[serde(deserialize_with = "zero_if_null")]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LaunchSpec {
    pub driver: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub effort: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub advisor: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub executable: String,
}

/// Shell lines that a run carries out itself, with no agent.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CommandSpec {
    pub run: String,
    pub time_limit: String,
}

impl CommandSpec {
    pub fn limit(&self) -> Result<Duration, String> {
        let limit = golang::parse_duration(self.time_limit.trim());
        limit
            .filter(|limit| (SHORTEST_COMMAND_LIMIT..=LONGEST_COMMAND_LIMIT).contains(limit))
            .ok_or_else(|| {
                format!(
                    "command.time_limit must be a duration from 1s to 24h, such as 30m, not {}",
                    quote(&self.time_limit)
                )
            })
    }
}

pub const DEFAULT_COMMAND_LIMIT: &str = "30m";
const SHORTEST_COMMAND_LIMIT: Duration = Duration::from_secs(1);
const LONGEST_COMMAND_LIMIT: Duration = Duration::from_secs(24 * 60 * 60);

/// What a run of an automation reaches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target<'a> {
    Agent,
    Member(&'a str),
    Bot(&'a str),
    Command(&'a CommandSpec),
}

impl<'a> Target<'a> {
    fn of(member: &'a str, bot: &'a str, command: Option<&'a CommandSpec>) -> Target<'a> {
        match (command, member, bot) {
            (Some(command), _, _) => Target::Command(command),
            (None, "", "") => Target::Agent,
            (None, "", bot) => Target::Bot(bot),
            (None, member, _) => Target::Member(member),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocationSpec {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    pub repository_sources: RepositorySources,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RepositorySources {
    pub default: RepositorySource,
    #[serde(deserialize_with = "zero_if_null")]
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub overrides: BTreeMap<String, RepositorySource>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RepositorySource {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
}

pub type EffectiveLaunch = UnattendedLaunchSpec;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Snapshot {
    pub api_version: String,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub definition_revision: i64,
    pub prompt: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub member: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub bot: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<CommandSpec>,
    #[serde(skip_serializing_if = "UnattendedLaunchSpec::is_zero")]
    pub launch: EffectiveLaunch,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub location: LocationSpec,
    pub continuity: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub catch_up: String,
}

pub fn parse_definition_yaml(fs: &Fs, data: &str) -> Result<(DefinitionSpec, String), Error> {
    parse_definition_edit(fs, data, |_| None)
}

/// A folder that the saved definition of the same id names already is kept as it is, also when it is gone.
pub fn parse_definition_edit(
    fs: &Fs,
    data: &str,
    saved: impl FnOnce(i64) -> Option<DefinitionSpec>,
) -> Result<(DefinitionSpec, String), Error> {
    let parsing = |err| format!("parse definition: {err}");
    let document = yaml::parse(data).map_err(parsing)?;
    let fields = definition_yaml::top_fields(document.as_ref()).map_err(parsing)?;
    if fields.contains("enabled") {
        return Err(RefusedError::new(
            REFUSAL_INVALID_INPUT,
            "enabled is managed outside the spec; use {attn automation enable <id>} or {attn automation disable <id>}",
        )
        .into());
    }
    if fields.contains("policy") {
        return Err(
            "policy has been removed; scheduled triggers take continuity and catch_up directly"
                .into(),
        );
    }
    let document = document.ok_or_else(|| parsing("EOF".into()))?;
    let mut spec = definition_yaml::read(&document).map_err(parsing)?;
    let kept = match spec.id {
        0 => None,
        id => saved(id),
    };
    let kept = kept.map(|before| before.folders()).unwrap_or_default();
    validate(fs, &mut spec, &kept)?;
    let canonical = golang::json(&spec)?;
    Ok((spec, canonical))
}

pub fn marshal_definition_yaml(spec: &DefinitionSpec) -> String {
    definition_yaml::write(spec)
}

pub fn starter_definition() -> DefinitionSpec {
    DefinitionSpec {
        api_version: API_VERSION.into(),
        name: "My automation".into(),
        join_queue: Some(true),
        trigger: TriggerSpec {
            kind: "manual".into(),
            ..TriggerSpec::default()
        },
        prompt: "Describe what the agent should do when this automation runs.".into(),
        location: LocationSpec {
            kind: "directory".into(),
            path: "/path/to/repository".into(),
            ..LocationSpec::default()
        },
        ..DefinitionSpec::default()
    }
}

pub fn starter_template_yaml() -> String {
    marshal_definition_yaml(&starter_definition())
}

/// Also puts the definition into its canonical form.
pub fn validate_definition(fs: &Fs, spec: &mut DefinitionSpec) -> Result<(), String> {
    validate(fs, spec, &[]).map_err(|err| err.to_string())
}

const CATCH_UP_WANTED: &str = "scheduled trigger requires trigger.catch_up skip or latest";

fn catches_up(trigger: &TriggerSpec) -> bool {
    matches!(&trigger.catch_up[..], "skip" | "latest")
}

fn validate(fs: &Fs, s: &mut DefinitionSpec, kept: &[String]) -> Result<(), Error> {
    let refuse = |why: &str| Err(Error::from(why));
    if s.api_version != API_VERSION {
        return Err(format!("api_version must be {}", quote(API_VERSION)).into());
    }
    if s.id < 0 {
        return refuse("id must be a positive automation number, or omitted when creating");
    }
    if s.name.trim().is_empty() {
        return refuse("name is required");
    }
    let trigger = s.trigger.kind.clone();
    if !s.trigger.guard.is_empty() && trigger != "scheduled" {
        return Err(format!("{trigger} trigger cannot configure guard").into());
    }
    s.member = s.member.trim().into();
    s.bot = s.bot.trim().into();
    match &trigger[..] {
        "manual" => {
            if s.trigger.repositories != RepositoryFilterSpec::default() {
                return refuse("manual trigger cannot configure repositories");
            }
            if s.trigger.schedule.is_some() {
                return refuse("manual trigger cannot configure schedule");
            }
        }
        "github_review_requested" => {
            validate_repository_filter(&mut s.trigger.repositories)?;
            if s.trigger.schedule.is_some() {
                return refuse("github_review_requested trigger cannot configure schedule");
            }
        }
        "scheduled" => {
            if s.trigger.repositories != RepositoryFilterSpec::default() {
                return refuse("scheduled trigger cannot configure repositories");
            }
            let Some(schedule) = &s.trigger.schedule else {
                return refuse("scheduled trigger requires schedule");
            };
            let mut schedule = schedule.clone();
            if !s.bot.is_empty() && schedule.time_zone.is_empty() {
                let home = machine_time_zone(fs);
                let home = home.map_err(|err| {
                    ScheduleError::Invalid(format!("schedule.time_zone is required: {err}"))
                })?;
                schedule = schedule.on_home_clock(&home);
            }
            compile_schedule(fs, &schedule).map_err(ScheduleError::Invalid)?;
        }
        _ => {
            return refuse("trigger.type must be manual, github_review_requested, or scheduled");
        }
    }
    if s.command.is_some() {
        return Ok(validate_command_target(fs, s, kept)?);
    }
    if s.prompt.trim().is_empty() {
        return refuse("prompt is required");
    }
    if !s.member.is_empty() && !s.bot.is_empty() {
        return refuse("an automation messages a member or runs as a bot, not both");
    }
    if !s.bot.is_empty() {
        return Ok(validate_bot_target(s)?);
    }
    if !s.member.is_empty() {
        return Ok(validate_member_target(s)?);
    }
    s.join_queue.get_or_insert(true);
    s.launch.driver = to_lower(&s.launch.driver).trim().into();
    if s.launch.driver.is_empty() {
        return refuse("launch.driver is required");
    }
    validate_location(fs, &mut s.location, kept)?;
    match &trigger[..] {
        "github_review_requested" => {
            if s.location.kind != "repository_worktree" {
                return refuse(
                    "github_review_requested trigger requires repository_worktree location",
                );
            }
            if !s.trigger.continuity.is_empty() {
                return refuse(
                    "github_review_requested trigger does not configure trigger.continuity; it is always per_subject",
                );
            }
            if !s.trigger.catch_up.is_empty() {
                return refuse(
                    "github_review_requested trigger does not configure trigger.catch_up; it is always latest",
                );
            }
        }
        "scheduled" => {
            if s.location.kind != "directory" {
                return refuse("scheduled trigger requires directory location");
            }
            if s.trigger.continuity.is_empty() {
                s.trigger.continuity = "fresh".into();
            }
            if !matches!(&s.trigger.continuity[..], "fresh" | "singleton") {
                return refuse("scheduled trigger requires trigger.continuity fresh or singleton");
            }
            if !catches_up(&s.trigger) {
                return refuse(CATCH_UP_WANTED);
            }
        }
        _ => {
            if !s.trigger.continuity.is_empty() {
                return refuse(
                    "manual trigger does not configure trigger.continuity; it is always fresh",
                );
            }
            if !s.trigger.catch_up.is_empty() {
                return refuse("manual trigger does not configure trigger.catch_up");
            }
        }
    }
    Ok(())
}

fn validate_location(fs: &Fs, location: &mut LocationSpec, kept: &[String]) -> Result<(), String> {
    let refuse = |why: &str| Err(why.to_string());
    let sources = &mut location.repository_sources;
    match &location.kind[..] {
        "directory" => {
            canonicalize_directory(fs, &mut location.path, "location.path", kept)?;
            if !sources.default.kind.is_empty() || !sources.overrides.is_empty() {
                return refuse("directory location cannot configure repository_sources");
            }
        }
        "repository_worktree" => {
            if !location.path.trim().is_empty() {
                return refuse("repository_worktree location cannot configure path");
            }
            if sources.default.kind != "managed_cache" {
                return refuse("repository_sources.default.type must be managed_cache");
            }
            if !sources.default.path.trim().is_empty() {
                return refuse("managed_cache source cannot configure path");
            }
            let mut canonical = BTreeMap::new();
            for (identity, mut source) in std::mem::take(&mut sources.overrides) {
                let field = format!("repository_sources.overrides[{}]", quote(&identity));
                let parsed = parse_identity(&identity).map_err(|err| format!("{field}: {err}"))?;
                if source.kind != "local_clone" {
                    return Err(format!("{field}.type must be local_clone"));
                }
                canonicalize_directory(fs, &mut source.path, &format!("{field}.path"), kept)?;
                let identity = parsed.to_string();
                if canonical.contains_key(&identity) {
                    let identity = quote(&identity);
                    return Err(format!("duplicate repository override {identity}"));
                }
                canonical.insert(identity, source);
            }
            sources.overrides = canonical;
        }
        _ => return refuse("location.type must be directory or repository_worktree"),
    }
    Ok(())
}

fn validate_command_target(fs: &Fs, s: &mut DefinitionSpec, kept: &[String]) -> Result<(), String> {
    let refuse = |why: &str| Err(why.to_string());
    if !s.member.is_empty() || !s.bot.is_empty() {
        return refuse(
            "an automation runs a command or reaches a member or a bot, not both; leave out member and bot",
        );
    }
    if !s.prompt.trim().is_empty() {
        return refuse(
            "an automation that runs a command starts no agent, so it cannot configure prompt",
        );
    }
    if s.launch != LaunchSpec::default() {
        return refuse(
            "an automation that runs a command starts no agent, so it cannot configure launch",
        );
    }
    if s.join_queue.is_some() {
        return refuse(
            "an automation that runs a command starts no session, so it cannot configure join_queue",
        );
    }
    if s.trigger.kind != "manual" && s.trigger.kind != "scheduled" {
        return Err(format!(
            "an automation that runs a command takes a manual or scheduled trigger, not {}",
            s.trigger.kind
        ));
    }
    if !s.trigger.continuity.is_empty() {
        return refuse(
            "an automation that runs a command does not configure trigger.continuity; every run is fresh",
        );
    }
    if s.trigger.kind == "scheduled" && !catches_up(&s.trigger) {
        return refuse(CATCH_UP_WANTED);
    }
    if s.trigger.kind == "manual" && !s.trigger.catch_up.is_empty() {
        return refuse("manual trigger does not configure trigger.catch_up");
    }
    if s.location.kind != "directory" {
        return refuse(
            "an automation that runs a command requires a directory location, the folder it runs in",
        );
    }
    validate_location(fs, &mut s.location, kept)?;
    let command = s.command.get_or_insert_default();
    if command.run.trim().is_empty() {
        return refuse("command.run is required");
    }
    if command.run.contains('\0') {
        return refuse("command.run cannot hold a NUL character");
    }
    command.time_limit = match command.time_limit.trim() {
        "" => DEFAULT_COMMAND_LIMIT.into(),
        limit => limit.into(),
    };
    command.limit().map(|_| ())
}

fn validate_member_target(s: &DefinitionSpec) -> Result<(), String> {
    let refuse = |why: &str| Err(why.to_string());
    if s.join_queue.is_some() {
        return refuse(
            "an automation that messages a member starts no session, so it cannot configure join_queue",
        );
    }
    if s.trigger.kind != "manual" && s.trigger.kind != "scheduled" {
        return Err(format!(
            "an automation that messages a member takes a manual or scheduled trigger, not {}",
            s.trigger.kind
        ));
    }
    if !s.trigger.guard.is_empty() {
        return refuse("an automation that messages a member cannot configure trigger.guard yet");
    }
    if s.launch != LaunchSpec::default() {
        return refuse(
            "an automation that messages a member starts no agent, so it cannot configure launch; the member's own settings apply",
        );
    }
    if s.location != LocationSpec::default() {
        return refuse(
            "an automation that messages a member cannot configure location; the member works in its own folder",
        );
    }
    if !s.trigger.continuity.is_empty() {
        return refuse(
            "an automation that messages a member does not configure trigger.continuity; every run goes to the member",
        );
    }
    if s.trigger.kind == "scheduled" && !catches_up(&s.trigger) {
        return refuse(CATCH_UP_WANTED);
    }
    if s.trigger.kind == "manual" && !s.trigger.catch_up.is_empty() {
        return refuse("manual trigger does not configure trigger.catch_up");
    }
    Ok(())
}

fn validate_bot_target(s: &mut DefinitionSpec) -> Result<(), String> {
    let refuse = |why: &str| Err(why.to_string());
    if s.join_queue.is_some() {
        return refuse(
            "an automation that runs as a bot answers in the bot's chat, so it cannot configure join_queue",
        );
    }
    if s.trigger.kind != "scheduled" {
        return Err(format!(
            "an automation that runs as a bot takes a scheduled trigger, not {}",
            s.trigger.kind
        ));
    }
    if !s.trigger.guard.is_empty() {
        return refuse("an automation that runs as a bot cannot configure trigger.guard");
    }
    if s.launch != LaunchSpec::default() {
        return refuse(
            "an automation that runs as a bot cannot configure launch; the bot chat's harness, model and effort apply",
        );
    }
    if s.location != LocationSpec::default() {
        return refuse(
            "an automation that runs as a bot cannot configure location; the bot works in its bot folder",
        );
    }
    if !s.trigger.continuity.is_empty() {
        return refuse(
            "an automation that runs as a bot does not configure trigger.continuity; every run goes to its routine chat",
        );
    }
    if s.trigger.catch_up.is_empty() {
        s.trigger.catch_up = "latest".into();
    }
    if !catches_up(&s.trigger) {
        return refuse(CATCH_UP_WANTED);
    }
    Ok(())
}

impl DefinitionSpec {
    fn folders(self) -> Vec<String> {
        let overrides = self.location.repository_sources.overrides;
        let overrides = overrides.into_values().map(|source| source.path);
        [self.location.path].into_iter().chain(overrides).collect()
    }

    pub fn runs_in_automations_queue(&self) -> bool {
        self.join_queue == Some(false)
    }

    pub fn target(&self) -> Target<'_> {
        Target::of(&self.member, &self.bot, self.command.as_ref())
    }

    pub fn starts_agent(&self) -> bool {
        self.target() == Target::Agent
    }
}

/// The continuity and the catch-up.
pub fn resolved_trigger_policy(spec: &DefinitionSpec) -> (&str, &str) {
    match &spec.trigger.kind[..] {
        "github_review_requested" => ("per_subject", "latest"),
        "scheduled" => {
            let continuity = match &spec.trigger.continuity[..] {
                "" => "fresh",
                continuity => continuity,
            };
            (continuity, &spec.trigger.catch_up)
        }
        _ => ("fresh", ""),
    }
}

fn validate_repository_filter(filter: &mut RepositoryFilterSpec) -> Result<(), String> {
    if filter.mode.is_empty() {
        filter.mode = "all_accessible".into();
    }
    if filter.mode != "all_accessible" {
        return Err("trigger.repositories.mode must be all_accessible".into());
    }
    let canonicalize = |field: &str, values: &mut Vec<String>| {
        let mut seen = HashSet::new();
        for value in values {
            let field = format!("trigger.repositories.{field} entry");
            let parsed = parse_identity(value);
            let parsed = parsed.map_err(|err| format!("{field} {}: {err}", quote(value)))?;
            *value = parsed.to_string();
            if !seen.insert(value.clone()) {
                return Err(format!("duplicate {field} {}", quote(value)));
            }
        }
        Ok(())
    };
    canonicalize("include", &mut filter.include)?;
    canonicalize("exclude", &mut filter.exclude)?;
    let mut included = filter.include.iter();
    match included.find(|identity| filter.exclude.contains(identity)) {
        Some(identity) => Err(format!(
            "repository {} cannot be both included and excluded",
            quote(identity)
        )),
        None => Ok(()),
    }
}

impl RepositoryFilterSpec {
    pub fn matches(&self, identity: &str) -> bool {
        let Ok(parsed) = parse_identity(identity) else {
            return false;
        };
        let canonical = parsed.to_string();
        !self.exclude.contains(&canonical)
            && (self.include.is_empty() || self.include.contains(&canonical))
    }
}

fn canonicalize_directory(
    fs: &Fs,
    path: &mut String,
    field: &str,
    kept: &[String],
) -> Result<(), String> {
    if !filepath::is_abs(path) {
        return Err(format!("{field} must be absolute"));
    }
    if kept.contains(path) {
        return Ok(());
    }
    let info = fs.metadata(&path);
    let info = info.map_err(|err| format!("{field}: {}", PathError::new("stat", path, err)))?;
    if !info.is_dir() {
        return Err(format!("{field} must be a directory"));
    }
    *path =
        filepath::eval_symlinks(fs, path).map_err(|err| format!("canonicalize {field}: {err}"))?;
    Ok(())
}

from_json! {
    #[derive(Clone, PartialEq, Serialize)]
    #[serde(deny_unknown_fields)]
    pub struct PullRequestInput {
        pub provider: String,
        pub host: String,
        pub owner: String,
        pub repository: String,
        pub number: i64,
        pub url: String,
        #[serde(skip_serializing_if = "gojson::is_default")]
        pub title: String,
        #[serde(skip_serializing_if = "gojson::is_default")]
        pub body: String,
        #[serde(skip_serializing_if = "gojson::is_default")]
        pub author: String,
        pub draft: bool,
        pub state: String,
        pub head_sha: String,
        #[serde(skip_serializing_if = "gojson::is_default")]
        pub head_ref: String,
        #[serde(skip_serializing_if = "gojson::is_default")]
        pub head_repository: String,
        #[serde(skip_serializing_if = "gojson::is_default")]
        pub base_sha: String,
        #[serde(skip_serializing_if = "gojson::is_default")]
        pub base_ref: String,
    }
}
to_json!(PullRequestInput);

static FULL_SHA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("^[0-9a-fA-F]{40}$").expect("a fixed pattern"));

pub fn parse_pull_request_input(raw: &str) -> Result<PullRequestInput, String> {
    let mut read = serde_json::Deserializer::from_str(raw).into_iter::<PullRequestInput>();
    let input = read
        .next()
        .unwrap_or_else(|| Err(serde::de::Error::custom("EOF")));
    let mut input = input.map_err(|err| format!("parse pull request input: {err}"))?;
    if !raw[read.byte_offset()..]
        .trim_matches([' ', '\t', '\r', '\n'])
        .is_empty()
    {
        return Err("parse pull request input: expected one JSON object".into());
    }
    if input.provider != "github" {
        return Err("pull request input provider must be github".into());
    }
    let identity = format!("{}/{}/{}", input.host, input.owner, input.repository);
    let identity =
        parse_identity(&identity).map_err(|err| format!("pull request repository: {err}"))?;
    if input.number <= 0 {
        return Err("pull request number must be positive".into());
    }
    if input.url.trim().is_empty() {
        return Err("pull request url is required".into());
    }
    if parse_pull_request_url(&input.url)? != (identity.clone(), input.number) {
        return Err("pull request url does not match repository identity and number".into());
    }
    if !FULL_SHA.is_match(&input.head_sha) {
        return Err("pull request head_sha must be a full commit SHA".into());
    }
    input.head_sha.make_ascii_lowercase();
    (input.host, input.owner, input.repository) = (identity.host, identity.owner, identity.name);
    Ok(input)
}

impl PullRequestInput {
    pub fn repository_identity(&self) -> String {
        format!("{}/{}/{}", self.host, self.owner, self.repository)
    }

    pub fn subject_key(&self) -> String {
        format!("{}#{}", self.repository_identity(), self.number)
    }
}

pub fn parse_pull_request_url(raw: &str) -> Result<(Identity, i64), String> {
    let parsed = Url::parse(raw.trim()).map_err(|err| format!("parse pull request url: {err}"))?;
    let host = parsed.host_text();
    let (name, port) = match host.rsplit_once(':') {
        Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => (name, port),
        _ => (&host[..], ""),
    };
    if parsed.scheme != "https"
        || parsed.user.is_some()
        || !parsed.raw_query.is_empty()
        || !parsed.fragment.is_empty()
        || name.is_empty()
        || !port.is_empty()
    {
        return Err("pull request url must be an https repository pull URL".into());
    }
    let path = parsed.escaped_path();
    let parts: Vec<&str> = path.trim().trim_matches('/').split('/').collect();
    let [owner, repository, "pull", number] = parts[..] else {
        return Err("pull request url path must be /owner/repository/pull/number".into());
    };
    if parts
        .iter()
        .any(|part| part.contains('%') || part.trim().is_empty())
    {
        return Err("pull request url contains an invalid path component".into());
    }
    let number = match atoi(number) {
        Ok(number) if number > 0 => number,
        _ => return Err("pull request url number must be positive".into()),
    };
    let identity = parse_identity(&format!("{name}/{owner}/{repository}"));
    Ok((identity.map_err(|err| err.to_string())?, number))
}

pub fn effective(spec: &DefinitionSpec, revision: i64) -> Result<Snapshot, String> {
    let (continuity, catch_up) = resolved_trigger_policy(spec);
    let mut snapshot = Snapshot {
        api_version: API_VERSION.into(),
        definition_revision: revision,
        prompt: spec.prompt.clone(),
        continuity: continuity.into(),
        catch_up: catch_up.into(),
        ..Snapshot::default()
    };
    match spec.target() {
        Target::Agent => {}
        Target::Member(_) | Target::Bot(_) => {
            snapshot.member = spec.member.clone();
            snapshot.bot = spec.bot.clone();
            return Ok(snapshot);
        }
        Target::Command(command) => {
            snapshot.command = Some(command.clone());
            snapshot.location = spec.location.clone();
            return Ok(snapshot);
        }
    }
    let asked = spec.launch.clone();
    snapshot.launch = EffectiveLaunch {
        agent: asked.driver,
        model: asked.model,
        effort: asked.effort,
        advisor: asked.advisor,
        executable: asked.executable,
        approval_product_mode: launchcontract::APPROVAL_AUTO.into(),
        approval_driver_mode: launchcontract::APPROVAL_AUTO.into(),
        directory_trust: launchcontract::TRUST_CONFIGURED_DIRECTORY.into(),
        recovery: launchcontract::RECOVERY_ADOPT_OR_RESTART_FRESH.into(),
    };
    snapshot.launch.validate()?;
    snapshot.location = spec.location.clone();
    Ok(snapshot)
}

impl Snapshot {
    pub fn target(&self) -> Target<'_> {
        Target::of(&self.member, &self.bot, self.command.as_ref())
    }

    pub fn starts_agent(&self) -> bool {
        self.target() == Target::Agent
    }

    pub fn on_demand(self) -> Snapshot {
        Snapshot {
            continuity: "fresh".into(),
            catch_up: String::new(),
            ..self
        }
    }

    pub fn continuation_contract(&self) -> ContinuationContract {
        ContinuationContract::new(&self.prompt, &self.launch, &self.location)
    }
}

/// What has to stay the same for a run to go on in the session of the run before it.
#[derive(Clone, Debug, PartialEq)]
pub struct ContinuationContract {
    prompt: String,
    launch: EffectiveLaunch,
    location: LocationSpec,
}

impl ContinuationContract {
    pub fn new(
        prompt: &str,
        launch: &EffectiveLaunch,
        location: &LocationSpec,
    ) -> ContinuationContract {
        let mut launch = launch.clone();
        if launch.approval_driver_mode == launchcontract::APPROVAL_AUTO_REVIEW {
            launch.approval_driver_mode = launchcontract::APPROVAL_AUTO.into();
        }
        ContinuationContract {
            prompt: prompt.into(),
            launch,
            location: location.clone(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeliveryIds {
    pub seed_id: String,
    pub session_id: String,
    pub profile_id: String,
}

#[derive(Clone, Debug, Default)]
pub struct WorkRequest {
    pub run_id: String,
    pub subject_key: String,
    pub continuity_key: String,
    pub provider: String,
    pub definition_id: i64,
    pub prompt: String,
    pub member: String,
    pub bot: String,
    pub command: Option<CommandSpec>,
    pub context: Option<Box<RawValue>>,
    pub launch: EffectiveLaunch,
    pub location: LocationSpec,
    pub ids: DeliveryIds,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PreparedLocation {
    pub directory: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub revision: String,
    pub resolved: Option<Box<RawValue>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResolvedLocation {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub repository: String,
    pub configured_source: RepositorySource,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub main_repository: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub worktree: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub revision: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub provider_ref: String,
}

#[derive(Clone, Debug, Default)]
pub struct DeliveryResult {
    pub seed_id: String,
    pub session_id: String,
    pub profile_id: String,
    pub directory: String,
    pub revision: String,
    pub mode: String,
    pub resolved: Option<Box<RawValue>>,
}
