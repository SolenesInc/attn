mod action;
mod copied;
mod field;
mod href;
mod lookup;
mod screen;
mod text;
pub(crate) mod words;

pub(crate) use action::{Action, Drawn, Hit, Input, Opens, Part, choices, chosen, perform};
pub(crate) use copied::{Copied, drawn as copied_drawn, layers as copied_layers};
pub(crate) use field::{Ids, id_words, named};
pub(crate) use href::{href, id_after, subject};
pub(crate) use lookup::{Answer, Known, Lookup, Route};
pub(crate) use screen::of_screen;
pub(crate) use text::{OpensLink, Text, is_id_of};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Subject {
    Seed(String),
    Session(String),
}

impl Subject {
    /// The form a person copies, pastes and says: a seed's whole id, or a session's short one.
    pub(crate) fn short(&self) -> Option<String> {
        let (id, prefix) = match self {
            Subject::Seed(id) => (id.as_str().into(), words::SEED),
            Subject::Session(id) => (attn_protocol::session_id::short(id), words::SESSION),
        };
        id.as_bytes().starts_with(prefix).then(|| id.into_owned())
    }

    pub(crate) fn id(&self) -> &str {
        let (Subject::Seed(id) | Subject::Session(id)) = self;
        id
    }

    fn opening(&self) -> &'static str {
        match self {
            Subject::Seed(_) => "Open seed",
            Subject::Session(_) => "Open agent",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Mark {
    pub(crate) target: Subject,
    pub(crate) at: [u32; 4],
}
