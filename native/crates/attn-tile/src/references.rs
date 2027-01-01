//! The ids of things in attn that a screen's words show. The host says what such an id does, where
//! the screen stands in a place whose ids act, and nothing a screen's script or program says can.

use std::rc::Rc;

use rune::El;
use rune_kit::markdown::Markdown;
use rune_luau::HostNode;

use crate::doors::SharedDoors;

/// What the ids in the words of one screen do. Without it a screen's words are only words.
pub trait References {
    /// Moves when the same words would show other ids, or the same ids would act differently.
    fn version(&self) -> u64;

    /// `words`, which no part of the screen takes presses on by itself, with its ids acting.
    fn words(&self, words: El) -> El;

    /// `read`, with the ids in it acting, and every other link it holds opened by `otherwise`.
    fn markdown(&self, read: Markdown, otherwise: Rc<dyn Fn(&str)>) -> Markdown;

    /// What [`References::markdown`] came to draw.
    fn document(&self, drawn: El) -> El;
}

/// The nodes whose words are typed, belong to what attn draws in them, or name a command.
const KEEP_THEIR_WORDS: &[&str] = &[
    "ask",
    "editor",
    "field",
    "md",
    "menu",
    "nameCard",
    "screen",
    "snoozeMenu",
    "surface",
];

pub(crate) fn keeps_its_words(node: &str) -> bool {
    KEEP_THEIR_WORDS.contains(&node)
}

pub(crate) fn acting(node: HostNode, doors: &SharedDoors) -> HostNode {
    if keeps_its_words(node.name()) {
        return node;
    }
    let doors = doors.clone();
    node.then(move |drawn| in_words(drawn, &doors))
}

/// Marks a text whose ids act, and says whether the keyboard reached it without them.
struct Acts {
    focusable: bool,
}

/// `drawn` with the ids in each of its texts acting, except in what it draws from an earlier build,
/// in a text that is typed, hidden, live or has links of its own, and in what a script drags by: an
/// id takes the press where it stands, which would leave its letters out of the drag.
pub(crate) fn in_words(mut drawn: El, doors: &SharedDoors) -> El {
    let Some(references) = doors.borrow().references.clone() else {
        return drawn;
    };
    act_in(&mut drawn, &*references);
    drawn
}

fn act_in(root: &mut El, references: &dyn References) {
    let mut rest = vec![root];
    while let Some(el) = rest.pop() {
        if el.handlers.on_drag.is_some() {
            each_acting(el, &|words| {
                let acts = words
                    .cold
                    .data
                    .iter()
                    .find_map(|data| data.downcast_ref::<Acts>());
                let focusable = acts.is_some_and(|acts| acts.focusable);
                words.cold_mut().focus.enabled = focusable;
                if let Some(text) = &mut words.text {
                    text.cold.links.clear();
                    text.cold.on_link = None;
                    text.cold.on_link_secondary = None;
                }
            });
            continue;
        }
        let drawn_now = !el.cold.has_memo() && el.cold.input.is_none();
        let plain = el.text.as_ref().is_some_and(|text| {
            !text.redacted
                && text.cold.live.is_none()
                && text.cold.links.is_empty()
                && text.cold.on_link.is_none()
        });
        if drawn_now && plain {
            let focusable = el.cold.focus.enabled;
            let words = references.words(std::mem::replace(el, rune::el()));
            let acts = (words.text.as_ref()).is_some_and(|text| !text.cold.links.is_empty());
            *el = if acts {
                words.data(Acts { focusable })
            } else {
                words
            };
        }
        rest.extend(el.children.iter_mut());
    }
}

/// Hands each text in `root` whose ids act to `change`.
pub(crate) fn each_acting(root: &mut El, change: &dyn Fn(&mut El)) {
    let mut rest = vec![root];
    while let Some(el) = rest.pop() {
        if el.cold.data.iter().any(|data| (**data).is::<Acts>()) {
            change(el);
        }
        rest.extend(el.children.iter_mut());
    }
}
