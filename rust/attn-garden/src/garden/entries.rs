use attn_protocol::go_values::{EDGE_BLOCKS, EDGE_DISCOVERED_FROM, EDGE_PART_OF};

pub fn move_entry_body(words: &str, detail: &str) -> String {
    match (words, detail) {
        ("", detail) => detail.into(),
        (words, "") => words.into(),
        (words, detail) => format!("{words}: {detail}"),
    }
}

/// What a link says in the log of the seed it starts at, and in the log of the seed it points to.
pub fn link_entry_bodies(kind: &str, from: &str, to: &str, linked: bool) -> (String, String) {
    match (kind, linked) {
        (EDGE_BLOCKS, true) => (format!("now blocks {to}"), format!("now waits for {from}")),
        (EDGE_BLOCKS, false) => (
            format!("no longer blocks {to}"),
            format!("no longer waits for {from}"),
        ),
        (EDGE_PART_OF, true) => (
            format!("joined plot {to}"),
            format!("{from} joined this plot"),
        ),
        (EDGE_PART_OF, false) => (format!("left plot {to}"), format!("{from} left this plot")),
        (EDGE_DISCOVERED_FROM, true) => (
            format!("discovered from {to}"),
            format!("{from} was discovered here"),
        ),
        (EDGE_DISCOVERED_FROM, false) => (
            format!("no longer discovered from {to}"),
            format!("{from} no longer discovered here"),
        ),
        (kind, true) => (
            format!("now {kind} {to}"),
            format!("{from} now {kind} this seed"),
        ),
        (kind, false) => (
            format!("no longer {kind} {to}"),
            format!("{from} no longer {kind} this seed"),
        ),
    }
}
