use std::collections::BTreeMap;

use attn_protocol::go_values::PROFILE_INSTRUCTIONS_MAX_BYTES;
use attn_protocol::{
    FsExistsMessage, FsExistsResultMessage, FsReadMessage, FsReadResultMessage, FsWriteMessage,
    FsWriteResultMessage,
};
use attn_ui::Tokens;
use attn_ui::blocks::{Actions, Block, Inline, Notice, SettingGroup, SettingItem, Stack, Status};
use attn_ui::system::{
    Button, FieldState, LongText, Look, Size, Type, area_box, resizable_text_area, words,
};
use rune::Tx;

use super::controls::segmented;
use super::{Section, autosave, is_open};
use crate::State;
use crate::crew::autosave::{Edits, Phase, Sent, Spec, lost};
use crate::crew::charter;
use crate::requests::Answer;

pub(super) const SWITCH: &str = "profile.instructions";
const FILE: &str = "profile.instructions.file";
const EDITOR: &str = "settings.instructions.editor";
const PAUSE_SECONDS: f64 = 0.7;
const EDITOR_HEIGHT: f32 = 300.0;

const CHOICES: &[(&str, &str)] = &[
    ("shared", "Same as every profile"),
    ("own", "Own for this profile"),
];

/// The text as the daemon last answered it. An empty hash says that the file does not exist.
#[derive(Clone)]
struct OnDisk {
    text: String,
    hash: String,
}

struct Instructions;

impl Spec for Instructions {
    type Draft = String;
    type Ack = OnDisk;

    fn equal(draft: &String, ack: &OnDisk) -> bool {
        *draft == ack.text
    }

    fn settled(ack: &OnDisk) -> String {
        ack.text.clone()
    }
}

/// The file of one profile, below that profile's Notebook.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    profile: String,
    path: String,
}

#[derive(Default)]
pub(super) struct Editor {
    edits: Edits<Instructions>,
    places: BTreeMap<String, Place>,
    fields: BTreeMap<String, LongText>,
    due: BTreeMap<String, f64>,
    shown: Option<String>,
    changes_seen: u64,
}

impl Editor {
    fn show_draft(&mut self, file: &str) {
        let Some(edit) = self.edits.get(file) else {
            return;
        };
        let field = self.fields.entry(file.to_owned()).or_default();
        if field.text != edit.draft {
            *field = LongText::new(edit.draft.clone());
        }
    }
}

fn editor(state: &mut State) -> &mut Editor {
    &mut state.window.settings.instructions
}

fn own(state: &State) -> bool {
    state.facts.settings.get(SWITCH).is_some_and(|v| v == "own")
}

fn file(state: &State) -> Option<&str> {
    if !state.facts.profile_settings_ready {
        return None;
    }
    let file = state.facts.settings.get(FILE)?;
    (!file.is_empty()).then_some(file)
}

fn notebook_root(state: &State) -> &str {
    let root = state
        .facts
        .settings
        .get(super::desktop::NOTEBOOK_ROOT_EFFECTIVE);
    root.map_or("", String::as_str)
}

fn place(state: &State) -> Option<(String, Place)> {
    let file = file(state)?;
    let path = file.strip_prefix(notebook_root(state))?;
    let place = Place {
        profile: state.facts.profiles.selected.clone(),
        path: path.trim_start_matches('/').to_owned(),
    };
    Some((file.to_owned(), place))
}

/// Reads the file of the selected profile once its page shows, and again after the file changed on disk.
pub(super) fn follow(state: &mut State, tx: &mut Tx) {
    let on_page = is_open(state) && state.window.settings.section == Section::Instructions;
    let Some((file, place)) = place(state).filter(|_| on_page) else {
        editor(state).shown = None;
        return;
    };
    let events = state.facts.file_change_events.clone();
    let root = notebook_root(state).to_owned();
    let editor = editor(state);
    let arrived = editor.shown.as_ref() != Some(&file);
    let changed = events.file_changed_since(&root, &place.path, editor.changes_seen);
    editor.changes_seen = events.seq;
    if arrived || changed {
        editor.shown = Some(file.clone());
        editor.places.insert(file.clone(), place);
        load(state, &file, tx);
    }
}

pub(super) fn reconnected(state: &mut State, tx: &mut Tx) {
    for file in editor(state).edits.lost_to_the_connection() {
        pump(state, &file, tx);
    }
    editor(state).shown = None;
    follow(state, tx);
}

fn answered(answer: &Answer, refusal: Option<String>) -> String {
    lost(answer)
        .or(refusal.filter(|why| !why.is_empty()))
        .unwrap_or_else(|| "The daemon did not answer".into())
}

type Then = Box<dyn FnOnce(&mut State, Result<OnDisk, String>, &mut Tx) + Send>;

fn read(state: &mut State, path: String, then: Then, tx: &mut Tx) {
    let asked = path.clone();
    state.ask(
        move |request_id| FsExistsMessage {
            path: asked,
            request_id: Some(request_id),
            ..FsExistsMessage::new()
        },
        move |state, answer, tx| {
            let reply = answer.parse::<FsExistsResultMessage>();
            match reply.as_ref().and_then(|r| r.result.as_ref()) {
                Some(found) if found.exists => read_text(state, path, then, tx),
                Some(_) => {
                    let missing = OnDisk {
                        text: String::new(),
                        hash: String::new(),
                    };
                    then(state, Ok(missing), tx);
                }
                None => {
                    let why = answered(&answer, reply.and_then(|r| r.error));
                    then(state, Err(why), tx);
                }
            }
        },
        tx,
    );
}

fn read_text(state: &mut State, path: String, then: Then, tx: &mut Tx) {
    state.ask(
        move |request_id| FsReadMessage {
            path,
            request_id: Some(request_id),
            ..FsReadMessage::new()
        },
        move |state, answer, tx| {
            let read = match answer.parse::<FsReadResultMessage>() {
                Some(FsReadResultMessage {
                    result: Some(file), ..
                }) => Ok(OnDisk {
                    text: file.content,
                    hash: file.hash,
                }),
                refused => Err(answered(&answer, refused.and_then(|r| r.error))),
            };
            then(state, read, tx);
        },
        tx,
    );
}

fn load(state: &mut State, file: &str, tx: &mut Tx) {
    let editor = editor(state);
    let Some(place) = editor.places.get(file).cloned() else {
        return;
    };
    editor.edits.loading(file, String::new());
    let fence = editor.edits.fence(file);
    let file = file.to_owned();
    let profile = place.profile;
    let then: Then = Box::new(move |state, read, _| {
        let still_here = state.facts.profiles.selected == profile;
        let editor = &mut state.window.settings.instructions;
        if !still_here || !editor.edits.current(&file, fence) {
            return;
        }
        match read {
            Ok(disk) => {
                let edited = editor.edits.get(&file).is_some_and(|e| {
                    e.phase != Phase::Saved
                        && e.acknowledged.as_ref().is_some_and(|a| a.hash != disk.hash)
                });
                if edited {
                    editor.edits.conflict(&file, disk);
                } else {
                    editor.edits.adopt(&file, disk);
                    editor.show_draft(&file);
                }
            }
            Err(why) => editor.edits.fail(&file, why),
        }
    });
    read(state, place.path, then, tx);
}

fn edited(state: &mut State, file: &str, tx: &mut Tx) {
    let editor = editor(state);
    let text = editor
        .fields
        .entry(file.to_owned())
        .or_default()
        .text
        .clone();
    editor.due.remove(file);
    if editor.edits.get(file).is_some_and(|e| e.draft == text) {
        return;
    }
    if editor.edits.update(file, text) {
        let at = tx.clock() + PAUSE_SECONDS;
        editor.due.insert(file.to_owned(), at);
        tx.wake_at(at);
    }
}

fn flush(state: &mut State, file: &str, tx: &mut Tx) {
    editor(state).due.remove(file);
    pump(state, file, tx);
}

pub(super) fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let due = editor(state).due.iter().filter(|(_, at)| now >= **at);
    let due: Vec<String> = due.map(|(file, _)| file.clone()).collect();
    for file in &due {
        flush(state, file, tx);
    }
    !due.is_empty()
}

fn pump(state: &mut State, file: &str, tx: &mut Tx) {
    let editor = editor(state);
    let Some(place) = editor.places.get(file).cloned() else {
        return;
    };
    let Some(write) = editor.edits.start(file) else {
        return;
    };
    let file = file.to_owned();
    let (generation, text) = (write.generation, write.draft.clone());
    let (path, profile) = (place.path.clone(), place.profile.clone());
    state.ask(
        move |request_id| FsWriteMessage {
            path,
            content: write.draft,
            base_hash: Some(write.acknowledged.hash).filter(|hash| !hash.is_empty()),
            profile_id: Some(profile),
            request_id: Some(request_id),
            ..FsWriteMessage::new()
        },
        move |state, answer, tx| {
            let reply = answer.parse::<FsWriteResultMessage>();
            let (result, error) = reply.map_or((None, None), |r| (r.result, r.error));
            let sent = match (lost(&answer), result) {
                (Some(why), _) => Sent::Lost(why),
                (None, Some(written)) if written.conflict => {
                    let then: Then = Box::new(move |state, read, tx| {
                        let sent = match read {
                            Ok(disk) => Sent::Conflict(disk),
                            Err(why) => Sent::Refused(why, None),
                        };
                        finish(state, &file, generation, sent, tx);
                    });
                    return read(state, place.path, then, tx);
                }
                (None, Some(written)) => Sent::Ack(OnDisk {
                    text,
                    hash: written.hash.unwrap_or_default(),
                }),
                (None, None) => Sent::Refused(answered(&answer, error), None),
            };
            finish(state, &file, generation, sent, tx);
        },
        tx,
    );
}

fn finish(state: &mut State, file: &str, generation: u64, sent: Sent<OnDisk>, tx: &mut Tx) {
    let editor = editor(state);
    if editor.edits.finish(file, generation, sent) {
        return pump(state, file, tx);
    }
    let kept = editor
        .edits
        .get(file)
        .is_some_and(|e| e.phase == Phase::Saved);
    if !kept && editor.shown.as_deref() != Some(file) {
        let said = "A profile's instructions were not saved. Your edit is still in Settings.";
        state.window.notify(said.to_owned(), tx);
    }
}

pub(super) fn page(state: &State, t: &Tokens) -> Vec<Block> {
    let title = format!("Agents in {}", super::browser::profile_name(state));
    let mut group = SettingGroup::new("settings.block.instructions", title);
    let Some(file) = file(state) else {
        return vec![
            group
                .row(SettingItem::block(
                    "settings.instructions.loading.row",
                    Status::new(
                        "settings.instructions.loading",
                        "Loading profile settings…",
                        true,
                    )
                    .build(t),
                ))
                .build(t),
        ];
    };
    let chosen = if own(state) { "own" } else { "shared" };
    group = group.row(
        SettingItem::new(
            "settings.instructions.switch",
            "Instructions",
            segmented(SWITCH, "Instructions", CHOICES, chosen, t, |state, value, tx| {
                autosave::apply(state, SWITCH, value, tx);
            }),
        )
        .copy("Your own text adds to your general file, such as ~/.claude/CLAUDE.md, and wins where the two conflict. Switching back keeps the text."),
    );
    if own(state) {
        let blocks = text(state, file, t).into_iter().enumerate();
        group = group.rows(blocks.map(|(i, block)| {
            SettingItem::block(format!("settings.instructions.text.{i}"), block)
        }));
    }
    vec![group.build(t)]
}

fn text(state: &State, file: &str, t: &Tokens) -> Vec<Block> {
    let held = &state.window.settings.instructions;
    let edit = held.edits.get(file);
    let named = file.to_owned();
    let Some((edit, disk)) = edit.and_then(|e| Some((e, e.acknowledged.as_ref()?))) else {
        let refused = edit.and_then(|e| e.error.clone());
        return vec![match refused {
            None => Status::new("settings.instructions.reading", "Loading…", true).build(t),
            Some(why) => Notice::error("settings.instructions.load-error", why)
                .action(
                    Button::new("Retry")
                        .size(Size::Compact)
                        .on_press(move |state: &mut State, tx: &mut Tx| load(state, &named, tx))
                        .build(t)
                        .key("settings.instructions.load-retry"),
                )
                .build(t),
        }];
    };
    let field = held
        .fields
        .get(file)
        .cloned()
        .unwrap_or_else(|| LongText::new(edit.draft.clone()));
    let (at, changed, left) = (named.clone(), named.clone(), named.clone());
    let area = resizable_text_area(&field, move |state: &mut State| {
        editor(state).fields.entry(at.clone()).or_default()
    })
    .key(EDITOR)
    .label("Instructions for this profile")
    .placeholder("Markdown. For example: Merge nothing from 23:00 to 08:00.")
    .rows(usize::MAX)
    .max_height(EDITOR_HEIGHT)
    .spellcheck(true)
    .on_change(move |state: &mut State, tx: &mut Tx| edited(state, &changed, tx))
    .on_blur(move |state: &mut State, tx: &mut Tx| flush(state, &left, tx));
    let (said, ink) = match edit.phase {
        Phase::Saved | Phase::Loading if disk.hash.is_empty() => ("No file yet", t.text_muted),
        phase @ (Phase::Error | Phase::Conflict) => (charter::status(phase), t.error),
        phase => (charter::status(phase), t.text_muted),
    };
    let head = Inline::loose()
        .key("settings.instructions.file")
        .label(file.to_owned())
        .w_full()
        .child(
            words(
                crate::ledger::query::tilde_path(file),
                Type::Mono,
                t.text_muted,
            )
            .wrap()
            .grow(1.0),
        )
        .child(
            words(said, Type::Small, ink)
                .key("settings.instructions.status")
                .role("status")
                .label(said),
        );
    let body = Stack::loose()
        .w_full()
        .child(head)
        .child(area_box(area, FieldState::Ready, t).into())
        .child(
            words(
                "New agents read this when they start. Running chats read a change with your next message, and a Claude terminal when you reload it. For other terminals, start a new conversation.",
                Type::Small,
                t.text_tertiary,
            )
            .wrap(),
        );
    let mut blocks = Vec::new();
    if edit.draft.len() > PROFILE_INSTRUCTIONS_MAX_BYTES as usize {
        blocks.push(
            Notice::warn(
                "settings.instructions.long",
                format!(
                    "attn gives agents the first {} KB and tells them to read the rest in the file. Shorten the text so that no agent misses a part.",
                    PROFILE_INSTRUCTIONS_MAX_BYTES / 1024
                ),
            )
            .build(t),
        );
    }
    if edit.phase == Phase::Error {
        let why = edit.error.clone().unwrap_or_default();
        blocks.push(
            Notice::error("settings.instructions.error", why)
                .action(
                    Button::new("Retry")
                        .size(Size::Compact)
                        .on_press(move |state: &mut State, tx: &mut Tx| flush(state, &named, tx))
                        .build(t)
                        .key("settings.instructions.retry"),
                )
                .build(t),
        );
    } else if edit.conflict.is_some() {
        let mine = named.clone();
        blocks.push(
                Notice::warn(
                    "settings.instructions.conflict",
                    "The file changed outside Settings. Your edit is still here. Choose which one to keep.",
                )
                .build(t),
            );
        blocks.push(
            Actions::new("settings.instructions.conflict.actions")
                .push(
                    Button::new("Use file version")
                        .size(Size::Compact)
                        .on_press(move |state: &mut State| {
                            let editor = editor(state);
                            editor.edits.use_external(&named);
                            editor.show_draft(&named);
                        })
                        .build(t)
                        .key("settings.instructions.use-file"),
                )
                .push(
                    Button::new("Keep my edit")
                        .size(Size::Compact)
                        .look(Look::Primary)
                        .on_press(move |state: &mut State, tx: &mut Tx| {
                            if editor(state).edits.keep_mine(&mine) {
                                pump(state, &mine, tx);
                            }
                        })
                        .build(t)
                        .key("settings.instructions.keep-mine"),
                )
                .build(),
        );
    }
    blocks.push(Block::custom("settings.instructions.text", body));
    blocks
}
