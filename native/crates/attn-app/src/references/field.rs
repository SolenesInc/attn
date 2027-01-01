use std::ops::Range;
use std::rc::Rc;

use attn_ui::Tokens;
use attn_ui::system::{Type, hover_layer, words};
use rune::{Color, El, Key, KeyEvent, Link, LinkPaint, PointerPress, Tx};

use super::action::{Drawn, Hit, Input, Opens, Part, perform};
use super::{Subject, href, subject};
use crate::State;
use crate::files::place::From;
use crate::reads::Reads;

const COPIES: &str = "id:";
const COPY_ONLY: &str = "id:here:";
const COPY_OR_OPEN: &str = "id:there:";

/// The parts of one text that show ids, each acting on its own letters. They are ranges of the
/// text, so they add no box to its layout and no control inside the row, card or button that holds
/// it, and what is not an id stays its host's.
pub(crate) struct Ids {
    links: Vec<(Range<usize>, Subject, Part)>,
    opens: Option<Opens>,
}

impl Ids {
    /// The whole of a text that is the id of what the reader is already in.
    pub(crate) fn here(target: Subject, shown: &str) -> Ids {
        Ids {
            links: vec![(0..shown.len(), target, Part::CopyOnly)],
            opens: None,
        }
    }

    /// The last place where `shown` says `id`, the id or the slug of a thing elsewhere.
    pub(crate) fn there(target: Subject, shown: &str, id: &str) -> Ids {
        let at = (!id.is_empty()).then(|| shown.rfind(id)).flatten();
        let links = at.map(|start| (start..start + id.len(), target, Part::Id));
        Ids {
            links: links.into_iter().collect(),
            opens: None,
        }
    }

    pub(crate) fn opening(mut self, opens: impl Fn(&mut State, &str, &mut Tx) + 'static) -> Ids {
        self.opens = Some(by_id(opens));
        self
    }

    /// `text` with its ids acting. `text` shows exactly the words the ids were found in.
    pub(crate) fn on(self, text: El, t: &Tokens) -> El {
        let opens = self.opens;
        let links = self.links.into_iter().filter_map(|(at, target, part)| {
            let short = target.short()?;
            Some(link(at, &target, part, &short, t))
        });
        let linked: Vec<Link> = links.collect();
        if linked.is_empty() {
            return text;
        }
        let (menu_opens, key_opens) = (opens.clone(), opens.clone());
        linked
            .into_iter()
            .fold(text, El::link)
            .on_link(move |state: &mut State, id: &str, tx: &mut Tx| {
                let Some(words) = tx.link_rect() else {
                    return;
                };
                act(state, id, words, Input::Press(tx.mods()), opens.clone(), tx);
            })
            .on_link_secondary(move |_: &mut State, id: &str, at, tx: &mut Tx| {
                let (pressed, opens) = (id.to_owned(), menu_opens.clone());
                tx.shown_links(pressed.clone(), move |state: &mut State, links, tx| {
                    let same = || links.iter().filter(|link| link.id == pressed);
                    let under = |[x, y, w, h]: &&[f32; 4]| {
                        (*x..=x + w).contains(&at.x) && (*y..=y + h).contains(&at.y)
                    };
                    let words = same().find_map(|link| link.lines.iter().find(under));
                    let focused = || same().find(|link| link.focused)?.lines.first();
                    if let Some(words) = words.or_else(focused) {
                        act(state, &pressed, *words, Input::Secondary(at), opens, tx);
                    }
                });
            })
            .on_key(move |_: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                presses_with_modifier(ev, &key_opens, tx)
            })
    }
}

/// Presses the focused id as a click holding the modifier does. Rune itself presses a focused link
/// only with a bare Enter or Space.
fn presses_with_modifier(ev: &KeyEvent, opens: &Option<Opens>, tx: &mut Tx) -> bool {
    if !is_press_with_modifier(ev) {
        return false;
    }
    let (mods, opens) = (ev.mods, opens.clone());
    tx.shown_links(COPIES, move |state: &mut State, links, tx| {
        let Some(link) = links.iter().find(|link| link.focused) else {
            return;
        };
        if let Some(words) = link.lines.first() {
            act(state, &link.id, *words, Input::Press(mods), opens, tx);
        }
    });
    true
}

pub(super) fn is_press_with_modifier(ev: &KeyEvent) -> bool {
    let presses = ev.key == Key::Enter || ev.key == Key::Text(" ".into());
    presses && crate::terminal::accelerator(ev.mods)
}

fn link(at: Range<usize>, target: &Subject, part: Part, short: &str, t: &Tokens) -> Link {
    let kind = match part {
        Part::CopyOnly => COPY_ONLY,
        _ => COPY_OR_OPEN,
    };
    let pointed = LinkPaint::new()
        .color(t.text_primary)
        .bg(hover_layer(t.bg_panel, t));
    let focused = pointed.ring(t.focus, FOCUS_RING);
    Link::new(at, format!("{kind}{}", href(target)))
        .role("button")
        .label(format!("Copy {short}"))
        .hover(pointed)
        .focused(focused)
}

const FOCUS_RING: f32 = 2.0;

fn by_id(opens: impl Fn(&mut State, &str, &mut Tx) + 'static) -> Opens {
    Rc::new(move |state: &mut State, hit: &Hit, tx: &mut Tx| opens(state, hit.target.id(), tx))
}

fn act(
    state: &mut State,
    id: &str,
    words: [f32; 4],
    input: Input,
    opens: Option<Opens>,
    tx: &mut Tx,
) {
    let here = id.strip_prefix(COPY_ONLY).map(|at| (Part::CopyOnly, at));
    let there = || id.strip_prefix(COPY_OR_OPEN).map(|at| (Part::Id, at));
    let Some((part, target)) = here.or_else(there) else {
        return;
    };
    let Some(target) = subject(target) else {
        return;
    };
    let hit = Hit {
        target,
        part,
        words,
        drawn: Drawn::Link(id.to_owned()),
    };
    on_hit(state, hit, input, opens, tx);
}

fn on_hit(state: &mut State, hit: Hit, input: Input, opens: Option<Opens>, tx: &mut Tx) {
    if let Some(action) = hit.action(input) {
        let from = From::here(state);
        perform(state, hit, action, from, opens, tx);
    }
}

/// An id that stands alone as a fact about something, such as in a byline.
pub(crate) fn id_words(target: Subject, ink: Color, t: &Tokens) -> El {
    let shown = target.id().to_owned();
    let shown = target.short().unwrap_or(shown);
    let ids = Ids::there(target, &shown, &shown);
    ids.on(words(shown, Type::Mono, ink).single_line(), t)
}

/// The control keyed `key`, which already opens `target` by its name, with the menu that also
/// copies its id.
pub(crate) fn named(
    control: El,
    key: String,
    target: Subject,
    opens: impl Fn(&mut State, &str, &mut Tx) + 'static,
) -> El {
    let opens = by_id(opens);
    let drawn = key.clone();
    control
        .key(key)
        .on_secondary_press(move |_: &mut State, at: PointerPress, tx: &mut Tx| {
            let (target, opens, drawn) = (target.clone(), opens.clone(), drawn.clone());
            tx.layout_of(drawn.clone(), move |state: &mut State, words, tx| {
                let Some(words) = words else {
                    return;
                };
                let hit = Hit {
                    target,
                    part: Part::Name,
                    words,
                    drawn: Drawn::Element(drawn),
                };
                on_hit(state, hit, Input::Secondary(at), Some(opens), tx);
            });
        })
}
