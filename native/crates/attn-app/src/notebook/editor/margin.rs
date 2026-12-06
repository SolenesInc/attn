//! The margin beside a live note (D4): a card for each suggestion on the note, at the line its
//! passage starts on, and the selection's chip that opens the refinements menu. A card holds
//! the keyboard when the user moves to it; while it does, its word diff shows in the text, Tab
//! accepts it and Esc drops it. On a page too narrow for the margin the cards sit under the
//! line their passage ends on.

use std::collections::BTreeMap;
use std::ops::Range;

use attn_ui::Tokens;
use attn_ui::blocks::{Card, Inline, Standing};
use attn_ui::system::{Button, Look, Size, Type, keycaps, words};
use rune::{El, Key, KeyEvent, TextEdit, Tx, col};
use rune_kit::{Menu, MenuItem, Placement, Spinner, TextInput};

use super::Editor;
use crate::State;
use crate::notebook::live::{Suggestion, SuggestionMode, SuggestionState};

/// How wide a margin card stands, and how far right of the text the margin sits; a page with
/// less room than both beside the text shows its cards under their lines.
pub(crate) const CARD_W: f32 = 280.0;
pub(crate) const CARD_GAP: f32 = 32.0;
/// The room between two cards the margin stacks.
const STACK_GAP: f32 = 8.0;
/// How tall a card stands before it has been laid out: a head, two lines and its actions.
const CARD_ESTIMATE: f32 = 120.0;

/// What a refinement asks the model to do with the passage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refinement {
    Tighten,
    Clarify,
    List,
    Diagram,
    Ask,
}

impl Refinement {
    /// The refinements the menu offers by name; a typed ask comes after them.
    const NAMED: [Refinement; 4] = [
        Refinement::Tighten,
        Refinement::Clarify,
        Refinement::List,
        Refinement::Diagram,
    ];

    pub(crate) fn wire(self) -> &'static str {
        match self {
            Refinement::Tighten => "tighten",
            Refinement::Clarify => "clarify",
            Refinement::List => "list",
            Refinement::Diagram => "diagram",
            Refinement::Ask => "ask",
        }
    }

    fn of(wire: &str) -> Option<Refinement> {
        [Refinement::Ask]
            .into_iter()
            .chain(Refinement::NAMED)
            .find(|r| r.wire() == wire)
    }

    fn label(self) -> &'static str {
        match self {
            Refinement::Tighten => "Tighten",
            Refinement::Clarify => "Clarify",
            Refinement::List => "Make a list",
            Refinement::Diagram => "Diagram",
            Refinement::Ask => "Ask",
        }
    }

    /// A diagram goes after the passage; everything else replaces it.
    pub(crate) fn mode(self) -> SuggestionMode {
        match self {
            Refinement::Diagram => SuggestionMode::InsertAfter,
            _ => SuggestionMode::Replace,
        }
    }
}

/// What the user does with a suggestion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    /// Puts alternative `n` in the text.
    Accept(usize),
    Dismiss,
    /// Asks again for the passage as it is now, with new words for a typed ask.
    Retry(Option<String>),
}

impl Act {
    pub(crate) fn wire(&self) -> &'static str {
        match self {
            Act::Accept(_) => "accept",
            Act::Dismiss => "dismiss",
            Act::Retry(_) => "retry",
        }
    }
}

/// The margin of a live note's editor.
#[derive(Clone, Debug, Default)]
pub(crate) struct Margin {
    /// The note is live: its selection can be refined.
    pub(crate) live: bool,
    /// The note's suggestions where they stand in the editor's text, in text order.
    pub(crate) suggestions: Vec<Suggestion>,
    /// The alternative each card shows, by suggestion; the first when it has none here.
    picked: BTreeMap<String, usize>,
    /// The suggestion whose card holds the keyboard.
    pub(crate) focused: Option<String>,
    /// The refinements menu is open over the selection.
    pub(crate) menu: bool,
    /// Words being written for a typed ask.
    pub(crate) asking: Option<Asking>,
}

/// A typed ask being written: of the selection, or the new ask of suggestion `of`.
#[derive(Clone, Debug)]
pub(crate) struct Asking {
    of: Option<String>,
    range: Range<usize>,
    pub(crate) words: TextEdit,
}

impl Margin {
    /// Takes the note's suggestions, where they stand in the editor's text.
    pub(crate) fn follow(&mut self, mut suggestions: Vec<Suggestion>) {
        suggestions.sort_by_key(|s| (s.start, s.end));
        self.picked
            .retain(|id, _| suggestions.iter().any(|s| &s.id == id));
        self.live = true;
        self.suggestions = suggestions;
    }

    fn picked(&self, s: &Suggestion) -> usize {
        self.picked
            .get(&s.id)
            .copied()
            .unwrap_or(0)
            .min(s.alternatives.len().saturating_sub(1))
    }

    /// The focused suggestion, while its card holds the keyboard.
    pub(crate) fn focused(&self) -> Option<&Suggestion> {
        let id = self.focused.as_deref()?;
        self.suggestions.iter().find(|s| s.id == id)
    }

    /// The alternative the focused card shows, when it can go in the text as it stands.
    pub(crate) fn previewed(&self) -> Option<(&Suggestion, &str)> {
        let s = self.focused()?;
        let alternative = s.alternatives.get(self.picked(s))?;
        (s.state == SuggestionState::Ready && s.mode == SuggestionMode::Replace)
            .then_some((s, alternative.as_str()))
    }
}

/// One difference between a passage and an alternative, at a byte offset of the passage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Removed(Range<usize>),
    Added(usize, String),
}

/// The most words times words a diff compares before it calls the whole passage replaced: two
/// long paragraphs of about 450 words each.
const DIFF_TRIPWIRE: usize = 200_000;

/// How `alternative` changes `asked`, word by word: the runs of words and spaces it removes and
/// adds, in order, by where they fall in `asked`.
pub(crate) fn changes(asked: &str, alternative: &str) -> Vec<Change> {
    let (a, b) = (tokens(asked), tokens(alternative));
    if a.len() * b.len() > DIFF_TRIPWIRE {
        return vec![
            Change::Removed(0..asked.len()),
            Change::Added(asked.len(), alternative.to_owned()),
        ];
    }
    let (n, m) = (a.len(), b.len());
    let mut kept = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            kept[i][j] = if a[i].1 == b[j].1 {
                kept[i + 1][j + 1] + 1
            } else {
                kept[i + 1][j].max(kept[i][j + 1])
            };
        }
    }
    let mut out: Vec<Change> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && a[i].1 == b[j].1 {
            i += 1;
            j += 1;
        } else if j < m && (i == n || kept[i][j + 1] >= kept[i + 1][j]) {
            let at = a.get(i).map_or(asked.len(), |t| t.0);
            match out.last_mut() {
                Some(Change::Added(last, words)) if *last == at => words.push_str(b[j].1),
                _ => out.push(Change::Added(at, b[j].1.to_owned())),
            }
            j += 1;
        } else {
            let range = a[i].0..a[i].0 + a[i].1.len();
            match out.last_mut() {
                Some(Change::Removed(last)) if last.end == range.start => last.end = range.end,
                _ => out.push(Change::Removed(range)),
            }
            i += 1;
        }
    }
    out
}

/// `text` cut into runs of word characters and runs of anything else, each with its offset.
fn tokens(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut word = None;
    for (at, c) in text.char_indices() {
        let is_word = c.is_alphanumeric() || c == '\'' || c == '’';
        if word.is_some_and(|w| w != is_word) {
            out.push((start, &text[start..at]));
            start = at;
        }
        word = Some(is_word);
    }
    if start < text.len() {
        out.push((start, &text[start..]));
    }
    out
}

/// The key of suggestion `id`'s card in the editor keyed `editor`.
pub(crate) fn card_key(editor: &str, id: &str) -> String {
    format!("{editor}.suggestion.{id}")
}

fn chip_key(editor: &str) -> String {
    format!("{editor}.refine")
}

fn ask_key(editor: &str) -> String {
    format!("{editor}.refine.ask")
}

/// Whether the editor's page leaves room for the margin beside the text.
pub(crate) fn beside(editor: &Editor) -> bool {
    editor.gutter >= CARD_W + CARD_GAP
}

/// One card the margin shows: where it is anchored, the line it sits under on a narrow page,
/// and whether it holds the keyboard.
struct Placed {
    key: String,
    anchor: usize,
    under: usize,
    focused: bool,
    el: El,
}

/// The line a passage of `range` ends on, which a card sits under on a narrow page.
fn last_line(editor: &Editor, range: &Range<usize>) -> usize {
    let end = editor.doc.pos(range.end);
    match end.col {
        0 if end.line > editor.doc.pos(range.start).line => end.line - 1,
        _ => end.line,
    }
}

fn cards(editor: &Editor, key: &str, t: &Tokens) -> Vec<Placed> {
    let margin = &editor.margin;
    let mut placed: Vec<Placed> = margin
        .suggestions
        .iter()
        .map(|s| {
            let range = s.start..s.end.max(s.start);
            Placed {
                key: card_key(key, &s.id),
                anchor: editor.doc.pos(range.start).line,
                under: last_line(editor, &range),
                focused: margin.focused.as_deref() == Some(s.id.as_str()),
                el: card(editor, key, s, t),
            }
        })
        .collect();
    if let Some(asking) = margin.asking.as_ref().filter(|a| a.of.is_none()) {
        placed.push(Placed {
            key: ask_key(key),
            anchor: editor.doc.pos(asking.range.start).line,
            under: last_line(editor, &asking.range),
            focused: true,
            el: ask_card(key, None, asking, t),
        });
    } else if let Some(range) = selection(editor).filter(|_| editor.focused || margin.menu) {
        placed.push(Placed {
            key: chip_key(key),
            anchor: editor.doc.pos(range.start).line,
            under: last_line(editor, &range),
            focused: true,
            el: chip(key, t),
        });
    }
    placed.sort_by_key(|p| p.anchor);
    placed
}

/// The selection, in bytes of the editor's text, when the note is live and something is
/// selected.
fn selection(editor: &Editor) -> Option<Range<usize>> {
    let (a, b) = editor.doc.range();
    let range = editor.doc.offset(a)..editor.doc.offset(b);
    (editor.margin.live && !range.is_empty()).then_some(range)
}

/// The tops of cards of `heights` anchored at `anchors`, in order: each at its anchor unless
/// the card above reaches it, then just under that card. The focused card stays at its anchor
/// and pushes the cards above it up.
fn stack(anchors: &[f32], heights: &[f32], focused: Option<usize>) -> Vec<f32> {
    let mut tops: Vec<f32> = Vec::with_capacity(anchors.len());
    for (i, &anchor) in anchors.iter().enumerate() {
        let floor = i
            .checked_sub(1)
            .map_or(f32::MIN, |p| tops[p] + heights[p] + STACK_GAP);
        tops.push(anchor.max(floor));
    }
    if let Some(f) = focused {
        tops[f] = anchors[f];
        for i in (0..f).rev() {
            tops[i] = tops[i].min(tops[i + 1] - STACK_GAP - heights[i]);
        }
        for i in f + 1..tops.len() {
            tops[i] = anchors[i].max(tops[i - 1] + heights[i - 1] + STACK_GAP);
        }
    }
    tops
}

/// The margin column right of the text of the editor keyed `key`, when its page leaves room.
pub(crate) fn column(editor: &Editor, key: &str, t: &Tokens) -> Option<El> {
    if !beside(editor) {
        return None;
    }
    let placed = cards(editor, key, t);
    if placed.is_empty() {
        return None;
    }
    let top = rune::memo::layout_with(&format!("{key}.rows"), |r| r[1]).unwrap_or(0.0);
    let anchors: Vec<f32> = placed
        .iter()
        .map(|p| {
            let line = format!("{key}.line.{}", editor.doc.id(p.anchor));
            rune::memo::layout_with(&line, |r| r[1])
                .map_or(p.anchor as f32 * editor.row_height(p.anchor), |y| y - top)
        })
        .collect();
    let heights: Vec<f32> = placed
        .iter()
        .map(|p| rune::memo::layout_size(&p.key).map_or(CARD_ESTIMATE, |[_, h]| h))
        .collect();
    let tops = stack(&anchors, &heights, placed.iter().position(|p| p.focused));
    Some(
        col()
            .key(format!("{key}.margin"))
            .absolute(editor.gutter + editor.width + CARD_GAP, 0.0)
            .w(CARD_W)
            .children(
                placed
                    .into_iter()
                    .zip(tops)
                    .map(|(p, top)| p.el.absolute(0.0, top).w(CARD_W)),
            ),
    )
}

/// The cards that sit under line `line` of the editor keyed `key`, on a page too narrow for
/// the margin.
pub(crate) fn under(editor: &Editor, key: &str, line: usize, t: &Tokens) -> Option<El> {
    if beside(editor) {
        return None;
    }
    let here: Vec<El> = cards(editor, key, t)
        .into_iter()
        .filter(|p| p.under == line)
        .map(|p| p.el.w_full().max_w(CARD_W * 1.5))
        .collect();
    (!here.is_empty()).then(|| {
        col()
            .key(format!("{key}.under.{line}"))
            .w_full()
            .gap(8.0)
            .children(here)
    })
}

/// The chip over the selection that opens the refinements menu.
fn chip(key: &str, t: &Tokens) -> El {
    let opened = key.to_owned();
    El::from(
        Button::new("Refine")
            .size(Size::Compact)
            .look(Look::Quiet)
            .trailing(keycaps([refine_keys()], t))
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                open_menu(state, &opened, tx);
            })
            .build(t),
    )
    .key(chip_key(key))
}

/// The keys that open the refinements menu, as their keycaps say them.
fn refine_keys() -> &'static str {
    match rune::KeyPlatform::current() {
        rune::KeyPlatform::Mac => "⌘K",
        _ => "Ctrl+K",
    }
}

/// Whether `ev` opens the refinements menu.
pub(crate) fn is_refine_key(ev: &KeyEvent) -> bool {
    matches!(ev.key, Key::Command('k')) && !ev.mods.shift && !ev.mods.alt
}

/// Opens the refinements menu over the selection of the editor keyed `key`. False when nothing
/// in a live note is selected.
pub(crate) fn open_menu(state: &mut State, key: &str, tx: &mut Tx) -> bool {
    let Some(editor) = crate::notebook::editor_of_mut(state, key) else {
        return false;
    };
    if selection(editor).is_none() {
        return false;
    }
    editor.margin.menu = true;
    editor.margin.asking = None;
    state.notebook.revision += 1;
    tx.focus_when_shown(format!("{key}.refine.menu-menu"), false);
    true
}

fn close_menu(state: &mut State, key: &str, tx: &mut Tx) {
    if let Some(editor) = crate::notebook::editor_of_mut(state, key) {
        editor.margin.menu = false;
    }
    state.notebook.revision += 1;
    crate::notebook::back_to_the_note(state, key, tx);
}

/// Refines the selection of the editor keyed `key` by `how`: its card shows at once, the
/// caret goes to the selection's end and the keyboard back to the text, where typing goes on.
fn run(state: &mut State, key: &str, how: Refinement, ask: String, tx: &mut Tx) {
    let Some(editor) = crate::notebook::editor_of_mut(state, key) else {
        return;
    };
    let range = match editor.margin.asking.take() {
        Some(asking) => Some(asking.range),
        None => selection(editor),
    };
    editor.margin.menu = false;
    if let Some(range) = range {
        let end = editor.doc.pos(range.end);
        editor.move_to(end, false);
        crate::notebook::live_docs::refine(state, key, range, how, ask);
    }
    state.notebook.revision += 1;
    crate::notebook::back_to_the_note(state, key, tx);
}

/// Starts a typed ask of the selection of the editor keyed `key`, or new words for suggestion
/// `of`, and puts the keyboard in its field.
fn start_ask(state: &mut State, key: &str, of: Option<String>, tx: &mut Tx) {
    let Some(editor) = crate::notebook::editor_of_mut(state, key) else {
        return;
    };
    let (range, words) = match &of {
        Some(id) => {
            let Some(s) = editor.margin.suggestions.iter().find(|s| &s.id == id) else {
                return;
            };
            (s.start..s.end, s.ask.clone())
        }
        None => {
            let Some(range) = selection(editor) else {
                return;
            };
            (range, String::new())
        }
    };
    editor.margin.menu = false;
    editor.margin.asking = Some(Asking {
        of,
        range,
        words: TextEdit::new(&words),
    });
    state.notebook.revision += 1;
    tx.focus_when_shown(ask_key(key), false);
}

/// The menu of refinements under the selection's chip of each editor that has it open.
pub(crate) fn menus(state: &State, t: &Tokens) -> Vec<El> {
    let notebook = &state.notebook;
    let surfaces = notebook
        .fullscreen
        .iter()
        .map(|s| (crate::notebook::model::SurfaceId::Fullscreen, s))
        .chain(
            notebook
                .tiles
                .iter()
                .map(|(tile, s)| (crate::notebook::model::SurfaceId::Tile(tile.clone()), s)),
        );
    let mut layer = Vec::new();
    for (id, surface) in surfaces {
        let key = crate::notebook::view::key(&id, "editor");
        let open = crate::notebook::editor_of(state, &key).is_some_and(|e| e.margin.menu);
        if !open || surface.open().is_none() {
            continue;
        }
        let item = |how: Refinement| {
            let chosen = key.clone();
            MenuItem::new(how.label())
                .key(format!("{key}.refine.{}", how.wire()))
                .on_select_tx(move |state: &mut State, tx: &mut Tx| {
                    run(state, &chosen, how, String::new(), tx)
                })
        };
        let asked = key.clone();
        let ask = MenuItem::new("Ask…")
            .key(format!("{key}.refine.ask-item"))
            .on_select_tx(move |state: &mut State, tx: &mut Tx| start_ask(state, &asked, None, tx));
        let closed = key.clone();
        let menu = Refinement::NAMED.into_iter().map(item).chain([ask]).fold(
            Menu::new(format!("{key}.refine.menu"))
                .anchor(chip_key(&key))
                .placement(Placement::BottomStart)
                .label("Refine the selection")
                .open(true)
                .on_close_tx(move |state: &mut State, tx: &mut Tx| close_menu(state, &closed, tx)),
            Menu::item,
        );
        menu.build(attn_ui::kit(t), &mut layer);
    }
    layer
}

/// A diagram's alternative as the note will draw it: its mermaid fence through the markdown
/// renderer.
fn drawn(source: &str, card: &str, t: &Tokens) -> El {
    let read = crate::markdown::diagrams(
        rune_kit::Markdown::new(source.to_owned()),
        format!("{card}.preview."),
        t,
    );
    let style = attn_ui::system::laid_out(
        attn_ui::system::read_alone_style(t.text_secondary, t),
        Some(CARD_W),
        None,
    );
    read.style(style).build(attn_ui::kit(t))
}

/// What suggestion `s` asked for, as its card names it.
fn asked_for(s: &Suggestion) -> String {
    match Refinement::of(&s.action) {
        Some(Refinement::Ask) => format!("Ask: “{}”", s.ask),
        Some(how) => how.label().to_owned(),
        None => s.action.clone(),
    }
}

fn card(editor: &Editor, key: &str, s: &Suggestion, t: &Tokens) -> El {
    let margin = &editor.margin;
    let focused = margin.focused.as_deref() == Some(s.id.as_str());
    let card = card_key(key, &s.id);
    let named = asked_for(s);
    let mut head = Inline::joined().child(
        words(named.clone(), Type::Name, t.text_primary)
            .single_line()
            .truncate()
            .max_w(CARD_W - 120.0),
    );
    let said = match s.state {
        SuggestionState::Pending => {
            head = head.child(
                Spinner::new()
                    .size(12.0)
                    .build(attn_ui::kit(t))
                    .key(format!("{card}.working")),
            );
            Some(("Refining…", t.text_tertiary))
        }
        SuggestionState::Stale => Some(("The passage changed since you asked", t.warning)),
        SuggestionState::Failed => Some(("Could not refine", t.warning)),
        SuggestionState::Ready => None,
    };
    if let Some((said, ink)) = said {
        head = head.child(words(said, Type::Small, ink).key(format!("{card}.state")));
    }
    let picked = margin.picked(s);
    let shown = s.alternatives.get(picked).map(|alt| {
        let body = match s.mode {
            SuggestionMode::InsertAfter => drawn(alt, &card, t),
            SuggestionMode::Replace => words(alt.clone(), Type::Body, t.text_primary).wrap(),
        };
        body.key(format!("{card}.alternative"))
    });
    let error = (s.state == SuggestionState::Failed && !s.error.is_empty())
        .then(|| words(s.error.clone(), Type::Small, t.text_secondary).wrap());
    let count = s.alternatives.len();
    let switch = (count > 1).then(|| {
        let step = |said: &'static str, part: &str, by: isize| {
            let (editor, id) = (key.to_owned(), s.id.clone());
            El::from(
                Button::new(said)
                    .size(Size::Compact)
                    .look(Look::Plain)
                    .on_press_tx(move |state: &mut State, _: &mut Tx| pick(state, &editor, &id, by))
                    .build(t),
            )
            .key(format!("{card}.{part}"))
        };
        Inline::joined()
            .child(step("‹", "previous", -1))
            .child(words(
                format!("{} of {count}", picked + 1),
                Type::Small,
                t.text_tertiary,
            ))
            .child(step("›", "next", 1))
    });
    let act = |said: &str, part: &str, caps: Option<&str>, what: Act| {
        let (editor, id) = (key.to_owned(), s.id.clone());
        let button = Button::new(said.to_owned())
            .size(Size::Compact)
            .look(Look::Plain);
        let button = match caps {
            Some(caps) => button.trailing(keycaps([caps], t)),
            None => button,
        };
        El::from(
            button
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    act(state, &editor, &id, what.clone(), tx)
                })
                .build(t),
        )
        .key(format!("{card}.{part}"))
    };
    let mut actions = Inline::loose();
    if s.state == SuggestionState::Ready {
        actions = actions.child(act(
            "Accept",
            "accept",
            focused.then_some("Tab"),
            Act::Accept(picked),
        ));
    }
    actions = actions.child(act(
        "Dismiss",
        "dismiss",
        focused.then_some("Esc"),
        Act::Dismiss,
    ));
    if s.state != SuggestionState::Pending {
        actions = actions.child(act("Retry", "retry", None, Act::Retry(None)));
        let (editor, id) = (key.to_owned(), s.id.clone());
        actions = actions.child(
            El::from(
                Button::new("Change the ask")
                    .size(Size::Compact)
                    .look(Look::Plain)
                    .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                        start_ask(state, &editor, Some(id.clone()), tx)
                    })
                    .build(t),
            )
            .key(format!("{card}.change")),
        );
    }
    let changing = margin
        .asking
        .as_ref()
        .filter(|a| a.of.as_deref() == Some(s.id.as_str()))
        .map(|a| ask_card(key, Some(&s.id), a, t));
    let (on_key, on_focus, id, focus_id, pressed) = (
        key.to_owned(),
        key.to_owned(),
        s.id.clone(),
        s.id.clone(),
        card.clone(),
    );
    Card::new(card)
        .standing(if focused {
            Standing::Picked
        } else {
            Standing::Resting
        })
        .push(head)
        .push_all(shown)
        .push_all(error)
        .push_all(switch.map(El::from))
        .push_all(changing)
        .push(actions)
        .build(t)
        .role("group")
        .label(format!("Suggestion: {named}"))
        .focusable(true)
        .on_press_tx(move |_: &mut State, tx: &mut Tx| tx.focus(pressed.clone(), false))
        .on_focus_change(move |state: &mut State, now: bool, _: &mut Tx| {
            if let Some(editor) = crate::notebook::editor_of_mut(state, &on_focus) {
                let margin = &mut editor.margin;
                if now {
                    margin.focused = Some(focus_id.clone());
                } else if margin.focused.as_deref() == Some(focus_id.as_str()) {
                    margin.focused = None;
                }
                state.notebook.revision += 1;
            }
        })
        .on_key(move |state: &mut State, ev, tx: &mut Tx| {
            card_key_pressed(state, &on_key, &id, ev, tx)
        })
}

fn card_key_pressed(state: &mut State, key: &str, id: &str, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let plain = !(ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.shift);
    let Some(editor) = crate::notebook::editor_of(state, key) else {
        return false;
    };
    let Some(s) = editor.margin.suggestions.iter().find(|s| s.id == id) else {
        return false;
    };
    let ready = s.state == SuggestionState::Ready;
    let picked = editor.margin.picked(s);
    match &ev.key {
        Key::Tab if plain && ready => act(state, key, id, Act::Accept(picked), tx),
        Key::Escape if plain => act(state, key, id, Act::Dismiss, tx),
        Key::Left if plain => pick(state, key, id, -1),
        Key::Right if plain => pick(state, key, id, 1),
        _ => return false,
    }
    true
}

/// Shows the alternative `by` away from the one suggestion `id`'s card shows, round.
fn pick(state: &mut State, key: &str, id: &str, by: isize) {
    let Some(editor) = crate::notebook::editor_of_mut(state, key) else {
        return;
    };
    let margin = &mut editor.margin;
    let Some(s) = margin.suggestions.iter().find(|s| s.id == id) else {
        return;
    };
    let n = s.alternatives.len();
    if n < 2 {
        return;
    }
    let now = margin.picked(s) as isize;
    let next = (now + by).rem_euclid(n as isize) as usize;
    margin.picked.insert(id.to_owned(), next);
    state.notebook.revision += 1;
}

/// Does `what` with suggestion `id` of the editor keyed `key`. Accepting or dropping gives the
/// keyboard back to the text.
fn act(state: &mut State, key: &str, id: &str, what: Act, tx: &mut Tx) {
    let leaves = matches!(what, Act::Accept(_) | Act::Dismiss);
    if let Some(editor) = crate::notebook::editor_of_mut(state, key) {
        editor.margin.asking = None;
        if leaves && editor.margin.focused.as_deref() == Some(id) {
            editor.margin.focused = None;
        }
    }
    crate::notebook::live_docs::act(state, key, id, what);
    state.notebook.revision += 1;
    if leaves {
        crate::notebook::back_to_the_note(state, key, tx);
    }
}

/// The field a typed ask is written in: of the selection when `of` is none, else the new
/// words for suggestion `of`.
fn ask_card(key: &str, of: Option<&str>, asking: &Asking, t: &Tokens) -> El {
    let (edit_key, keys_key, of) = (key.to_owned(), key.to_owned(), of.map(str::to_owned));
    let field = TextInput::new(&asking.words)
        .key(ask_key(key))
        .label("Ask for the passage")
        .placeholder("Ask for this passage…")
        .on_edit(move |state: &mut State| {
            let editor = crate::notebook::editor_of_mut(state, &edit_key).expect("the ask shows");
            &mut editor.margin.asking.as_mut().expect("the ask shows").words
        })
        .on_change(|state: &mut State, _: &mut Tx| state.notebook.revision += 1)
        .on_key(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            ask_key_pressed(state, &keys_key, of.as_deref(), ev, tx)
        });
    let field = El::from(field.build(attn_ui::kit(t)));
    if asking.of.is_some() {
        return field;
    }
    Card::new(format!("{}.card", ask_key(key)))
        .standing(Standing::Picked)
        .push(words("Ask", Type::Name, t.text_primary))
        .push(field)
        .push(words("⏎ refine · esc cancel", Type::Small, t.text_tertiary).a11y_hidden())
        .build(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(asked: &str, changes: &[Change]) -> String {
        let mut out = String::new();
        let mut at = 0;
        for change in changes {
            match change {
                Change::Removed(r) => {
                    out.push_str(&asked[at..r.start]);
                    at = r.end;
                }
                Change::Added(to, words) => {
                    out.push_str(&asked[at..*to]);
                    at = *to;
                    out.push_str(words);
                }
            }
        }
        out.push_str(&asked[at..]);
        out
    }

    /// The changes rebuild the alternative from the passage, keep the words the two share, and
    /// stay in passage order, for any pair of short texts.
    #[test]
    fn the_word_changes_turn_the_passage_into_the_alternative_and_keep_what_they_share() {
        assert_eq!(
            changes("We will probably ship it.", "We ship it."),
            vec![Change::Removed(3..17)]
        );
        let words = [
            "we", "ship", "it", "next", "week", "é", ",", ".", " ", "\n", "  ",
        ];
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for _ in 0..3000 {
            let mut text = |len: usize| -> String {
                (0..next(len)).map(|_| words[next(words.len())]).collect()
            };
            let (a, b) = (text(14), text(14));
            let got = changes(&a, &b);
            assert_eq!(apply(&a, &got), b, "{a:?} -> {b:?}: {got:?}");
            let at = |c: &Change| match c {
                Change::Removed(r) => r.start,
                Change::Added(to, _) => *to,
            };
            assert!(got.windows(2).all(|w| at(&w[0]) <= at(&w[1])), "{got:?}");
        }
    }
}

fn ask_key_pressed(
    state: &mut State,
    key: &str,
    of: Option<&str>,
    ev: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    match &ev.key {
        Key::Enter => {
            let Some(editor) = crate::notebook::editor_of_mut(state, key) else {
                return false;
            };
            let said = editor
                .margin
                .asking
                .as_ref()
                .map(|a| a.words.text.trim().to_owned())
                .unwrap_or_default();
            if said.is_empty() {
                return true;
            }
            match of {
                Some(id) => act(state, key, id, Act::Retry(Some(said)), tx),
                None => run(state, key, Refinement::Ask, said, tx),
            }
        }
        Key::Escape => {
            if let Some(editor) = crate::notebook::editor_of_mut(state, key) {
                editor.margin.asking = None;
            }
            state.notebook.revision += 1;
            crate::notebook::back_to_the_note(state, key, tx);
        }
        _ => return false,
    }
    true
}
