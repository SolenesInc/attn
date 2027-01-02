use std::collections::BTreeMap;

use attn_tile::{Body, Data};

use super::Open;

/// The key of the button that says yes.
pub(super) const YES: &str = "yes";

/// The id of the one field that `field` gives.
pub(super) const VALUE: &str = "value";

/// What a dialog asks: its title and text, and its buttons.
#[derive(Clone)]
pub(crate) struct Dialog {
    title: String,
    text: Option<String>,
    yes: String,
    no: String,
    danger: bool,
    buttons: Vec<Extra>,
    body: Option<Body>,
    /// What the yes button says while the asker checks the answer.
    busy: Option<String>,
    starts_on_yes: bool,
}

/// A button besides yes and no.
#[derive(Clone)]
struct Extra {
    key: String,
    label: String,
    look: Option<String>,
}

const OPTIONS: [&str; 10] = [
    "title", "text", "yes", "no", "danger", "buttons", "body", "field", "busy", "checks",
];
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
            body: None,
            busy: None,
            starts_on_yes: false,
        }
    }

    pub(crate) fn text(mut self, text: impl Into<String>) -> Dialog {
        self.text = Some(text.into());
        self
    }

    pub(crate) fn no(mut self, no: impl Into<String>) -> Dialog {
        self.no = no.into();
        self
    }

    pub(crate) fn danger(mut self) -> Dialog {
        self.danger = true;
        self
    }

    pub(crate) fn busy(mut self, busy: impl Into<String>) -> Dialog {
        self.busy = Some(busy.into());
        self
    }

    pub(crate) fn starts_on_yes(mut self) -> Dialog {
        self.starts_on_yes = true;
        self
    }

    /// A button at the start of the row, which answers with `key`.
    pub(crate) fn button(mut self, key: &str, label: &str, look: &str) -> Dialog {
        self.buttons.push(Extra {
            key: key.to_owned(),
            label: label.to_owned(),
            look: Some(look.to_owned()),
        });
        self
    }

    /// Asks for one value too, in a field with these `props`.
    pub(crate) fn field<const N: usize>(self, props: [(&str, Data); N]) -> Dialog {
        self.node(VALUE, "field", props)
    }

    /// Puts one more node of ASP in the body.
    pub(crate) fn node<const N: usize>(
        mut self,
        id: &str,
        kind: &str,
        props: [(&str, Data); N],
    ) -> Dialog {
        let props = props.map(|(name, value)| (name.to_owned(), value));
        let body = self.body.take().unwrap_or_default();
        let body = body.with(id, kind, &props.into());
        self.body = Some(body.expect("attn gives its own dialogs nodes that fit"));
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
        let nodes = list(options, "body")?;
        let body = match given(options, "field") {
            None if nodes.is_empty() => None,
            None => Some(Body::of(nodes).map_err(|why| format!("body: {why}"))?),
            Some(_) if !nodes.is_empty() => {
                return Err("body and field: give one of them".to_owned());
            }
            Some(field) => {
                let props = fields(field).ok_or("field is a table of props")?;
                Some(Body::default().with(VALUE, "field", props)?)
            }
        };
        Ok(Dialog {
            title,
            text: text(options, "text")?,
            yes: text(options, "yes")?.unwrap_or_else(|| "OK".to_owned()),
            no: text(options, "no")?.unwrap_or_else(|| "Cancel".to_owned()),
            danger: flag(options, "danger")?,
            buttons,
            body,
            busy: text(options, "busy")?,
            starts_on_yes: false,
        })
    }

    pub(super) fn body(&self) -> Option<&Body> {
        self.body.as_ref()
    }

    pub(super) fn starts_in_body(&self) -> bool {
        self.body.as_ref().is_some_and(Body::has_input)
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
    pub(super) fn subject(&self, open: &Open) -> Data {
        let is_busy = open.checked.is_some();
        let says_yes = (open.checked.as_ref()).is_some_and(|answer| answer.button == YES);
        let yes = (self.busy.as_ref())
            .filter(|_| says_yes)
            .unwrap_or(&self.yes);
        let starts = match (self.starts_in_body(), self.starts_on_yes) {
            (true, _) => "body",
            (false, true) => "yes",
            (false, false) => "no",
        };
        let buttons = self.buttons.iter().map(Extra::data).collect();
        map([
            ("title", Some(Data::from(self.title.as_str()))),
            ("text", self.text.as_deref().map(Data::from)),
            ("yes", Some(Data::from(yes.as_str()))),
            ("no", Some(Data::from(self.no.as_str()))),
            ("danger", Some(Data::Bool(self.danger))),
            ("buttons", Some(Data::List(buttons))),
            ("body", Some(Data::Bool(self.body.is_some()))),
            ("starts", Some(Data::from(starts))),
            ("busy", Some(Data::Bool(is_busy))),
            ("held", Some(Data::Bool(open.is_held()))),
            ("reason", open.reason.as_deref().map(Data::from)),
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

fn given<'a>(given: &'a Fields, name: &str) -> Option<&'a Data> {
    given.get(name).filter(|value| **value != Data::Nil)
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
