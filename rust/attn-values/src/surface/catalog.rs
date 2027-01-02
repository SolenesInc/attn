//! The kinds of surface nodes. make generate-types writes the table from blood/surfacegen/catalog.blood.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    Text,
    Flag,
    Choice,
    Date,
    Action,
    Keys,
    TextList,
    Rows,
    Bound,
    Count,
}

#[derive(Debug)]
pub struct Prop {
    pub name: &'static str,
    pub kind: Type,
    pub required: bool,
    pub choices: &'static [&'static str],
    pub doc: &'static str,
}

#[derive(Debug)]
pub struct Event {
    pub name: &'static str,
    pub fields: &'static str,
    pub doc: &'static str,
}

#[derive(Debug)]
pub struct Kind {
    pub name: &'static str,
    pub summary: &'static str,
    pub children: bool,
    pub props: &'static [Prop],
    pub events: &'static [Event],
    pub plain: &'static str,
    /// A Luau screen already calls `ui.<name>` as Rune or attn defines it, with its own props; the surface draws the kind
    /// with the same parts.
    pub rune: bool,
}

include!("catalog_generated.rs");

impl Kind {
    pub fn prop(&self, name: &str) -> Option<&'static Prop> {
        let props: &'static [Prop] = self.props;
        props.iter().chain(COMMON).find(|prop| prop.name == name)
    }
}

pub fn named(name: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|kind| kind.name == name)
}
