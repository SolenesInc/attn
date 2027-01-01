use std::sync::Arc;

use attn_client::Facts;
use attn_protocol::{DesktopUpdateTileMessage, Seed, SeedCheckTally, SeedDocument};
use attn_ui::Tokens;
use attn_ui::blocks::{
    Block, Byline, Card, Entry, Head, Inline, Prose, Refusal, Section, Stack, Standing, entries,
};
use attn_ui::system::LongText;
use attn_ui::system::{
    ATTNDOC_WIDE_MEASURE, Button, FieldState, Link, Look, Said, Size, Tone, Type, WRITTEN_MEASURE,
    area_box, meter, tag, words,
};
use rune::{El, KeyEvent, Tx, col, memo, row};

use super::beds;
use super::model::{self, Index, Relation, SessionNames};
use crate::State;
use crate::attndoc::editor::chips::CommentedDiagrams;
use crate::files::place::{self, From, Thing};
use crate::markdown::diagram_comments::{DiagramComments, written_in};
use crate::references::{Subject, id_words};

pub(super) struct Sheet<'a> {
    pub(super) prefix: String,
    pub(super) view: String,
    pub(super) go: Go,
    pub(super) names: &'a SessionNames,
    pub(super) garden: &'a super::ProfileState,
    pub(super) window_garden: &'a super::Garden,
    pub(super) seeds: &'a [Arc<Seed>],
    pub(super) terminals: &'a crate::terminal::Terminals,
    pub(super) facts: &'a Facts,
    pub(super) chief: bool,
    pub(super) readings: &'a crate::markdown::Readings,
    pub(super) pictures: &'a crate::markdown::Pictures,
    pub(super) drafts: Option<&'a crate::markdown::Drafts>,
    pub(super) now_ms: i64,
    pub(super) harnesses: &'a [attn_protocol::Harness],
    pub(super) t: &'a Tokens,
}

#[derive(Clone)]
pub(super) enum Go {
    Garden,
    Tile { desktop: String, tile: String },
    Panel { ask: String },
}

impl Go {
    pub(super) fn from(&self) -> From {
        match self {
            Go::Garden => From::Desktop,
            Go::Tile { desktop, tile } => From::Beside(attn_client::TileKey {
                desktop: desktop.clone(),
                tile: tile.clone(),
            }),
            Go::Panel { ask } => From::Ask(ask.clone()),
        }
    }

    pub(super) fn to(&self, state: &mut State, id: &str, tx: &mut Tx) {
        match self {
            Go::Garden => super::drill(state, id, tx),
            Go::Panel { .. } => place::show(state, Thing::Seed(id.to_owned()), self.from(), tx),
            Go::Tile { desktop, tile } => {
                let (desktop_id, tile_id) = (desktop.clone(), tile.clone());
                let params = id.to_owned();
                state.ask(
                    |request_id| DesktopUpdateTileMessage {
                        request_id,
                        desktop_id,
                        tile_id,
                        tile_params: Some(params),
                        ..DesktopUpdateTileMessage::new()
                    },
                    |state, answer, tx| {
                        if let Err(reason) = answer.outcome() {
                            state.window.profile.garden.check_focus = None;
                            state
                                .window
                                .notify(format!("Could not open the seed: {reason}"), tx);
                        }
                    },
                    tx,
                );
            }
        }
    }
}

/// The parts of a seed page that stand under a heading of their own, which `]]` and `[[` stop
/// at besides the plan's headings.
const SECTIONS: [&str; 6] = ["plot", "authorization", "checks", "related", "files", "log"];

pub(super) fn section_headings(prefix: &str) -> Vec<String> {
    (SECTIONS.iter())
        .map(|part| format!("{prefix}.{part}.heading"))
        .collect()
}

pub(super) fn plan_key(prefix: &str, id: &str) -> String {
    format!("{prefix}.plan.{id}")
}

impl Sheet<'_> {
    pub(super) fn shown(&self, spot: &super::spot::Spot) -> super::spot::Shown<'_> {
        self.window_garden.shown(spot)
    }

    pub(super) fn key(&self, part: &str) -> String {
        format!("{}.{part}", self.prefix)
    }

    pub(super) fn note(&self, part: &str, words: impl Into<Said>) -> Block {
        Prose::empty(self.key(part), words).build(self.t)
    }

    pub(super) fn small_note(&self, part: &str, said: impl Into<String>) -> El {
        let said = said.into();
        words(said, Type::Small, self.t.text_tertiary)
            .key(self.key(part))
            .role("note")
            .wrap()
    }

    pub(super) fn section(&self, part: &str, title: &str) -> Section {
        Section::new(self.key(part), title.to_owned()).region(title)
    }

    pub(super) fn head(&self, here: &Seed, aside: Vec<El>, notes: Vec<El>) -> Head {
        let t = self.t;
        let mut facts = Byline::new().wrap();
        if let Some((sentence, _)) = model::harvest_when(here) {
            facts = facts.push(self.harvest_when(here, sentence));
        }
        let bed_name = here.bed.as_deref().filter(|b| !b.is_empty());
        let is_root = model::parent_of(here).is_empty();
        if is_root && !beds::is_automation(here) {
            let label = bed_name.unwrap_or("Unassigned");
            let bed_key = self.key("head.bed");
            let return_key = bed_key.clone();
            let seed_id = here.id.clone();
            let btn: El = Button::new(label.to_owned())
                .look(Look::Plain)
                .size(Size::Compact)
                .on_press(move |state: &mut State, tx: &mut Tx| {
                    beds::open_bed_picker(state, &seed_id, Some(return_key.clone()), tx)
                })
                .build(t)
                .key(bed_key)
                .label(format!("Bed: {label}. Press to assign bed"))
                .into();
            facts = facts.push(btn);
        } else if let Some(name) = bed_name {
            let bed_tag: El = tag(self.key("head.bed"), name.to_owned(), Tone::Neutral, t).into();
            facts = facts.push(bed_tag.help("Inherited from root plot"));
        } else if beds::is_automation(here) {
            let auto_tag: El = tag(self.key("head.bed"), "automation", Tone::Neutral, t).into();
            facts = facts.push(auto_tag);
        }
        let tender = model::tender_of(here, self.names);
        if !tender.is_empty() {
            facts = facts.said(format!("tended by {tender}"), t);
        }
        if here.planter.r#ref.as_str().starts_with("member:") {
            facts = facts.said(format!("by {}", here.planter.name), t);
        }
        if !model::is_plot(here)
            && let Some(tally) = model::check_tally(here)
        {
            facts = facts.push(self.tally(here, &tally));
        }
        let facts = facts
            .said(model::ago(&here.created_at, self.now_ms), t)
            .push(id_words(Subject::Seed(here.id.clone()), t.text_tertiary, t))
            .build(t);
        let facts = Inline::joined()
            .key(self.key("head.meta"))
            .w_full()
            .child(self.state_trigger(here))
            .child(words("·", Type::Small, t.text_dimmed).a11y_hidden())
            .child(facts.grow(1.0).min_w(0.0));
        let gone_to = self
            .garden
            .check_focus
            .as_ref()
            .is_some_and(|f| f.sheet == self.prefix && f.seed == here.id);
        let facts = if gone_to {
            facts.on_layout_tx(|state: &mut State, _, tx: &mut Tx| {
                if let Some(focus) = state.window.profile.garden.check_focus.take() {
                    tx.scroll_center(focus.check_box.clone());
                    tx.focus_and_reveal(&focus.check_box, false);
                }
            })
        } else {
            facts
        };
        let head = Head::new(self.key("head.title"), here.title.clone()).note(
            Stack::tight()
                .child(facts)
                .children(self.state_composer(here))
                .children(notes),
        );
        aside.into_iter().fold(head, Head::aside)
    }

    pub(super) fn head_after(
        &self,
        here: &Seed,
        index: &Index,
        attention: Option<beds::Attention>,
    ) -> Vec<Block> {
        let t = self.t;
        let mut after = Vec::new();
        let att = attention
            .unwrap_or_else(|| beds::AttentionIndex::of(self.facts).attention(here, index));
        let live = beds::live_session(here, &self.facts.sessions).map(|(session, agent_state)| {
            let name = self
                .names
                .get(&session.id)
                .cloned()
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| session.label.clone());
            (session.id.clone(), name, agent_state)
        });
        if let Some(strip) = beds::pulse_strip(
            self.key("head.pulse"),
            here.pulse.as_deref(),
            att,
            live,
            matches!(self.go, Go::Garden),
            t,
        ) {
            after.push(Block::custom(self.key("head.pulse.block"), strip));
        }
        if let Some(wait) = model::wait_of(here, self.now_ms) {
            let tender = model::tender_of(here, self.names);
            let card = Card::new(self.key("head.wait"))
                .standing(Standing::Resting)
                .push(super::board::wait_marker(&wait, t))
                .push(Inline::tight().children(super::wait_controls(
                    &self.key("head.wait"),
                    &here.id,
                    &tender,
                    &wait,
                    t,
                )))
                .build(t);
            after.push(Block::custom(self.key("head.wait.block"), card));
        }
        if let Some(reason) = here.reason.as_ref().filter(|r| !r.is_empty()) {
            after.push(Prose::empty(self.key("head.reason"), reason.clone()).build(t));
        }
        if model::is_plot(here) {
            let progress = Inline::loose()
                .key(self.key("head.progress"))
                .children(progress_meter(here, t))
                .child(
                    said(model::progress_words(here), t)
                        .key(self.key("head.progress.words"))
                        .role("note")
                        .label(model::progress_words(here)),
                )
                .children(model::check_tally(here).map(|tally| self.tally(here, &tally)));
            after.push(Block::custom(self.key("head.progress"), progress));
        }
        after
    }

    fn tally(&self, here: &Seed, tally: &SeedCheckTally) -> El {
        let (said_words, sentence) = (model::tally_words(tally), model::tally_sentence(tally));
        let own = here.checks.as_ref().is_some_and(|c| !c.is_empty())
            || here.shared_checks.as_ref().is_some_and(|c| !c.is_empty());
        if !own {
            return said(said_words, self.t).help(format!("checks: {sentence}"));
        }
        let (checks, heading) = (self.key("checks"), self.key("checks.heading"));
        let link: El = Link::new(self.key("head.tally"), said_words)
            .ink(self.t.text_tertiary)
            .build(self.t)
            .into();
        link.on_press(move |_: &mut State, tx: &mut Tx| {
            tx.scroll_into_view(checks.clone());
            tx.focus_and_reveal(&heading, false);
        })
        .label(format!("Checks: {sentence}"))
    }

    fn harvest_when(&self, here: &Seed, sentence: String) -> El {
        let url = here
            .harvest_when
            .as_ref()
            .map(|h| h.url.trim().to_owned())
            .unwrap_or_default();
        if url.is_empty() {
            return said(sentence, self.t);
        }
        let link: El = Link::new(self.key("head.harvest-when"), format!("{sentence} ↗"))
            .ink(self.t.text_tertiary)
            .build(self.t)
            .into();
        link.help(url.clone())
            .on_press(move |state: &mut State, tx: &mut Tx| {
                crate::markdown::links::open_held(state, &url, tx.mods(), tx)
            })
            .role("link")
            .label(sentence)
    }

    fn home_away(&self) -> Option<String> {
        crate::machine::Machines::of(self.facts).away(None)
    }

    fn log_body(&self, id: &str, body: &str) -> El {
        let view = format!("{}/log.{id}", self.view);
        let kept = self.readings.kept(&view);
        let t = *self.t;
        let body = line_breaks(body);
        let document = crate::markdown::Document {
            path: String::new(),
            session: None,
            host: None,
            away: self.home_away(),
            view,
            opens_seed: None,
            seed: None,
            part: None,
            ids: kept.ids.clone(),
            ask: None,
            placed: Vec::new(),
            notebook_root: None,
            from: self.go.from(),
        };
        crate::markdown::memo_reading(
            self.key(&format!("log.{id}.body")),
            &document,
            (body.clone(), kept.clone(), t),
            |document| {
                crate::markdown::reader(
                    &body,
                    document.clone(),
                    std::rc::Rc::default(),
                    kept,
                    None,
                    attn_ui::system::laid_across(attn_ui::system::note_style(t.text_secondary, &t)),
                    &t,
                )
            },
        )
    }

    pub(super) fn plan(&self, here: &Seed) -> Block {
        let editor_key = super::plan_editor::editor_key(&self.prefix);
        if super::plan_editor::active_for(self.facts, here)
            && let Some(surface) = self.window_garden.plan_editors.get(&editor_key)
            && surface.seed_id == here.id
        {
            return self.a1_plan(here, &editor_key, surface);
        }
        if here.body.trim().is_empty() {
            return self.note("body.empty", "No body — the title is the whole seed.");
        }
        let body = here.body.clone();
        let view = self.view.clone();
        let key = self.key("plan");
        let t = *self.t;
        let kept = self.readings.kept(&view);
        let in_card = matches!(self.go, Go::Tile { .. });
        let width = kept.width.map(|w| w as f32);
        let (padding, text_width) = if in_card {
            let (padding, text) = attn_ui::blocks::document_inside(width.unwrap_or(0.0));
            (padding, width.map(|_| text))
        } else {
            (Default::default(), width)
        };
        let measure = match self.go {
            Go::Garden => super::view::READER_TEXT,
            Go::Tile { .. } | Go::Panel { .. } => attn_ui::blocks::DOCUMENT,
        };
        let style = attn_ui::system::laid_out_as_set(
            attn_ui::system::note_style(t.text_primary, &t),
            measure,
            text_width,
            &t,
        );
        let pictures = self.pictures.of_seed(&here.id);
        let pictured = self.pictures.revision;
        let finding = crate::markdown::find::finding(self.readings, &view);
        let found = crate::markdown::find::highlights(finding, &body, &view);
        let document = crate::markdown::Document {
            path: String::new(),
            session: None,
            host: None,
            away: self.home_away(),
            view: view.clone(),
            opens_seed: None,
            seed: Some(here.id.clone()),
            part: None,
            ids: kept.ids.clone(),
            ask: None,
            placed: Vec::new(),
            notebook_root: None,
            from: self.go.from(),
        };
        let read = {
            let (body, kept) = (body.clone(), kept.clone());
            move |document: &crate::markdown::Document, marking| {
                crate::markdown::reader(
                    &body,
                    document.clone(),
                    pictures.clone(),
                    kept,
                    marking,
                    style,
                    &t,
                )
            }
        };
        let shows = crate::markdown::Shows::Seed(here.id.clone());
        let plan = move |reading: El| {
            col()
                .key(key)
                .role("document")
                .label("Plan")
                .w_full()
                .on_layout_tx({
                    let (view, shows) = (view.clone(), shows.clone());
                    move |state: &mut State, [_, _, w, _], tx: &mut Tx| {
                        state.readings.measured(&view, &shows, w, tx)
                    }
                })
                .child(if in_card {
                    crate::markdown::card(padding, reading, &t)
                } else {
                    reading
                })
        };
        if let (Go::Tile { tile, .. }, Some(drafts)) = (&self.go, self.drafts) {
            let (reading, over) = crate::markdown::seed_reader(
                (drafts, self.readings),
                tile,
                (&document, &here.id, found, text_width),
                (&body, &kept, pictured, t),
                read,
                &t,
            );
            return Block::part(plan(reading).children(over)).wide();
        }
        Block::part(crate::markdown::memo_reading(
            plan_key(&self.prefix, &here.id),
            &document,
            (body.clone(), kept.clone(), pictured, t, found.clone()),
            move |document| {
                let washes = crate::markdown::Marking::washes(found);
                plan(read(document, Some(washes)))
            },
        ))
        .wide()
    }

    fn a1_plan(
        &self,
        here: &Seed,
        editor_key: &str,
        surface: &super::plan_editor::PlanSurface,
    ) -> Block {
        let editor = &surface.editor;
        let t = *self.t;
        let view = self.view.clone();
        let kept = self.readings.kept(&view);
        let in_card = matches!(self.go, Go::Tile { .. });
        let width = kept.width.map(|w| w as f32);
        let padding = if in_card {
            attn_ui::blocks::document_inside(width.unwrap_or(0.0)).0
        } else {
            Default::default()
        };
        let profile_id = if here.profile_id.is_empty() {
            self.facts.profiles.selected.as_str()
        } else {
            here.profile_id.as_str()
        };
        let chips_key = editor.has_chips().then(|| {
            (
                profile_id.to_owned(),
                Arc::as_ptr(&self.facts.garden) as usize,
                self.facts.sessions.as_ptr() as usize,
                self.facts.sessions.len(),
                self.facts.crew.as_ptr() as usize,
                self.facts.crew.len(),
            )
        });
        let (commented, over) = match (&self.go, self.drafts) {
            (Go::Tile { tile, .. }, Some(drafts)) => {
                let uri = crate::markdown::drafts::Source::Seed(here.id.clone()).uri();
                let (draft, reading) = (drafts.get(&uri), self.readings.tiles.get(tile));
                let comments = DiagramComments::of(draft, reading, tile, &t);
                let passages = draft.and_then(|draft| draft.passages.as_ref());
                let source = passages.map_or("", |(_, passages)| passages.written());
                let written = written_in(source, editor.diagrams()).into_iter().collect();
                let (frame, seen) = (self.key("plan"), format!("seed-tile.{tile}.viewport"));
                let around = (frame.as_str(), seen.as_str());
                let over = crate::markdown::annotating::in_document(
                    self.readings,
                    tile,
                    around,
                    (0.0, None),
                    &t,
                );
                (Some(CommentedDiagrams { comments, written }), over)
            }
            _ => (None, Vec::new()),
        };
        let editor_el = memo(
            editor_key.to_owned(),
            (
                here.id.clone(),
                editor.visual_key(),
                chips_key,
                &commented,
                t,
            ),
            || {
                let lookup = crate::attndoc::editor::chips::ChipLookup {
                    profile_id,
                    seeds: self.facts.garden.of(profile_id),
                    sessions: &self.facts.sessions,
                    crew: &self.facts.crew,
                    notebook_paths: &[],
                    commented: commented.as_ref(),
                };
                crate::attndoc::editor::view::view(
                    editor,
                    editor_key,
                    "Plan",
                    &lookup,
                    (
                        super::plan_editor::editor_of,
                        super::plan_editor::editor_of_mut,
                    ),
                    super::plan_editor::edited,
                    &t,
                )
            },
        );
        let content = if in_card {
            crate::markdown::card(padding, editor_el, &t)
        } else {
            editor_el
        };
        let annotations = match (&self.go, self.drafts) {
            (Go::Tile { .. }, Some(drafts)) => {
                Some(self.seed_annotations(here, editor_key, editor.is_wide(), drafts))
            }
            _ => None,
        };
        let save_error = surface
            .save_error
            .as_ref()
            .map(|err| Refusal::new(format!("{editor_key}.save-error"), err.clone()).build(&t));
        let shows = crate::markdown::Shows::Seed(here.id.clone());
        Block::part(
            col()
                .key(self.key("plan"))
                .role("document")
                .label("Plan")
                .w_full()
                .on_layout_tx({
                    let (view, shows) = (view.clone(), shows.clone());
                    move |state: &mut State, [_, _, w, _], tx: &mut Tx| {
                        state.readings.measured(&view, &shows, w, tx)
                    }
                })
                .children(save_error)
                .child(content)
                .children(annotations)
                .children(over),
        )
        .wide()
    }

    fn seed_annotations(
        &self,
        here: &Seed,
        editor_key: &str,
        wide: bool,
        drafts: &crate::markdown::Drafts,
    ) -> El {
        let t = self.t;
        let uri = crate::markdown::drafts::Source::Seed(here.id.clone()).uri();
        let marks = drafts
            .get(&uri)
            .map(|d| d.marks.as_slice())
            .unwrap_or_default();
        let max_w = if wide {
            ATTNDOC_WIDE_MEASURE
        } else {
            WRITTEN_MEASURE
        };
        let mut stack = Stack::tight()
            .key(format!("{editor_key}.annotations"))
            .w_full()
            .max_w(max_w)
            .self_center();

        let ek_start = editor_key.to_owned();
        let annotate_btn: El = Button::new("Annotate")
            .size(Size::Compact)
            .look(Look::Quiet)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                super::plan_editor::start_annotate(state, &ek_start, tx)
            })
            .build(t)
            .key(format!("{editor_key}.annotate"))
            .label("Annotate seed")
            .into();
        let mut bar = Inline::tight().w_full().child(annotate_btn);
        if !marks.is_empty() {
            bar = bar.child(
                tag(
                    format!("{editor_key}.annotations.count"),
                    format!(
                        "{} {}",
                        marks.len(),
                        if marks.len() == 1 {
                            "annotation"
                        } else {
                            "annotations"
                        }
                    ),
                    Tone::Neutral,
                    t,
                )
                .into(),
            );
        }
        stack = stack.child(bar);

        if let Some(draft) = self.window_garden.plan_editors.annotating(editor_key) {
            let ek_edit = editor_key.to_owned();
            let ek_save = editor_key.to_owned();
            let ek_cancel = editor_key.to_owned();
            let ek_key = editor_key.to_owned();
            let mut card =
                Card::new(format!("{editor_key}.annotate.composer")).standing(Standing::Resting);
            if !draft.quote.is_empty() {
                card = card.push(
                    words(format!("\"{}\"", draft.quote), Type::Small, t.text_tertiary).wrap(),
                );
            }
            let input = attn_ui::system::text_area(&draft.text)
                .key(format!("{editor_key}.annotate.input"))
                .rows(2)
                .label("Annotation comment")
                .placeholder("Add a review note on this seed...")
                .on_edit(move |state: &mut State| {
                    super::plan_editor::edit_annotate(state, &ek_edit)
                })
                .on_key(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                    if ev.key == rune::Key::Escape {
                        super::plan_editor::cancel_annotate(state, &ek_key, tx);
                        return true;
                    }
                    if ev.key == rune::Key::Enter && (ev.mods.cmd || ev.mods.ctrl) {
                        super::plan_editor::submit_annotate(state, &ek_key, tx);
                        return true;
                    }
                    false
                });
            let save_btn: El = Button::new("Save note")
                .size(Size::Compact)
                .look(Look::Primary)
                .disabled(draft.text.text.trim().is_empty())
                .on_press(move |state: &mut State, tx: &mut Tx| {
                    super::plan_editor::submit_annotate(state, &ek_save, tx)
                })
                .build(t)
                .key(format!("{editor_key}.annotate.save"))
                .into();
            let cancel_btn: El = Button::new("Cancel")
                .size(Size::Compact)
                .look(Look::Quiet)
                .on_press(move |state: &mut State, tx: &mut Tx| {
                    super::plan_editor::cancel_annotate(state, &ek_cancel, tx)
                })
                .build(t)
                .key(format!("{editor_key}.annotate.cancel"))
                .into();
            card = card
                .push(area_box(input, FieldState::Ready, t))
                .push(Inline::tight().child(save_btn).child(cancel_btn));
            stack = stack.child(card.build(t));
        }

        for mark in marks {
            let mark_id = mark.id.clone();
            let label = crate::markdown::marks::label_text(mark);
            let comment = mark
                .text
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let quote = mark
                .anchor
                .as_ref()
                .map(|a| a.exact.trim())
                .filter(|s| !s.is_empty());
            let mut body_stack = Stack::tight().w_full();
            if let Some(q) = quote {
                body_stack = body_stack
                    .child(words(format!("\"{q}\""), Type::Small, t.text_tertiary).wrap());
            }
            if let Some(l) = label {
                body_stack = body_stack.child(words(l, Type::Small, t.text_secondary).wrap());
            }
            if let Some(c) = comment {
                body_stack =
                    body_stack.child(words(c.to_owned(), Type::Body, t.text_primary).wrap());
            }
            let remove_id = mark_id.clone();
            let remove_btn: El = Button::new("Remove")
                .size(Size::Compact)
                .look(Look::Quiet)
                .on_press(move |state: &mut State, tx: &mut Tx| {
                    let now = tx.clock();
                    if state.drafts.remove(&remove_id, now) {
                        tx.wake_at(now);
                    }
                })
                .build(t)
                .key(format!("{editor_key}.annotation.{mark_id}.remove"))
                .label("Remove annotation")
                .into();
            let item = row().w_full().child(body_stack.grow(1.0)).child(remove_btn);
            stack = stack.child(
                Card::new(format!("{editor_key}.annotation.{mark_id}"))
                    .standing(Standing::Resting)
                    .push(item)
                    .build(t),
            );
        }

        stack
    }

    pub(super) fn seeds(&self, part: &str, title: &str, rows: Vec<Relation>) -> Option<Block> {
        self.seeds_saying(part, title, rows, |seed| Some(seed.status.clone()))
    }

    pub(super) fn seeds_saying(
        &self,
        part: &str,
        title: &str,
        rows: Vec<Relation>,
        says: impl Fn(&Seed) -> Option<String>,
    ) -> Option<Block> {
        if rows.is_empty() {
            return None;
        }
        let t = self.t;
        let mut list = Stack::tight().w_full();
        for relation in rows {
            let other: Arc<Seed> = relation.seed.clone();
            let go = self.go.clone();
            let id = other.id.clone();
            let key = if relation.label.is_empty() {
                self.key(&format!("{part}.{}", other.id))
            } else {
                self.key(&format!("{part}.{}.{}", relation.label, other.id))
            };
            let link: El = Link::new(key, other.title.clone())
                .kind(Type::Body)
                .ink(t.text_primary)
                .build(t)
                .into();
            let line = row()
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    Inline::loose()
                        .children((!relation.label.is_empty()).then(|| {
                            words(relation.label, Type::Small, t.text_tertiary).w(RELATION_LABEL)
                        }))
                        .child(
                            link.on_press(move |state: &mut State, tx: &mut Tx| {
                                go.to(state, &id, tx)
                            }),
                        )
                        .w(0.0)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .children(says(&other).map(|words| said(words, t)));
            list = list.child(line);
        }
        Some(
            self.section(part, title)
                .push(Block::custom(self.key(&format!("{part}.list")), list))
                .build(t),
        )
    }

    pub(super) fn log(&self, document: Option<&SeedDocument>, error: Option<&str>) -> Block {
        let t = self.t;
        let log = self.section("log", "Log");
        if let Some(error) = error {
            return log.push(self.note("log.error", error.to_owned())).build(t);
        }
        let Some(document) = document else {
            return log.build(t);
        };
        let mut log = log;
        if document.notes.is_empty() {
            log = log.push(self.note("log.empty", "Nothing on this seed’s log yet."));
        }
        let spoken = document
            .notes
            .iter()
            .filter(|n| n.kind != "attach" && n.kind != "detach");
        let shown: Vec<El> = spoken
            .map(|entry| {
                let who =
                    model::who_name(entry.author.r#ref.as_str(), &entry.author.name, self.names);
                let mut item = Entry::new(
                    self.key(&format!("log.{}", entry.id)),
                    who,
                    model::ago(&entry.created_at, self.now_ms),
                )
                .accent(entry.kind == "handoff");
                if entry.kind != "note" {
                    item = item.kind(entry.kind.clone());
                }
                if !entry.body.is_empty() {
                    item = item.body(self.log_body(&entry.id, &entry.body));
                }
                item.build(t)
            })
            .collect();
        if !shown.is_empty() {
            log = log.push(Block::custom(self.key("log.entries"), entries(shown)));
        }
        let withheld = (document.notes_total - document.notes.len() as i64).max(0);
        if withheld > 0 {
            log = log.push(self.note(
                "log.withheld",
                format!(
                    "{withheld} more {} on the log.",
                    if withheld == 1 { "entry" } else { "entries" }
                ),
            ));
        }
        log.build(t)
    }
}

/// How wide the name of a relation runs before the seed it names: "discovered from", the
/// longest, in `Small`.
const RELATION_LABEL: f32 = 96.0;

fn progress_meter(here: &Seed, t: &Tokens) -> Option<El> {
    let p = here.plot_progress.as_ref().filter(|p| p.total > 0)?;
    let rest = (p.total - p.done - p.growing - p.parked - p.withered).max(0);
    Some(meter([
        ((p.done - p.withered) as f32, t.text_muted),
        (p.growing as f32, t.brand),
        (p.parked as f32, t.warning),
        (p.withered as f32, t.error),
        (rest as f32, t.accent.alpha(0.5)),
    ]))
}

pub(super) fn said(said: impl Into<Said>, t: &Tokens) -> El {
    words(said, Type::Small, t.text_tertiary)
}

pub(super) fn words_field(
    written: &LongText,
    key: String,
    label: &str,
    placeholder: &str,
    lens: impl for<'a> Fn(&'a mut State) -> &'a mut LongText + 'static,
    keyed: impl Fn(&mut State, &KeyEvent, &mut Tx) -> bool + 'static,
    t: &Tokens,
) -> El {
    let area = attn_ui::system::resizable_text_area(written, lens)
        .key(key)
        .rows(2)
        .label(label.to_owned())
        .placeholder(placeholder.to_owned())
        .on_key(keyed);
    area_box(area, FieldState::Ready, t).into()
}

pub(crate) fn line_breaks(body: &str) -> String {
    let mut fence: Option<&str> = None;
    let lines: Vec<&str> = body.lines().collect();
    let mut out = String::with_capacity(body.len() + lines.len() * 2);
    for (i, line) in lines.iter().enumerate() {
        let marker = ["```", "~~~"]
            .into_iter()
            .find(|m| line.trim_start().starts_with(m));
        match (fence, marker) {
            (None, Some(m)) => fence = Some(m),
            (Some(open), Some(m)) if open == m => fence = None,
            _ => {}
        }
        out.push_str(line);
        let next_written = lines.get(i + 1).is_some_and(|n| !n.trim().is_empty());
        if fence.is_none() && marker.is_none() && !line.trim().is_empty() && next_written {
            out.push_str("  ");
        }
        out.push('\n');
    }
    out
}
