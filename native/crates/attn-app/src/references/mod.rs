mod href;
mod lookup;
pub(crate) mod words;

pub(crate) use href::{href, id_after, subject};
pub(crate) use lookup::{Answer, Known, Lookup, Route};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Subject {
    Seed(String),
    Session(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Mark {
    pub(crate) target: Subject,
    pub(crate) at: [u32; 4],
}
