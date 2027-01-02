use std::collections::BTreeMap;

use attn_tile::Data;

/// The key of the button that says yes.
const YES: &str = "yes";

/// What a dialog asks: its title and text, and its buttons.
#[derive(Clone)]
pub(crate) struct Dialog {
    title: String,
    text: Option<String>,
    yes: String,
    no: String,
    danger: bool,
    buttons: Vec<Extra>,
}

/// A button besides yes and no.
#[derive(Clone)]
struct Extra {
    key: String,
    label: String,
    look: Option<String>,
}

const OPTIONS: [&str; 6] = ["title", "text", "yes", "no", "danger", "buttons"];
const LOOKS: [&str; 3] = ["primary", "quiet", "danger"];

impl Dialog {
    pub(crate) fn confirm(title: impl Into<String>, yes: impl Into<String>) -> Dialog {
        Dialog {
            title: title.into(),
            text: None,
            yes: yes.into(),
            no: "Cancel".to_owned(),
            danger: false,
            buttons: Vec::new(),
        }
    }

    pub(crate) fn text(mut self, text: impl Into<String>) -> Dialog {
        self.text = Some(text.into());
        self
    }

    /// The dialog that a module's `options` describe.
    pub(crate) fn of(options: &Data) -> Result<Dialog, String> {
        let options = fields(options).ok_or("pass a table of options, such as { title = … }")?;
        only(options, &OPTIONS, "option")?;
        let title = text(options, "title")?.ok_or("title is missing")?;
        let buttons: Vec<Extra> = list(options, "buttons")?
            .iter()
            .map(Extra::of)
            .collect::<Result<_, _>>()?;
        for (at, extra) in buttons.iter().enumerate() {
            if extra.key == YES || buttons[..at].iter().any(|other| other.key == extra.key) {
                return Err(format!("buttons: key {:?} is taken", extra.key));
            }
        }
        Ok(Dialog {
            title,
            text: text(options, "text")?,
            yes: text(options, "yes")?.unwrap_or_else(|| "OK".to_owned()),
            no: text(options, "no")?.unwrap_or_else(|| "Cancel".to_owned()),
            danger: flag(options, "danger")?,
            buttons,
        })
    }

    pub(super) fn title(&self) -> &str {
        &self.title
    }

    pub(super) fn said(&self) -> &str {
        self.text.as_deref().unwrap_or_default()
    }

    pub(super) fn has_button(&self, key: &str) -> bool {
        key == YES || self.buttons.iter().any(|extra| extra.key == key)
    }

    /// What `attn.subject()` gives the screen that draws it.
    pub(super) fn subject(&self) -> Data {
        let buttons = self.buttons.iter().map(Extra::data).collect();
        map([
            ("title", Some(Data::from(self.title.as_str()))),
            ("text", self.text.as_deref().map(Data::from)),
            ("yes", Some(Data::from(self.yes.as_str()))),
            ("no", Some(Data::from(self.no.as_str()))),
            ("danger", Some(Data::Bool(self.danger))),
            ("buttons", Some(Data::List(buttons))),
        ])
    }
}

impl Extra {
    fn of(button: &Data) -> Result<Extra, String> {
        let button = fields(button).ok_or("buttons: each item is a table { key, label, look? }")?;
        only(button, &["key", "label", "look"], "button option")?;
        let named = |name| text(button, name).map_err(|why| format!("buttons: {why}"));
        let look = named("look")?;
        if let Some(look) = &look
            && !LOOKS.contains(&look.as_str())
        {
            return Err(format!(
                "buttons: look is primary, quiet or danger, not {look:?}"
            ));
        }
        Ok(Extra {
            key: named("key")?.ok_or("buttons: key is missing")?,
            label: named("label")?.ok_or("buttons: label is missing")?,
            look,
        })
    }

    fn data(&self) -> Data {
        map([
            ("key", Some(Data::from(self.key.as_str()))),
            ("label", Some(Data::from(self.label.as_str()))),
            ("look", self.look.as_deref().map(Data::from)),
        ])
    }
}

type Fields = BTreeMap<String, Data>;

fn fields(data: &Data) -> Option<&Fields> {
    match data {
        Data::Map(fields) => Some(fields),
        _ => None,
    }
}

fn only(given: &Fields, known: &[&str], what: &str) -> Result<(), String> {
    match given.keys().find(|name| !known.contains(&name.as_str())) {
        Some(name) => Err(format!("unknown {what} {name:?}")),
        None => Ok(()),
    }
}

fn text(given: &Fields, name: &str) -> Result<Option<String>, String> {
    match given.get(name) {
        None | Some(Data::Nil) => Ok(None),
        Some(Data::String(text)) if !text.trim().is_empty() => Ok(Some(text.clone())),
        Some(_) => Err(format!("{name} is a non-empty string")),
    }
}

fn flag(given: &Fields, name: &str) -> Result<bool, String> {
    match given.get(name) {
        None | Some(Data::Nil) => Ok(false),
        Some(Data::Bool(on)) => Ok(*on),
        Some(_) => Err(format!("{name} is true or false")),
    }
}

fn list<'a>(given: &'a Fields, name: &str) -> Result<&'a [Data], String> {
    match given.get(name) {
        None | Some(Data::Nil) => Ok(&[]),
        Some(Data::List(items)) => Ok(items),
        Some(Data::Map(none)) if none.is_empty() => Ok(&[]),
        Some(_) => Err(format!("{name} is a list")),
    }
}

fn map<const N: usize>(fields: [(&str, Option<Data>); N]) -> Data {
    let given = fields.into_iter();
    Data::Map(
        given
            .filter_map(|(name, value)| Some((name.to_owned(), value?)))
            .collect(),
    )
}
