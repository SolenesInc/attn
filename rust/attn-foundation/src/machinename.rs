use attn_rt::golang::{quote, text};

/// Names the home, wherever it runs.
pub const HOME_NAME: &str = "home";

pub const HERE: &str = "here";

pub const AUTO: &str = "auto";

/// Whether delegation routing gives the name a meaning of its own.
pub fn reserved_routing_name(name: &str) -> bool {
    [HERE, AUTO, HOME_NAME].contains(&text::to_lower(name.trim()).as_str())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Machine {
    pub id: String,
    pub name: String,
    pub home: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameError {
    Unknown { text: String, names: Vec<String> },
    Shared { text: String, ids: Vec<String> },
}

impl std::fmt::Display for NameError {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NameError::Unknown { text, names } => {
                write!(
                    to,
                    "no machine {}; machines: {}",
                    quote(text),
                    names.join(", ")
                )
            }
            NameError::Shared { text, ids } => write!(
                to,
                "{} names more than one machine: {}; name one by its id",
                quote(text),
                ids.join(", ")
            ),
        }
    }
}

impl std::error::Error for NameError {}

pub fn read(text: &str, machines: &[Machine]) -> Result<Machine, NameError> {
    let text = text.trim();
    if text::equal_fold(text, HOME_NAME)
        && let Some(home) = machines.iter().find(|machine| machine.home)
    {
        return Ok(home.clone());
    }
    let mut found: Vec<&Machine> = Vec::new();
    for machine in machines {
        if holds(machine, text) && !found.iter().any(|other| other.id == machine.id) {
            found.push(machine);
        }
    }
    match &found[..] {
        [only] => Ok((*only).clone()),
        [] => Err(NameError::Unknown {
            text: text.to_string(),
            names: names(machines),
        }),
        several => Err(NameError::Shared {
            text: text.to_string(),
            ids: several.iter().map(|machine| machine.id.clone()).collect(),
        }),
    }
}

fn holds(machine: &Machine, text: &str) -> bool {
    machine.id == text || !machine.name.is_empty() && text::equal_fold(&machine.name, text)
}

fn names(machines: &[Machine]) -> Vec<String> {
    let mut names = vec![HOME_NAME.to_string()];
    for Machine { name, .. } in machines {
        if !name.is_empty() && !names.iter().any(|known| text::equal_fold(known, name)) {
            names.push(name.clone());
        }
    }
    names
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachinePath {
    pub machine: Machine,
    pub rest: String,
}

const SCHEMES: [&str; 5] = ["http", "https", "mailto", "attn", "file"];

/// None for a text that names no path on a machine.
pub fn read_path(text: &str, machines: &[Machine]) -> Result<Option<MachinePath>, NameError> {
    let lower = text::to_lower(text);
    let led_by = |scheme: &&str| {
        let rest = lower.strip_prefix(*scheme);
        rest.is_some_and(|rest| rest.starts_with(':'))
    };
    if SCHEMES.iter().any(led_by) {
        return Ok(None);
    }
    let end = longest_label(text, machines).or_else(|| {
        let colon = text.find(':')?;
        (colon > 0 && !text[..colon].contains('/')).then_some(colon)
    });
    let Some(end) = end else {
        return Ok(None);
    };
    let rest = &text[end + 1..];
    if !is_path(rest) {
        return Ok(None);
    }
    Ok(Some(MachinePath {
        machine: read(&text[..end], machines)?,
        rest: rest.to_string(),
    }))
}

/// Where the longest name of a machine that the text starts with ends, before its colon.
fn longest_label(text: &str, machines: &[Machine]) -> Option<usize> {
    let mut longest = None;
    for machine in machines {
        let home = if machine.home { HOME_NAME } else { "" };
        for label in [&machine.id, &machine.name, home] {
            let end = label.len();
            if end > longest.unwrap_or(0)
                && text.as_bytes().get(end) == Some(&b':')
                && text::equal_fold(&text[..end], label)
            {
                longest = Some(end);
            }
        }
    }
    longest
}

fn is_path(rest: &str) -> bool {
    rest.starts_with('/') || rest == "~" || rest.starts_with("~/")
}
