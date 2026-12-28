use std::ops::Range;

use rune::{TextEdit, Tx};

use super::Terminals;
use super::blocks::Part;

#[derive(Default)]
pub(crate) struct Filtering {
    pub(crate) query: TextEdit,
    pub(super) open: bool,
    pub(crate) case: bool,
    block: u64,
    lines: Vec<Filtered>,
    pub(crate) height: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Filtered {
    pub(crate) offset: u32,
    pub(crate) text: String,
    pub(crate) matches: Vec<Range<usize>>,
}

impl Filtering {
    pub(crate) fn lines(&self) -> Option<&[Filtered]> {
        (!self.query.text.is_empty()).then_some(self.lines.as_slice())
    }

    pub(crate) fn count(&self) -> String {
        match self.lines.len() {
            1 => "1 line".into(),
            n => format!("{n} lines"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ShownFilter {
    id: String,
    query: String,
    caret: (usize, usize),
    focused: bool,
    case: bool,
    lines: Vec<Filtered>,
    results_height: u32,
}

/// The share of the terminal's height the filtered lines take at most before they scroll.
const RESULTS_SHARE: f32 = 0.4;

impl Terminals {
    pub(crate) fn open_filter(&mut self, id: &str, block: u64, tx: &mut Tx) {
        if !self.panes.contains_key(id) {
            return;
        }
        if self.finding(id).is_some() {
            self.close_find(id, tx);
        }
        let mut query = TextEdit::default();
        query.focused = true;
        self.filters.insert(
            id.to_owned(),
            Filtering {
                query,
                open: true,
                case: false,
                block,
                lines: Vec::new(),
                height: None,
            },
        );
        tx.focus_and_reveal(filter_field_key(id), false);
        self.undrawn = true;
    }

    pub(crate) fn filtering(&self, id: &str) -> Option<&Filtering> {
        self.filters.get(id).filter(|f| f.open)
    }

    pub(crate) fn filter_panels(&self) -> Vec<ShownFilter> {
        let mut panels: Vec<ShownFilter> = self
            .filters
            .iter()
            .filter(|(_, f)| f.open)
            .map(|(id, f)| ShownFilter {
                id: id.clone(),
                query: f.query.text.clone(),
                caret: (f.query.anchor, f.query.focus),
                focused: f.query.focused,
                case: f.case,
                lines: f.lines.clone(),
                results_height: self.filter_results_height(id) as u32,
            })
            .collect();
        panels.sort_by(|a, b| a.id.cmp(&b.id));
        panels
    }

    pub(crate) fn filter_results_height(&self, id: &str) -> f32 {
        let height = self
            .panes
            .get(id)
            .and_then(|term| term.layout.slot)
            .map_or(0.0, |((_, h), _)| h);
        height * RESULTS_SHARE
    }

    pub(crate) fn filter_query(&mut self, id: &str) -> &mut TextEdit {
        &mut self.filters.entry(id.to_owned()).or_default().query
    }

    pub(crate) fn filter_edited(&mut self, id: &str) {
        self.filter_again(id);
    }

    pub(crate) fn toggle_filter_case(&mut self, id: &str) {
        if let Some(filtering) = self.filters.get_mut(id) {
            filtering.case = !filtering.case;
            filtering.query.focused = true;
        }
        self.filter_again(id);
    }

    pub(crate) fn close_filter(&mut self, id: &str, tx: &mut Tx) {
        if self.filters.remove(id).is_some_and(|f| f.open) {
            self.undrawn = true;
            tx.blur();
        }
    }

    pub(crate) fn scroll_to_filtered(&mut self, id: &str, offset: u32) {
        let Some(block) = self.filtering(id).map(|f| f.block) else {
            return;
        };
        let Some(term) = self.panes.get_mut(id) else {
            return;
        };
        let Some(rows) = term.blocks.block(block).and_then(|b| b.rows()) else {
            return;
        };
        Terminals::scroll_to_row(term, rows.output + offset);
        self.undrawn = true;
    }

    fn filter_again(&mut self, id: &str) {
        let Some((block, query, case)) = self
            .filters
            .get(id)
            .map(|f| (f.block, f.query.text.clone(), f.case))
        else {
            return;
        };
        let output = (!query.is_empty())
            .then(|| self.block_text(id, block, Part::Output))
            .flatten()
            .unwrap_or_default();
        if let Some(filtering) = self.filters.get_mut(id) {
            filtering.lines = filter_lines(&output, &query, case);
        }
        self.undrawn = true;
    }
}

pub(crate) fn filter_field_key(id: &str) -> String {
    format!("terminal.{id}.filter.field")
}

fn filter_lines(output: &str, query: &str, case: bool) -> Vec<Filtered> {
    if query.is_empty() {
        return Vec::new();
    }
    output
        .split('\n')
        .enumerate()
        .filter_map(|(offset, line)| {
            let matches = matches_in(line, query, case);
            (!matches.is_empty()).then(|| Filtered {
                offset: offset as u32,
                text: line.to_owned(),
                matches,
            })
        })
        .collect()
}

fn matches_in(line: &str, query: &str, case: bool) -> Vec<Range<usize>> {
    let fold = |text: &str| -> Vec<(char, Range<usize>)> {
        text.char_indices()
            .flat_map(|(at, c)| {
                let source = at..at + c.len_utf8();
                let folded: Vec<char> = if case {
                    vec![c]
                } else {
                    c.to_lowercase().collect()
                };
                folded.into_iter().map(move |f| (f, source.clone()))
            })
            .collect()
    };
    let hay = fold(line);
    let needle: Vec<char> = fold(query).into_iter().map(|(c, _)| c).collect();
    let mut matches = Vec::new();
    let mut from = 0;
    while from + needle.len() <= hay.len() {
        let found = hay[from..from + needle.len()]
            .iter()
            .map(|(c, _)| *c)
            .eq(needle.iter().copied());
        if found {
            let last = &hay[from + needle.len() - 1].1;
            matches.push(hay[from].1.start..last.end);
            from += needle.len();
        } else {
            from += 1;
        }
    }
    matches
}
