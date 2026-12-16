use attn_ui::Tokens;
use attn_ui::blocks::{Block, Inline};
use attn_ui::system::{Button, Look, Size};
use rune::{El, Tx};

use super::comments;
use super::feeds::Receiver;
use crate::State;
use crate::browser::PageId;

const LOAD_VERSION: &str = "asks.panel.artifact.load";
const RECEIVER: &str = "asks.panel.artifact.receiver";

pub(crate) fn receiver(state: &State, page: &PageId, t: &Tokens) -> Option<El> {
    let shown = super::shown(state, page)?;
    let feed = state.window.artifacts.feeds.of(&shown.id)?;
    let said = match feed.receiver.as_ref()? {
        Receiver::To(name) => format!("Comments go to {name}"),
        Receiver::Nobody(why) => format!("Nobody receives comments: {why}"),
    };
    let said = attn_ui::system::words(said, attn_ui::system::Type::Body, t.text_secondary);
    Some(said.key(RECEIVER).min_w(0.0).truncate())
}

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
    let receiver = receiver(state, page, t).filter(|_| !comments::on(state, page));
    let comment = receiver.is_some().then(|| {
        let label = match comments::key_label(state) {
            Some(key) => format!("Comment  {key}"),
            None => "Comment".to_owned(),
        };
        El::from(
            Button::new(label)
                .size(Size::Compact)
                .look(Look::Quiet)
                .disabled(!comments::offered(state, page))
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
        .children(receiver)
        .children(comment);
    Some(Block::custom("asks.panel.artifact.block", bar))
}
