//! What attn reads of the window as it is laid out.
//!
//! Rune hands an answer a `Tx` whose clock stands at 0, so a wait that starts in one would be over
//! at once. Each answer here has the clock of the handler that asked. Upstream's issue
//! anomalyco/rune#12017 asks for the fix in Rune, and with it this file and its clippy bans can go.
#![expect(
    clippy::disallowed_methods,
    reason = "the one door to Rune's reads of what is laid out, whose answers come with a clock at 0"
)]

use rune::{ElementInfo, Picked, ScrollAnchor, ScrollPos, ShownLink, StateAccess, TextHit, Tx};

use crate::State;

pub(crate) trait Reads {
    fn layout_of(
        &mut self,
        key: impl Into<String>,
        answer: impl FnOnce(&mut State, Option<[f32; 4]>, &mut Tx) + 'static,
    );

    fn shown_elements(
        &mut self,
        answer: impl FnOnce(&mut State, &[ElementInfo], &mut Tx) + 'static,
    );

    /// [`Reads::shown_elements`] for a caller that has no need of the state.
    fn elements_alone(&mut self, answer: impl FnOnce(&[ElementInfo], &mut Tx) + 'static);

    fn shown_links(
        &mut self,
        prefix: impl Into<String>,
        answer: impl FnOnce(&mut State, Vec<ShownLink>, &mut Tx) + 'static,
    );

    fn topmost_under(
        &mut self,
        within: impl Into<String>,
        at: [f32; 2],
        answer: impl FnOnce(&mut State, Option<Picked>, &mut Tx) + 'static,
    );

    /// The text drawn under `at`, and the byte of it there.
    fn text_under(
        &mut self,
        within: impl Into<String>,
        at: [f32; 2],
        answer: impl FnOnce(&mut State, Option<TextHit>, &mut Tx) + 'static,
    );

    fn all_under(
        &mut self,
        within: impl Into<String>,
        at: [f32; 2],
        answer: impl FnOnce(&mut State, Vec<Picked>, &mut Tx) + 'static,
    );

    fn scrolled_to(
        &mut self,
        view: impl Into<String>,
        answer: impl FnOnce(Option<ScrollPos>, &mut Tx) + 'static,
    );

    /// The first `limit` rows in view of the virtual list keyed `list`.
    fn top_rows(
        &mut self,
        list: impl Into<String>,
        limit: usize,
        answer: impl FnOnce(Vec<ScrollAnchor>, &mut Tx) + 'static,
    );
}

impl Reads for Tx {
    fn layout_of(
        &mut self,
        key: impl Into<String>,
        answer: impl FnOnce(&mut State, Option<[f32; 4]>, &mut Tx) + 'static,
    ) {
        let asked = self.clock;
        self.read_layout(key, move |state: &mut State, laid, tx| {
            tx.clock = asked;
            answer(state, laid, tx);
        });
    }

    fn shown_elements(
        &mut self,
        answer: impl FnOnce(&mut State, &[ElementInfo], &mut Tx) + 'static,
    ) {
        let asked = self.clock;
        self.read_elements(move |state: &mut State, elements, tx| {
            tx.clock = asked;
            answer(state, elements, tx);
        });
    }

    fn elements_alone(&mut self, answer: impl FnOnce(&[ElementInfo], &mut Tx) + 'static) {
        let asked = self.clock;
        self.read_elements_erased(move |_: StateAccess<'_>, elements, tx| {
            tx.clock = asked;
            answer(elements, tx);
        });
    }

    fn shown_links(
        &mut self,
        prefix: impl Into<String>,
        answer: impl FnOnce(&mut State, Vec<ShownLink>, &mut Tx) + 'static,
    ) {
        let asked = self.clock;
        self.find_links(prefix, move |state: &mut State, links, tx| {
            tx.clock = asked;
            answer(state, links, tx);
        });
    }

    fn topmost_under(
        &mut self,
        within: impl Into<String>,
        [x, y]: [f32; 2],
        answer: impl FnOnce(&mut State, Option<Picked>, &mut Tx) + 'static,
    ) {
        let asked = self.clock;
        self.element_at_in(within, x, y, move |state: &mut State, picked, tx| {
            tx.clock = asked;
            answer(state, picked, tx);
        });
    }

    fn text_under(
        &mut self,
        within: impl Into<String>,
        [x, y]: [f32; 2],
        answer: impl FnOnce(&mut State, Option<TextHit>, &mut Tx) + 'static,
    ) {
        let asked = self.clock;
        self.text_at_in(within, x, y, false, move |state: &mut State, hit, tx| {
            tx.clock = asked;
            answer(state, hit, tx);
        });
    }

    fn all_under(
        &mut self,
        within: impl Into<String>,
        [x, y]: [f32; 2],
        answer: impl FnOnce(&mut State, Vec<Picked>, &mut Tx) + 'static,
    ) {
        let asked = self.clock;
        self.elements_at_in(within, x, y, move |state: &mut State, picked, tx| {
            tx.clock = asked;
            answer(state, picked, tx);
        });
    }

    fn scrolled_to(
        &mut self,
        view: impl Into<String>,
        answer: impl FnOnce(Option<ScrollPos>, &mut Tx) + 'static,
    ) {
        let asked = self.clock;
        self.read_scroll_offset_erased(view, move |_: StateAccess<'_>, at, tx| {
            tx.clock = asked;
            answer(at, tx);
        });
    }

    fn top_rows(
        &mut self,
        list: impl Into<String>,
        limit: usize,
        answer: impl FnOnce(Vec<ScrollAnchor>, &mut Tx) + 'static,
    ) {
        let asked = self.clock;
        self.read_anchors_erased(list, limit, move |_: StateAccess<'_>, rows, tx| {
            tx.clock = asked;
            answer(rows, tx);
        });
    }
}
