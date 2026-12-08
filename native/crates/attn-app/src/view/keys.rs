//! The keys a view answers while its tile holds the keyboard: j and k move the highlight over
//! the view's rows, foldable headings, questions, clips and `one-by-one` parts, and it rests
//! on the first of them until the user moves it, so the keys below act at once; ↩ folds a
//! heading, and keeps and goes on in a `one-by-one`, where s skips and ← and → step back and on.
//! On a question, or in a `one-by-one` item that holds one, digits pick a choice and e writes the
//! text; ↩ on a file question, or f in a `one-by-one` item, chooses its file, and ⌫ takes it back;
//! ⌘↩ sends the view's answers; r starts the view's commands while they wait for the user.
//! ↩ on a list's row runs its `press:` command, and a control's letter runs its command: on the
//! highlighted row for a row's control, from anywhere for one in `:::controls`, and an entry's
//! letter puts the keyboard in its line.
//! Space plays or pauses the clip at the highlight, and Shift with ← or → moves it back or on.

use std::borrow::Cow;
use std::collections::BTreeSet;

use attn_protocol::{
    DesktopTileContentMessage, ViewCommandCall, ViewDocument, ViewPart, ViewPartEach,
};
use rune::{Key, KeyEvent, Tx};
use serde_json::Value;

use attn_client::TileKey;

use super::Commands;
use super::answers::{self, Answers, KEPT, SKIPPED};
use super::values::{Data, Scope, row_id};
use super::{TileState, draw};
use crate::State;

/// A place the highlight can rest.
#[derive(Clone)]
enum Stop {
    /// A list's heading: foldable, or offering `group-controls`, in the items around it.
    Fold {
        key: String,
        foldable: bool,
        list: Box<ViewPart>,
        trail: Vec<(Value, String)>,
    },
    /// The heading of an item of a `foldable` each, by the key its fold is kept under.
    Item(String),
    Row(String),
    /// A list's row: the list, and the items it is inside of, each with its row, then its own.
    ListRow {
        key: String,
        list: Box<ViewPart>,
        trail: Vec<(Value, String)>,
    },
    /// A `one-by-one`: the rows of its items, and what each item shows.
    Steps {
        key: String,
        rows: Vec<String>,
        blocks: Vec<ViewPart>,
    },
    /// A question outside a `one-by-one`, in the row it is in.
    Question {
        key: String,
        row: Option<String>,
        part: Box<ViewPart>,
    },
    Clip(String),
}

impl Stop {
    fn key(&self) -> String {
        match self {
            Stop::Fold { key, .. } | Stop::Item(key) => format!("{key}.head"),
            Stop::Row(key)
            | Stop::ListRow { key, .. }
            | Stop::Steps { key, .. }
            | Stop::Question { key, .. }
            | Stop::Clip(key) => key.clone(),
        }
    }
}

/// Visits `parts` and every part inside them.
pub(crate) fn each_part(parts: &[ViewPart], visit: &mut impl FnMut(&ViewPart)) {
    for part in parts {
        visit(part);
        if let Some(each) = &part.each {
            each_part(&each.blocks, visit);
        }
        if let Some(steps) = &part.one_by_one {
            each_part(&steps.blocks, visit);
        }
    }
}

fn is_question(part: &ViewPart) -> bool {
    part.question.is_some()
        || part.question_multi.is_some()
        || part.question_text.is_some()
        || part.question_file.is_some()
}

/// The markdown of `parts`' prose and pictures, with each item's values in place.
pub(crate) fn each_text(parts: &[ViewPart], scope: &Scope<'_>, out: &mut impl FnMut(String)) {
    for part in parts {
        if let Some(prose) = &part.markdown {
            out(scope.text(&prose.text));
        }
        let media = part.media.iter().map(|m| (&m.label, &m.file));
        let compared = part
            .compare
            .iter()
            .flat_map(|c| &c.media)
            .map(|m| (&m.label, &m.file));
        for (label, file) in media.chain(compared) {
            out(format!("![{}]({})", scope.text(label), scope.text(file)));
        }
        let containers = part.each.iter().map(|e| (&e.items, &e.blocks));
        let steps = part.one_by_one.iter().map(|s| (&s.items, &s.blocks));
        for (items, blocks) in containers.chain(steps) {
            for item in scope.items(items) {
                each_text(blocks, &scope.within(item), out);
            }
        }
    }
}

/// What the item of `each`, keyed `key`, whose values are `scope` and whose row is `row`, shows
/// while the folds in `folded` are folded: the key of its fold, when its heading folds it, and
/// its blocks, unless it is folded.
fn item_shows<'a>(
    each: &'a ViewPartEach,
    key: &str,
    scope: &Scope<'_>,
    row: &str,
    folded: &BTreeSet<String>,
) -> (Option<String>, Option<Cow<'a, [ViewPart]>>) {
    match draw::folding(each, key, scope, row) {
        None => (None, Some(Cow::Borrowed(&each.blocks))),
        Some(folding) => {
            let shown = !folded.contains(&folding.key);
            (
                Some(folding.key),
                shown.then_some(Cow::Owned(folding.blocks)),
            )
        }
    }
}

/// The clips `parts` draws under `prefix`, each by its key and the file it names: every shown
/// item's in an `each`, with the items `folded` names folded, and in a `one-by-one` the item `at`
/// gives for its key and its items' rows.
pub(super) fn clips(
    parts: &[ViewPart],
    scope: &Scope<'_>,
    prefix: &str,
    (at, folded): (&impl Fn(&str, &[String]) -> usize, &BTreeSet<String>),
    out: &mut Vec<(String, String)>,
) {
    for (i, part) in parts.iter().enumerate() {
        if part.problem.is_some() {
            continue;
        }
        let key = format!("{prefix}.{i}");
        if let Some(media) = &part.media {
            let file = scope.text(&media.file);
            if draw::sounds(&file) {
                out.push((key.clone(), file));
            }
        }
        for (n, media) in part.compare.iter().flat_map(|c| &c.media).enumerate() {
            let file = scope.text(&media.file);
            if draw::sounds(&file) {
                out.push((format!("{key}.{n}"), file));
            }
        }
        if let Some(each) = &part.each {
            for (n, item) in scope.items(&each.items).iter().enumerate() {
                let scope = scope.within(item);
                let (_, Some(blocks)) = item_shows(each, &key, &scope, &row_id(item, n), folded)
                else {
                    continue;
                };
                clips(&blocks, &scope, &format!("{key}.{n}"), (at, folded), out);
            }
        }
        if let Some(steps) = &part.one_by_one {
            let items = scope.items(&steps.items);
            let rows: Vec<String> = (items.iter().enumerate())
                .map(|(n, item)| row_id(item, n))
                .collect();
            let current = at(&key, &rows);
            if let Some(item) = items.get(current) {
                clips(
                    &steps.blocks,
                    &scope.within(item),
                    &format!("{key}.{current}"),
                    (at, folded),
                    out,
                );
            }
        }
    }
}

/// The places the highlight can rest in `parts`, in order, as `parts` draws them under
/// `prefix`.
fn stops(
    parts: &[ViewPart],
    (scope, trail): (&Scope<'_>, &[(Value, String)]),
    prefix: &str,
    state: &TileState,
    out: &mut Vec<Stop>,
) {
    let row = trail.last().map(|(_, row)| row.as_str());
    for (i, part) in parts.iter().enumerate() {
        if part.problem.is_some() {
            continue;
        }
        let key = format!("{prefix}.{i}");
        if part
            .media
            .as_ref()
            .is_some_and(|media| draw::sounds(&scope.text(&media.file)))
        {
            out.push(Stop::Clip(key.clone()));
        }
        for (n, media) in part.compare.iter().flat_map(|c| &c.media).enumerate() {
            if draw::sounds(&scope.text(&media.file)) {
                out.push(Stop::Clip(format!("{key}.{n}")));
            }
        }
        if is_question(part) {
            out.push(Stop::Question {
                key: key.clone(),
                row: row.map(str::to_owned),
                part: Box::new(part.clone()),
            });
        }
        if let Some(list) = &part.list {
            let items = scope.items(&list.items);
            let headed = i
                .checked_sub(1)
                .and_then(|above| parts[above].markdown.as_ref())
                .is_some_and(|prose| draw::last_heading(&scope.text(&prose.text)).is_some());
            let shown = !items.is_empty() || list.slots.empty.is_some();
            let foldable = list.foldable == Some(true);
            let has_group_controls = list
                .slots
                .group_controls
                .as_deref()
                .is_some_and(|calls| !calls.is_empty());
            if headed && shown && (foldable || has_group_controls) {
                out.push(Stop::Fold {
                    key: key.clone(),
                    foldable,
                    list: Box::new(part.clone()),
                    trail: trail.to_vec(),
                });
            }
            if !state.folded.contains(&key) {
                out.extend(items.iter().enumerate().map(|(n, item)| {
                    let mut trail = trail.to_vec();
                    trail.push((item.clone(), row_id(item, n)));
                    Stop::ListRow {
                        key: format!("{key}.row.{n}"),
                        list: Box::new(part.clone()),
                        trail,
                    }
                }));
            }
        }
        if let Some(table) = &part.table {
            let rows = scope.items(&table.items).len();
            out.extend((0..rows).map(|n| Stop::Row(format!("{key}.row.{n}"))));
        }
        if let Some(each) = &part.each {
            for (n, item) in scope.items(&each.items).iter().enumerate() {
                let row = row_id(item, n);
                let scope = scope.within(item);
                let (head, blocks) = item_shows(each, &key, &scope, &row, &state.folded);
                out.extend(head.map(Stop::Item));
                let Some(blocks) = blocks else { continue };
                let mut inside = trail.to_vec();
                inside.push((item.clone(), row));
                stops(
                    &blocks,
                    (&scope, &inside),
                    &format!("{key}.{n}"),
                    state,
                    out,
                );
            }
        }
        if let Some(steps) = &part.one_by_one {
            let items = scope.items(&steps.items);
            out.push(Stop::Steps {
                key,
                rows: (items.iter().enumerate())
                    .map(|(n, item)| row_id(item, n))
                    .collect(),
                blocks: steps.blocks.clone(),
            });
        }
    }
}

/// The stops of `view` on the tile `tile`, and the one the highlight rests on: where the user
/// moved it while it is still a stop, or else the first.
fn resting_stop(view: &ViewDocument, tile: &str, state: &TileState) -> (Vec<Stop>, Option<usize>) {
    let data = Data::of(view);
    let mut found = Vec::new();
    stops(
        &view.parts,
        (&data.scope(0), &[]),
        &format!("tile.{tile}.view"),
        state,
        &mut found,
    );
    let moved =
        (state.highlight.as_ref()).and_then(|key| found.iter().position(|s| &s.key() == key));
    let at = moved.or((!found.is_empty()).then_some(0));
    (found, at)
}

fn see_stop(key: &str, target: Option<&str>, first: &mut Option<String>) -> bool {
    if first.is_none() {
        *first = Some(key.to_owned());
        if target.is_none() {
            return true;
        }
    }
    target == Some(key)
}

fn find_highlight(
    parts: &[ViewPart],
    scope: &Scope<'_>,
    prefix: &str,
    state: &TileState,
    target: Option<&str>,
    first: &mut Option<String>,
) -> bool {
    for (i, part) in parts.iter().enumerate() {
        if part.problem.is_some() {
            continue;
        }
        let key = format!("{prefix}.{i}");
        if part
            .media
            .as_ref()
            .is_some_and(|media| draw::sounds(&scope.text(&media.file)))
            && see_stop(&key, target, first)
        {
            return true;
        }
        for (n, media) in part.compare.iter().flat_map(|c| &c.media).enumerate() {
            if draw::sounds(&scope.text(&media.file))
                && see_stop(&format!("{key}.{n}"), target, first)
            {
                return true;
            }
        }
        if is_question(part) && see_stop(&key, target, first) {
            return true;
        }
        if let Some(list) = &part.list {
            let items = scope.items(&list.items);
            let headed = i
                .checked_sub(1)
                .and_then(|above| parts[above].markdown.as_ref())
                .is_some_and(|prose| draw::last_heading(&scope.text(&prose.text)).is_some());
            let shown = !items.is_empty() || list.slots.empty.is_some();
            let foldable = list.foldable == Some(true);
            let has_group_controls = list
                .slots
                .group_controls
                .as_deref()
                .is_some_and(|calls| !calls.is_empty());
            if headed
                && shown
                && (foldable || has_group_controls)
                && see_stop(&format!("{key}.head"), target, first)
            {
                return true;
            }
            if !state.folded.contains(&key) && !items.is_empty() {
                if first.is_none() {
                    *first = Some(format!("{key}.row.0"));
                    if target.is_none() {
                        return true;
                    }
                }
                if let Some(target) = target
                    && let Some(rest) = target
                        .strip_prefix(&key)
                        .and_then(|rest| rest.strip_prefix(".row."))
                    && let Ok(n) = rest.parse::<usize>()
                    && n < items.len()
                    && (n == 0 || !rest.starts_with('0'))
                {
                    return true;
                }
            }
        }
        if let Some(table) = &part.table {
            let rows = scope.items(&table.items).len();
            if rows > 0 {
                if first.is_none() {
                    *first = Some(format!("{key}.row.0"));
                    if target.is_none() {
                        return true;
                    }
                }
                if let Some(target) = target
                    && let Some(rest) = target
                        .strip_prefix(&key)
                        .and_then(|rest| rest.strip_prefix(".row."))
                    && let Ok(n) = rest.parse::<usize>()
                    && n < rows
                    && (n == 0 || !rest.starts_with('0'))
                {
                    return true;
                }
            }
        }
        if let Some(each) = &part.each {
            for (n, item) in scope.items(&each.items).iter().enumerate() {
                let scope = scope.within(item);
                let (head, blocks) =
                    item_shows(each, &key, &scope, &row_id(item, n), &state.folded);
                if head.is_some_and(|head| see_stop(&format!("{head}.head"), target, first)) {
                    return true;
                }
                if let Some(blocks) = blocks
                    && find_highlight(&blocks, &scope, &format!("{key}.{n}"), state, target, first)
                {
                    return true;
                }
            }
        }
        if part.one_by_one.is_some() && see_stop(&key, target, first) {
            return true;
        }
    }
    false
}

/// The key of the stop the highlight rests on in `view` on the tile `tile`.
pub(super) fn resting_highlight(
    view: &ViewDocument,
    tile: &str,
    state: &TileState,
) -> Option<String> {
    let data = Data::of(view);
    let target = state.highlight.as_deref();
    let mut first = None;
    let matched = find_highlight(
        &view.parts,
        &data.scope(0),
        &format!("tile.{tile}.view"),
        state,
        target,
        &mut first,
    );
    if matched {
        target.map(str::to_owned).or(first)
    } else {
        first
    }
}

/// The view tile holding the keyboard, with nothing over it: its tile and its content.
pub(super) fn held(state: &State) -> Option<(String, &attn_client::TileContent)> {
    if state.views.confirming.is_some() {
        return None;
    }
    if let Some(place) = crate::asks::panel::keys_view(state) {
        let content = state.facts.tile_contents.get(&place)?;
        content.message.view.as_ref()?;
        return Some((place.tile, content));
    }
    if !state.window.tiles_in_front() {
        return None;
    }
    let holder = state.window.keyboard.as_ref()?;
    let key = attn_client::TileKey {
        desktop: holder.desktop.clone(),
        tile: holder.pane.clone(),
    };
    let content = state.facts.tile_contents.get(&key)?;
    content.message.view.as_ref()?;
    Some((holder.pane.clone(), content))
}

/// What a question part asks: its name, its choices' labels, whether it takes several, and
/// whether it is written. A file question is not among them: ↩ or f chooses its file.
fn asked(part: &ViewPart) -> Option<(&str, Vec<String>, bool, bool)> {
    let labels =
        |q: &attn_protocol::AskQuestion| q.choices.iter().map(|c| c.label.clone()).collect();
    match (&part.question, &part.question_multi, &part.question_text) {
        (Some(q), _, _) => Some((&q.name, labels(&q.question), false, false)),
        (_, Some(q), _) => Some((&q.name, labels(&q.question), true, false)),
        (_, _, Some(q)) => Some((&q.name, Vec::new(), false, true)),
        _ => None,
    }
}

/// Whether the view asks anything, so it has answers to send.
pub(crate) fn asks(parts: &[ViewPart]) -> bool {
    let mut any = false;
    each_part(parts, &mut |part| {
        any |= asked(part).is_some() || part.question_file.is_some() || part.one_by_one.is_some()
    });
    any
}

/// What the user did with the row `row` of a `one-by-one` of `blocks`: skipped, changed when
/// they wrote over a question's `Value:`, or kept.
pub(crate) fn verdict(
    blocks: &[ViewPart],
    answers: &Answers<'_>,
    row: &str,
) -> Option<&'static str> {
    let changed = (blocks.iter())
        .filter_map(|b| b.question_text.as_ref().filter(|q| q.value.is_some()))
        .any(|q| answers.text_in(row, &q.name).is_some());
    match answers.step(row) {
        Some(SKIPPED) => Some("skipped"),
        _ if changed => Some("changed"),
        Some(KEPT) => Some("kept"),
        _ => None,
    }
}

/// The keys a `one-by-one` of `blocks` answers.
pub(crate) fn steps_hint(blocks: &[ViewPart]) -> String {
    let mut hint = String::from("↩ keep · s skip");
    if blocks.iter().any(|b| asked(b).is_some_and(|a| a.3)) {
        hint.push_str(" · e write");
    }
    if blocks.iter().any(|b| asked(b).is_some_and(|a| !a.3)) {
        hint.push_str(" · 1–9 pick");
    }
    if blocks.iter().any(|b| b.question_file.is_some()) {
        hint.push_str(" · f file");
    }
    hint.push_str(" · ← →");
    hint
}

/// The question of `blocks` the keys reach in a `one-by-one` item keyed `item`: the first
/// written one for e, the first with choices for a digit, with its key.
fn question_in<'a>(
    blocks: &'a [ViewPart],
    item: &str,
    written: bool,
) -> Option<(String, &'a ViewPart)> {
    (blocks.iter().enumerate())
        .find(|(_, b)| b.problem.is_none() && asked(b).is_some_and(|a| a.3 == written))
        .map(|(i, b)| (format!("{item}.{i}"), b))
}

/// Picks the `digit`th choice of `question`, keyed `key`, in `row`; or, on a written one,
/// puts the keyboard in its field.
fn answer_with(
    state: &mut State,
    (place, row): (&TileKey, Option<String>),
    (key, question): (&str, &ViewPart),
    (digit, hands): (Option<usize>, Hands),
    tx: &mut Tx,
) -> bool {
    let Some((name, labels, many, written)) = asked(question) else {
        return false;
    };
    if written {
        if digit.is_some() || hands == Hands::Agent {
            return false;
        }
        tx.focus(draw::field_key(key), true);
        return true;
    }
    let Some(label) = digit
        .and_then(|d| d.checked_sub(1))
        .and_then(|d| labels.get(d))
    else {
        return false;
    };
    let pick = {
        let content = answers::content_of(state, place);
        let kept = content.and_then(|c| c.message.answers.as_ref());
        let answers = Answers::of(place, kept, &state.views);
        let answers = match row {
            Some(row) => answers.within(row),
            None => answers,
        };
        answers.pick(name, label, many)
    };
    pick(state, tx);
    true
}

/// The item a `one-by-one` keyed `key`, whose items are `rows`, rests on.
pub(super) fn steps_at(state: &State, place: &TileKey, key: &str, rows: &[String]) -> usize {
    let moved = state.views.of(place).steps.get(key).and_then(|s| s.at);
    let kept = answers::content_of(state, place).and_then(|c| c.message.answers.as_ref());
    resting(moved, rows, &Answers::of(place, kept, &state.views))
}

/// Where a `one-by-one` whose items are `rows` rests: where the user `moved` it, or else its
/// first item they have not kept or skipped.
pub(crate) fn resting(moved: Option<usize>, rows: &[String], answers: &Answers<'_>) -> usize {
    moved.unwrap_or_else(|| {
        rows.iter()
            .position(|r| answers.step(r).is_none())
            .unwrap_or(rows.len())
    })
}

/// What a key does to the clip at the highlight.
enum Listen {
    Toggle,
    Seek(f64),
}

/// The clip at the highlight of the view `message` shows at `place`: the first drawn at or
/// inside what the highlight is on, or else the view's first.
fn clip_at(
    state: &State,
    place: &TileKey,
    message: &DesktopTileContentMessage,
) -> Option<super::sounds::Clip> {
    let view = message.view.as_ref()?;
    let mut drawn = Vec::new();
    let tile = state.views.of(place);
    clips(
        &view.parts,
        &Data::of(view).scope(0),
        &format!("tile.{}.view", place.tile),
        (&|key, rows| steps_at(state, place, key, rows), &tile.folded),
        &mut drawn,
    );
    let highlight = tile.highlight;
    let inside = |key: &String| {
        highlight.as_ref().is_some_and(|h| {
            key == h
                || key
                    .strip_prefix(h.as_str())
                    .is_some_and(|r| r.starts_with('.'))
        })
    };
    let (_, file) = drawn
        .iter()
        .find(|(key, _)| inside(key))
        .or(drawn.first())?;
    let host = message.host.as_deref().filter(|h| !h.is_empty());
    super::clip(host, &message.path, file)
}

/// Who gives a view its key: the person at the keyboard, or an agent with `view press`, whose
/// keys do what the person's would, short of starting the view's commands and of what takes the
/// keyboard or opens a window.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hands {
    Person,
    Agent,
}

/// A key the window heard while nothing has focus, which the view tile holding the keyboard
/// takes.
pub(crate) fn on_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if tx.focused().is_some() || ev.mods.cmd || ev.mods.ctrl || ev.mods.alt {
        return false;
    }
    if let Some((tile, _)) = held(state)
        && super::script::enter(state, &tile, ev, tx)
    {
        return true;
    }
    let Some((tile, content)) = held(state) else {
        return false;
    };
    let place = TileKey {
        desktop: content.message.desktop_id.clone(),
        tile,
    };
    take(state, &place, ev, Hands::Person, tx)
}

/// The view tile at `place` takes `ev` from `hands`. Whether it did.
pub(crate) fn take(
    state: &mut State,
    place: &TileKey,
    ev: &KeyEvent,
    hands: Hands,
    tx: &mut Tx,
) -> bool {
    if hands == Hands::Agent && state.views.confirming.is_some() {
        return false;
    }
    let Some(content) = answers::content_of(state, place) else {
        return false;
    };
    if content.message.view.is_none() {
        return false;
    }
    let tile = place.tile.clone();
    let place = place.clone();
    let heard = match (&ev.key, ev.mods.shift) {
        (Key::Text(text), _) if text == " " => Some(Listen::Toggle),
        (Key::Left, true) => Some(Listen::Seek(-super::sounds::SEEK_SECONDS)),
        (Key::Right, true) => Some(Listen::Seek(super::sounds::SEEK_SECONDS)),
        _ => None,
    };
    if let Some(heard) = heard
        && let Some(clip) = clip_at(state, &place, &content.message)
    {
        match heard {
            Listen::Toggle => super::sounds::toggle(state, &clip),
            Listen::Seek(by) => super::sounds::seek(state, &clip, by),
        }
        return true;
    }
    let view = content.message.view.as_ref().expect("held holds a view");
    let (found, at) = resting_stop(view, &tile, &state.views.of(&place));
    let here = at.and_then(|at| found.get(at)).cloned();
    let typed = match &ev.key {
        Key::Text(text) => text.as_str(),
        _ => "",
    };
    let digit = typed.parse::<usize>().ok().filter(|d| (1..=9).contains(d));
    let waits = super::start::waits(view);
    let header: Vec<(String, i64, Vec<ViewCommandCall>)> = (view.parts.iter().enumerate())
        .filter(|(_, part)| part.problem.is_none())
        .filter_map(|(i, part)| {
            Some((
                format!("tile.{tile}.view.{i}"),
                part.line,
                part.controls.as_ref()?.controls.clone(),
            ))
        })
        .collect();
    enum EntryKey {
        Ready,
        Unavailable(String),
        Busy,
    }
    let lines: Vec<(String, char, EntryKey)> = {
        let ran = content.message.view_commands.as_deref().unwrap_or_default();
        let commands = Commands::of(
            &place,
            view,
            ran,
            &state.views.entries,
            state.window.follow_next_turn,
        );
        (view.parts.iter().enumerate())
            .filter(|(_, part)| part.problem.is_none())
            .filter_map(|(i, part)| {
                let entry = part.entry.as_ref()?;
                let letter = commands.letter(&entry.command.command)?;
                let phase = match commands.at(part.line).phase(&entry.command) {
                    super::commands::Phase::Unavailable(why) => EntryKey::Unavailable(why),
                    super::commands::Phase::Busy => EntryKey::Busy,
                    _ => EntryKey::Ready,
                };
                Some((
                    draw::field_key(&format!("tile.{tile}.view.{i}")),
                    letter,
                    phase,
                ))
            })
            .collect()
    };
    match (&ev.key, typed, here) {
        (_, "r", _) if waits => {
            hands == Hands::Person && {
                super::start::start(state, &place.desktop, &tile);
                true
            }
        }
        (Key::Down, _, _) | (_, "j", _) => {
            let Some(at) = at else { return false };
            highlight(state, &place, &found, at + 1, tx)
        }
        (Key::Up, _, _) | (_, "k", _) => {
            let Some(at) = at else { return false };
            highlight(state, &place, &found, at.saturating_sub(1), tx)
        }
        (
            Key::Enter,
            _,
            Some(
                Stop::Fold {
                    key,
                    foldable: true,
                    ..
                }
                | Stop::Item(key),
            ),
        ) => {
            toggle_fold(state, &place, &key);
            true
        }
        (
            Key::Left,
            _,
            Some(
                Stop::Fold {
                    key,
                    foldable: true,
                    ..
                }
                | Stop::Item(key),
            ),
        ) => {
            fold(state, &place, &key, true);
            true
        }
        (
            Key::Right,
            _,
            Some(
                Stop::Fold {
                    key,
                    foldable: true,
                    ..
                }
                | Stop::Item(key),
            ),
        ) => {
            fold(state, &place, &key, false);
            true
        }
        (Key::Enter, _, Some(Stop::Steps { key, rows, .. })) => {
            step(state, &place, (&key, &rows), Verdict::Keep, tx)
        }
        (_, "s", Some(Stop::Steps { key, rows, .. })) => {
            step(state, &place, (&key, &rows), Verdict::Skip, tx)
        }
        (Key::Left, _, Some(Stop::Steps { key, rows, .. })) => {
            step(state, &place, (&key, &rows), Verdict::Back, tx)
        }
        (Key::Right, _, Some(Stop::Steps { key, rows, .. })) => {
            step(state, &place, (&key, &rows), Verdict::On, tx)
        }
        (_, "f", Some(Stop::Steps { key, rows, blocks })) => {
            let at = steps_at(state, &place, &key, &rows);
            let file = (blocks.iter())
                .find_map(|b| b.question_file.as_ref().filter(|_| b.problem.is_none()));
            match (rows.get(at), file) {
                (Some(row), Some(file)) if hands == Hands::Person => {
                    answers::choose_file(&place, (row.clone(), file.name.clone()), tx);
                    true
                }
                _ => false,
            }
        }
        (Key::Backspace | Key::Delete, _, Some(Stop::Steps { key, rows, blocks })) => {
            let at = steps_at(state, &place, &key, &rows);
            let file = (blocks.iter())
                .find_map(|b| b.question_file.as_ref().filter(|_| b.problem.is_none()));
            match (rows.get(at), file) {
                (Some(row), Some(file)) => {
                    answers::remove_file(state, &place, (row.clone(), file.name.clone()), tx);
                    true
                }
                _ => false,
            }
        }
        (Key::Backspace | Key::Delete, _, Some(Stop::Question { row, part, .. }))
            if part.question_file.is_some() =>
        {
            let name = (part.question_file.as_ref())
                .map(|f| f.name.clone())
                .unwrap_or_default();
            answers::remove_file(state, &place, (row.unwrap_or_default(), name), tx);
            true
        }
        (Key::Enter, _, Some(Stop::Question { row, part, .. })) if part.question_file.is_some() => {
            if hands == Hands::Agent {
                return false;
            }
            let name = part
                .question_file
                .as_ref()
                .map(|f| f.name.clone())
                .unwrap_or_default();
            answers::choose_file(&place, (row.unwrap_or_default(), name), tx);
            true
        }
        (_, _, Some(Stop::Steps { key, rows, blocks })) if digit.is_some() || typed == "e" => {
            let at = steps_at(state, &place, &key, &rows);
            let Some(row) = rows.get(at).cloned() else {
                return false;
            };
            let item = format!("{key}.{at}");
            match question_in(&blocks, &item, digit.is_none()) {
                Some((question, part)) => answer_with(
                    state,
                    (&place, Some(row)),
                    (&question, part),
                    (digit, hands),
                    tx,
                ),
                None => false,
            }
        }
        (_, _, Some(Stop::Question { key, row, part }))
            if digit.is_some() || typed == "e" || ev.key == Key::Enter =>
        {
            answer_with(state, (&place, row), (&key, &part), (digit, hands), tx)
        }
        (Key::Enter, _, Some(Stop::ListRow { key, list, trail })) => {
            if let Some(call) = list.list.as_ref().and_then(|l| l.slots.press.as_ref()) {
                run_keyed(
                    state,
                    &place,
                    (list.line, &trail),
                    Some(key.as_str()),
                    |_| Some(call.clone()),
                    tx,
                );
            }
            true
        }
        (Key::Enter, _, Some(Stop::Row(_))) => true,
        (Key::Text(_), letter, here) if letter.len() == 1 => {
            let on_stop = match &here {
                Some(Stop::ListRow { key, list, trail }) => {
                    let calls = (list.list.as_ref())
                        .and_then(|l| l.slots.controls.clone())
                        .unwrap_or_default();
                    run_keyed(
                        state,
                        &place,
                        (list.line, trail),
                        Some(key.as_str()),
                        |commands| commands.lettered(&calls, letter).cloned(),
                        tx,
                    )
                }
                Some(Stop::Fold {
                    key, list, trail, ..
                }) => {
                    let calls = (list.list.as_ref())
                        .and_then(|l| l.slots.group_controls.clone())
                        .unwrap_or_default();
                    let head = format!("{key}.head");
                    run_keyed(
                        state,
                        &place,
                        (list.line, trail),
                        Some(head.as_str()),
                        |commands| commands.lettered(&calls, letter).cloned(),
                        tx,
                    )
                }
                _ => false,
            };
            let typed_into = letter.chars().next().and_then(|c| {
                lines
                    .iter()
                    .find(|(_, own, _)| own.eq_ignore_ascii_case(&c))
            });
            on_stop
                || header.iter().any(|(part_key, line, calls)| {
                    run_keyed(
                        state,
                        &place,
                        (*line, &[]),
                        Some(part_key.as_str()),
                        |commands| commands.lettered(calls, letter).cloned(),
                        tx,
                    )
                })
                || typed_into.is_some_and(|(field, _, phase)| match phase {
                    EntryKey::Ready => {
                        hands == Hands::Person && {
                            tx.focus(field.clone(), true);
                            true
                        }
                    }
                    EntryKey::Unavailable(why) => {
                        state.views.refused(&place, Some(why.clone()));
                        true
                    }
                    EntryKey::Busy => true,
                })
        }
        _ => false,
    }
}

/// Runs the command `pick` chooses from the commands of the part on `line`, in the rows of
/// `trail`, as a press of its control would. Whether `pick` chose one that applies here.
fn run_keyed(
    state: &mut State,
    place: &TileKey,
    (line, trail): (i64, &[(Value, String)]),
    from: Option<&str>,
    pick: impl FnOnce(&Commands<'_>) -> Option<ViewCommandCall>,
    tx: &mut Tx,
) -> bool {
    let run = {
        let Some(content) = answers::content_of(state, place) else {
            return false;
        };
        let Some(view) = content.message.view.as_ref() else {
            return false;
        };
        let ran = content.message.view_commands.as_deref().unwrap_or_default();
        let data = Data::of(view);
        let mut scope = data.scope(0);
        let mut commands = Commands::of(
            place,
            view,
            ran,
            &state.views.entries,
            state.window.follow_next_turn,
        )
        .at(line);
        for (item, row) in trail {
            scope = scope.within(item);
            commands = commands.within(row.clone());
        }
        let Some(call) = pick(&commands) else {
            return false;
        };
        let Some(run) = commands.keyed(&call, &scope, from) else {
            return false;
        };
        run
    };
    run(state, tx);
    true
}

/// The send key on a view tile holding the keyboard: sends its answers to the agent that opened
/// it, when it asks something and an agent did.
pub(crate) fn send_key(state: &mut State, tx: &mut Tx) -> bool {
    let Some((tile, content)) = held(state) else {
        return false;
    };
    let place = TileKey {
        desktop: content.message.desktop_id.clone(),
        tile,
    };
    let asking = (content.message.view.as_ref())
        .is_some_and(|v| super::sends(v, content.message.answers.as_ref()));
    if !asking || !bound(state, &place) {
        return false;
    }
    answers::send(state, &place, tx);
    true
}

/// Whether an agent opened the view the tile at `place` shows, so its answers can go back.
fn bound(state: &State, place: &TileKey) -> bool {
    state
        .facts
        .desktops
        .iter()
        .find(|d| d.id == place.desktop)
        .is_some_and(|d| crate::desktop::tile_session(d, &place.tile).is_some())
}

fn highlight(state: &mut State, place: &TileKey, found: &[Stop], to: usize, tx: &mut Tx) -> bool {
    let Some(stop) = found.get(to.min(found.len().saturating_sub(1))) else {
        return false;
    };
    let key = stop.key();
    state
        .views
        .change(place, |s| s.highlight = Some(key.clone()));
    tx.scroll_into_view(key);
    true
}

/// Folds or unfolds the list, or the item of a `foldable` each, keyed `list`, and puts the
/// highlight on its heading.
pub(super) fn toggle_fold(state: &mut State, place: &TileKey, list: &str) {
    let folded = state.views.of(place).folded.contains(list);
    fold(state, place, list, !folded);
}

fn fold(state: &mut State, place: &TileKey, list: &str, folded: bool) {
    state.views.change(place, |s| {
        if folded {
            s.folded.insert(list.to_owned());
        } else {
            s.folded.remove(list);
        }
        s.highlight = Some(format!("{list}.head"));
    });
}

enum Verdict {
    Keep,
    Skip,
    Back,
    On,
}

/// Moves the `one-by-one` keyed `key`, whose items are `rows`, past its item with `verdict`:
/// keeping or skipping it is an answer the home keeps. After the last item it shows what the
/// user did with each.
fn step(
    state: &mut State,
    place: &TileKey,
    (key, rows): (&str, &[String]),
    verdict: Verdict,
    tx: &mut Tx,
) -> bool {
    let count = rows.len();
    let at = steps_at(state, place, key, rows);
    let given = match verdict {
        Verdict::Keep if at < count => Some(KEPT),
        Verdict::Skip if at < count => Some(SKIPPED),
        _ => None,
    };
    state.views.change(place, |s| {
        let steps = s.steps.entry(key.to_owned()).or_default();
        steps.at = Some(match verdict {
            Verdict::Keep | Verdict::Skip if at < count => at + 1,
            Verdict::Back => at.saturating_sub(1),
            Verdict::On => (at + 1).min(count),
            _ => at,
        });
    });
    state.views.steps_revision += 1;
    if let Some(given) = given {
        answers::step(state, place, rows[at].clone(), given, tx);
    }
    true
}
