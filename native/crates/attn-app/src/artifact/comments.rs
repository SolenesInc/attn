use attn_protocol::{
    ArtifactBox, ArtifactComment, ArtifactCommentMessage, ArtifactCommentResultMessage,
    ArtifactWindow,
};
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Inline, Refusal, Stack};
use attn_ui::system::{Button, FieldState, Look, Size, Type, area_box, words};
use rune::{El, Key, KeyEvent, Tx};

use crate::State;
use crate::action::Action;
use crate::browser::{PageId, Pick, PickLayer};

#[derive(Clone, Default)]
pub(crate) struct Comments {
    on: bool,
    picked: Option<(Pick, u32)>,
    words: rune::TextEdit,
    words_rev: u64,
    gathered: Vec<Comment>,
    sending: bool,
    refused: Option<String>,
    sent: Option<usize>,
}

#[derive(Clone)]
struct Comment {
    pick: Pick,
    version: u32,
    words: String,
}

impl Comments {
    fn untouched(&self) -> bool {
        !self.on && self.gathered.is_empty() && self.refused.is_none() && self.sent.is_none()
    }

    fn layer(&self) -> PickLayer {
        match (self.on, self.sending, &self.picked) {
            (false, _, _) => PickLayer::Off,
            (true, true, _) => PickLayer::Held,
            (true, false, None) => PickLayer::Armed,
            (true, false, Some(_)) => PickLayer::Marked,
        }
    }
}

fn with_comments<R>(state: &State, page: &PageId, f: impl FnOnce(&Comments) -> R) -> Option<R> {
    super::with_shown(state, page, |shown| f(&shown.comments))
}

fn with_comments_mut<R>(
    state: &mut State,
    page: &PageId,
    f: impl FnOnce(&mut Comments) -> R,
) -> Option<R> {
    super::with_shown_mut(state, page, |shown| f(&mut shown.comments))
}

fn words_mut<'a>(state: &'a mut State, page: &PageId) -> &'a mut rune::TextEdit {
    match page {
        PageId::Asks => {
            if crate::asks::panel::shown_artifact(state).is_none() {
                return &mut state.window.artifacts.unshown_words;
            }
            &mut crate::asks::panel::shown_artifact_mut(state)
                .expect("shown")
                .comments
                .words
        }
        PageId::Tile(key) => {
            let shared_state = {
                let mut shared = state.shared.artifacts.lock().unwrap();
                let state_pair = shared
                    .tiles
                    .get(key)
                    .map(|shown| (shown.comments.words_rev, shown.comments.words.clone()));
                if state_pair.is_some() {
                    shared.revision += 1;
                }
                state_pair
            };
            let Some((rev, shared_words)) = shared_state else {
                return &mut state.window.artifacts.unshown_words;
            };
            let entry = state
                .window
                .artifacts
                .draft_words
                .entry(key.clone())
                .or_insert_with(|| (rev, shared_words.clone()));
            if entry.0 != rev {
                *entry = (rev, shared_words);
            }
            &mut entry.1
        }
    }
}

fn words_ref<'a>(state: &'a State, page: &PageId, comments: &'a Comments) -> &'a rune::TextEdit {
    match page {
        PageId::Asks => &comments.words,
        PageId::Tile(key) => state
            .window
            .artifacts
            .draft_words
            .get(key)
            .filter(|(rev, _)| *rev == comments.words_rev)
            .map_or(&comments.words, |(_, edit)| edit),
    }
}

fn publish_tile_words(state: &mut State, page: &PageId) {
    let PageId::Tile(key) = page else {
        return;
    };
    let Some(mut edit) = state
        .window
        .artifacts
        .draft_words
        .get(key)
        .map(|(_, edit)| edit.clone())
    else {
        return;
    };
    edit.focused = false;
    let rev = {
        let mut shared = state.shared.artifacts.lock().unwrap();
        let Some(shown) = shared.tiles.get_mut(key) else {
            return;
        };
        shown.comments.words = edit;
        shown.comments.words_rev += 1;
        let rev = shown.comments.words_rev;
        shared.revision += 1;
        rev
    };
    if let Some(entry) = state.window.artifacts.draft_words.get_mut(key) {
        entry.0 = rev;
    }
    state
        .shared
        .wake_peers(state.window.tile.as_ref().map(|t| t.key()));
}

fn take_words(state: &mut State, page: &PageId) -> String {
    match page {
        PageId::Asks => crate::asks::panel::shown_artifact_mut(state)
            .map(|shown| std::mem::take(&mut shown.comments.words).text.clone())
            .unwrap_or_default(),
        PageId::Tile(key) => {
            let local = state
                .window
                .artifacts
                .draft_words
                .remove(key)
                .map(|(rev, edit)| (rev, edit.text.clone()));
            with_comments_mut(state, page, |comments| {
                let text = match local {
                    Some((rev, text)) if rev == comments.words_rev => text,
                    _ => comments.words.text.clone(),
                };
                comments.words = rune::TextEdit::default();
                comments.words_rev += 1;
                text
            })
            .unwrap_or_default()
        }
    }
}

fn sync(state: &State, page: &PageId) {
    let layer = with_comments(state, page, Comments::layer).unwrap_or(PickLayer::Off);
    crate::browser::pick_in(page, layer);
}

pub(crate) fn layer_loaded(state: &State, page: &PageId) {
    sync(state, page);
}

fn back_to_holder(page: &PageId, tx: &mut Tx) {
    match page {
        PageId::Asks => tx.focus_and_reveal(crate::asks::SHEET, false),
        PageId::Tile(_) => {}
    }
}

fn page_lets_go(state: &mut State, page: &PageId, tx: &Tx) {
    match page {
        PageId::Asks => crate::browser::asks_page_lets_go(state, tx),
        PageId::Tile(_) => {}
    }
}

const QUOTE_CHARS: usize = 60;

pub(crate) fn offered(state: &State, page: &PageId) -> bool {
    let Some((id, pinned)) =
        super::with_shown(state, page, |shown| (shown.id.clone(), shown.pinned))
    else {
        return false;
    };
    let feed = state.shared.artifact_feed(&id);
    pinned.is_some()
        && feed.is_some_and(|feed| {
            matches!(feed.receiver, Some(super::feeds::Receiver::To(_))) && !feed.withdrawn
        })
}

pub(crate) fn on(state: &State, page: &PageId) -> bool {
    with_comments(state, page, |c| c.on).unwrap_or(false)
}

pub(crate) fn toggle(state: &mut State, page: &PageId, tx: &mut Tx) -> bool {
    if on(state, page) {
        leave(state, page, tx);
        return true;
    }
    if !offered(state, page) {
        return false;
    }
    let toggled = with_comments_mut(state, page, |comments| {
        comments.on = true;
        comments.picked = None;
        comments.words = rune::TextEdit::default();
        comments.words_rev += 1;
        comments.refused = None;
        comments.sent = None;
    })
    .is_some();
    if !toggled {
        return false;
    }
    if let PageId::Tile(key) = page {
        state.window.artifacts.draft_words.remove(key);
    }
    sync(state, page);
    true
}

pub(crate) fn leave(state: &mut State, page: &PageId, tx: &mut Tx) {
    let left = with_comments_mut(state, page, |comments| {
        comments.on = false;
        comments.picked = None;
        comments.words = rune::TextEdit::default();
        comments.words_rev += 1;
    })
    .is_some();
    if !left {
        return;
    }
    if let PageId::Tile(key) = page {
        state.window.artifacts.draft_words.remove(key);
    }
    sync(state, page);
    back_to_holder(page, tx);
}

pub(crate) fn picked(state: &mut State, page: &PageId, pick: Pick, tx: &mut Tx) -> bool {
    let outcome = super::with_shown_mut(state, page, |shown| {
        let version = shown.pinned?;
        if !matches!(shown.comments.layer(), PickLayer::Armed | PickLayer::Marked) {
            return None;
        }
        let fresh = shown.comments.picked.replace((pick, version)).is_none();
        if fresh {
            shown.comments.words = rune::TextEdit::default();
            shown.comments.words_rev += 1;
        }
        Some(fresh)
    })
    .flatten();
    let Some(fresh) = outcome else {
        sync(state, page);
        return false;
    };
    if fresh && let PageId::Tile(key) = page {
        state.window.artifacts.draft_words.remove(key);
    }
    sync(state, page);
    page_lets_go(state, page, tx);
    tx.focus_and_reveal(super::key(page, "comment.words"), false);
    true
}

pub(crate) fn picked_in_pop_out(state: &mut State, key: &attn_client::TileKey, pick: Pick) -> bool {
    let page = PageId::Tile(key.clone());
    let outcome = super::with_shown_mut(state, &page, |shown| {
        let version = shown.pinned?;
        if !matches!(shown.comments.layer(), PickLayer::Armed | PickLayer::Marked) {
            return None;
        }
        let fresh = shown.comments.picked.replace((pick, version)).is_none();
        if fresh {
            shown.comments.words = rune::TextEdit::default();
            shown.comments.words_rev += 1;
        }
        Some(fresh)
    })
    .flatten();
    sync(state, &page);
    let Some(fresh) = outcome else {
        return false;
    };
    let focus_key = super::key(&page, "comment.words");
    let tile_key = key.clone();
    state.shared.notify_window(
        &key.desktop,
        &key.tile,
        Box::new(move |state, tx| {
            if fresh {
                state.window.artifacts.draft_words.remove(&tile_key);
            }
            tx.focus_and_reveal(focus_key, false);
            true
        }),
    );
    true
}

fn written(state: &State, page: &PageId) -> bool {
    with_comments(state, page, |c| {
        c.on && c.picked.is_some() && !c.words.text.trim().is_empty()
    })
    .unwrap_or(false)
}

fn gather(state: &mut State, page: &PageId) -> bool {
    if !written(state, page) {
        return false;
    }
    let words = take_words(state, page);
    with_comments_mut(state, page, |comments| {
        let Some((pick, version)) = comments.picked.take() else {
            return false;
        };
        comments.gathered.push(Comment {
            pick,
            version,
            words: words.trim().to_owned(),
        });
        true
    })
    .unwrap_or(false)
}

fn add(state: &mut State, page: &PageId) -> bool {
    let added = gather(state, page);
    if added {
        sync(state, page);
    }
    added
}

fn remove(state: &mut State, page: &PageId, n: usize) {
    with_comments_mut(state, page, |comments| {
        if n < comments.gathered.len() {
            comments.gathered.remove(n);
        }
    });
}

pub(crate) fn send(state: &mut State, page: &PageId, tx: &mut Tx) {
    let (Some(holder), Some(id)) = (
        super::holder(state, page),
        super::with_shown(state, page, |shown| shown.id.clone()),
    ) else {
        return;
    };
    if with_comments(state, page, |c| !c.sending).unwrap_or(false) {
        gather(state, page);
    }
    let prepared = with_comments_mut(state, page, |comments| {
        let last = comments.gathered.last().filter(|_| !comments.sending)?;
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
        Some((window, sent))
    })
    .flatten();
    let Some((window, sent)) = prepared else {
        return;
    };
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
                && super::with_shown(state, &page, |shown| shown.id == id).unwrap_or(false);
            let sent = refused.is_none();
            let updated = super::with_held_mut(state, &holder, &id, |shown| {
                let comments = &mut shown.comments;
                comments.sending = false;
                comments.refused = refused;
                if sent {
                    *comments = Comments {
                        words_rev: comments.words_rev + 1,
                        sent: Some(comments.gathered.len()),
                        ..Comments::default()
                    };
                }
            })
            .is_some();
            if !updated {
                return;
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

pub(crate) fn send_key(state: &mut State, page: &PageId, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let pressed = match state.keymap.binding(&Action::MarkdownSendAnnotations) {
        Some(crate::keymap::Binding::Chord(chord)) => state.keymap.matches(&chord, ev, tx),
        _ => false,
    };
    if !pressed || !on(state, page) {
        return false;
    }
    send(state, page, tx);
    true
}

fn words_key(state: &mut State, page: &PageId, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if send_key(state, page, ev, tx) {
        return true;
    }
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

pub(crate) fn view(state: &State, page: &PageId, t: &Tokens) -> Option<Block> {
    let comments = with_comments(state, page, Clone::clone)?;
    if comments.untouched() {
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
            .key(super::key(page, &format!("comment.{n}")))
            .w_full()
            .child(small(
                format!(
                    "{}. On {}{version}: {}",
                    n + 1,
                    quote(&comment.pick),
                    comment.words.lines().next().unwrap_or("")
                ),
                super::key(page, &format!("comment.{n}.said")),
            ))
            .child(El::from(
                Button::new("Remove")
                    .size(Size::Compact)
                    .look(Look::Quiet)
                    .on_press({
                        let page = page.clone();
                        move |state: &mut State, _: &mut Tx| remove(state, &page, n)
                    })
                    .build(t)
                    .key(super::key(page, &format!("comment.{n}.remove"))),
            ))
    });
    let edit_ref = words_ref(state, page, &comments);
    let writing = comments.on.then(|| match &comments.picked {
        Some((pick, _)) => Stack::tight()
            .w_full()
            .child(small(
                format!("On {}", quote(pick)),
                super::key(page, "comment.on"),
            ))
            .child(El::from(area_box(
                attn_ui::system::text_area(edit_ref)
                    .key(super::key(page, "comment.words"))
                    .rows(2)
                    .label("Your comment".to_owned())
                    .placeholder("What should the agent change here?".to_owned())
                    .on_edit({
                        let page = page.clone();
                        move |state: &mut State| words_mut(state, &page)
                    })
                    .on_change({
                        let page = page.clone();
                        move |state: &mut State, _: &mut Tx| publish_tile_words(state, &page)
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
            super::key(page, "comment.pick"),
        ),
    });
    let sent = (comments.sent)
        .map(|count| match count {
            1 => "Sent 1 comment.".to_owned(),
            n => format!("Sent {n} comments."),
        })
        .map(|said| small(said, super::key(page, "comment.sent")));
    let refused = (comments.refused.clone())
        .map(|why| Refusal::new(super::key(page, "comment.refused"), why).build(t));
    let unwritten = !written(state, page);
    let count = comments.gathered.len() + usize::from(!unwritten);
    let send = (count > 0).then(|| {
        let label = match (comments.sending, count) {
            (true, _) => "Sending…".to_owned(),
            (false, 1) => "Send 1 comment".to_owned(),
            (false, n) => format!("Send {n} comments"),
        };
        let label = match (
            !comments.sending && comments.on,
            label_of(state, &Action::MarkdownSendAnnotations),
        ) {
            (true, Some(key)) => format!("{label}  {key}"),
            _ => label,
        };
        El::from(
            Button::new(label)
                .size(Size::Compact)
                .look(Look::Primary)
                .on_press({
                    let page = page.clone();
                    move |state: &mut State, tx: &mut Tx| send(state, &page, tx)
                })
                .build(t)
                .key(super::key(page, "comment.send")),
        )
    });
    let add = (comments.picked.is_some() && comments.on).then(|| {
        El::from(
            Button::new("Add  ⏎")
                .size(Size::Compact)
                .look(Look::Quiet)
                .disabled(unwritten)
                .on_press({
                    let page = page.clone();
                    move |state: &mut State, tx: &mut Tx| {
                        if add(state, &page) {
                            back_to_holder(&page, tx);
                        }
                    }
                })
                .build(t)
                .key(super::key(page, "comment.add")),
        )
    });
    let done = comments.on.then(|| {
        let label = match label_of(state, &Action::NotebookComment) {
            Some(key) => format!("Done  {key}"),
            None => "Done".to_owned(),
        };
        El::from(
            Button::new(label)
                .size(Size::Compact)
                .look(Look::Quiet)
                .on_press({
                    let page = page.clone();
                    move |state: &mut State, tx: &mut Tx| leave(state, &page, tx)
                })
                .build(t)
                .key(super::key(page, "comment.done")),
        )
    });
    let receiver = comments
        .on
        .then(|| super::bar::receiver(state, page, t))
        .flatten();
    let actions = Inline::joined()
        .key(super::key(page, "comment.actions"))
        .w_full()
        .child(receiver.map_or_else(|| rune::col().grow(1.0), |said| said.grow(1.0)))
        .children(add)
        .children(done)
        .children(send);
    let body = Stack::loose()
        .key(super::key(page, "comments"))
        .role("group")
        .label("Comments on the artifact")
        .w_full()
        .children(gathered)
        .children(writing)
        .children(sent)
        .children(refused)
        .child(actions);
    Some(Block::custom(super::key(page, "comments.block"), body))
}

pub(crate) fn label_of(state: &State, action: &Action) -> Option<String> {
    (state.keymap)
        .binding(action)
        .map(|binding| state.keymap.label(binding))
}
