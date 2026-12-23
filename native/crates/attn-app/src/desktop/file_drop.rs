use std::path::PathBuf;

use attn_ui::Tokens;
use attn_ui::blocks::{Block, Notice};
use attn_ui::system::drop_overlay;
use rune::{El, Tx};

use crate::State;
use crate::asks::attach::file_name;
use crate::held_shell::quoted;
use crate::shell::Holder;
use crate::terminal::{Heard, Target, Typed};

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
    let session = (super::held_terminals(&state.facts))
        .find(|held| held.runtime == terminal)
        .map(|held| held.session.to_owned());
    match session {
        Some(session) => type_paths(state, terminal, &session, paths, tx),
        None => {
            let said = "Could not paste the file: its terminal is closed.";
            state.window.notify(said.to_owned(), tx);
        }
    }
}

fn type_paths(state: &mut State, terminal: &str, session: &str, paths: &[PathBuf], tx: &mut Tx) {
    let session = state.facts.sessions.iter().find(|s| s.id == session);
    let Some(host) = session.map(|s| s.host.clone()) else {
        let said = "Could not take the file: attn does not know this terminal's machine.";
        state.window.notify(said.to_owned(), tx);
        return;
    };
    let drops = &mut state.window.desk.file_drops;
    drops.started += 1;
    drops.revision += 1;
    let id = drops.started;
    drops.coming.push(Dropped {
        id,
        terminal: terminal.to_owned(),
        files: (paths.iter())
            .map(|path| Coming {
                name: file_name(path),
                done: 0,
                total: path.metadata().map_or(0, |meta| meta.len()),
                ended: None,
            })
            .collect(),
    });
    for (index, path) in paths.iter().enumerate() {
        crate::files::bring_from_here(
            state,
            path,
            host.as_deref(),
            move |state, done, total| {
                if let Some(file) = state.window.desk.file_drops.file(id, index) {
                    (file.done, file.total) = (done, total);
                }
            },
            move |state, arrived, tx| ended(state, id, index, arrived, tx),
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
    let trace = state.terminals.trace.lock().unwrap().window_heard(
        Heard::Paste,
        Target::Terminal,
        false,
        now,
    );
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
