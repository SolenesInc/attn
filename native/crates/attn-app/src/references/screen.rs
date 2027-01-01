use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

use attn_client::TileKey;
use attn_ui::Tokens;
use rune::{El, Tx};
use rune_kit::Markdown;

use super::href::is_found;
use super::{Hit, Subject, Text, field, subject};
use crate::State;
use crate::files::place::From;
use crate::markdown::ids::{self, Ids};

/// The ids in the words of the screen or surface drawn at `at`, none in the sidebar, whose words
/// are only words.
pub(crate) fn of_screen(
    state: &State,
    at: &TileKey,
    t: &Tokens,
) -> Option<Rc<dyn attn_tile::References>> {
    let named = (!crate::module::is_sidebar(at)).then(|| ids::of_screen(state, at))?;
    Some(Rc::new(InScreen {
        ids: named,
        from: From::screen(state, at),
        stops: state.window.ephemeral.focus.stops_at_ids_in() == Some(at),
        t: *t,
    }))
}

#[derive(Clone)]
struct InScreen {
    ids: Ids,
    from: From,
    stops: bool,
    t: Tokens,
}

impl InScreen {
    fn known(&self, href: &str) -> Option<Subject> {
        subject(href).filter(|target| self.ids.knows(target))
    }

    fn linked(&self, words: El, named: Vec<(Range<usize>, Subject)>) -> El {
        field::Ids::found(named, self.from.clone()).on(words, &self.t)
    }

    /// `linked`, a text that only ids make a Tab stop, as one while the keyboard is in the screen.
    fn stop(&self, linked: El) -> El {
        self.ids.show();
        match self.stops {
            true => linked,
            false => linked.focusable(false),
        }
    }

    fn stop_in(&self, mut drawn: El) -> El {
        let links = drawn.text.as_ref().map_or(&[][..], |text| &text.cold.links);
        if !links.is_empty() && links.iter().all(|link| is_found(&link.id)) {
            drawn = self.stop(drawn);
        }
        for child in &mut drawn.children {
            *child = self.stop_in(std::mem::replace(child, rune::el()));
        }
        drawn
    }

    fn text(&self) -> Text {
        let from = self.from.clone();
        Text {
            ids: self.ids.clone(),
            from: from.clone(),
            opens: Rc::new(
                move |state: &mut State, href: &str, hit: &Hit, tx: &mut Tx| {
                    let target = hit.target.clone();
                    ids::open_at(state, href, target, hit.words, from.clone(), tx);
                },
            ),
        }
    }
}

impl attn_tile::References for InScreen {
    fn version(&self) -> u64 {
        let mut h = DefaultHasher::new();
        (&self.ids, &self.from, self.stops && self.ids.are_shown()).hash(&mut h);
        h.finish()
    }

    fn words(&self, words: El) -> El {
        let shown = words.text.as_ref().map(|text| text.content_str());
        let named = shown.map_or_else(Vec::new, |shown| self.ids.in_text(shown));
        match named.is_empty() {
            true => words,
            false if words.cold.focus.enabled => self.linked(words, named),
            false => self.stop(self.linked(words, named)),
        }
    }

    fn markdown(&self, read: Markdown, otherwise: Rc<dyn Fn(&str)>) -> Markdown {
        let (styled, t) = (self.clone(), self.t);
        let (pressed, menu) = (self.clone(), self.clone());
        let opens = otherwise.clone();
        ids::unmarked(read, &self.ids)
            .code_link(self.t.text_primary, {
                let ids = self.ids.clone();
                move |code| ids::whole(&ids, code)
            })
            .link_style(move |href| styled.known(href).map(|_| ids::look_of(&t)))
            .on_link_tx(
                move |_: &mut State, href: &str, tx: &mut Tx| match pressed.known(href) {
                    Some(target) => pressed.text().press(href, target, tx),
                    None => otherwise(href),
                },
            )
            .on_link_secondary(move |_: &mut State, href: &str, at, tx: &mut Tx| {
                match menu.known(href) {
                    Some(target) => menu.text().menu(href, target, at, tx),
                    None => attn_tile::link_menu::<State>(href, at, opens.clone(), tx),
                }
            })
    }

    fn document(&self, drawn: El) -> El {
        self.text().keys(self.stop_in(drawn))
    }
}
