use std::collections::BTreeMap;
use std::sync::LazyLock;

use attn_rt::golang::{self, quote};
use serde_json::Value;

const DEFAULT_ID: &str = "attn";

macro_rules! schemes {
    ($($id:literal)*) => {
        [$(($id, include_str!(concat!("../../../internal/colors/schemes/", $id, ".json")))),*]
    };
}

/// The default scheme first, the others by name.
static FILES: [(&str, &str); 6] = schemes![
    "attn" "catppuccin" "catppuccin-frappe" "catppuccin-macchiato" "classic" "tokyo-night"
];

#[derive(Clone, Debug, serde::Deserialize)]
pub struct Scheme {
    #[serde(skip)]
    pub id: String,
    pub name: String,
    pub dark: Appearance,
    pub light: Appearance,
}

#[derive(Clone, Debug, serde::Deserialize)]
pub struct Appearance {
    pub ui: BTreeMap<String, String>,
    pub terminal: BTreeMap<String, String>,
}

pub fn schemes() -> &'static [Scheme] {
    static SCHEMES: LazyLock<Vec<Scheme>> = LazyLock::new(|| {
        let read = FILES.iter().map(|(id, file)| {
            let scheme: Scheme = serde_json::from_str(file)
                .unwrap_or_else(|err| panic!("color scheme {id}.json: {err}"));
            Scheme {
                id: id.to_string(),
                ..scheme
            }
        });
        read.collect()
    });
    &SCHEMES
}

pub fn find(id: &str) -> Option<&'static Scheme> {
    schemes().iter().find(|scheme| scheme.id == id)
}

pub fn check_scheme(id: &str) -> Result<(), String> {
    if id.is_empty() || find(id).is_some() {
        return Ok(());
    }
    let ids: Vec<&str> = schemes().iter().map(|scheme| &scheme.id[..]).collect();
    Err(format!(
        "{} is not a color scheme; schemes: {}",
        quote(id),
        ids.join(", ")
    ))
}

const SEED_NAMES: [&str; 8] = [
    "accent", "bg", "error", "focus", "ink", "neutral", "success", "warning",
];

struct Group {
    names: Vec<&'static str>,
    allow_alpha: bool,
}

impl Group {
    fn of(name: &str) -> Option<Group> {
        let vocabulary = &schemes()[0].dark;
        debug_assert_eq!(schemes()[0].id, DEFAULT_ID);
        let names =
            |colors: &'static BTreeMap<String, String>| colors.keys().map(String::as_str).collect();
        Some(match name {
            "ui" => Group {
                names: names(&vocabulary.ui),
                allow_alpha: true,
            },
            "terminal" => Group {
                names: names(&vocabulary.terminal),
                allow_alpha: false,
            },
            "seed" => Group {
                names: SEED_NAMES.to_vec(),
                allow_alpha: false,
            },
            _ => return None,
        })
    }

    fn spelled(&self) -> &'static str {
        if self.allow_alpha {
            "#rrggbb or #rrggbbaa"
        } else {
            "#rrggbb"
        }
    }

    fn valid(&self, color: &str) -> bool {
        let digits = color.strip_prefix('#').unwrap_or_default();
        (digits.len() == 6 || self.allow_alpha && digits.len() == 8)
            && digits.bytes().all(|b| b.is_ascii_hexdigit())
    }
}

/// Refuses colors laid over the scheme that name nothing in it.
pub fn check_overrides(value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Ok(());
    }
    let unreadable = |err: String| {
        format!(r##"not a JSON object like {{"dark":{{"ui":{{"bg_app":"#24273a"}}}}}}: {err}"##)
    };
    let read: Value = serde_json::from_str(&golang::tolerant_json(value.as_bytes()))
        .map_err(|err| unreadable(err.to_string()))?;
    let appearances = match &read {
        Value::Object(appearances) => appearances,
        Value::Null => return Ok(()),
        other => {
            return Err(unreadable(format!(
                "json: cannot unmarshal {} into Go value of type map[string]interface {{}}",
                json_kind(other)
            )));
        }
    };
    for (appearance, groups) in appearances {
        if appearance != "dark" && appearance != "light" {
            return Err(format!(
                "{appearance} is not an appearance; use dark or light"
            ));
        }
        let groups = groups.as_object().ok_or_else(|| {
            format!("{appearance} is not an object of ui, terminal and seed colors")
        })?;
        for (name, colors) in groups {
            check_group(appearance, name, colors)?;
        }
    }
    Ok(())
}

fn check_group(appearance: &str, group: &str, colors: &Value) -> Result<(), String> {
    let known = Group::of(group)
        .ok_or_else(|| format!("{appearance}.{group} is not a group; use ui, terminal or seed"))?;
    let colors = colors.as_object().ok_or_else(|| {
        format!("{appearance}.{group} is not an object of color names and colors")
    })?;
    for (name, color) in colors {
        if !known.names.contains(&&name[..]) {
            return Err(format!(
                "{appearance}.{group}.{name} is not a color name; {group} names: {}",
                known.names.join(", ")
            ));
        }
        if !color.as_str().is_some_and(|color| known.valid(color)) {
            return Err(format!(
                "{appearance}.{group}.{name}: {} is not a {group} color; use {}",
                golang::json(color).unwrap_or_default(),
                known.spelled()
            ));
        }
    }
    Ok(())
}

fn json_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}
