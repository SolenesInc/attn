use std::ops::Range;
use std::path::{Path, PathBuf};

use attn_protocol::go_values::BROUGHT_FILES_FOLDER;
use attn_ui::Tokens;
use attn_ui::glyph;
use attn_ui::system::{IconSize, drop_overlay, file_chip, file_kind, file_size, icon_button};
use pulldown_cmark::{Event, Parser};
use rune::{El, Tx};

use super::talk;
use crate::State;
use crate::files::brought_name;
use crate::shell::Holder;
use crate::uploads::file_name;

#[derive(Clone, Debug)]
pub(super) struct Attached {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) size: Option<u64>,
    pub(super) percent: u64,
    pub(super) path: Option<String>,
    /// Where the file is on this machine, when this window brings it.
    pub(super) source: Option<PathBuf>,
}

/// A file that a message names by its place in the cache of its agent's machine, as attn writes it.
pub(super) struct Named {
    pub(super) at: Range<usize>,
    pub(super) name: String,
    pub(super) path: String,
}

pub(super) fn named_in(text: &str) -> Vec<Named> {
    if !text.contains(BROUGHT_FILES_FOLDER) {
        return Vec::new();
    }
    (Parser::new(text).into_offset_iter())
        .filter_map(|(event, at)| match event {
            Event::Code(path) => Some(Named {
                at,
                name: brought_name(&path)?.to_owned(),
                path: path.into_string(),
            }),
            _ => None,
        })
        .collect()
}

fn rewritten(text: &str, written: impl Fn(&Named) -> String) -> String {
    let mut out = String::new();
    let mut from = 0;
    for file in named_in(text) {
        out.push_str(&text[from..file.at.start]);
        out.push_str(&written(&file));
        from = file.at.end;
    }
    out.push_str(&text[from..]);
    out
}

pub(super) fn by_name(text: &str) -> String {
    rewritten(text, |file| file.name.clone())
}

pub(super) fn linked_by_name(text: &str) -> String {
    rewritten(text, |file| {
        let mut name = String::new();
        for c in file.name.chars() {
            if c.is_ascii_punctuation() {
                name.push('\\');
            }
            name.push(c);
        }
        format!("[{name}]({})", attn_term::links::file_url(&file.path))
    })
}

impl Attached {
    pub(super) fn arrived(file: &Named) -> Attached {
        Attached {
            id: uuid::Uuid::new_v4().to_string(),
            name: file.name.clone(),
            size: None,
            percent: 100,
            path: Some(file.path.clone()),
            source: None,
        }
    }
}

pub(super) fn add(state: &mut State, session: &str, paths: &[PathBuf]) {
    for path in paths {
        let file = Attached {
            id: uuid::Uuid::new_v4().to_string(),
            name: file_name(path),
            size: path.metadata().ok().map(|meta| meta.len()),
            percent: 0,
            path: None,
            source: Some(path.to_owned()),
        };
        talk::attach_file(state, session, file);
    }
}

/// Brings a file the composer holds to its agent's machine.
pub(super) fn bring(state: &mut State, session: &str, (id, path): (&str, &Path), tx: &mut Tx) {
    let host = (state.facts.sessions.iter())
        .find(|s| s.id.as_str() == session)
        .and_then(|s| s.host.clone());
    let (heard_in, heard) = (session.to_owned(), id.to_owned());
    let (brought_to, brought) = (session.to_owned(), id.to_owned());
    crate::files::bring_from_here(
        state,
        path,
        host.as_deref(),
        move |state, done, total, _| {
            let percent = crate::files::percent(done, total);
            talk::file_changed(state, &heard_in, &heard, |file| file.percent = percent);
        },
        move |state, arrived, tx| talk::file_arrived(state, &brought_to, &brought, arrived, tx),
        tx,
    );
}

pub(super) fn chips((pane, session): (&str, &str), attached: &[Attached], t: &Tokens) -> Vec<El> {
    (attached.iter())
        .map(|file| {
            let (owner, id) = (session.to_owned(), file.id.clone());
            let key = format!("tile.{pane}.chat.file.{}", file.id);
            let remove = icon_button(
                format!("{key}.remove"),
                format!("Remove {}", file.name),
                glyph::TIMES,
                IconSize::Small,
            )
            .on_press(move |state: &mut State| talk::detach(state, &owner, &id))
            .build(t);
            let detail = match file.path {
                Some(_) => file.size.map(file_size).unwrap_or_default(),
                None => format!("{}%", file.percent),
            };
            let kind = file_kind(&file.name, false);
            file_chip(key, &file.name, kind, detail, Some(remove.into()), t)
        })
        .collect()
}

pub(super) fn drop_zone(body: El, (tile, session): (Holder, &str), over: bool, t: &Tokens) -> El {
    let (hovered, dropped) = (session.to_owned(), session.to_owned());
    let overlay = over.then(|| {
        drop_overlay(
            format!("chat.{session}.drop"),
            "Drop to attach to your message",
            t,
        )
    });
    body.children(overlay)
        .on_drop_hover(move |state: &mut State, over: bool, _: &mut Tx| {
            let chats = &mut state.window.desk.chats;
            chats.dragged_over = over.then(|| hovered.clone());
            chats.revision += 1;
        })
        .on_drop_files(move |state: &mut State, paths: &[PathBuf], tx: &mut Tx| {
            state.window.desk.chats.dragged_over = None;
            crate::desktop::activate_pressed(state, &tile.desktop, &tile.pane, tx);
            add(state, &dropped, paths);
            talk::focus_composer(state, &dropped, tx);
            state.tick(tx);
        })
}
