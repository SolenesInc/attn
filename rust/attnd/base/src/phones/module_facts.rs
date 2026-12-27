use std::collections::HashMap;

use attn_protocol::Session;
use attn_rt::golang::text::to_lower;

/// The name of each harness by its id.
#[derive(Default)]
pub struct HarnessNames(pub HashMap<String, String>);

impl HarnessNames {
    pub fn display_name(&self, session: &Session) -> String {
        let title = session.title.as_deref().unwrap_or_default();
        match (&session.label[..], title) {
            ("", "") => self.name_of(&session.agent),
            ("", title) => title.into(),
            (label, _) => label.into(),
        }
    }

    pub fn name_of(&self, id: &str) -> String {
        let id = to_lower(id.trim());
        if id.is_empty() {
            return "Unknown harness".into();
        }
        let known = self.0.get(&id).map(|name| name.trim());
        known.filter(|name| !name.is_empty()).map_or_else(
            || {
                let words = id.split(['-', '_', ' ']).filter(|word| !word.is_empty());
                words.map(capitalized).collect::<Vec<_>>().join(" ")
            },
            String::from,
        )
    }
}

pub fn capitalized(word: &str) -> String {
    let mut rest = word.chars();
    let first = rest.next().map(to_upper);
    first.into_iter().chain(rest).collect()
}

/// One character for one, as Go does it: "ß" stays as it is.
pub fn to_upper(c: char) -> char {
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(upper), None) => upper,
        _ => c,
    }
}
