use attn_ui::system::TextInput;
use std::ops::Range;
use std::rc::Rc;

use attn_ui::Tokens;
use attn_ui::blocks::TerminalBar;
use rune::{El, Key, KeyEvent, TextEdit, Tx};
use rune_kit::markdown::Dialect;
use rune_kit::{Case, Highlight, Markdown};

use crate::State;

/// The find field's width.
const FIELD_W: f32 = 160.0;

pub(crate) type Source = Rc<dyn for<'a> Fn(&'a State) -> Option<&'a str>>;

#[derive(Default)]
pub(crate) struct Finding {
    pub(crate) query: TextEdit,
    pub(crate) open: bool,
    current: usize,
}

impl Finding {
    pub(crate) fn matches(&self, source: &str) -> Vec<Vec<Range<usize>>> {
        let written = attn_ui::markdown::searched(source);
        let (query, case) = (&self.query.text, Case::Insensitive);
        Markdown::find_with_transform(source, query, case, Dialect::new(), &written)
    }

    fn current(&self, count: usize) -> Option<usize> {
        (count > 0).then(|| self.current.min(count - 1))
    }
}

fn field_key(view: &str) -> String {
    format!("{view}.find.input")
}

fn match_key(view: &str, at: usize) -> String {
    format!("{view}.find.match.{at}")
}

pub(crate) fn finding<'r>(readings: &'r super::Readings, view: &str) -> Option<&'r Finding> {
    readings.finds.get(view).filter(|f| f.open)
}

pub(crate) fn open(state: &mut State, view: &str, tx: &mut Tx) {
    let finding = state.readings.finds.entry(view.to_owned()).or_default();
    finding.open = true;
    finding.query.anchor = 0;
    finding.query.focus = finding.query.text.len();
    finding.query.focused = true;
    state.readings.revision += 1;
    tx.focus(field_key(view), false);
}

pub(crate) fn close(state: &mut State, view: &str, tx: &mut Tx) -> bool {
    let Some(finding) = state.readings.finds.get_mut(view).filter(|f| f.open) else {
        return false;
    };
    finding.open = false;
    finding.query.focused = false;
    hand_back(view, tx);
    state.readings.revision += 1;
    true
}

fn hand_back(view: &str, tx: &mut Tx) {
    match crate::garden::home_of(view) {
        Some(home) => tx.focus(home, false),
        None => tx.blur(),
    }
}

pub(crate) fn step(state: &mut State, view: &str, source: &Source, forward: bool, tx: &mut Tx) {
    select(
        state,
        view,
        source,
        |current, count| {
            current.map(|at| {
                if forward {
                    (at + 1) % count
                } else {
                    (at + count - 1) % count
                }
            })
        },
        tx,
    );
}

fn select(
    state: &mut State,
    view: &str,
    source: &Source,
    pick: impl FnOnce(Option<usize>, usize) -> Option<usize>,
    tx: &mut Tx,
) {
    let (Some(finding), Some(text)) = (finding(&state.readings, view), source(state)) else {
        return;
    };
    let matches = finding.matches(text);
    let Some(current) = pick(finding.current(matches.len()), matches.len()) else {
        return;
    };
    let folds = matches
        .get(current)
        .and_then(|ranges| ranges.first())
        .map_or_else(Vec::new, |range| enclosing_folds(text, range.start));
    state.readings.finds.get_mut(view).unwrap().current = current;
    state.readings.revision += 1;
    for fold in folds {
        state.readings.fold(view, fold, true);
    }
    tx.scroll_center(match_key(view, current));
}

fn enclosing_folds(source: &str, at: usize) -> Vec<usize> {
    let mut offsets = attn_ui::markdown::enclosing_details(source, at);
    if !offsets.is_empty() {
        let order = super::details_order(source);
        for offset in &mut offsets {
            *offset = order(*offset);
        }
    }
    offsets
}

pub(crate) fn highlights(
    finding: Option<&Finding>,
    source: &str,
    view: &str,
) -> Vec<(Vec<Range<usize>>, Highlight)> {
    let Some(finding) = finding else {
        return Vec::new();
    };
    let matches = finding.matches(source);
    let current = finding.current(matches.len());
    matches
        .into_iter()
        .enumerate()
        .map(|(at, ranges)| {
            let wash = if Some(at) == current {
                Highlight::current()
            } else {
                Highlight::new()
            };
            (ranges, wash.key(match_key(view, at)))
        })
        .collect()
}

pub(crate) fn bar(view: &str, finding: &Finding, count: usize, source: Source, t: &Tokens) -> El {
    let (edit, edited, keyed) = (view.to_owned(), view.to_owned(), view.to_owned());
    let typed = source.clone();
    let changed = source.clone();
    let field = TextInput::new(&finding.query)
        .key(field_key(view))
        .label("Find in document")
        .placeholder("Find")
        .on_edit(move |state: &mut State| {
            state.readings.revision += 1;
            &mut state.readings.finds.entry(edit.clone()).or_default().query
        })
        .on_change(move |state: &mut State, tx: &mut Tx| {
            select(state, &edited, &changed, |_, _| Some(0), tx);
        })
        .on_key(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            field_key_pressed(state, &keyed, &typed, ev, tx)
        });
    let said = match finding.current(count) {
        Some(at) => format!("{}/{count}", at + 1),
        None => "0/0".into(),
    };
    let stepper = |part: &str, glyph: &'static str, label: &str, forward: bool| {
        let (view, source) = (view.to_owned(), source.clone());
        button(view.clone(), part, glyph, label, t, move |state, tx| {
            step(state, &view, &source, forward, tx)
        })
    };
    let closes = view.to_owned();
    let bar = TerminalBar::new(format!("{view}.find"))
        .field(field, FIELD_W, t)
        .count(format!("{view}.find.count"), said, t)
        .push(stepper(
            "prev",
            attn_ui::glyph::PREVIOUS,
            "Previous match",
            false,
        ))
        .push(stepper("next", attn_ui::glyph::NEXT, "Next match", true))
        .push(button(
            view.to_owned(),
            "close",
            attn_ui::glyph::TIMES,
            "Close find",
            t,
            move |state, tx| {
                close(state, &closes, tx);
            },
        ))
        .build(t);
    TerminalBar::corner(vec![bar])
}

fn field_key_pressed(
    state: &mut State,
    view: &str,
    source: &Source,
    ev: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    let forward = match ev.key {
        Key::Escape => return close(state, view, tx),
        Key::Enter => !ev.mods.shift,
        _ => return false,
    };
    step(state, view, source, forward, tx);
    if let Some(finding) = state.readings.finds.get_mut(view) {
        finding.query.focused = false;
    }
    hand_back(view, tx);
    true
}

fn button(
    view: String,
    part: &str,
    glyph: &'static str,
    label: &str,
    t: &Tokens,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    TerminalBar::button(format!("{view}.find.{part}"), label, glyph, false)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            press(state, tx);
            if finding(&state.readings, &view).is_some() {
                tx.focus(field_key(&view), false);
            }
        })
        .build(t)
        .into()
}
