//! Comments on the artifact the Asks panel shows: the person picks an element in the artifact,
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
use crate::browser::Pick;

/// One artifact's comments in one ask's panel: those gathered for the next send, and while
/// comment mode is on, the element picked for the one being written.
#[derive(Default)]
pub(crate) struct Comments {
    on: bool,
    picked: Option<Pick>,
    gathered: Vec<(Pick, String)>,
    /// The version the first gathered comment was written on, which the send names.
    version: Option<u32>,
    sending: bool,
    refused: Option<String>,
}

impl Comments {
    /// Whether a pick in the page is the one attn asked for.
    fn armed(&self) -> bool {
        self.on && self.picked.is_none() && !self.sending
    }
}

pub(crate) const COMMENT: &str = "asks.panel.artifact.comment";
pub(crate) const WORDS: &str = "asks.panel.artifact.comment.words";
pub(crate) const ADD: &str = "asks.panel.artifact.comment.add";
pub(crate) const SEND: &str = "asks.panel.artifact.comment.send";
pub(crate) const DONE: &str = "asks.panel.artifact.comment.done";
const QUOTE_CHARS: usize = 60;

/// Whether the artifact on screen offers comment mode: its page shows a version and the daemon
/// says someone receives comments on it.
pub(crate) fn offered(state: &State) -> bool {
    let Some((id, pinned)) = super::panel::shown_artifact(state) else {
        return false;
    };
    let feed = state.window.asks.feeds.of(&id);
    pinned.is_some() && feed.is_some_and(|feed| feed.receiver && !feed.withdrawn)
}

/// Whether comment mode is on for the artifact on screen.
pub(crate) fn on(state: &State) -> bool {
    super::panel::shown_comments(state).is_some_and(|c| c.on)
}

/// Turns comment mode on, arming a pick in the artifact, or off; false when the artifact on
/// screen offers none.
pub(crate) fn toggle(state: &mut State, tx: &mut Tx) -> bool {
    if on(state) {
        leave(state, tx);
        return true;
    }
    if !offered(state) {
        return false;
    }
    let Some(comments) = super::panel::shown_comments_mut(state) else {
        return false;
    };
    comments.on = true;
    comments.picked = None;
    comments.refused = None;
    crate::browser::pick_in_asks_page(true);
    true
}

/// Leaves comment mode, dropping the comment being written and keeping those gathered.
pub(crate) fn leave(state: &mut State, tx: &mut Tx) {
    let Some(comments) = super::panel::shown_comments_mut(state) else {
        return;
    };
    comments.on = false;
    comments.picked = None;
    crate::browser::pick_in_asks_page(false);
    tx.focus(super::SHEET, false);
}

/// The person picked an element in the artifact on screen: taken only while attn armed the
/// pick, it opens attn's box for their words and takes the keyboard from the page.
pub(crate) fn picked(state: &mut State, pick: Pick, tx: &mut Tx) -> bool {
    let Some(comments) = super::panel::shown_comments_mut(state).filter(|c| c.armed()) else {
        return false;
    };
    comments.picked = Some(pick);
    state.window.asks.panels.comment_words = rune::TextEdit::default();
    crate::browser::asks_page_lets_go(state);
    tx.focus(WORDS, false);
    true
}

/// The artifact's page loaded again, which forgets an armed pick: attn arms it again.
pub(crate) fn reloaded(state: &State) {
    if super::panel::shown_comments(state).is_some_and(Comments::armed) {
        crate::browser::pick_in_asks_page(true);
    }
}

/// Gathers the comment being written and arms a pick for the next; false when it has no words.
fn add(state: &mut State) -> bool {
    let written = state
        .window
        .asks
        .panels
        .comment_words
        .text
        .trim()
        .to_owned();
    let pinned = super::panel::shown_artifact(state).and_then(|(_, pinned)| pinned);
    let Some(comments) = super::panel::shown_comments_mut(state) else {
        return false;
    };
    let Some(pick) = comments.picked.take().filter(|_| !written.is_empty()) else {
        return false;
    };
    comments.gathered.push((pick, written));
    comments.version = comments.version.or(pinned);
    state.window.asks.panels.comment_words = rune::TextEdit::default();
    crate::browser::pick_in_asks_page(true);
    true
}

fn remove(state: &mut State, n: usize) {
    if let Some(comments) = super::panel::shown_comments_mut(state)
        && n < comments.gathered.len()
    {
        comments.gathered.remove(n);
        if comments.gathered.is_empty() {
            comments.version = None;
        }
    }
}

/// Sends the gathered comments to the agent that receives them, as one message.
pub(crate) fn send(state: &mut State, tx: &mut Tx) {
    let Some((ask, id, _)) = super::panel::shown_artifact_of_ask(state) else {
        return;
    };
    let Some(comments) = super::panel::shown_comments_mut(state) else {
        return;
    };
    let Some(version) = comments.version.filter(|_| !comments.sending) else {
        return;
    };
    let Some((last, _)) = comments.gathered.last() else {
        return;
    };
    let window = ArtifactWindow {
        width: last.window[0],
        height: last.window[1],
    };
    let sent: Vec<ArtifactComment> = (comments.gathered.iter())
        .map(|(pick, words)| ArtifactComment {
            text: pick.text.clone(),
            path: pick.path.clone(),
            r#box: ArtifactBox {
                x: pick.rect[0],
                y: pick.rect[1],
                width: pick.rect[2],
                height: pick.rect[3],
            },
            words: words.clone(),
        })
        .collect();
    comments.sending = true;
    comments.refused = None;
    let artifact_id = id.clone();
    state.ask(
        move |request_id| ArtifactCommentMessage {
            request_id,
            artifact_id,
            version: i64::from(version),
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
            let shown = (super::panel::shown_artifact_of_ask(state))
                .is_some_and(|(on, shown, _)| on == ask && shown == id);
            let Some(comments) = super::panel::comments_of(state, &ask, &id) else {
                return;
            };
            let Some(why) = refused else {
                *comments = Comments::default();
                if shown {
                    crate::browser::pick_in_asks_page(false);
                    tx.focus(super::SHEET, false);
                }
                return;
            };
            comments.sending = false;
            comments.refused = Some(why);
        },
        tx,
    );
}

/// The keys of attn's box for the words: Enter gathers the comment, Shift-Enter starts a new
/// line, Escape leaves comment mode.
fn words_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match ev.key {
        Key::Enter if !ev.mods.shift && !(ev.mods.cmd || ev.mods.ctrl) => {
            add(state);
            tx.focus(super::SHEET, false);
            true
        }
        Key::Escape => {
            leave(state, tx);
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

/// The comments under the artifact: those gathered, with what removes each, and in comment mode
/// what to pick or attn's box for the words on the element picked.
pub(crate) fn view(state: &State, t: &Tokens) -> Option<Block> {
    let comments = super::panel::shown_comments(state)?;
    if !comments.on && comments.gathered.is_empty() && comments.refused.is_none() {
        return None;
    }
    let small = |said: String, key: String| {
        words(said, Type::Small, t.text_secondary)
            .key(key)
            .grow(1.0)
            .min_w(0.0)
            .truncate()
    };
    let gathered = comments
        .gathered
        .iter()
        .enumerate()
        .map(|(n, (pick, said))| {
            Inline::joined()
                .key(format!("asks.panel.artifact.comment.{n}"))
                .w_full()
                .child(small(
                    format!(
                        "{}. On {}: {}",
                        n + 1,
                        quote(pick),
                        said.lines().next().unwrap_or("")
                    ),
                    format!("asks.panel.artifact.comment.{n}.said"),
                ))
                .child(El::from(
                    Button::new("Remove")
                        .size(Size::Compact)
                        .look(Look::Quiet)
                        .on_press_tx(move |state: &mut State, _: &mut Tx| remove(state, n))
                        .build(t)
                        .key(format!("asks.panel.artifact.comment.{n}.remove")),
                ))
        });
    let writing = comments.on.then(|| match &comments.picked {
        Some(pick) => Stack::tight()
            .w_full()
            .child(small(
                format!("On {}", quote(pick)),
                "asks.panel.artifact.comment.on".into(),
            ))
            .child(El::from(area_box(
                TextArea::new(&state.window.asks.panels.comment_words)
                    .key(WORDS)
                    .rows(2)
                    .label("Your comment".to_owned())
                    .placeholder("What should the agent change here?".to_owned())
                    .on_edit(|state: &mut State| &mut state.window.asks.panels.comment_words)
                    .on_key(words_key),
                FieldState::Ready,
                t,
            ))),
        None => small(
            "Click what you want to comment on in the artifact.".to_owned(),
            "asks.panel.artifact.comment.pick".into(),
        ),
    });
    let refused = (comments.refused.clone())
        .map(|why| Refusal::new("asks.panel.artifact.comment.refused", why).build(t));
    let count = comments.gathered.len();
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
                .on_press_tx(|state: &mut State, tx: &mut Tx| send(state, tx))
                .build(t)
                .key(SEND),
        )
    });
    let add = (comments.picked.is_some() && comments.on).then(|| {
        El::from(
            Button::new("Add  ⏎")
                .size(Size::Compact)
                .look(Look::Quiet)
                .on_press_tx(|state: &mut State, tx: &mut Tx| {
                    add(state);
                    tx.focus(super::SHEET, false);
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
                .on_press_tx(|state: &mut State, tx: &mut Tx| leave(state, tx))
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
