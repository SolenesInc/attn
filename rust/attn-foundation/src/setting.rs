use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

#[rustfmt::skip]
mod generated;

pub use generated::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Home,
    Machine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    AllProfiles,
    PerProfile,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Bool,
    Free,
    Checked,
    Computed,
    Secret,
}

pub const ON: &str = "true";
pub const SECRET_SET: &str = "set";
/// A secret setting's row says which store holds its value, and settings show the row.
pub const SECRET_IN_KEYCHAIN: &str = "set (keychain)";
pub const SECRET_IN_DATABASE: &str = "set (attn database)";

/// Keys of settings that are gone, for the migrations and clean-ups that still name them.
pub const RETIRED_SHELF_LAYOUT_ENABLED: &str = "shelf_layout_enabled";
pub const RETIRED_BROUT_TYPESAFE_KEY: &str = "brout.typesafe_key";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    NotAFeature,
    Experimental,
    OnByDefault,
    OffByDefault,
}

impl Stage {
    pub fn as_str(self) -> &'static str {
        match self {
            Stage::NotAFeature => "",
            Stage::Experimental => "experimental",
            Stage::OnByDefault => "on by default",
            Stage::OffByDefault => "off by default",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Agents,
    Interface,
    Connections,
    Data,
}

impl Group {
    pub fn as_str(self) -> &'static str {
        match self {
            Group::Agents => "Agents",
            Group::Interface => "Interface",
            Group::Connections => "Connections",
            Group::Data => "Data",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applies {
    Now,
    NewAgents,
    NewTerminals,
    NextDaemonStart,
}

impl Applies {
    pub fn as_str(self) -> &'static str {
        match self {
            Applies::Now => "Now",
            Applies::NewAgents => "New agents",
            Applies::NewTerminals => "New terminals",
            Applies::NextDaemonStart => "Next daemon start",
        }
    }

    pub fn timing(self) -> &'static str {
        match self {
            Applies::Now => "",
            Applies::NewAgents => "Starts with the next agent you open.",
            Applies::NewTerminals => "Starts with the next terminal you open.",
            Applies::NextDaemonStart => "Starts the next time attn's daemon restarts.",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Info {
    pub name: &'static str,
    pub summary: &'static str,
    pub note: &'static str,
    pub group: Option<Group>,
    pub applies: Option<Applies>,
    pub stage: Stage,
    /// Go's Where.
    pub place: &'static str,
    pub since: &'static str,
    pub search: &'static str,
}

#[derive(Clone, Debug)]
pub struct Setting {
    pub info: Info,
    pub key: Cow<'static, str>,
    pub class: Class,
    pub kind: Kind,
    pub scope: Scope,
    pub default: &'static str,
    pub internal: bool,
    pub set_by: &'static str,
    pub description: &'static str,
}

impl std::fmt::Display for Setting {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str(&self.key)
    }
}

pub fn all() -> impl Iterator<Item = &'static Setting> {
    TABLE.iter().copied().filter(|setting| !setting.internal)
}

pub fn features() -> impl Iterator<Item = &'static Setting> {
    all().filter(|setting| setting.info.stage != Stage::NotAFeature)
}

impl Setting {
    /// Why a command of a feature that is off is refused.
    pub fn refusal(&self) -> String {
        let name = self.info.name;
        let page = match self.info.stage {
            Stage::Experimental => "Experimental",
            _ => self.info.place,
        };
        format!(
            "{name} is off. Turn it on in Settings → {page} → {name} ({})",
            self.key
        )
    }

    pub fn is_family(&self) -> bool {
        self.key.contains('<')
    }

    pub fn read_only(&self) -> bool {
        self.kind == Kind::Computed
    }

    pub fn shown<'a>(&self, value: &'a str) -> &'a str {
        if self.kind == Kind::Secret && !value.is_empty() {
            return SECRET_SET;
        }
        value
    }

    /// One setting of a family, such as the price of one model.
    pub fn named(&self, name: &str) -> Setting {
        let (before, rest) = self.key.split_once('<').expect("a family's key has <");
        let (_, after) = rest.split_once('>').expect("a family's key closes its <");
        Setting {
            key: format!("{before}{name}{after}").into(),
            ..self.clone()
        }
    }

    pub fn matches(&self, key: &str) -> bool {
        self.is_family() && pattern_matches(&self.key, key)
    }

    pub fn with_default<'a>(&self, stored: &'a str) -> &'a str {
        if !self.default.is_empty() && stored.trim().is_empty() {
            return self.default;
        }
        stored
    }
}

pub fn lookup(key: &str) -> Option<&'static Setting> {
    static EXACT: LazyLock<HashMap<&str, &Setting>> =
        LazyLock::new(|| TABLE.iter().map(|s| (&*s.key, *s)).collect());
    if let Some(setting) = EXACT.get(key) {
        return Some(setting);
    }
    let families = |led_by_name: bool| {
        let settings = TABLE.iter().copied();
        settings.filter(move |s| s.is_family() && s.key.starts_with('<') == led_by_name)
    };
    families(false)
        .chain(families(true))
        .find(|setting| setting.matches(key))
}

pub fn class_of(key: &str) -> Class {
    lookup(key).map_or(Class::Home, |setting| setting.class)
}

pub fn fill_defaults(values: &mut BTreeMap<String, String>) {
    for setting in all().filter(|setting| !setting.default.is_empty()) {
        let value = values.entry(setting.key.to_string()).or_default();
        *value = setting.with_default(value).to_string();
    }
}

pub fn parse_bool(value: &str) -> bool {
    let value = attn_rt::golang::text::to_lower(value);
    matches!(value.trim(), "1" | "true" | "yes" | "on")
}

fn pattern_matches(mut pattern: &str, mut key: &str) -> bool {
    loop {
        let Some((before, rest)) = pattern.split_once('<') else {
            return pattern == key;
        };
        let Some(after) = key.strip_prefix(before) else {
            return false;
        };
        pattern = rest.split_once('>').map_or("", |(_, after)| after);
        let fixed = pattern.split('<').next().unwrap_or_default();
        if fixed.is_empty() {
            return !after.is_empty();
        }
        key = match after.find(fixed) {
            None | Some(0) => return false,
            Some(at) => &after[at..],
        };
    }
}
