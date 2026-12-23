use std::path::{Path, PathBuf};

use attn_ui::Tokens;
use attn_ui::glyph;
use attn_ui::system::{IconSize, drop_overlay, file_chip, file_kind, file_size, icon_button};
use rune::{El, Tx};

use super::talk;
use crate::State;
use crate::asks::attach::file_name;

#[derive(Clone, Debug)]
pub(super) struct Attached {
    pub(super) id: String,
    pub(super) name: String,
    size: u64,
    pub(super) percent: u64,
    pub(super) path: Option<String>,
}

pub(super) fn add(state: &mut State, session: &str, paths: &[PathBuf], tx: &mut Tx) {
    for path in paths {
        attach(state, session, path, tx);
    }
}

fn attach(state: &mut State, session: &str, path: &Path, tx: &mut Tx) {
    let file = Attached {
        id: uuid::Uuid::new_v4().to_string(),
        name: file_name(path),
        size: path.metadata().map_or(0, |meta| meta.len()),
        percent: 0,
        path: None,
    };
    let host = (state.facts.sessions.iter())
        .find(|s| s.id == session)
        .and_then(|s| s.host.clone());
    let (heard_in, heard) = (session.to_owned(), file.id.clone());
    let (brought_to, brought) = (session.to_owned(), file.id.clone());
    talk::attach_file(state, session, file);
    crate::files::bring_from_here(
        state,
        path,
        host.as_deref(),
        move |state, done, total| {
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
                Some(_) => file_size(file.size),
                None => format!("{}%", file.percent),
            };
            let kind = file_kind(&file.name, false);
            file_chip(key, &file.name, kind, detail, Some(remove.into()), t)
        })
        .collect()
}

pub(super) fn drop_zone(body: El, session: &str, over: bool, t: &Tokens) -> El {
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
            add(state, &dropped, paths, tx);
            talk::focus_composer(state, &dropped, tx);
            state.tick(tx);
        })
}
