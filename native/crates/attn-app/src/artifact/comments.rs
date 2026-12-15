//! Comments on the artifact a page shows: the person picks an element in the artifact,
//! writes what they want of it in attn's own box, never in the artifact, and sends the comments
//! gathered so far to the agent that receives them as one message.

use attn_protocol::{
    ArtifactBox, ArtifactComment, ArtifactCommentMessage, ArtifactCommentResultMessage,
    ArtifactWindow,
};
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Inline, Refusal, Stack};
use attn_ui::system::{Button, FieldState, Look, Size, Type, area_box, words};
use rune::{El, Key, KeyEvent, Tx};
use rune_kit::TextArea;

use crate::State;
use crate::browser::{PageId, Pick, PickLayer};

/// One artifact view's comments: those gathered for the next send, while comment mode is on the
/// element picked for the one being written with the version it was picked on and its words, and
/// how many the last send delivered until comment mode comes on again. It alone decides what the
/// artifact's pick layer does.
#[derive(Default)]
pub(crate) struct Comments {
    on: bool,
    picked: Option<(Pick, u32)>,
    words: rune::TextEdit,
    gathered: Vec<Comment>,
    sending: bool,
    refused: Option<String>,
    sent: Option<usize>,
}

/// A gathered comment: the element, the version it was picked on, and the person's words.
struct Comment {
    pick: Pick,
    version: u32,
    words: String,
}

impl Comments {
    fn layer(&self) -> PickLayer {
        match (self.on, self.sending, &self.picked) {
            (false, _, _) => PickLayer::Off,
            (true, true, _) => PickLayer::Held,
            (true, false, None) => PickLayer::Armed,
            (true, false, Some(_)) => PickLayer::Marked,
        }
    }
}

fn comments<'a>(state: &'a State, page: &PageId) -> Option<&'a Comments> {
    super::shown(state, page).map(|shown| &shown.comments)
}

fn comments_mut<'a>(state: &'a mut State, page: &PageId) -> Option<&'a mut Comments> {
    super::shown_mut(state, page).map(|shown| &mut shown.comments)
}

/// The words of the comment being written on the artifact `page` shows.
fn words_mut<'a>(state: &'a mut State, page: &PageId) -> &'a mut rune::TextEdit {
    if comments(state, page).is_none() {
        return &mut state.window.artifacts.unshown_words;
    }
    &mut comments_mut(state, page).expect("shown").words
}

/// Tells the pick layer of the artifact `page` shows what its comments say it does.
fn sync(state: &State, page: &PageId) {
    let layer = comments(state, page).map_or(PickLayer::Off, Comments::layer);
    crate::browser::pick_in(page, layer);
}

/// The pick layer of the artifact `page` shows loaded in a new document: it hears what to do.
pub(crate) fn layer_loaded(state: &State, page: &PageId) {
    sync(state, page);
}

/// Gives the keyboard back to what holds `page`.
fn back_to_holder(page: &PageId, tx: &mut Tx) {
    match page {
        PageId::Asks => tx.focus(crate::asks::SHEET, false),
        PageId::Tile(_) => {}
    }
}

/// `page` gives up the keyboard to attn's own box.
fn page_lets_go(state: &mut State, page: &PageId) {
    match page {
        PageId::Asks => crate::browser::asks_page_lets_go(state),
        PageId::Tile(_) => {}
    }
}

pub(crate) const COMMENT: &str = "asks.panel.artifact.comment";
pub(crate) const WORDS: &str = "asks.panel.artifact.comment.words";
pub(crate) const ADD: &str = "asks.panel.artifact.comment.add";
pub(crate) const SEND: &str = "asks.panel.artifact.comment.send";
pub(crate) const DONE: &str = "asks.panel.artifact.comment.done";
pub(crate) const SENT: &str = "asks.panel.artifact.comment.sent";
const QUOTE_CHARS: usize = 60;

/// Whether the artifact `page` shows offers comment mode: the page shows a version and the
/// daemon says someone receives comments on it.
pub(crate) fn offered(state: &State, page: &PageId) -> bool {
    let Some(shown) = super::shown(state, page) else {
        return false;
    };
    let feed = state.window.artifacts.feeds.of(&shown.id);
    shown.pinned.is_some() && feed.is_some_and(|feed| feed.receiver && !feed.withdrawn)
}

/// Whether comment mode is on for the artifact `page` shows.
pub(crate) fn on(state: &State, page: &PageId) -> bool {
    comments(state, page).is_some_and(|c| c.on)
}

/// Turns comment mode on, arming a pick in the artifact, or off; false when the artifact `page`
/// shows offers none.
pub(crate) fn toggle(state: &mut State, page: &PageId, tx: &mut Tx) -> bool {
    if on(state, page) {
        leave(state, page, tx);
        return true;
    }
    if !offered(state, page) {
        return false;
    }
    let Some(comments) = comments_mut(state, page) else {
        return false;
    };
    comments.on = true;
    comments.picked = None;
    comments.refused = None;
    comments.sent = None;
    sync(state, page);
    true
}

/// Leaves comment mode, dropping the comment being written and keeping those gathered.
pub(crate) fn leave(state: &mut State, page: &PageId, tx: &mut Tx) {
    let Some(comments) = comments_mut(state, page) else {
        return;
    };
    comments.on = false;
    comments.picked = None;
    sync(state, page);
    back_to_holder(page, tx);
}

/// The person picked an element in the artifact `page` shows: taken only while the comments arm
/// the layer, on the version the page shows, it opens attn's box for their words, or moves the
/// comment being written there with its words, and takes the keyboard from the page. A pick
/// they do not want tells the layer again what to do.
pub(crate) fn picked(state: &mut State, page: &PageId, pick: Pick, tx: &mut Tx) -> bool {
    let wanted = super::shown_mut(state, page)
        .and_then(|shown| shown.pinned.map(|version| (&mut shown.comments, version)))
        .filter(|(c, _)| matches!(c.layer(), PickLayer::Armed | PickLayer::Marked));
    let Some((comments, version)) = wanted else {
        sync(state, page);
        return false;
    };
    if comments.picked.replace((pick, version)).is_none() {
        comments.words = rune::TextEdit::default();
    }
    sync(state, page);
    page_lets_go(state, page);
    tx.focus(WORDS, false);
    true
}

/// Whether the comment being written has words, so Add and Send take it.
fn written(state: &State, page: &PageId) -> bool {
    comments(state, page)
        .is_some_and(|c| c.on && c.picked.is_some() && !c.words.text.trim().is_empty())
}

/// Moves the comment being written to those gathered; false when it has no words, which keeps
/// it.
fn gather(state: &mut State, page: &PageId) -> bool {
    if !written(state, page) {
        return false;
    }
    let Some(comments) = comments_mut(state, page) else {
        return false;
    };
    let words = std::mem::take(&mut comments.words);
    let Some((pick, version)) = comments.picked.take() else {
        return false;
    };
    comments.gathered.push(Comment {
        pick,
        version,
        words: words.text.trim().to_owned(),
    });
    true
}

/// Gathers the comment being written and arms the layer for the next; false when it has no
/// words, which keeps the comment being written.
fn add(state: &mut State, page: &PageId) -> bool {
    let added = gather(state, page);
    if added {
        sync(state, page);
    }
    added
}

fn remove(state: &mut State, page: &PageId, n: usize) {
    if let Some(comments) = comments_mut(state, page)
        && n < comments.gathered.len()
    {
        comments.gathered.remove(n);
    }
}

/// Sends the gathered comments, with the one being written once it has words, to the agent that
/// receives them, as one message.
pub(crate) fn send(state: &mut State, page: &PageId, tx: &mut Tx) {
    let (Some(holder), Some(id)) = (
        super::holder(state, page),
        super::shown(state, page).map(|shown| shown.id.clone()),
    ) else {
        return;
    };
    if comments(state, page).is_some_and(|c| !c.sending) {
        gather(state, page);
    }
    let Some(comments) = comments_mut(state, page) else {
        return;
    };
    let Some(last) = comments.gathered.last().filter(|_| !comments.sending) else {
        return;
    };
    let window = ArtifactWindow {
        width: last.pick.window[0],
        height: last.pick.window[1],
    };
    let sent: Vec<ArtifactComment> = (comments.gathered.iter())
        .map(|comment| ArtifactComment {
            version: i64::from(comment.version),
            text: comment.pick.text.clone(),
            path: comment.pick.path.clone(),
            r#box: ArtifactBox {
                x: comment.pick.rect[0],
                y: comment.pick.rect[1],
                width: comment.pick.rect[2],
                height: comment.pick.rect[3],
            },
            words: comment.words.clone(),
        })
        .collect();
    comments.sending = true;
    comments.refused = None;
    sync(state, page);
    let artifact_id = id.clone();
    let page = page.clone();
    state.ask(
        move |request_id| ArtifactCommentMessage {
            request_id,
            artifact_id,
            window,
            comments: sent,
            ..ArtifactCommentMessage::new()
        },
        move |state, answer, tx| {
            let refused = match answer.parse::<ArtifactCommentResultMessage>() {
                Some(r) if r.success => None,
                Some(r) => Some(
                    r.error
                        .unwrap_or_else(|| "the daemon refused the comments".into()),
                ),
                None => Some("the daemon did not answer, so the comments may not have gone".into()),
            };
            let shown = super::holder(state, &page).as_ref() == Some(&holder)
                && super::shown(state, &page).is_some_and(|shown| shown.id == id);
            let Some(comments) =
                super::held_mut(state, &holder, &id).map(|shown| &mut shown.comments)
            else {
                return;
            };
            let sent = refused.is_none();
            comments.sending = false;
            comments.refused = refused;
            if sent {
                *comments = Comments {
                    sent: Some(comments.gathered.len()),
                    ..Comments::default()
                };
            }
            if shown {
                sync(state, &page);
            }
            if shown && sent {
                back_to_holder(&page, tx);
            }
        },
        tx,
    );
}

/// The keys of attn's box for the words: Enter gathers the comment once it has words,
/// Shift-Enter starts a new line, Escape leaves comment mode.
fn words_key(state: &mut State, page: &PageId, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match ev.key {
        Key::Enter if !ev.mods.shift && !(ev.mods.cmd || ev.mods.ctrl) => {
            if add(state, page) {
                back_to_holder(page, tx);
            }
            true
        }
        Key::Escape => {
            leave(state, page, tx);
            true
        }
        _ => false,
    }
}

/// The element a comment is on, as the person reads it.
fn quote(pick: &Pick) -> String {
    let text = pick.text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return "an element with no text".to_owned();
    }
    let mut chars = text.chars();
    let cut: String = chars.by_ref().take(QUOTE_CHARS).collect();
    match chars.next() {
        Some(_) => format!("“{cut}…”"),
        None => format!("“{cut}”"),
    }
}

/// The comments under the artifact `page` shows: those gathered, with what removes each, and in
/// comment mode what to pick or attn's box for the words on the element picked.
pub(crate) fn view(state: &State, page: &PageId, t: &Tokens) -> Option<Block> {
    let comments = comments(state, page)?;
    if !comments.on
        && comments.gathered.is_empty()
        && comments.refused.is_none()
        && comments.sent.is_none()
    {
        return None;
    }
    let small = |said: String, key: String| {
        words(said, Type::Small, t.text_secondary)
            .key(key)
            .grow(1.0)
            .min_w(0.0)
            .truncate()
    };
    let first = comments.gathered.first().map(|comment| comment.version);
    let versioned = (comments.gathered.iter()).any(|comment| Some(comment.version) != first);
    let gathered = comments.gathered.iter().enumerate().map(|(n, comment)| {
        let version = match versioned {
            true => format!(" (v{})", comment.version),
            false => String::new(),
        };
        Inline::joined()
            .key(format!("asks.panel.artifact.comment.{n}"))
            .w_full()
            .child(small(
                format!(
                    "{}. On {}{version}: {}",
                    n + 1,
                    quote(&comment.pick),
                    comment.words.lines().next().unwrap_or("")
                ),
                format!("asks.panel.artifact.comment.{n}.said"),
            ))
            .child(El::from(
                Button::new("Remove")
                    .size(Size::Compact)
                    .look(Look::Quiet)
                    .on_press_tx({
                        let page = page.clone();
                        move |state: &mut State, _: &mut Tx| remove(state, &page, n)
                    })
                    .build(t)
                    .key(format!("asks.panel.artifact.comment.{n}.remove")),
            ))
    });
    let writing = comments.on.then(|| match &comments.picked {
        Some((pick, _)) => Stack::tight()
            .w_full()
            .child(small(
                format!("On {}", quote(pick)),
                "asks.panel.artifact.comment.on".into(),
            ))
            .child(El::from(area_box(
                TextArea::new(&comments.words)
                    .key(WORDS)
                    .rows(2)
                    .label("Your comment".to_owned())
                    .placeholder("What should the agent change here?".to_owned())
                    .on_edit({
                        let page = page.clone();
                        move |state: &mut State| words_mut(state, &page)
                    })
                    .on_key({
                        let page = page.clone();
                        move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                            words_key(state, &page, ev, tx)
                        }
                    }),
                FieldState::Ready,
                t,
            ))),
        None => small(
            "Click what you want to comment on in the artifact.".to_owned(),
            "asks.panel.artifact.comment.pick".into(),
        ),
    });
    let sent = (comments.sent)
        .map(|count| match count {
            1 => "Sent 1 comment.".to_owned(),
            n => format!("Sent {n} comments."),
        })
        .map(|said| small(said, SENT.into()));
    let refused = (comments.refused.clone())
        .map(|why| Refusal::new("asks.panel.artifact.comment.refused", why).build(t));
    let unwritten = !written(state, page);
    let count = comments.gathered.len() + usize::from(!unwritten);
    let send = (count > 0).then(|| {
        let label = match (comments.sending, count) {
            (true, _) => "Sending…".to_owned(),
            (false, 1) => "Send 1 comment".to_owned(),
            (false, n) => format!("Send {n} comments"),
        };
        El::from(
            Button::new(label)
                .size(Size::Compact)
                .look(Look::Primary)
                .on_press_tx({
                    let page = page.clone();
                    move |state: &mut State, tx: &mut Tx| send(state, &page, tx)
                })
                .build(t)
                .key(SEND),
        )
    });
    let add = (comments.picked.is_some() && comments.on).then(|| {
        El::from(
            Button::new("Add  ⏎")
                .size(Size::Compact)
                .look(Look::Quiet)
                .disabled(unwritten)
                .on_press_tx({
                    let page = page.clone();
                    move |state: &mut State, tx: &mut Tx| {
                        if add(state, &page) {
                            back_to_holder(&page, tx);
                        }
                    }
                })
                .build(t)
                .key(ADD),
        )
    });
    let done = comments.on.then(|| {
        let label = match key_label(state) {
            Some(key) => format!("Done  {key}"),
            None => "Done".to_owned(),
        };
        El::from(
            Button::new(label)
                .size(Size::Compact)
                .look(Look::Quiet)
                .on_press_tx({
                    let page = page.clone();
                    move |state: &mut State, tx: &mut Tx| leave(state, &page, tx)
                })
                .build(t)
                .key(DONE),
        )
    });
    let actions = Inline::joined()
        .key("asks.panel.artifact.comment.actions")
        .w_full()
        .child(rune::col().grow(1.0))
        .children(add)
        .children(done)
        .children(send);
    let body = Stack::loose()
        .key("asks.panel.artifact.comments")
        .role("group")
        .label("Comments on the artifact")
        .w_full()
        .children(gathered)
        .children(writing)
        .children(sent)
        .children(refused)
        .child(actions);
    Some(Block::custom("asks.panel.artifact.comments.block", body))
}

/// The key that turns comment mode on and off, as the keymap shows it.
pub(crate) fn key_label(state: &State) -> Option<String> {
    (state.keymap)
        .binding(&crate::action::Action::NotebookComment)
        .map(|binding| state.keymap.label(binding))
}
