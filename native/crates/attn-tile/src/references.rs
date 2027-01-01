//! The ids of things in attn that a screen's words show. The host says what such an id does, where
//! the screen stands in a place whose ids act, and nothing a screen's script or program says can.

use std::rc::Rc;

use rune::{El, PointerPress, PopupItem, PopupMenu, Tx};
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

/// The menu that Rune itself gives a link to the web. A text that answers a secondary press on the
/// ids it links gives its other links this one.
pub fn link_menu<S: 'static>(href: &str, at: PointerPress, opens: Rc<dyn Fn(&str)>, tx: &mut Tx) {
    if !["http:", "https:", "mailto:"]
        .iter()
        .any(|scheme| href.starts_with(scheme))
    {
        return;
    }
    let menu = PopupMenu::new()
        .item(PopupItem::new("open", "Open Link"))
        .item(PopupItem::new("copy", "Copy Link"));
    let href = href.to_owned();
    tx.popup_menu(
        menu,
        (at.x, at.y),
        move |_: &mut S, picked, tx| match picked {
            Some("open") => opens(&href),
            Some("copy") => tx.copy(href),
            _ => {}
        },
    );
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

/// Marks what a press presses, for a host that has to know whether an id stands in it.
struct Pressed;

/// Whether a press under a point, other than on an id there, presses something.
pub fn presses(picked: &rune::Picked) -> bool {
    picked.data::<Pressed>().is_some()
}

/// `el`, a text or a node that hears a press or a drag, as a script finished it.
pub(crate) fn finished(el: El, doors: &SharedDoors) -> El {
    match doors.borrow().references.clone() {
        Some(references) if el.text.is_some() => acted(el, &*references),
        Some(_) => held(el),
        None => el,
    }
}

/// `drawn` with the ids in each of its texts acting, except in what it draws from an earlier build.
pub(crate) fn in_words(mut drawn: El, doors: &SharedDoors) -> El {
    let Some(references) = doors.borrow().references.clone() else {
        return drawn;
    };
    act_in(&mut drawn, &*references);
    drawn
}

/// Acts in `el` and says whether an id in it does. A control hides its own words from a screen
/// reader, which has to hear of the ids there that the keyboard reaches.
fn act_in(el: &mut El, references: &dyn References) -> bool {
    if el.cold.has_memo() {
        return false;
    }
    let mut acts = false;
    for child in &mut el.children {
        acts |= act_in(child, references);
    }
    let drawn = std::mem::replace(el, rune::el());
    *el = acted(drawn, references);
    acts |= (el.cold.data.iter()).any(|data| (**data).is::<Acts>());
    if acts && el.cold.a11y.hidden {
        el.cold_mut().a11y.hidden = false;
    }
    acts
}

/// `el` with the ids in its own text acting, unless the text is typed, hidden, live or has links of
/// its own.
fn acted(el: El, references: &dyn References) -> El {
    let plain = el.cold.input.is_none()
        && el.text.as_ref().is_some_and(|text| {
            !text.redacted
                && text.cold.live.is_none()
                && text.cold.links.is_empty()
                && text.cold.on_link.is_none()
        });
    if !plain {
        return held(el);
    }
    let focusable = el.cold.focus.enabled;
    let words = references.words(el);
    let acts = (words.text.as_ref()).is_some_and(|text| !text.cold.links.is_empty());
    held(if acts {
        words.data(Acts { focusable })
    } else {
        words
    })
}

/// `el` marked where it hears a press. Where it is dragged by, the ids in it are only words: an id
/// takes the press where it stands, which would leave its letters out of the drag.
pub(crate) fn held(mut el: El) -> El {
    if el.handlers.on_drag.is_some() {
        each_acting(&mut el, &|words| {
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
    }
    match el.handlers.on_press.is_some() {
        true => el.data(Pressed),
        false => el,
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
