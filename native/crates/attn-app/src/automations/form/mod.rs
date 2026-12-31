pub(crate) mod model;
mod view;

use std::collections::BTreeMap;
use std::sync::OnceLock;

use attn_protocol::{
    AutomationApplyMessage, AutomationApplyResultMessage, AutomationDefinitionGetMessage,
    AutomationDefinitionResultMessage, AutomationDeleteMessage, AutomationSchedulePreviewMessage,
    AutomationSchedulePreviewResultMessage, AutomationSetEnabledMessage, LaunchDesktopSetting,
};
use attn_ui::system::LongText;
use icu_time::TimeZone;
use icu_time::zone::iana::IanaParserExtended;
use rune::{TextEdit, Tx};

use super::DRAWER;
use super::schedule::{self, Friendly, Tab};
use crate::State;
use crate::calendar;
use crate::requests::Answer;
use model::{CatchUp, Continuity, Field, Location, Override, Runs, Trigger, Values};

pub(crate) use view::{long_date, overlay, view};

pub(crate) const KEY: &str = "automations.form";
const REVISION_CONFLICT: &str = "revision_conflict";
const ONCE_TIME: (u32, u32) = (9, 0);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Load {
    Loading,
    Ready,
    Failed(String),
}

#[derive(Default)]
pub(crate) struct Preview {
    asked: Option<PreviewOf>,
    pub(crate) times: Vec<String>,
    pub(crate) error: Option<String>,
    pub(crate) refused: bool,
    pub(crate) at_ms: i64,
}

#[derive(Clone, PartialEq, Eq)]
struct PreviewOf {
    cron: String,
    at: Option<String>,
    time_zone: String,
}

pub(crate) struct Form {
    pub(crate) id: Option<i64>,
    pub(crate) load: Load,
    pub(crate) revision: i64,
    pub(crate) enabled: Option<bool>,
    pub(crate) join_queue: Option<bool>,
    pub(crate) profile: String,
    pub(crate) launch_desktop: Option<LaunchDesktopSetting>,
    pub(crate) yaml: String,

    pub(crate) runs: Runs,
    pub(crate) command: LongText,
    pub(crate) time_limit: TextEdit,
    pub(crate) trigger: Trigger,
    pub(crate) continuity: Continuity,
    pub(crate) catch_up: CatchUp,
    pub(crate) location: Location,
    pub(crate) agent: String,
    pub(crate) model: String,
    pub(crate) effort: String,
    pub(crate) advisor: String,
    pub(crate) name: TextEdit,
    pub(crate) prompt: LongText,
    pub(crate) directory: TextEdit,
    pub(crate) guard: TextEdit,
    pub(crate) cron: TextEdit,
    pub(crate) time_zone: TextEdit,
    pub(crate) executable: TextEdit,
    pub(crate) include: Vec<String>,
    pub(crate) exclude: Vec<String>,
    pub(crate) include_draft: TextEdit,
    pub(crate) exclude_draft: TextEdit,
    pub(crate) overrides: Vec<(TextEdit, TextEdit)>,

    pub(crate) errors: BTreeMap<Field, String>,
    pub(crate) saving: bool,
    pub(crate) save_error: Option<String>,
    pub(crate) stale: bool,
    pub(crate) delete_armed: bool,
    pub(crate) advanced: bool,
    pub(crate) definition_shown: bool,
    pub(crate) copied: bool,
    pub(crate) cron_tab: bool,
    pub(crate) once: bool,
    pub(crate) once_date: TextEdit,
    pub(crate) once_time: (u32, u32),
    pub(crate) replaced: Option<String>,
    pub(crate) preview: Preview,
    pub(crate) open_select: Option<String>,
    pub(crate) zone_suggestions: ZoneSuggestions,
    focused: Option<String>,
    placed: Option<String>,
    opening: u64,
    reading: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ZoneSuggestions {
    #[default]
    Hidden,
    Shown {
        active: Option<usize>,
    },
}

pub(crate) fn field_key(field: Field) -> String {
    match field {
        Field::Name => format!("{KEY}.name"),
        Field::Prompt => format!("{KEY}.prompt"),
        Field::Command => format!("{KEY}.command"),
        Field::TimeLimit => format!("{KEY}.time-limit"),
        Field::DirectoryPath => format!("{KEY}.directory"),
        Field::CatchUp => format!("{KEY}.catchup-latest"),
        Field::Agent => format!("{KEY}.runs-as"),
        Field::Include(_) => format!("{KEY}.repositories-include"),
        Field::Exclude(_) => format!("{KEY}.repositories-exclude"),
        Field::OverrideRepository(i) => format!("{KEY}.override-repository.{i}"),
        Field::OverridePath(i) => format!("{KEY}.override-path.{i}"),
    }
}

fn field_of_key(key: &str) -> Option<fn(&Field) -> bool> {
    let rest = key.strip_prefix(KEY)?.strip_prefix('.')?;
    let (name, index) = match rest.split_once('.') {
        Some((name, i)) => (name, i.parse::<usize>().ok()),
        None => (rest, None),
    };
    let check: fn(&Field) -> bool = match (name, index) {
        ("name", None) => |f| *f == Field::Name,
        ("prompt", None) => |f| *f == Field::Prompt,
        ("command", None) => |f| *f == Field::Command,
        ("time-limit", None) => |f| *f == Field::TimeLimit,
        ("directory", None) => |f| *f == Field::DirectoryPath,
        ("repositories-include", None) => |f| matches!(f, Field::Include(_)),
        ("repositories-exclude", None) => |f| matches!(f, Field::Exclude(_) | Field::Include(_)),
        ("override-repository", Some(_)) | ("override-path", Some(_)) => {
            |f| matches!(f, Field::OverrideRepository(_) | Field::OverridePath(_))
        }
        _ => return None,
    };
    Some(check)
}

pub(crate) fn local_zone() -> String {
    let named = std::env::var("TZ").ok().map(|tz| {
        let tz = tz.strip_prefix(':').unwrap_or(&tz);
        tz.split_once("zoneinfo/")
            .map_or(tz, |(_, name)| name)
            .to_owned()
    });
    let linked = || {
        let target = std::fs::read_link("/etc/localtime").ok()?;
        let target = target.to_string_lossy();
        Some(target.split_once("zoneinfo/")?.1.to_owned())
    };
    named
        .as_deref()
        .and_then(canonical_zone)
        .or_else(|| linked().as_deref().and_then(canonical_zone))
        .unwrap_or("UTC")
        .to_owned()
}

fn canonical_zone(name: &str) -> Option<&'static str> {
    let name = name.to_lowercase();
    zones()
        .iter()
        .find(|(_, names)| names.contains(&name))
        .map(|(zone, _)| zone.as_str())
}

fn zones() -> &'static [(String, Vec<String>)] {
    static ZONES: OnceLock<Vec<(String, Vec<String>)>> = OnceLock::new();
    ZONES.get_or_init(|| {
        let mut zones: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for zone in IanaParserExtended::new().iter_all() {
            if zone.time_zone == TimeZone::UNKNOWN {
                continue;
            }
            let canonical = match zone.canonical {
                "Etc/UTC" => "UTC",
                canonical => canonical,
            };
            zones
                .entry(canonical.to_owned())
                .or_insert_with(|| vec![canonical.to_lowercase()])
                .push(zone.normalized.to_lowercase());
        }
        let utc = zones.remove_entry("UTC");
        utc.into_iter().chain(zones).collect()
    })
}

pub(crate) fn zones_matching(typed: &str) -> Vec<&'static str> {
    let typed = typed.trim().to_lowercase();
    if typed.is_empty() {
        return Vec::new();
    }
    zones()
        .iter()
        .filter(|(_, names)| names.iter().any(|name| name.contains(&typed)))
        .map(|(zone, _)| zone.as_str())
        .collect()
}

pub(crate) fn choose_zone(state: &mut State, zone: &str, tx: &mut Tx) {
    if let Some(f) = form_mut(state) {
        f.time_zone.replace_text(zone);
        f.zone_suggestions = ZoneSuggestions::Hidden;
    }
    sync_overlay(state);
    follow_preview(state, tx);
}

impl Form {
    fn new(id: Option<i64>, profile: String, opening: u64) -> Form {
        let mut form = Form {
            id,
            load: if id.is_some() {
                Load::Loading
            } else {
                Load::Ready
            },
            revision: 0,
            enabled: None,
            join_queue: None,
            profile,
            launch_desktop: None,
            yaml: String::new(),
            runs: Runs::Agent,
            command: LongText::default(),
            time_limit: TextEdit::default(),
            trigger: Trigger::Manual,
            continuity: Continuity::Fresh,
            catch_up: CatchUp::Latest,
            location: Location::Directory,
            agent: String::new(),
            model: String::new(),
            effort: String::new(),
            advisor: String::new(),
            name: TextEdit::default(),
            prompt: LongText::default(),
            directory: TextEdit::default(),
            guard: TextEdit::default(),
            cron: TextEdit::default(),
            time_zone: TextEdit::default(),
            executable: TextEdit::default(),
            include: Vec::new(),
            exclude: Vec::new(),
            include_draft: TextEdit::default(),
            exclude_draft: TextEdit::default(),
            overrides: Vec::new(),
            errors: BTreeMap::new(),
            saving: false,
            save_error: None,
            stale: false,
            delete_armed: false,
            advanced: false,
            definition_shown: false,
            copied: false,
            cron_tab: false,
            once: false,
            once_date: TextEdit::default(),
            once_time: ONCE_TIME,
            replaced: None,
            preview: Preview::default(),
            open_select: None,
            zone_suggestions: ZoneSuggestions::Hidden,
            focused: None,
            placed: None,
            opening,
            reading: 0,
        };
        form.reset(Values::new(&local_zone()));
        form
    }

    fn reset(&mut self, values: Values) {
        self.join_queue = values.join_queue;
        self.runs = values.runs;
        self.command = LongText::new(values.command);
        self.time_limit = TextEdit::new(values.time_limit);
        self.trigger = values.trigger;
        self.continuity = values.continuity;
        self.catch_up = values.catch_up;
        self.location = values.location;
        self.agent = values.agent;
        self.model = values.model;
        self.effort = values.effort;
        self.advisor = values.advisor;
        self.name = TextEdit::new(values.name);
        self.prompt = LongText::new(values.prompt);
        self.directory = TextEdit::new(values.directory);
        self.guard = TextEdit::new(values.guard);
        self.cron = TextEdit::new(values.cron);
        self.time_zone = TextEdit::new(values.time_zone);
        self.executable = TextEdit::new(values.executable);
        self.include = values.include;
        self.exclude = values.exclude;
        self.overrides = values
            .overrides
            .into_iter()
            .map(|o| (TextEdit::new(o.repository), TextEdit::new(o.path)))
            .collect();
        self.errors.clear();
        self.cron_tab = false;
        self.once = values.at.is_some();
        let (date, time) = values
            .at
            .as_deref()
            .and_then(|at| at.split_once('T'))
            .unwrap_or_default();
        self.once_date = TextEdit::new(date);
        self.once_time = time
            .split_once(':')
            .and_then(|(hour, minute)| Some((hour.parse().ok()?, minute.parse().ok()?)))
            .unwrap_or(ONCE_TIME);
        self.replaced = None;
    }

    fn at(&self) -> Option<String> {
        let (hour, minute) = self.once_time;
        self.once
            .then(|| format!("{}T{hour:02}:{minute:02}", self.once_date.text.trim()))
    }

    pub(crate) fn values(&self) -> Values {
        Values {
            name: self.name.text.clone(),
            id: self.id.unwrap_or(0),
            join_queue: self.join_queue,
            runs: self.runs,
            command: self.command.text.clone(),
            time_limit: self.time_limit.text.clone(),
            trigger: self.trigger,
            cron: self.cron.text.clone(),
            at: self.at(),
            time_zone: self.time_zone.text.clone(),
            guard: self.guard.text.clone(),
            continuity: self.continuity,
            catch_up: self.catch_up,
            include: self.include.clone(),
            exclude: self.exclude.clone(),
            agent: self.agent.clone(),
            model: self.model.clone(),
            effort: self.effort.clone(),
            advisor: self.advisor.clone(),
            executable: self.executable.text.clone(),
            location: self.location,
            directory: self.directory.text.clone(),
            overrides: self
                .overrides
                .iter()
                .map(|(r, p)| Override {
                    repository: r.text.clone(),
                    path: p.text.clone(),
                })
                .collect(),
            prompt: self.prompt.text.clone(),
        }
    }

    pub(crate) fn check(&mut self, which: impl Fn(&Field) -> bool) {
        let all = model::validate(&self.values());
        self.errors.retain(|f, _| !which(f));
        self.errors
            .extend(all.into_iter().filter(|(f, _)| which(f)));
    }

    pub(crate) fn edited(&mut self, which: impl Fn(&Field) -> bool) {
        self.placed = None;
        if self.errors.keys().any(&which) {
            self.check(which);
        }
    }

    pub(crate) fn mode(&self) -> &'static str {
        if self.id.is_some() { "edit" } else { "create" }
    }

    pub(crate) fn schedule(&self) -> (Tab, Option<Friendly>) {
        if self.once {
            return (Tab::Once, None);
        }
        let friendly = schedule::friendly(&self.cron.text);
        let tab = match &friendly {
            Some(f) if !self.cron_tab => f.tab(),
            _ => Tab::Cron,
        };
        (tab, friendly)
    }

    pub(crate) fn save_blocked(&self) -> bool {
        self.saving || (self.trigger == Trigger::Scheduled && self.preview.refused)
    }

    pub(crate) fn automation_state(
        &self,
        harnesses: &[attn_protocol::Harness],
    ) -> serde_json::Value {
        let values = self.values();
        let takes = takes(harnesses, &values.agent);
        serde_json::json!({
            "present": true,
            "mode": self.mode(),
            "definitionId": self.id,
            "revision": self.revision,
            "status": match &self.load {
                Load::Loading => "loading",
                Load::Ready => "ready",
                Load::Failed(_) => "load-error",
            },
            "loadError": match &self.load { Load::Failed(e) => e.as_str(), _ => "" },
            "spec": model::spec(&values, &takes),
            "errors": self.errors.iter().map(|(f, m)| (f.path(), m.clone())).collect::<BTreeMap<_, _>>(),
            "saving": self.saving,
            "saveBlocked": self.save_blocked(),
            "saveError": self.save_error.clone().unwrap_or_default(),
            "stale": self.stale,
            "enabled": self.enabled,
            "deleteArmed": self.delete_armed,
            "scheduleTab": Tab::ALL.iter().find(|(t, ..)| *t == self.schedule().0).map(|(_, id, _)| *id),
            "replaced": self.replaced,
            "preview": {"times": self.preview.times, "error": self.preview.error},
        })
    }
}

pub(super) fn sync_overlay(state: &mut State) {
    let open = form(state).is_some_and(|f| {
        matches!(f.zone_suggestions, ZoneSuggestions::Shown { .. }) || f.open_select.is_some()
    });
    if open {
        state.window.push_overlay(
            crate::focus::Overlay::AutomationForm,
            crate::focus::FocusReturn::None,
        );
    } else {
        state
            .window
            .leave_overlay(crate::focus::Overlay::AutomationForm);
    }
}

pub(crate) fn form(state: &State) -> Option<&Form> {
    state.window.automations.form.as_ref()
}

pub(crate) fn form_mut(state: &mut State) -> Option<&mut Form> {
    state.window.automations.form.as_mut()
}

fn opened_as(state: &mut State, opening: u64) -> Option<&mut Form> {
    form_mut(state).filter(|f| f.opening == opening)
}

fn takes(harnesses: &[attn_protocol::Harness], agent: &str) -> attn_protocol::HarnessOptions {
    crate::harness::catalog::options(harnesses, agent)
        .cloned()
        .unwrap_or_default()
}

pub(crate) fn open(state: &mut State, definition: Option<i64>, tx: &mut Tx) {
    let profile = state.facts.profiles.selected.clone();
    let opening = state.window.automations.issue();
    state.window.automations.form = Some(Form::new(definition, profile, opening));
    state.window.profile.automations.pull_request = None;
    match definition {
        Some(id) => read(state, id, false, tx),
        None => place_keyboard(state, tx),
    }
}

fn place_keyboard(state: &mut State, tx: &mut Tx) {
    if let Some(f) = form_mut(state) {
        f.placed = Some(field_key(Field::Name));
    }
    tx.focus_and_reveal(field_key(Field::Name), false);
}

fn read(state: &mut State, id: i64, reload: bool, tx: &mut Tx) {
    let automations = &mut state.window.automations;
    let reading = automations.issue();
    let Some(f) = automations.form.as_mut() else {
        return;
    };
    f.reading = reading;
    state.ask(
        |request_id| AutomationDefinitionGetMessage {
            request_id: Some(request_id),
            definition_id: id,
            ..AutomationDefinitionGetMessage::new()
        },
        move |state, answer, tx: &mut Tx| {
            let Some(f) = form_mut(state).filter(|f| f.reading == reading) else {
                return;
            };
            let read = answer.outcome().and_then(|reply| {
                let result = reply
                    .parse::<AutomationDefinitionResultMessage>()
                    .ok_or("Failed to load automation definition")?;
                let values = model::values_of(
                    result.spec_json.as_deref().unwrap_or_default(),
                    &local_zone(),
                )?;
                Ok((result, values))
            });
            match (read, reload) {
                (Ok((result, values)), _) => {
                    f.reset(values);
                    f.yaml = result.spec_yaml.unwrap_or_default();
                    if let Some(d) = result.definition {
                        f.id = Some(d.id);
                        f.revision = d.revision;
                        f.launch_desktop = d.launch_desktop;
                        f.profile = d.profile_id.into_inner();
                        f.enabled = Some(d.enabled);
                    }
                    f.load = Load::Ready;
                    f.save_error = None;
                    f.stale = false;
                    if !reload {
                        place_keyboard(state, tx);
                    }
                }
                (Err(why), false) => f.load = Load::Failed(why),
                (Err(why), true) => {
                    f.stale = false;
                    f.save_error = Some(why);
                }
            }
        },
        tx,
    );
}

pub(crate) fn reload(state: &mut State, tx: &mut Tx) {
    if let Some(id) = form(state).and_then(|f| f.id) {
        read(state, id, true, tx);
    }
}

pub(crate) fn choose_desktop(
    state: &mut State,
    _item_id: &str,
    desktop: LaunchDesktopSetting,
    _tx: &mut Tx,
) {
    if let Some(f) = form_mut(state) {
        f.launch_desktop = Some(desktop);
    }
}

pub(crate) fn close(state: &mut State, tx: &mut Tx) {
    if state.window.automations.form.take().is_some() {
        state
            .window
            .leave_overlay(crate::focus::Overlay::AutomationForm);
        crate::settings::close_route_picker(state, tx);
        tx.focus_and_reveal(DRAWER, false);
    }
}

pub(crate) fn save(state: &mut State, tx: &mut Tx) {
    let Some(f) = form_mut(state) else { return };
    if f.load != Load::Ready || f.save_blocked() {
        return;
    }
    f.check(|_| true);
    if let Some(first) = f.errors.keys().next().copied() {
        f.advanced |= matches!(
            first,
            Field::OverrideRepository(_) | Field::OverridePath(_) | Field::CatchUp
        );
        tx.focus_and_reveal(field_key(first), true);
        return;
    }
    f.saving = true;
    f.save_error = None;
    f.stale = false;
    let values = f.values();
    let (expected_id, expected_revision) = (f.id.unwrap_or(0), f.revision);
    let launch_desktop = f
        .launch_desktop
        .clone()
        .filter(|_| values.runs == Runs::Agent);
    let profile = Some(f.profile.clone()).filter(|p| !p.is_empty());
    let opening = f.opening;
    let spec = model::spec(&values, &takes(&state.facts.harnesses, &values.agent)).to_string();
    state.ask(
        |request_id| AutomationApplyMessage {
            request_id: Some(request_id),
            definition_yaml: spec,
            expected_id: Some(expected_id),
            expected_revision: Some(expected_revision),
            launch_desktop_setting: launch_desktop,
            profile_id: profile.map(attn_protocol::ProfileRef::new),
            ..AutomationApplyMessage::new()
        },
        move |state, answer, tx: &mut Tx| {
            let Some(f) = opened_as(state, opening) else {
                return;
            };
            f.saving = false;
            let code = match &answer {
                Answer::Reply(reply) => reply
                    .parse::<AutomationApplyResultMessage>()
                    .and_then(|r| r.error_code),
                _ => None,
            };
            match answer.outcome() {
                Ok(_) => {
                    state.window.automations.form = None;
                    state
                        .window
                        .leave_overlay(crate::focus::Overlay::AutomationForm);
                    tx.focus_and_reveal(DRAWER, false);
                    super::list(state, tx);
                }
                Err(why) => {
                    f.stale = code.as_deref() == Some(REVISION_CONFLICT);
                    f.save_error = Some(why);
                }
            }
        },
        tx,
    );
}

pub(crate) fn delete(state: &mut State, tx: &mut Tx) {
    let Some(f) = form_mut(state) else { return };
    let Some(id) = f.id else { return };
    if !f.delete_armed {
        f.delete_armed = true;
        return;
    }
    let opening = f.opening;
    state.ask(
        |request_id| AutomationDeleteMessage {
            request_id: Some(request_id),
            definition_id: id,
            ..AutomationDeleteMessage::new()
        },
        move |state, answer, tx: &mut Tx| {
            let outcome = answer.outcome();
            let Some(f) = opened_as(state, opening) else {
                return;
            };
            match outcome {
                Ok(_) => {
                    state.window.automations.form = None;
                    if state.window.profile.automations.selected == Some(id) {
                        state.window.profile.automations.selected = None;
                    }
                    state
                        .window
                        .leave_overlay(crate::focus::Overlay::AutomationForm);
                    tx.focus_and_reveal(DRAWER, false);
                    super::list(state, tx);
                }
                Err(why) => {
                    f.delete_armed = false;
                    f.save_error = Some(why);
                }
            }
        },
        tx,
    );
}

pub(crate) fn toggle_enabled(state: &mut State, tx: &mut Tx) {
    let Some(f) = form(state) else { return };
    let (Some(id), Some(enabled)) = (f.id, f.enabled) else {
        return;
    };
    let next = !enabled;
    state.ask(
        |request_id| AutomationSetEnabledMessage {
            request_id: Some(request_id),
            definition_id: id,
            enabled: next,
            ..AutomationSetEnabledMessage::new()
        },
        move |state, answer, _| {
            let outcome = answer.outcome();
            if let Some(f) = form_mut(state).filter(|f| f.id == Some(id)) {
                match &outcome {
                    Ok(_) => f.enabled = Some(next),
                    Err(why) => f.save_error = Some(why.clone()),
                }
            }
            if outcome.is_ok()
                && let Some(d) = state
                    .window
                    .profile
                    .automations
                    .definitions
                    .iter_mut()
                    .find(|d| d.id == id)
            {
                d.enabled = next;
            }
        },
        tx,
    );
}

pub(crate) fn choose_trigger(state: &mut State, trigger: Trigger) {
    let Some(f) = form_mut(state) else { return };
    f.trigger = trigger;
    f.save_error = None;
    f.stale = false;
    let failed: Vec<Field> = f.errors.keys().copied().collect();
    f.check(|field| failed.contains(field));
}

pub(crate) fn choose_runs(state: &mut State, runs: Runs) {
    let Some(f) = form_mut(state) else { return };
    f.runs = runs;
    let trigger = match f.trigger {
        Trigger::GitHub if runs == Runs::Command => Trigger::Manual,
        trigger => trigger,
    };
    choose_trigger(state, trigger);
}

pub(crate) fn choose_tab(state: &mut State, tab: Tab) {
    let tomorrow = calendar::local_day(state.wall_ms()) + 1;
    let Some(f) = form_mut(state) else { return };
    f.once = tab == Tab::Once;
    if f.once {
        if f.once_date.text.is_empty() {
            f.once_date = TextEdit::new(calendar::date_of_day(tomorrow));
        }
        return;
    }
    if tab == Tab::Cron {
        f.cron_tab = true;
        return;
    }
    f.cron_tab = false;
    let current = schedule::friendly(&f.cron.text);
    if current.as_ref().map(Friendly::tab) == Some(tab) {
        return;
    }
    if current.is_none() && !f.cron.text.trim().is_empty() {
        f.replaced = Some(f.cron.text.clone());
    }
    f.cron = TextEdit::new(Friendly::for_tab(tab, current.as_ref()).cron());
}

pub(crate) fn set_schedule(state: &mut State, schedule: Friendly) {
    if let Some(f) = form_mut(state) {
        f.cron = TextEdit::new(schedule.cron());
    }
}

pub(crate) fn undo_replace(state: &mut State) {
    let Some(f) = form_mut(state) else { return };
    if let Some(cron) = f.replaced.take() {
        f.cron = TextEdit::new(cron);
    }
}

pub(crate) fn add_repository(state: &mut State, exclude: bool) {
    let Some(f) = form_mut(state) else { return };
    let (list, draft) = if exclude {
        (&mut f.exclude, &mut f.exclude_draft)
    } else {
        (&mut f.include, &mut f.include_draft)
    };
    let canonical = draft.text.trim().to_lowercase();
    if canonical.is_empty() {
        return;
    }
    list.push(canonical);
    *draft = TextEdit::default();
    f.check(|f| matches!(f, Field::Include(_) | Field::Exclude(_)));
}

pub(crate) fn remove_repository(state: &mut State, exclude: bool, index: usize) {
    let Some(f) = form_mut(state) else { return };
    let list = if exclude {
        &mut f.exclude
    } else {
        &mut f.include
    };
    if index < list.len() {
        list.remove(index);
    }
    f.check(|f| matches!(f, Field::Include(_) | Field::Exclude(_)));
}

pub(crate) fn add_override(state: &mut State, tx: &mut Tx) {
    let Some(f) = form_mut(state) else { return };
    f.overrides.push((TextEdit::default(), TextEdit::default()));
    tx.focus_and_reveal(
        field_key(Field::OverrideRepository(f.overrides.len() - 1)),
        true,
    );
}

pub(crate) fn remove_override(state: &mut State, index: usize) {
    let Some(f) = form_mut(state) else { return };
    if index < f.overrides.len() {
        f.overrides.remove(index);
    }
    f.errors
        .retain(|field, _| !matches!(field, Field::OverrideRepository(_) | Field::OverridePath(_)));
    f.edited(|_| false);
}

pub(crate) fn directory_chosen(state: &mut State, folder: String) {
    if let Some(f) = form_mut(state) {
        f.directory = TextEdit::new(folder);
        f.check(|f| *f == Field::DirectoryPath);
    }
}

pub(crate) fn follow_focus(state: &mut State, tx: &mut Tx) -> bool {
    let Some(f) = form_mut(state) else {
        return false;
    };
    let focused = tx.focused().map(str::to_owned);
    let mut changed = false;
    if focused != f.focused {
        let left = std::mem::replace(&mut f.focused, focused.clone());
        let placed = left.is_some() && f.placed == left;
        if left.is_some() && focused != f.placed {
            f.placed = None;
        }
        if let Some(which) = left.as_deref().and_then(field_of_key).filter(|_| !placed) {
            f.check(which);
            changed = true;
        }
        let mut hid_zones = false;
        if focused.as_deref() != Some(view::TIME_ZONE)
            && f.zone_suggestions != ZoneSuggestions::Hidden
        {
            f.zone_suggestions = ZoneSuggestions::Hidden;
            changed = true;
            hid_zones = true;
        }
        let stays = matches!(focused.as_deref(), Some(view::DELETE | DRAWER));
        if f.delete_armed && !stays {
            f.delete_armed = false;
            changed = true;
        }
        if hid_zones {
            sync_overlay(state);
        }
    }
    changed |= follow_preview(state, tx);
    changed | crate::settings::discover_routes(state, &[view::route_target()], tx)
}

pub(crate) fn follow_preview(state: &mut State, tx: &mut Tx) -> bool {
    let Some(f) = form_mut(state) else {
        return false;
    };
    let wanted = (f.trigger == Trigger::Scheduled && f.load == Load::Ready).then(|| PreviewOf {
        cron: if f.once {
            String::new()
        } else {
            f.cron.text.clone()
        },
        at: f.at(),
        time_zone: f.time_zone.text.clone(),
    });
    let Some(asked) = wanted.filter(|w| f.preview.asked.as_ref() != Some(w)) else {
        return false;
    };
    preview(state, asked, tx);
    true
}

fn preview(state: &mut State, of: PreviewOf, tx: &mut Tx) {
    let Some(f) = form_mut(state) else { return };
    f.preview.asked = Some(of.clone());
    let asked = f.preview.asked.clone();
    state.ask(
        |request_id| AutomationSchedulePreviewMessage {
            request_id: Some(request_id),
            cron: of.cron,
            at: of.at,
            time_zone: of.time_zone,
            ..AutomationSchedulePreviewMessage::new()
        },
        move |state, answer, _: &mut Tx| {
            let at_ms = state.wall_ms();
            let Some(f) = form_mut(state).filter(|f| f.preview.asked == asked) else {
                return;
            };
            let refused = matches!(&answer, Answer::Reply(_));
            match answer.outcome() {
                Ok(reply) => {
                    let result = reply.parse::<AutomationSchedulePreviewResultMessage>();
                    f.preview.times = result.and_then(|r| r.times).unwrap_or_default();
                    f.preview.error = None;
                    f.preview.refused = false;
                    f.preview.at_ms = at_ms;
                }
                Err(why) => {
                    f.preview.times.clear();
                    f.preview.error = Some(why);
                    f.preview.refused = refused;
                }
            }
        },
        tx,
    );
}
