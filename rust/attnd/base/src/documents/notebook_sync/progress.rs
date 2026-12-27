use attn_protocol::OutpostNotebook;

/// What a new state of an outpost's copies means for whoever looks at the outposts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    Changed,
    Progressed,
    Same,
}

impl Shown {
    pub fn between(before: Option<&OutpostNotebook>, now: &OutpostNotebook) -> Shown {
        let Some(before) = before else {
            return Shown::Changed;
        };
        let told = |of: &OutpostNotebook| {
            let conflicts = of.conflicts.unwrap_or_default();
            let given = |text: &Option<String>| text.clone().unwrap_or_default();
            (
                of.state.clone(),
                given(&of.error),
                conflicts,
                given(&of.previous_root),
            )
        };
        let left = |of: &OutpostNotebook| {
            (
                of.need_bytes.unwrap_or_default(),
                of.need_items.unwrap_or_default(),
            )
        };
        if told(before) != told(now) {
            Shown::Changed
        } else if left(before) != left(now) {
            Shown::Progressed
        } else {
            Shown::Same
        }
    }
}
