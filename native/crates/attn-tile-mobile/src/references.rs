use std::ops::Range;
use std::rc::Rc;

use attn_tile::{References, link_menu, presses};
use rune::{Color, El, Link, LinkPaint, Span, Tx};
use rune_kit::markdown::{Markdown, TextLink};
use serde_json::json;

use crate::{PAGE, Phone, ask_id, topmost_under};

/// Leads the address of a word that may name a seed or a session. The phone app asks the home what
/// it names once a person presses it, so a screen at rest asks nothing.
const WORD: &str = "attn-word:";
const ADDRESSES: [&str; 2] = ["attn://", "http://attn.localhost/#"];
const HEX_ID: usize = 8;

/// What the ids in a screen's words do on the phone: a tap on one goes to the phone app, or to the
/// control that holds it, and a hold on one always goes to the phone app.
pub(crate) struct OnPhone {
    pub(crate) ink: Color,
}

impl References for OnPhone {
    fn version(&self) -> u64 {
        0
    }

    fn words(&self, words: El) -> El {
        let text = words.text.as_ref();
        let (shown, selectable) =
            text.map_or(("", false), |text| (text.content_str(), text.selectable));
        let named: Vec<Link> = (words_in(shown).into_iter())
            .map(|at| Link::new(at.clone(), address(&shown[at])).hover(LinkPaint::new()))
            .collect();
        if named.is_empty() {
            return words;
        }
        let acting = (named.into_iter().fold(words, El::link))
            .on_link(|_: &mut Phone, href: &str, tx: &mut Tx| tapped(href, tx));
        match selectable {
            true => acting,
            false => acting.on_link_secondary(|phone: &mut Phone, href: &str, at, _: &mut Tx| {
                ask(phone, href, [at.x, at.y], true);
            }),
        }
    }

    fn markdown(&self, read: Markdown, otherwise: Rc<dyn Fn(&str)>) -> Markdown {
        let opens = otherwise.clone();
        read.text_links((), |run| {
            let words = words_in(run).into_iter();
            words
                .map(|at| TextLink::new(at.clone(), address(&run[at])))
                .collect()
        })
        .code_link(self.ink, |code| {
            matches!(words_in(code).as_slice(), [at] if *at == (0..code.len()))
                .then(|| address(code))
        })
        .link_style(|href| {
            href.starts_with(WORD)
                .then(|| (Span::new(0, 0), LinkPaint::new()))
        })
        .on_link_tx(
            move |_: &mut Phone, href: &str, tx: &mut Tx| match href.starts_with(WORD) {
                true => tapped(href, tx),
                false => otherwise(href),
            },
        )
        .on_link_secondary(move |phone: &mut Phone, href: &str, at, tx: &mut Tx| {
            let names = href.starts_with(WORD) || ADDRESSES.iter().any(|at| href.starts_with(at));
            match names {
                true => ask(phone, href, [at.x, at.y], true),
                false => link_menu::<Phone>(href, at, opens.clone(), tx),
            }
        })
    }

    fn document(&self, drawn: El) -> El {
        drawn
    }
}

fn address(word: &str) -> String {
    format!("{WORD}{word}")
}

/// The words of `text` shaped as an id, or as the slug of a seed.
fn words_in(text: &str) -> Vec<Range<usize>> {
    let in_word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    let mut words = Vec::new();
    let mut from = 0;
    for run in text.split(|c| !in_word(c)) {
        let (start, end) = (from, from + run.len());
        from = end + text[end..].chars().next().map_or(0, char::len_utf8);
        let (left, right) = (run.trim_start_matches('-'), run.trim_end_matches('-'));
        let word = start + run.len() - left.len()..start + right.len();
        if word.start < word.end && names_something(&text[word.clone()]) {
            words.push(word);
        }
    }
    words
}

fn names_something(word: &str) -> bool {
    let hex = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
    if word.len() == HEX_ID && word.bytes().all(hex) {
        return true;
    }
    let plain = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-';
    word.contains('-') && word.bytes().all(plain) && word.bytes().any(|c| c.is_ascii_lowercase())
}

/// Presses the control that holds the word, and hands the word to the phone app where none does.
fn tapped(href: &str, tx: &mut Tx) {
    let Some(point) = tx.press_point() else {
        return;
    };
    let point = point.window();
    let (at, href) = ([point.x, point.y], href.to_owned());
    topmost_under(tx, at, move |phone, touched, tx| {
        match touched.is_some_and(|touched| presses(&touched)) {
            true => tx.press_in(PAGE, at),
            false => ask(phone, &href, at, false),
        }
    });
}

/// Asks the phone app what `href` names, `{"id", "named", "held", "at": [x, y]}`: to copy its id,
/// or to offer that after a hold.
fn ask(phone: &mut Phone, href: &str, at: [f32; 2], held: bool) {
    let named = href.strip_prefix(WORD).unwrap_or(href);
    phone
        .asked
        .push(json!({ "id": ask_id(), "named": named, "held": held, "at": at }));
}
