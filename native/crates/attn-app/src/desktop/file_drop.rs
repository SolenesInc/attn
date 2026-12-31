use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use attn_protocol::AttachmentOwner;
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Notice};
use attn_ui::system::drop_overlay;
use rune::{ClipboardImage, El, Tx};

use crate::State;
use crate::held_shell::quoted;
use crate::machine::Machines;
use crate::shell::Holder;
use crate::terminal::{Heard, Target, Typed};
use crate::uploads::{Chunked, Uploaded, discard_upload, file_name, read_png, upload};

const UNKNOWN_MACHINE: &str =
    "Could not take the file: attn does not know which machine this terminal runs on.";
const PASTED_PICTURE: &str = "pasted-screenshot.png";

#[derive(Default)]
pub(crate) struct FileDrops {
    dragged_over: Option<String>,
    coming: Vec<Dropped>,
    started: u64,
    revision: u64,
}

struct Dropped {
    id: u64,
    terminal: String,
    files: Vec<Coming>,
}

struct Coming {
    name: String,
    done: u64,
    total: u64,
    ended: Option<Option<String>>,
}

impl FileDrops {
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    fn expect(&mut self, terminal: &str, files: impl IntoIterator<Item = (String, u64)>) -> u64 {
        self.started += 1;
        self.revision += 1;
        self.coming.push(Dropped {
            id: self.started,
            terminal: terminal.to_owned(),
            files: (files.into_iter())
                .map(|(name, total)| Coming {
                    name,
                    done: 0,
                    total,
                    ended: None,
                })
                .collect(),
        });
        self.started
    }

    fn heard(&mut self, id: u64, index: usize, done: u64, total: u64) {
        if let Some(file) = self.file(id, index) {
            (file.done, file.total) = (done, total);
        }
    }

    fn file(&mut self, id: u64, index: usize) -> Option<&mut Coming> {
        self.revision += 1;
        let dropped = self.coming.iter_mut().find(|dropped| dropped.id == id)?;
        dropped.files.get_mut(index)
    }

    fn take_ended(&mut self, id: u64) -> Option<Dropped> {
        let ended = |dropped: &Dropped| dropped.files.iter().all(|file| file.ended.is_some());
        let at = (self.coming.iter()).position(|dropped| dropped.id == id && ended(dropped))?;
        self.revision += 1;
        Some(self.coming.remove(at))
    }
}

pub(crate) fn zone(
    slot: El,
    (runtime, session): (&str, &str),
    tile: Holder,
    drops: &FileDrops,
    t: &Tokens,
) -> El {
    let (hovered, terminal, session) = (runtime.to_owned(), runtime.to_owned(), session.to_owned());
    let overlay = (drops.dragged_over.as_deref() == Some(runtime)).then(|| {
        drop_overlay(
            format!("terminal.{runtime}.drop"),
            "Drop to type the file's path",
            t,
        )
    });
    slot.children(overlay)
        .on_drop_hover(move |state: &mut State, over: bool, _: &mut Tx| {
            let drops = &mut state.window.desk.file_drops;
            drops.dragged_over = over.then(|| hovered.clone());
            drops.revision += 1;
        })
        .on_drop_files(move |state: &mut State, paths: &[PathBuf], tx: &mut Tx| {
            let drops = &mut state.window.desk.file_drops;
            drops.dragged_over = None;
            drops.revision += 1;
            if !tile.desktop.is_empty() {
                super::actions::activate_pressed(state, &tile.desktop, &tile.pane, tx);
            }
            type_paths(state, &terminal, &session, paths, tx);
            state.tick(tx);
        })
}

pub(crate) fn notice(drops: &FileDrops, runtime: &str, t: &Tokens) -> Option<Block> {
    let coming = || {
        (drops.coming.iter())
            .filter(|dropped| dropped.terminal == runtime)
            .flat_map(|dropped| &dropped.files)
            .filter(|file| file.ended.is_none())
    };
    let what = match coming().count() {
        0 => return None,
        1 => coming().next()?.name.clone(),
        n => format!("{n} files"),
    };
    let done = coming().map(|file| file.done).sum();
    let total: u64 = coming().map(|file| file.total).sum();
    let percent = if total == 0 {
        0
    } else {
        crate::files::percent(done, total)
    };
    let said = format!("Bringing {what} to this terminal's machine: {percent}%");
    Some(Notice::info(format!("terminal.{runtime}.bringing"), said).build(t))
}

pub(crate) fn paste(state: &mut State, terminal: &str, paths: &[PathBuf], tx: &mut Tx) {
    match session_in(state, terminal) {
        Some(session) => type_paths(state, terminal, &session, paths, tx),
        None => refuse(state, UNKNOWN_MACHINE, tx),
    }
}

pub(crate) fn paste_picture(
    state: &mut State,
    terminal: &str,
    image: &ClipboardImage,
    tx: &mut Tx,
) -> bool {
    let Some(session) = session_in(state, terminal) else {
        return false;
    };
    let host = host_of(state, &session).flatten();
    if Machines::of(&state.facts).on_app_machine(host.as_deref()) {
        return false;
    }
    let png: Arc<[u8]> = image.png().into();
    let size = png.len() as u64;
    let picture = uuid::Uuid::new_v4().to_string();
    let coming = [(PASTED_PICTURE.to_owned(), size)];
    let id = state.window.desk.file_drops.expect(terminal, coming);
    let file = Chunked {
        owner: AttachmentOwner {
            kind: attn_protocol::AttachmentOwnerKind::Terminal,
            id: session,
        },
        id: picture.clone(),
        name: PASTED_PICTURE.into(),
        size,
        wanted: Box::new(|_| true),
        read: read_png(png),
        ended: Box::new(move |state, how, tx| {
            if let Uploaded::Failed(why) = how {
                return ended(state, id, 0, Err(why.into()), tx);
            }
            let stored = picture.clone();
            crate::files::bring(
                state,
                crate::files::attachment(picture.clone()),
                host.clone().unwrap_or_default(),
                move |state, done, total, _| state.window.desk.file_drops.heard(id, 0, done, total),
                move |state, arrived, tx| {
                    discard_upload(state, &stored, tx);
                    ended(state, id, 0, arrived.map_err(String::from), tx);
                },
                tx,
            );
        }),
    };
    upload(state, Rc::new(file), 0, tx);
    true
}

fn session_in(state: &State, terminal: &str) -> Option<String> {
    (super::held_terminals(&state.facts))
        .find(|held| held.runtime == terminal)
        .map(|held| held.session.to_owned())
        .filter(|session| host_of(state, session).is_some())
}

fn host_of(state: &State, session: &str) -> Option<Option<String>> {
    (state.facts.sessions.iter())
        .find(|s| s.id.as_str() == session)
        .map(|s| s.host.clone())
}

fn refuse(state: &mut State, said: &str, tx: &mut Tx) {
    state.window.notify(said.to_owned(), tx);
}

fn type_paths(state: &mut State, terminal: &str, session: &str, paths: &[PathBuf], tx: &mut Tx) {
    let Some(host) = host_of(state, session) else {
        return refuse(state, UNKNOWN_MACHINE, tx);
    };
    let coming = (paths.iter()).map(|path| {
        (
            file_name(path),
            path.metadata().map_or(0, |meta| meta.len()),
        )
    });
    let id = state.window.desk.file_drops.expect(terminal, coming);
    for (index, path) in paths.iter().enumerate() {
        crate::files::bring_from_here(
            state,
            path,
            host.as_deref(),
            move |state, done, total, _| state.window.desk.file_drops.heard(id, index, done, total),
            move |state, arrived, tx| {
                ended(state, id, index, arrived.map_err(String::from), tx);
            },
            tx,
        );
    }
}

fn ended(state: &mut State, id: u64, index: usize, arrived: Result<String, String>, tx: &mut Tx) {
    let arrived = arrived.and_then(|path| {
        if path.chars().any(char::is_control) {
            Err("its path has a line break or another control character".to_owned())
        } else {
            Ok(path)
        }
    });
    let drops = &mut state.window.desk.file_drops;
    if let Some(file) = drops.file(id, index) {
        let (name, path, why) = match arrived {
            Ok(path) => (file.name.clone(), Some(path), None),
            Err(why) => (file.name.clone(), None, Some(why)),
        };
        file.ended = Some(path);
        if let Some(why) = why {
            let said = format!("Could not bring {name} to the terminal: {why}");
            state.window.notify(said, tx);
        }
    }
    let Some(dropped) = state.window.desk.file_drops.take_ended(id) else {
        return;
    };
    let paths: Vec<String> = (dropped.files.into_iter())
        .filter_map(|file| file.ended.flatten())
        .collect();
    if !paths.is_empty() {
        type_in(state, &dropped.terminal, &paths, tx);
    }
}

fn type_in(state: &mut State, terminal: &str, paths: &[String], tx: &mut Tx) {
    let words: String = paths.iter().map(|path| quoted(path) + " ").collect();
    let now = tx.clock();
    let trace =
        state
            .terminals
            .trace
            .lock()
            .window_heard(Heard::Paste, Target::Terminal, false, now);
    let kept = super::kept_terminals(&state.facts).any(|kept| kept == terminal);
    let typed = match state.terminals.encode_paste(terminal, &words) {
        Some(_) if state.terminals.stopped(terminal) => Typed::Nowhere,
        Some(bytes) => crate::terminal::type_into(state, terminal, &bytes, &trace, tx),
        None if kept => {
            state.terminals.held.hold_paste(terminal, &words, &trace);
            Typed::Taken
        }
        None => Typed::Nowhere,
    };
    let why = match typed {
        Typed::Taken => return,
        Typed::Refused => "its machine is out of reach",
        Typed::Nowhere => "it has ended",
    };
    let said = format!("Could not type into the terminal: {why}. The path is {words}");
    state.window.notify(said.trim_end().to_owned(), tx);
}
