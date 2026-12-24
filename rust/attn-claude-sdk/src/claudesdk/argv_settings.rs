use serde::{Deserialize, Serialize};

use attn_rt::golang;

use super::opt::Record;
use super::opt::{Raw, parse, zero};
use super::{
    Error, Options, argv_await_initialize, flag_settings, json_stringify, refuse_flag_settings,
    settings_by_initialize,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SettingsState {
    #[serde(
        deserialize_with = "zero",
        skip_serializing_if = "super::opt::is_false"
    )]
    pub sent_settings: bool,
}

pub const SETTING_SOURCE_USER: &str = "user";
pub const SETTING_SOURCE_PROJECT: &str = "project";
pub const SETTING_SOURCE_LOCAL: &str = "local";

pub const DELIVERY_ARGV: &str = "argv";
pub const DELIVERY_INITIALIZE: &str = "initialize";

const ALL_SKILLS: &str = "all";

pub(super) fn argv_agent(o: &Options) -> Vec<String> {
    match o.agent.as_deref() {
        Some(agent) if !agent.is_empty() => vec![format!("--agent={agent}")],
        _ => Vec::new(),
    }
}

pub(super) fn argv_allowed_tools(o: &Options) -> Vec<String> {
    let mut tools = o.allowed_tools.clone().unwrap_or_default();
    let mut add = |rule: String| {
        if !tools.contains(&rule) {
            tools.push(rule);
        }
    };
    match skills_of(o) {
        Some(Skills::All) => add("Skill".to_string()),
        Some(Skills::Named(names)) => {
            for name in names {
                add(format!("Skill({name})"));
            }
        }
        None => {}
    }
    if tools.is_empty() {
        return Vec::new();
    }
    vec![format!("--allowedTools={}", tools.join(","))]
}

pub(super) fn argv_setting_sources(o: &Options) -> Vec<String> {
    o.setting_sources
        .iter()
        .map(|sources| format!("--setting-sources={}", sources.join(",")))
        .collect()
}

pub(super) fn argv_initialize_fields(o: &Options) -> Vec<String> {
    let mut args = Vec::new();
    let settings = settings_by_initialize(o);
    if (settings || plugins_by_initialize(o)) && argv_await_initialize(o).is_empty() {
        args.push("--await-initialize".to_string());
    }
    if settings {
        args.push("--initialize-fields=settings".to_string());
    }
    args
}

pub(super) fn argv_plugin_dir(o: &Options) -> Vec<String> {
    if plugins_by_initialize(o) {
        return Vec::new();
    }
    o.plugins
        .iter()
        .flatten()
        .map(|raw| {
            let plugin = plugin_dir_entry(raw.get()).unwrap_or_default();
            if plugin.skip_mcp_discovery {
                format!("--plugin-dir-no-mcp={}", plugin.path)
            } else {
                format!("--plugin-dir={}", plugin.path)
            }
        })
        .collect()
}

pub(super) fn argv_plugin_dir_no_mcp(_o: &Options) -> Vec<String> {
    Vec::new()
}

pub(super) fn argv_managed_settings(o: &Options) -> Vec<String> {
    let Some(managed) = &o.managed_settings else {
        return Vec::new();
    };
    vec![
        "--managed-settings".to_string(),
        json_stringify(managed.get()),
    ]
}

pub(super) fn argv_settings(o: &Options) -> Vec<String> {
    let layer = flag_settings(o);
    let value = match (layer.path.is_empty(), layer.inline) {
        (false, _) => layer.path,
        (true, Some(_)) if !settings_by_initialize(o) => layer.text,
        _ => return Vec::new(),
    };
    if value.starts_with('-') {
        return vec![format!("--settings={value}")];
    }
    vec!["--settings".to_string(), value]
}

pub(super) fn refuse_settings(o: &Options) -> Result<(), Error> {
    for (option, value) in [
        ("settingsDelivery", &o.settings_delivery),
        ("pluginDelivery", &o.plugin_delivery),
    ] {
        if let Some(v) = value
            && v != DELIVERY_ARGV
            && v != DELIVERY_INITIALIZE
        {
            return Err(Error::Option {
                option: option.into(),
                reason: format!(
                    "{} is neither {} nor {}",
                    golang::quote(v),
                    golang::quote(DELIVERY_ARGV),
                    golang::quote(DELIVERY_INITIALIZE)
                ),
            });
        }
    }
    for raw in o.plugins.iter().flatten() {
        if let Err(reason) = plugin_dir_entry(raw.get()) {
            return Err(Error::Option {
                option: "plugins".into(),
                reason,
            });
        }
    }
    refuse_skills(o)?;
    refuse_flag_settings(o)
}

#[derive(Default)]
struct PluginDirEntry {
    path: String,
    skip_mcp_discovery: bool,
}

/// Keys match in any case and the last one wins, as Go's decoder reads a struct.
fn plugin_dir_entry(text: &str) -> Result<PluginDirEntry, String> {
    let fields: Option<Record<Raw>> = parse(text).map_err(|e| e.to_string())?;
    let mut entry = PluginDirEntry::default();
    for (key, value) in fields.unwrap_or_default().iter() {
        let failed = |e: serde_json::Error| e.to_string();
        if key.eq_ignore_ascii_case("path") {
            if let Some(path) = parse(value.get()).map_err(failed)? {
                entry.path = path;
            }
        } else if key.eq_ignore_ascii_case("skipMcpDiscovery")
            && let Some(skip) = parse(value.get()).map_err(failed)?
        {
            entry.skip_mcp_discovery = skip;
        }
    }
    Ok(entry)
}

pub(super) fn plugins_by_initialize(o: &Options) -> bool {
    o.plugin_delivery.as_deref().unwrap_or(DELIVERY_ARGV) == DELIVERY_INITIALIZE
        && o.plugins.as_ref().is_some_and(|p| !p.is_empty())
}

pub(super) enum Skills {
    All,
    Named(Vec<String>),
}

/// None for no skills option and for one that is neither a list of names nor 'all'.
pub(super) fn skills_of(o: &Options) -> Option<Skills> {
    let raw: &Raw = o.skills.as_ref()?;
    if let Ok(word) = parse::<Option<String>>(raw.get()) {
        return (word.as_deref() == Some(ALL_SKILLS)).then_some(Skills::All);
    }
    let names = parse::<Vec<Option<String>>>(raw.get()).ok()?;
    Some(Skills::Named(
        names.into_iter().map(Option::unwrap_or_default).collect(),
    ))
}

fn is_skill_name_delimiter(c: char) -> bool {
    matches!(c, '(' | ')' | ',' | '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{feff}')
}

fn refuse_skills(o: &Options) -> Result<(), Error> {
    if o.skills.is_none() {
        return Ok(());
    }
    let names = match skills_of(o) {
        Some(Skills::All) => return Ok(()),
        Some(Skills::Named(names)) => names,
        None => {
            return Err(Error::Option {
                option: "skills".into(),
                reason: "skills is a list of skill names or 'all'".into(),
            });
        }
    };
    for name in names {
        if let Some(fault) = skill_name_fault(&name) {
            return Err(Error::SkillName {
                option: "skills".into(),
                reason: format!("skill name {} {fault}", golang::quote(&name)),
            });
        }
    }
    Ok(())
}

fn skill_name_fault(name: &str) -> Option<&'static str> {
    let fault = if name.trim().is_empty() {
        "is empty"
    } else if name != name.trim() {
        "starts or ends with whitespace, which the Skill tool trims"
    } else if name.contains(is_skill_name_delimiter) {
        "holds a parenthesis, a comma, a control character or a byte-order mark"
    } else if name == "*" {
        "is a wildcard; use 'all' to enable every skill"
    } else if name.ends_with(":*") || name.ends_with(" *") {
        "ends in a wildcard; list each skill by its exact name"
    } else if name.starts_with('/') {
        "is a slash command; give the skill's name"
    } else if name.contains(r"\\") {
        "holds consecutive backslashes, which the rule parser collapses"
    } else if name.ends_with('\\') {
        "ends with an unpaired backslash"
    } else {
        return None;
    };
    Some(fault)
}
