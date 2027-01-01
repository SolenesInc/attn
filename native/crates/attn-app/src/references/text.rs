use std::cell::RefCell;
use std::rc::Rc;

use attn_ui::blocks::{MarkIn, MentionMark};
use rune::{El, ElementInfo, KeyEvent, PointerPress, ShownLink, TextHit, Tx};

use super::action::{Drawn, Hit, Input, Opens, Part, perform};
use super::field::is_press_with_modifier;
use super::{Subject, subject};
use crate::State;
use crate::files::place::From;
use crate::markdown::ids::{Ids, Mention};
use crate::reads::Reads;

const WINDOW: &str = "window";

/// A text that Rune lays out with its references as links, each with a mark beside it or none. The
/// letters of an id copy it, and a name or a mark opens what it names. What a press lands on is
/// read from the window once it comes, so a text at rest costs nothing.
#[derive(Clone)]
pub(crate) struct Text {
    pub(crate) ids: Ids,
    pub(crate) from: From,
    pub(crate) opens: OpensLink,
}

/// Opens what was hit, which the text links to as the address it gets.
pub(crate) type OpensLink = Rc<dyn Fn(&mut State, &str, &Hit, &mut Tx)>;
type Otherwise = Rc<dyn Fn(&mut State, &mut Tx)>;

impl Text {
    /// Acts on the link `href`, which names `target`, in the `on_link` handler that runs now.
    pub(crate) fn press(self, href: &str, target: Subject, tx: &mut Tx) {
        let (Some(first), mods) = (tx.link_rect(), tx.mods()) else {
            return;
        };
        let at = tx.press_point().map(|p| [p.window_x, p.window_y]);
        let href = href.to_owned();
        drawn_now(&href.clone(), tx, move |state, links, elements, tx| {
            let lines = || (links.iter().filter(|link| link.id == href)).flat_map(|l| &l.lines);
            let words = match at {
                Some(at) => lines().find(|line| holds(**line, at)),
                None => lines().find(|line| holds(first, middle(**line))),
            };
            let named = label_of(elements, &href, first);
            let part = match named.is_some_and(|label| is_id_of(&target, label, &self.ids)) {
                true => Part::Id,
                false => Part::Name,
            };
            let words = *words.unwrap_or(&first);
            self.act(state, (href, target, part, words), Input::Press(mods), tx);
        });
    }

    /// Shows what the link `href`, which names `target`, can do.
    pub(crate) fn menu(self, href: &str, target: Subject, at: PointerPress, tx: &mut Tx) {
        let href = href.to_owned();
        drawn_now(&href.clone(), tx, move |state, links, _, tx| {
            let same = || links.iter().filter(|link| link.id == href);
            let under = same()
                .flat_map(|link| &link.lines)
                .find(|line| holds(**line, [at.x, at.y]));
            let focused = || same().find(|link| link.focused)?.lines.first();
            if let Some(words) = under.or_else(focused).copied() {
                let hit = (href, target, Part::Name, words);
                self.act(state, hit, Input::Secondary(at), tx);
            }
        });
    }

    /// `text` with its marks opening what they mark.
    pub(crate) fn marks(self, text: El) -> El {
        text.on_background_press(self.or_mark(|_: &mut State, tx: &mut Tx| tx.live_only()))
    }

    /// A press that opens the thing whose mark is under it, and does `otherwise` everywhere else.
    pub(crate) fn or_mark(
        self,
        otherwise: impl Fn(&mut State, &mut Tx) + 'static,
    ) -> impl Fn(&mut State, &mut Tx) + 'static {
        let otherwise: Otherwise = Rc::new(otherwise);
        move |state: &mut State, tx: &mut Tx| {
            let Some(at) = tx.press_point().map(|p| [p.window_x, p.window_y]) else {
                return otherwise(state, tx);
            };
            let (text, otherwise, mods) = (self.clone(), otherwise.clone(), tx.mods());
            let under = Rc::new(RefCell::new(None));
            let keeps = under.clone();
            tx.text_under(WINDOW, at, move |_: &mut State, hit, _| {
                *keeps.borrow_mut() = hit
            });
            drawn_now("", tx, move |state, links, elements, tx| {
                let under = under.borrow_mut().take();
                let marked = under.and_then(|hit| marked_at(at, &hit, links, elements, &text.ids));
                match marked {
                    Some((href, target, words)) => {
                        let hit = (href, target, Part::Name, words);
                        text.act(state, hit, Input::Press(mods), tx);
                    }
                    None => otherwise(state, tx),
                }
            });
        }
    }

    /// Opens the focused reference in `text` on Enter or Space with the modifier, as a click
    /// holding it does. Rune itself presses a focused link only with a bare Enter or Space.
    pub(crate) fn keys(self, text: El) -> El {
        text.on_key(move |_: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            let focused = tx.focused().filter(|_| is_press_with_modifier(ev));
            let Some((href, target)) = focused.and_then(|at| Some((at.to_owned(), subject(at)?)))
            else {
                return false;
            };
            let (text, mods) = (self.clone(), ev.mods);
            drawn_now(&href.clone(), tx, move |state, links, _, tx| {
                let focused = links.iter().find(|link| link.focused);
                if let Some(words) = focused.and_then(|link| link.lines.first()).copied() {
                    let hit = (href, target, Part::Name, words);
                    text.act(state, hit, Input::Press(mods), tx);
                }
            });
            true
        })
    }

    fn act(
        self,
        state: &mut State,
        (href, target, part, words): (String, Subject, Part, [f32; 4]),
        input: Input,
        tx: &mut Tx,
    ) {
        let hit = Hit {
            target,
            part,
            words,
            drawn: Drawn::Link(href.clone()),
        };
        let Some(action) = hit.action(input) else {
            return;
        };
        let opens: Opens = Rc::new(move |state: &mut State, hit: &Hit, tx: &mut Tx| {
            (self.opens)(state, &href, hit, tx)
        });
        perform(state, hit, action, self.from, Some(opens), tx);
    }
}

/// Whether `label` is an id of `target` in any form a text writes one: whole, short, or a slug.
pub(crate) fn is_id_of(target: &Subject, label: &str, ids: &Ids) -> bool {
    let label = label.trim();
    let whole = |(at, named): (std::ops::Range<usize>, Subject)| {
        at.len() == label.len() && named == *target
    };
    label == target.id()
        || target.short().as_deref() == Some(label)
        || matches!(target, Subject::Seed(id) if ids.is_slug_of(label, id))
        || ids.in_text(label).into_iter().any(whole)
}

/// The links with the prefix `href` and every element, as the window draws them now. Rune tells of
/// no link once it has laid a window out and until it has drawn it, as in the frame that wakes the
/// window for a press, so links that only the elements tell of are read again in the next frame.
fn drawn_now(
    href: &str,
    tx: &mut Tx,
    answer: impl FnOnce(&mut State, &[ShownLink], &[ElementInfo], &mut Tx) + 'static,
) {
    let asked = href.to_owned();
    links_and_elements(href, tx, move |state, links, elements, tx| {
        let names = |key: &str| key.starts_with(&asked) && subject(key).is_some();
        let has_reference =
            |e: &ElementInfo| e.role == "link" && e.key.as_deref().is_some_and(names);
        if links.is_empty() && elements.iter().any(has_reference) {
            tx.live_only();
            links_and_elements(&asked, tx, answer);
        } else {
            answer(state, links, elements, tx);
        }
    });
}

fn links_and_elements(
    href: &str,
    tx: &mut Tx,
    answer: impl FnOnce(&mut State, &[ShownLink], &[ElementInfo], &mut Tx) + 'static,
) {
    let links = Rc::new(RefCell::new(Vec::new()));
    let keeps = links.clone();
    tx.shown_links(href, move |_: &mut State, links, _| {
        *keeps.borrow_mut() = links
    });
    tx.shown_elements(move |state: &mut State, elements, tx| {
        let links = links.take();
        answer(state, &links, elements, tx);
    });
}

/// The words of the link to `href` whose first line is `first`.
fn label_of<'a>(elements: &'a [ElementInfo], href: &str, first: [f32; 4]) -> Option<&'a str> {
    let starts_here = |link: &&ElementInfo| {
        is_link(link, href) && link.rect[1] == first[1] && holds(link.rect, middle(first))
    };
    let width = |link: &&ElementInfo| link.rect[2] * link.rect[3];
    let links = elements.iter().filter(starts_here);
    let link = links.min_by(|a, b| width(a).total_cmp(&width(b)))?;
    link.text.as_deref()
}

/// The reference whose mark is drawn at `at`, with the first line of its words. Rune tells where
/// links are and not where icons are, but it takes a point on an icon for the start of the words
/// after it, on whichever side of them the direction of the text puts the icon.
fn marked_at(
    at: [f32; 2],
    under: &TextHit,
    links: &[ShownLink],
    elements: &[ElementInfo],
    ids: &Ids,
) -> Option<(String, Subject, [f32; 4])> {
    let host = elements.iter().position(|e| e.path == under.path())?;
    let from_here = elements[host].text.as_deref()?.get(under.offset()..)?;
    let line_height = elements[host].text_style.as_ref()?.line_height;
    let mut marked = elements.iter().filter_map(|link| {
        let (href, label) = (link.key.as_deref()?, link.text.as_deref()?);
        if link.parent != Some(host) || !is_link(link, href) || !from_here.starts_with(label) {
            return None;
        }
        let target = subject(href)?;
        let mark = ids.mark(&Mention::Subject(target.clone()))?;
        let same = links.iter().filter(|shown| shown.id == href);
        let first = same.filter_map(|shown| shown.lines.first()).find(|line| {
            (link.rect[1]..link.rect[1] + line_height).contains(&line[1])
                && holds(link.rect, middle(**line))
                && beside(**line, &mark)
                    .iter()
                    .any(|square| holds(*square, at))
        })?;
        Some((href.to_owned(), target, *first))
    });
    let found = marked.next()?;
    marked.all(|other| other.1 == found.1).then_some(found)
}

/// The two squares where the mark of words that start on `line` can be.
fn beside([x, y, w, h]: [f32; 4], mark: &MentionMark) -> [[f32; 4]; 2] {
    let (size, gap) = mark.size_and_gap(MarkIn::Reading);
    let top = y + (h - size) / 2.0;
    [x - gap - size, x + w + gap].map(|left| [left, top, size, size])
}

fn is_link(element: &ElementInfo, href: &str) -> bool {
    element.role == "link" && element.key.as_deref() == Some(href)
}

fn holds([x, y, w, h]: [f32; 4], [px, py]: [f32; 2]) -> bool {
    (x..=x + w).contains(&px) && (y..=y + h).contains(&py)
}

fn middle([x, y, w, h]: [f32; 4]) -> [f32; 2] {
    [x + w / 2.0, y + h / 2.0]
}
