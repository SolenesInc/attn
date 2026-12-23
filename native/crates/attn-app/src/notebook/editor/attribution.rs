use std::collections::BTreeMap;
use std::ops::Range;

use attn_ui::Tokens;
use attn_ui::blocks::{Card, Inline};
use attn_ui::system::{Button, DotShape, DotSize, Look, Size, Type, dot, keycaps, words};
use rune::text::{TextDecoration, TextHighlight};
use rune::{Color, El, Key, Tx};

use super::markdown::Shown;
use super::view::Access;
use super::{Editor, Pos};
use crate::State;
use crate::notebook::live::{Author, AuthorKind, Document, Edit, Splice};

/// The widest an author's name stands in the card's head, so it stays on the dot's line: the
/// card less its padding, the dot and the gap after it.
const CARD_NAME_MAX_W: f32 = super::margin::CARD_W - 48.0;
/// The widest an author's chip stands in the status line, its dot and about twenty characters
/// of `Small`, so long session names leave the word count in place.
const STATUS_NAME_MAX_W: f32 = 160.0;
/// How much of the removed text the card quotes.
const QUOTED_CHARS: usize = 240;

#[derive(Clone, Debug, Default)]
pub(crate) struct Attribution {
    pub(crate) edits: BTreeMap<String, Edit>,
    spans: Vec<(Range<usize>, String)>,
    pieces: Vec<Piece>,
    removals: Vec<Removal>,
    pub(crate) chosen: Option<String>,
    pub(crate) dismissed: Option<(String, Pos)>,
    pub(crate) xray: bool,
    pub(crate) spotlight: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Piece {
    line: usize,
    cols: Range<usize>,
    edit: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Removal {
    at: Pos,
    edit: String,
    words: usize,
    quoted: String,
}

impl Removal {
    fn label(&self) -> String {
        match self.words {
            0 => "removed".to_owned(),
            1 => "removed 1 word".to_owned(),
            n => format!("removed {n} words"),
        }
    }
}

impl Attribution {
    pub(crate) fn follow<'a>(
        &mut self,
        document: &Document,
        pending: impl Iterator<Item = &'a Splice> + Clone,
        lines: &[String],
    ) {
        let starts: Vec<usize> = lines
            .iter()
            .scan(0, |at, line| {
                let start = *at;
                *at += line.len() + 1;
                Some(start)
            })
            .collect();
        let place = |offset: usize| {
            let line = starts.partition_point(|&s| s <= offset).saturating_sub(1);
            Pos::new(
                line,
                offset.saturating_sub(starts[line]).min(lines[line].len()),
            )
        };
        self.edits = document.edits.clone();
        self.spans = document
            .fragment
            .spans
            .iter()
            .filter_map(|s| {
                let start = carried(s.start, pending.clone(), Edge::Start);
                let end = carried(s.end, pending.clone(), Edge::End);
                (start < end).then(|| (start..end, s.edit.clone()))
            })
            .collect();
        self.pieces = Vec::new();
        for (range, edit) in &self.spans {
            let (a, b) = (place(range.start), place(range.end));
            for (line, text) in lines.iter().enumerate().take(b.line + 1).skip(a.line) {
                let from = if line == a.line { a.col } else { 0 };
                let to = if line == b.line { b.col } else { text.len() };
                if from < to {
                    self.pieces.push(Piece {
                        line,
                        cols: from..to,
                        edit: edit.clone(),
                    });
                }
            }
        }
        let edits = &self.edits;
        let waiting = |id: &str| edits.get(id).is_some_and(|e| !e.reviewed);
        self.removals = document
            .fragment
            .tombstones
            .iter()
            .filter(|t| waiting(&t.edit))
            .map(|t| Removal {
                at: place(carried(t.at, pending.clone(), Edge::End)),
                edit: t.edit.clone(),
                words: t.removed.text.split_whitespace().count(),
                quoted: quote(&t.removed.text),
            })
            .collect();
        if self.chosen.as_deref().is_some_and(|id| !waiting(id)) {
            self.chosen = None;
        }
    }

    pub(crate) fn waiting(&self) -> Vec<(Pos, &str)> {
        let mut first: BTreeMap<&str, Pos> = BTreeMap::new();
        let places = self
            .pieces
            .iter()
            .map(|p| (Pos::new(p.line, p.cols.start), p.edit.as_str()))
            .chain(self.removals.iter().map(|r| (r.at, r.edit.as_str())));
        for (at, id) in places {
            if self.unreviewed(id) {
                let kept = first.entry(id).or_insert(at);
                *kept = (*kept).min(at);
            }
        }
        let mut order: Vec<(Pos, &str)> = first.into_iter().map(|(id, at)| (at, id)).collect();
        order.sort();
        order
    }

    pub(crate) fn hidden_mark(
        &self,
        lines: Range<usize>,
        removals_only: bool,
        t: &Tokens,
    ) -> Option<Color> {
        let pieces = self
            .pieces
            .iter()
            .filter(|_| !removals_only)
            .filter(|p| lines.contains(&p.line))
            .map(|p| p.edit.as_str());
        let removals = self
            .removals
            .iter()
            .filter(|r| lines.contains(&r.at.line))
            .map(|r| r.edit.as_str());
        let id = pieces.chain(removals).find(|id| self.unreviewed(id))?;
        Some(author_color(&self.edits.get(id)?.author, t))
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.spans.is_empty() && self.removals.is_empty()
    }

    fn unreviewed(&self, id: &str) -> bool {
        self.edits.get(id).is_some_and(|e| !e.reviewed)
    }

    pub(crate) fn waiting_lines(&self) -> Vec<(usize, &Author)> {
        let mut lines: Vec<(Pos, &str)> = self
            .pieces
            .iter()
            .filter(|p| self.unreviewed(&p.edit))
            .map(|p| (Pos::new(p.line, p.cols.start), p.edit.as_str()))
            .chain(self.removals.iter().map(|r| (r.at, r.edit.as_str())))
            .collect();
        lines.sort();
        lines.dedup_by_key(|(at, _)| at.line);
        lines
            .into_iter()
            .filter_map(|(at, id)| Some((at.line, &self.edits.get(id)?.author)))
            .collect()
    }

    pub(crate) fn edited_inside(&self, splices: &[Splice]) -> Vec<String> {
        let mut spans: Vec<(Range<usize>, &str)> = self
            .spans
            .iter()
            .filter(|(_, id)| self.unreviewed(id))
            .map(|(r, id)| (r.clone(), id.as_str()))
            .collect();
        let mut touched: Vec<String> = Vec::new();
        for s in splices {
            for (r, id) in &spans {
                let inside = if s.del > 0 {
                    s.at < r.end && r.start < s.at + s.del
                } else {
                    r.start < s.at && s.at < r.end
                };
                if inside && !touched.iter().any(|t| t == id) {
                    touched.push((*id).to_owned());
                }
            }
            for (r, _) in &mut spans {
                *r = carried(r.start, std::iter::once(s), Edge::Start)
                    ..carried(r.end, std::iter::once(s), Edge::End);
            }
        }
        touched
    }

    fn removals_on(&self, line: usize) -> &[Removal] {
        let from = self.removals.partition_point(|r| r.at.line < line);
        let to = self.removals.partition_point(|r| r.at.line <= line);
        &self.removals[from..to]
    }

    fn pieces_on(&self, line: usize) -> &[Piece] {
        let from = self.pieces.partition_point(|p| p.line < line);
        let to = self.pieces.partition_point(|p| p.line <= line);
        &self.pieces[from..to]
    }

    fn at(&self, p: Pos) -> Option<&str> {
        let pieces = self
            .pieces_on(p.line)
            .iter()
            .filter(|piece| piece.cols.start <= p.col && p.col <= piece.cols.end)
            .map(|piece| piece.edit.as_str());
        let removals = self
            .removals_on(p.line)
            .iter()
            .filter(|r| r.at == p)
            .map(|r| r.edit.as_str());
        let mut found: Vec<&str> = pieces.chain(removals).collect();
        found.sort_by_key(|id| !self.unreviewed(id));
        found.first().copied()
    }

    pub(crate) fn put_pills(&self, line: usize, shown: &mut Shown) {
        for removal in self.removals_on(line) {
            let at = shown.to_display(removal.at.col);
            let pill = shown.put_in(at, &format!(" {} ", removal.label()));
            shown
                .removals
                .push((pill.start + 1..pill.end - 1, removal.edit.clone()));
        }
    }

    pub(crate) fn decorate(
        &self,
        line: usize,
        shown: &Shown,
        t: &Tokens,
    ) -> (Vec<TextDecoration>, Vec<TextHighlight>) {
        let (mut dashes, mut tints) = (Vec::new(), Vec::new());
        for piece in self.pieces_on(line) {
            let Some(edit) = self.edits.get(&piece.edit) else {
                continue;
            };
            let ink = author_color(&edit.author, t);
            let range = shown.to_display(piece.cols.start)..shown.to_display(piece.cols.end);
            if range.is_empty() {
                continue;
            }
            if !edit.reviewed {
                dashes.push(TextDecoration::underline(range.clone()).dashed().color(ink));
            }
            let lit = self.xray
                || self
                    .spotlight
                    .as_deref()
                    .is_some_and(|who| who == author_key(&edit.author));
            if lit {
                tints.push(TextHighlight::new(range, ink.alpha(0.22)));
            }
        }
        for (range, id) in &shown.removals {
            let Some(edit) = self.edits.get(id) else {
                continue;
            };
            let ink = author_color(&edit.author, t);
            tints.push(
                TextHighlight::new(range.clone(), ink.alpha(0.12))
                    .color(ink)
                    .ring(ink.alpha(0.55), 1.0),
            );
        }
        (dashes, tints)
    }

    pub(super) fn shows_in(&self, lines: &Range<usize>) -> bool {
        let chosen = self.chosen.as_deref();
        let active_edit = |edit_id: &str| {
            chosen == Some(edit_id)
                || self.edits.get(edit_id).is_some_and(|edit| {
                    self.xray
                        || self
                            .spotlight
                            .as_deref()
                            .is_some_and(|who| who == author_key(&edit.author))
                })
        };
        self.pieces
            .iter()
            .any(|p| lines.contains(&p.line) && active_edit(&p.edit))
            || self
                .removals
                .iter()
                .any(|r| lines.contains(&r.at.line) && active_edit(&r.edit))
    }

    pub(super) fn carded(&self, editor: &Editor) -> Option<&str> {
        if !editor.focused {
            return self.chosen.as_deref();
        }
        let caret = editor.doc.caret;
        let id = self.at(caret)?;
        if self.dismissed.as_ref() == Some(&(id.to_owned(), caret)) {
            return None;
        }
        (self.unreviewed(id) || self.xray).then_some(id)
    }

    fn anchor(&self, id: &str) -> Option<usize> {
        self.pieces
            .iter()
            .filter(|p| p.edit == id)
            .map(|p| p.line)
            .chain(
                self.removals
                    .iter()
                    .filter(|r| r.edit == id)
                    .map(|r| r.at.line),
            )
            .min()
    }
}

#[derive(Clone, Copy)]
enum Edge {
    Start,
    End,
}

fn carried<'a>(mut at: usize, splices: impl Iterator<Item = &'a Splice>, edge: Edge) -> usize {
    for s in splices {
        let end = s.at + s.del;
        at = match edge {
            _ if at < s.at => at,
            Edge::End if at == s.at => at,
            _ if at >= end => at - s.del + s.ins.len(),
            Edge::Start => s.at + s.ins.len(),
            Edge::End => s.at,
        };
    }
    at
}

fn quote(removed: &str) -> String {
    let flat = removed.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(QUOTED_CHARS) {
        Some((cut, _)) => format!("{}…", &flat[..cut]),
        None => flat,
    }
}

pub(crate) fn author_key(author: &Author) -> String {
    match author.kind {
        AuthorKind::Agent if !author.session_id.is_empty() => {
            format!("agent:{}", author.session_id)
        }
        AuthorKind::Agent => format!("agent-named:{}", author.name),
        AuthorKind::Refine => "refine".to_owned(),
        AuthorKind::Unknown => "unknown".to_owned(),
        AuthorKind::User => "user".to_owned(),
    }
}

pub(crate) fn author_name(author: &Author) -> String {
    match author.kind {
        AuthorKind::Agent if !author.name.is_empty() => author.name.clone(),
        AuthorKind::Agent => "An agent".to_owned(),
        AuthorKind::Refine => "Refine".to_owned(),
        AuthorKind::Unknown => "Outside attn".to_owned(),
        AuthorKind::User => "You".to_owned(),
    }
}

pub(crate) fn author_color(author: &Author, t: &Tokens) -> Color {
    match author.kind {
        AuthorKind::Refine => t.merged,
        AuthorKind::Agent => {
            let inks = [t.warning, t.success, t.state_waiting, t.brand];
            let seed = author_key(author).bytes().fold(0x811c_9dc5_u32, |h, b| {
                (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
            });
            inks[seed as usize % inks.len()]
        }
        AuthorKind::Unknown | AuthorKind::User => t.text_tertiary,
    }
}

pub(crate) fn card_key(editor: &str) -> String {
    format!("{editor}.review")
}

pub(crate) fn card(editor: &Editor, key: &str, now_ms: i64, t: &Tokens) -> Option<(usize, El)> {
    let attribution = &editor.attribution;
    let id = attribution.carded(editor)?;
    let line = super::view::drawing_row(editor, attribution.anchor(id)?);
    let edit = attribution.edits.get(id)?;
    let ink = author_color(&edit.author, t);
    let name = author_name(&edit.author);
    let head = Inline::joined()
        .child(dot(ink, DotShape::Filled, DotSize::Small))
        .child(
            words(name.clone(), Type::Name, t.text_primary)
                .single_line()
                .truncate()
                .max_w(CARD_NAME_MAX_W),
        );
    let made = [edit.author.harness.as_str(), edit.activity.as_str()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    let ago = crate::garden::model::ago(&edit.at, now_ms);
    let state = if edit.reviewed {
        "reviewed"
    } else {
        "not reviewed yet"
    };
    let when = match ago.is_empty() {
        true => state.to_owned(),
        false => format!("{ago} · {state}"),
    };
    let removed: Vec<El> = attribution
        .removals
        .iter()
        .filter(|r| r.edit == id)
        .map(|r| {
            words(
                format!("Removed “{}”", r.quoted),
                Type::Small,
                t.text_secondary,
            )
            .wrap()
        })
        .collect();
    let card = card_key(key);
    let act =
        |said: &str, part: &str, keys: Option<&str>, run: fn(&mut State, &str, &str, &mut Tx)| {
            let (editor, edit) = (key.to_owned(), id.to_owned());
            let button = Button::new(said.to_owned())
                .size(Size::Compact)
                .look(Look::Plain);
            let button = match keys {
                Some(keys) => button.trailing(keycaps([keys], t)),
                None => button,
            };
            El::from(
                button
                    .on_press(move |state: &mut State, tx: &mut Tx| run(state, &editor, &edit, tx))
                    .build(t),
            )
            .key(format!("{card}.{part}"))
        };
    let mut actions = Inline::loose();
    if !edit.reviewed {
        actions = actions.child(act(
            "Mark reviewed",
            "reviewed",
            Some("R"),
            crate::notebook::review::mark_reviewed,
        ));
    }
    if edit.author.kind == AuthorKind::Agent && !edit.author.session_id.is_empty() {
        let session = edit.author.session_id.clone();
        actions = actions.child(
            El::from(
                Button::new("Open session")
                    .size(Size::Compact)
                    .look(Look::Plain)
                    .on_press(move |state: &mut State, tx: &mut Tx| {
                        crate::notebook::review::open_session(state, &session, tx)
                    })
                    .build(t),
            )
            .key(format!("{card}.session")),
        );
    }
    if !edit.reviewed {
        actions = actions.child(act(
            "Revert",
            "revert",
            None,
            crate::notebook::review::revert,
        ));
    }
    let (on_key, edit_id) = (key.to_owned(), id.to_owned());
    let built = Card::new(card)
        .push(head)
        .push_all((!made.is_empty()).then(|| words(made, Type::Small, t.text_secondary).wrap()))
        .push_all(removed)
        .push(words(when, Type::Small, t.text_tertiary))
        .push(actions)
        .build(t)
        .role("group")
        .label(format!("Edit by {name}"))
        .focusable(true)
        .on_key(move |state: &mut State, ev, tx: &mut Tx| {
            let plain = !(ev.mods.cmd || ev.mods.ctrl || ev.mods.alt);
            match &ev.key {
                Key::Text(said) if plain && said.eq_ignore_ascii_case("r") => {
                    crate::notebook::review::mark_reviewed(state, &on_key, &edit_id, tx);
                    true
                }
                Key::Escape => {
                    crate::notebook::review::close_card(state, &on_key, &edit_id, tx);
                    true
                }
                _ => false,
            }
        });
    Some((line, built))
}

pub(crate) fn status(
    editor: &Editor,
    key: &str,
    next_keys: Option<&str>,
    access: Access,
    t: &Tokens,
) -> Option<El> {
    let attribution = &editor.attribution;
    let mut authors: Vec<&Author> = Vec::new();
    for (_, id) in &attribution.spans {
        if let Some(edit) = attribution.edits.get(id)
            && !authors
                .iter()
                .any(|a| author_key(a) == author_key(&edit.author))
        {
            authors.push(&edit.author);
        }
    }
    let waiting = attribution.waiting();
    if authors.is_empty() && waiting.is_empty() {
        return None;
    }
    let mut line = Inline::loose();
    if let Some(&(_, first)) = waiting.first() {
        let ink = attribution
            .edits
            .get(first)
            .map_or(t.text_tertiary, |e| author_color(&e.author, t));
        let said = format!("{} to review", waiting.len());
        let next = key.to_owned();
        let button = Button::new(said)
            .size(Size::Compact)
            .look(Look::Quiet)
            .leading(dot(ink, DotShape::Filled, DotSize::Small));
        let button = match next_keys {
            Some(keys) => button.trailing(keycaps([keys], t)),
            None => button,
        };
        line = line.child(
            El::from(
                button
                    .on_press(move |state: &mut State, tx: &mut Tx| {
                        crate::notebook::review::next_in(state, &next, tx);
                    })
                    .build(t),
            )
            .key(format!("{key}.to-review")),
        );
    }
    for author in authors {
        let who = author_key(author);
        let hover = key.to_owned();
        line = line.child(
            Inline::joined()
                .child(dot(
                    author_color(author, t),
                    DotShape::Filled,
                    DotSize::Small,
                ))
                .child(
                    words(author_name(author), Type::Small, t.text_tertiary)
                        .single_line()
                        .truncate(),
                )
                .max_w(STATUS_NAME_MAX_W)
                .key(format!("{key}.author.{who}"))
                .on_hover_change(move |state: &mut State, hovered: bool, _: &mut Tx| {
                    if let Some(editor) = access(state, &hover) {
                        editor.attribution.spotlight = hovered.then(|| who.clone());
                        state.notebook.revision += 1;
                    }
                }),
        );
    }
    Some(
        line.child(keycaps([crate::notebook::review::xray_key()], t))
            .child(words("authors", Type::Small, t.text_tertiary)),
    )
}
