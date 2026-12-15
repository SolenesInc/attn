//! The strip under an artifact's page: the version it shows, the later one its agent published,
//! and the button that turns comment mode on.

use attn_ui::Tokens;
use attn_ui::blocks::{Block, Inline};
use attn_ui::system::{Button, Look, Size};
use rune::{El, Tx};

use super::comments;
use crate::State;
use crate::browser::PageId;

const LOAD_VERSION: &str = "asks.panel.artifact.load";

/// What the artifact view of `page` says under the page: that its agent withdrew it, or the
/// version it shows beside the button that loads the later one the agent published.
pub(crate) fn view(state: &State, page: &PageId, t: &Tokens) -> Option<Block> {
    let shown = super::shown(state, page)?;
    let key_of = |action: &crate::action::Action| {
        (state.keymap.binding(action)).map(|binding| state.keymap.label(binding))
    };
    let said = |words: String, key: &str| {
        attn_ui::system::words(words, attn_ui::system::Type::Body, t.text_secondary)
            .key(key.to_owned())
            .grow(1.0)
            .min_w(0.0)
            .truncate()
    };
    let bar = Inline::joined()
        .key("asks.panel.artifact.bar")
        .w_full()
        .min_h(Size::Regular.height());
    if (state.window.artifacts.feeds.of(&shown.id)).is_some_and(|f| f.withdrawn) {
        let words = "This artifact was withdrawn.".to_owned();
        let bar = bar.child(said(words, "asks.panel.artifact.withdrawn"));
        return Some(Block::custom("asks.panel.artifact.block", bar));
    }
    let newer = super::offered(state, page)
        .zip(shown.pinned)
        .map(|(version, shown)| {
            let load = match key_of(&crate::action::Action::SessionRefreshPrs) {
                Some(key) => format!("New version {version}  {key}"),
                None => format!("New version {version}"),
            };
            let words = format!("Version {shown}");
            let button = Button::new(load)
                .size(Size::Compact)
                .look(Look::Quiet)
                .on_press_tx({
                    let page = page.clone();
                    move |state: &mut State, _: &mut Tx| {
                        super::load_offered(state, &page);
                    }
                })
                .build(t)
                .key(LOAD_VERSION);
            (words, El::from(button))
        });
    let comment = (comments::offered(state, page) && !comments::on(state, page)).then(|| {
        let label = match comments::key_label(state) {
            Some(key) => format!("Comment  {key}"),
            None => "Comment".to_owned(),
        };
        El::from(
            Button::new(label)
                .size(Size::Compact)
                .look(Look::Quiet)
                .on_press_tx({
                    let page = page.clone();
                    move |state: &mut State, tx: &mut Tx| {
                        comments::toggle(state, &page, tx);
                    }
                })
                .build(t)
                .key(comments::COMMENT),
        )
    });
    if newer.is_none() && comment.is_none() {
        return None;
    }
    let (words, load) = newer.unzip();
    let bar = bar
        .child(said(words.unwrap_or_default(), "asks.panel.artifact.said"))
        .children(load)
        .children(comment);
    Some(Block::custom("asks.panel.artifact.block", bar))
}
