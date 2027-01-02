//! What a node of a surface takes, for everything that is given one: a program's surface at the home, and a dialog's
//! body in the app.

pub mod catalog;

use crate::{Bound, Options};
use catalog::{Kind, Prop, Type};

/// A prop's value as whoever gave the node wrote it.
#[derive(Clone, Debug)]
pub enum Given<'a> {
    Nothing,
    Flag,
    Number(f64),
    Text(&'a str),
    List(Vec<Given<'a>>),
    Map(Vec<(&'a str, Given<'a>)>),
}

impl<'a> Given<'a> {
    fn text(&self) -> Option<&'a str> {
        match self {
            Given::Text(text) => Some(text),
            _ => None,
        }
    }

    fn is_text(&self) -> bool {
        self.text().is_some()
    }

    fn is_filled(&self) -> bool {
        self.text().is_some_and(|text| !text.is_empty())
    }
}

/// Refuses props that a node of `kind` does not take, or that make no sense together.
pub fn check(kind: &Kind, props: &[(&str, Given)]) -> Result<(), String> {
    for prop in kind.props {
        if prop.required && !props.iter().any(|(name, _)| *name == prop.name) {
            return Err(format!("a {} needs {}", kind.name, prop.name));
        }
    }
    for (name, value) in props {
        if *name == "actions" {
            check_actions(kind, value)?;
            continue;
        }
        let prop =
            (kind.prop(name)).ok_or_else(|| format!("a {} takes no prop {name}", kind.name))?;
        check_value(prop, value).map_err(|why| format!("{name}: {why}"))?;
    }
    match kind.name {
        "field" => check_field(props),
        _ => Ok(()),
    }
}

fn check_field(props: &[(&str, Given)]) -> Result<(), String> {
    let prop = |name: &str| {
        let named = props.iter().find(|(given, _)| *given == name);
        named.map(|(_, value)| value)
    };
    let bound = |name| match prop(name)? {
        Given::Text(text) => Some(Bound::Text(text)),
        Given::Number(number) => Some(Bound::Number(*number)),
        _ => None,
    };
    let options = Options {
        of: prop("type").and_then(Given::text),
        required: false,
        min: bound("min"),
        max: bound("max"),
        value: prop("value").and_then(Given::text),
    };
    options.wanted().map(|_| ())
}

fn check_value(prop: &Prop, value: &Given) -> Result<(), String> {
    let texts =
        |list: &Given| matches!(list, Given::List(items) if items.iter().all(Given::is_text));
    let fits = match prop.kind {
        Type::Flag => matches!(value, Given::Flag),
        Type::Text => value.is_text(),
        Type::Bound => matches!(value, Given::Number(_) | Given::Text(_)),
        Type::Count => matches!(value, Given::Number(n) if *n >= 1.0 && crate::is_whole(*n)),
        Type::Action => value.is_filled(),
        Type::Date => value.text().is_some_and(is_day),
        Type::Choice => value
            .text()
            .is_some_and(|text| prop.choices.contains(&text)),
        Type::Keys => matches!(value, Given::Map(keys)
            if keys.iter().all(|(key, action)| action.is_filled() && !key.is_empty())),
        Type::TextList => match value {
            Given::List(items) if prop.required && items.is_empty() => {
                return Err("needs at least one entry".to_owned());
            }
            list => texts(list),
        },
        Type::Rows => matches!(value, Given::List(rows) if rows.iter().all(texts)),
    };
    if fits {
        return Ok(());
    }
    Err(match prop.kind {
        Type::Flag => "is true or false".to_owned(),
        Type::Text => "is text".to_owned(),
        Type::Bound => "is a number, or a size such as 300MB".to_owned(),
        Type::Count => "is a whole number above 0".to_owned(),
        Type::Action => "names an action".to_owned(),
        Type::Date => "is a day as YYYY-MM-DD".to_owned(),
        Type::Choice => format!("is one of {}", prop.choices.join(", ")),
        Type::Keys => {
            "maps each key to the action it runs, such as {\"Backspace\": \"delete\"}".to_owned()
        }
        Type::TextList => "is a list of text".to_owned(),
        Type::Rows => "is a list of rows, each a list of text".to_owned(),
    })
}

fn check_actions(kind: &Kind, value: &Given) -> Result<(), String> {
    let Given::Map(actions) = value else {
        return Err("actions maps each event to the action it runs".to_owned());
    };
    for (event, action) in actions {
        if !kind.events.iter().any(|known| known.name == *event) {
            let names: Vec<&str> = kind.events.iter().map(|event| event.name).collect();
            if names.is_empty() {
                return Err(format!("a {} has no events", kind.name));
            }
            return Err(format!(
                "a {} has no event {event}: its events are {}",
                kind.name,
                names.join(", ")
            ));
        }
        if !action.is_filled() {
            return Err(format!("actions.{event} names an action"));
        }
    }
    Ok(())
}

fn is_day(text: &str) -> bool {
    let bytes = text.as_bytes();
    let number = |from: usize, to: usize| {
        let part = bytes.get(from..to)?;
        part.iter().try_fold(0_u32, |sum, byte| {
            byte.is_ascii_digit()
                .then(|| sum * 10 + u32::from(byte - b'0'))
        })
    };
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let (Some(year), Some(month), Some(day)) = (number(0, 4), number(5, 7), number(8, 10)) else {
        return false;
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&day)
}
