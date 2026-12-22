use attn_ui::Tokens;
use attn_ui::blocks::{Block, Inline};
use attn_ui::system::{Button, Look, Size};
use rune::{El, Tx};

use super::comments;
use super::feeds::Receiver;
use crate::State;
use crate::browser::PageId;

pub(crate) fn receiver(state: &State, page: &PageId, t: &Tokens) -> Option<El> {
    let id = super::with_shown(state, page, |shown| shown.id.clone())?;
    let feed = state.shared.artifact_feed(&id)?;
    let said = match feed.receiver.as_ref()? {
        Receiver::To(name) => format!("Comments go to {name}"),
        Receiver::Nobody(why) => format!("Nobody receives comments: {why}"),
    };
    let said = attn_ui::system::words(said, attn_ui::system::Type::Body, t.text_secondary);
    Some(said.key(super::key(page, "receiver")).min_w(0.0).truncate())
}

pub(crate) fn view(state: &State, page: &PageId, t: &Tokens) -> Option<Block> {
    let (id, pinned) = super::with_shown(state, page, |shown| (shown.id.clone(), shown.pinned))?;
    let said = |words: String, key: &str| {
        attn_ui::system::words(words, attn_ui::system::Type::Body, t.text_secondary)
            .key(key.to_owned())
            .grow(1.0)
            .min_w(0.0)
            .truncate()
    };
    let bar = Inline::joined()
        .key(super::key(page, "bar"))
        .w_full()
        .min_h(Size::Regular.height());
    if state.shared.artifact_feed(&id).is_some_and(|f| f.withdrawn) {
        let words = "This artifact was withdrawn.".to_owned();
        let bar = bar.child(said(words, &super::key(page, "withdrawn")));
        return Some(Block::custom(super::key(page, "block"), bar));
    }
    let newer = super::offered(state, page)
        .zip(pinned)
        .map(|(version, shown)| {
            let load = match comments::label_of(state, &crate::action::Action::SessionRefreshPrs) {
                Some(key) => format!("New version {version}  {key}"),
                None => format!("New version {version}"),
            };
            let words = format!("Version {shown}");
            let button = Button::new(load)
                .size(Size::Compact)
                .look(Look::Plain)
                .on_press_tx({
                    let page = page.clone();
                    move |state: &mut State, _: &mut Tx| {
                        super::load_offered(state, &page);
                    }
                })
                .build(t)
                .key(super::key(page, "load"));
            (words, El::from(button))
        });
    let receiver = receiver(state, page, t).filter(|_| !comments::on(state, page));
    let comment = receiver.is_some().then(|| {
        let label = match comments::label_of(state, &crate::action::Action::NotebookComment) {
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
                .key(super::key(page, "comment")),
        )
    });
    if newer.is_none() && comment.is_none() {
        return None;
    }
    let (words, load) = newer.unzip();
    let bar = bar
        .child(said(words.unwrap_or_default(), &super::key(page, "said")))
        .children(load)
        .children(receiver)
        .children(comment);
    Some(Block::custom(super::key(page, "block"), bar))
}
