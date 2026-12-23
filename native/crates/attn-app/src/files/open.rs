use std::path::Path;

use attn_client::TileKey;
use attn_protocol::go_values::{
    DOCUMENT_FILE_TYPES, MAX_EDITOR_TILE_FILE_BYTES, SCRIPT_FILE_TYPES, VIDEO_FILE_TYPES,
};
use attn_protocol::{FileAddress, FileOpenMessage, OpenedFile, PathAddress, SeedFileAddress};
use rune::Tx;

use crate::State;
use crate::file_openers::Openers;
use crate::machine::Machines;
use crate::markdown::{gallery, links};
use crate::notebook::file_kind::{FileKind, file_kind};

pub(crate) struct Link {
    pub(crate) address: FileAddress,
    pub(crate) line: Option<u32>,
    pub(crate) session: Option<String>,
    pub(crate) beside: Option<TileKey>,
    pub(crate) editor: Option<TerminalEditor>,
}

pub(crate) struct TerminalEditor {
    pub(crate) cwd: Option<String>,
    pub(crate) beside: Option<(String, String)>,
}

impl Link {
    pub(crate) fn to(address: FileAddress) -> Link {
        Link {
            address,
            line: None,
            session: None,
            beside: None,
            editor: None,
        }
    }
}

pub(crate) fn of_seed(seed_id: String, filename: String) -> FileAddress {
    FileAddress {
        seed_file: Some(SeedFileAddress { filename, seed_id }),
        ..FileAddress::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum With {
    Tile,
    Reader,
    Gallery,
    Editor,
    SystemApp,
    ItsFolder,
}

impl With {
    pub(crate) fn of(name: &str, openers: &Openers) -> With {
        if openers.tile(name).is_some() {
            With::Tile
        } else if links::is_markdown(name) {
            With::Reader
        } else if openers.chose_system(name) {
            With::SystemApp
        } else if links::is_image(name) {
            With::Gallery
        } else if matches!(file_kind(name), FileKind::Text | FileKind::AttnDoc) {
            With::Editor
        } else if links::is_one_of(name, DOCUMENT_FILE_TYPES)
            || links::is_one_of(name, VIDEO_FILE_TYPES)
        {
            With::SystemApp
        } else {
            With::ItsFolder
        }
    }
}

pub(crate) fn open(state: &mut State, link: Link, tx: &mut Tx) {
    let named = named(state, &link.address);
    find(
        state,
        link.address.clone(),
        move |state, found, tx| match found {
            Ok(file) => show(state, link, file, tx),
            Err(why) => could_not_open(state, &named, &why, tx),
        },
        tx,
    );
}

pub(crate) fn reveal(state: &mut State, address: FileAddress, tx: &mut Tx) {
    let named = named(state, &address);
    find(
        state,
        address.clone(),
        move |state, found, tx| match found {
            Ok(file) => {
                let to = Machines::of(&state.facts).app_host().unwrap_or_default();
                bring(
                    state,
                    address,
                    file,
                    to,
                    |_, path, tx| show_in_folder(&path, tx),
                    tx,
                )
            }
            Err(why) => could_not_open(state, &named, &why, tx),
        },
        tx,
    );
}

pub(crate) fn copy_path(state: &mut State, address: FileAddress, tx: &mut Tx) {
    let named = named(state, &address);
    find(
        state,
        address,
        move |state, found, tx| {
            let path = found.map(|file| file.path_here.or(file.place.map(|place| place.path)));
            match path {
                Ok(Some(path)) => tx.copy(path),
                Ok(None) => could_not_open(state, &named, "it has no path", tx),
                Err(why) => could_not_open(state, &named, &why, tx),
            }
        },
        tx,
    );
}

fn find(
    state: &mut State,
    address: FileAddress,
    then: impl FnOnce(&mut State, Result<OpenedFile, String>, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    state.ask(
        |request_id| FileOpenMessage {
            address,
            request_id,
            ..FileOpenMessage::new()
        },
        move |state, answer, tx| then(state, super::found(answer), tx),
        tx,
    );
}

fn show(state: &mut State, link: Link, file: OpenedFile, tx: &mut Tx) {
    let Link {
        address,
        line,
        session,
        beside,
        editor,
    } = link;
    let Some(place) = file.place.clone() else {
        let why = "it is part of a module and has no place on a disk";
        return could_not_open(state, &file.name, why, tx);
    };
    let with = With::of(&file.name, &state.readings.openers);
    let sniffed = || (file.path_here.as_deref()).is_some_and(crate::editor::edits_as_text);
    let asked_there = address
        .path
        .as_ref()
        .is_some_and(|at| at.host == place.host);
    if let Some(editor) = editor
        && !matches!(with, With::Tile | With::Reader)
        && (with == With::Editor || sniffed())
    {
        let folder = place.path.rsplit_once('/').map(|(folder, _)| folder);
        let cwd = (editor.cwd.filter(|_| asked_there))
            .unwrap_or_else(|| folder.unwrap_or("/").to_owned());
        return crate::editor::open_in_terminal(
            state,
            &place.path,
            line,
            cwd,
            place.host,
            editor.beside,
            tx,
        );
    }
    let at_home = String::new();
    let app_host = Machines::of(&state.facts).app_host().unwrap_or_default();
    let with = match with {
        With::Editor if editor_tile_reads(state, &file, &place) => With::Editor,
        With::Editor if links::is_one_of(&file.name, SCRIPT_FILE_TYPES) => With::ItsFolder,
        With::Editor => With::SystemApp,
        with => with,
    };
    match with {
        With::Reader => links::open_markdown(state, place.path, place.host, session, tx),
        With::Gallery => gallery::open_file(state, place.host, place.path, tx),
        With::Tile => {
            let show = move |state: &mut State, path: String, tx: &mut Tx| match state
                .readings
                .openers
                .tile(&path)
                .map(str::to_owned)
            {
                Some(opener) => {
                    crate::file_openers::show(state, &opener, &path, beside.as_ref(), tx);
                    Ok(())
                }
                None => Err("the tile that opens it is gone".to_owned()),
            };
            bring(state, address, file, at_home, show, tx)
        }
        With::Editor => {
            let show = move |state: &mut State, path: String, tx: &mut Tx| {
                crate::shell::uncover_tiles(state, tx);
                crate::notebook::open_file_tile(state, &path, line, tx);
                Ok(())
            };
            bring(state, address, file, at_home, show, tx)
        }
        With::SystemApp => {
            let show = |_: &mut State, path: String, tx: &mut Tx| {
                crate::system_links::open(&attn_term::links::file_url(&path), tx)
                    .map_err(|why| why.to_string())
            };
            bring(state, address, file, app_host, show, tx)
        }
        With::ItsFolder => {
            let name = file.name.clone();
            let show = move |state: &mut State, path: String, tx: &mut Tx| {
                show_in_folder(&path, tx)?;
                let said = format!("attn knows no app for {name}, so it is shown in its folder");
                state.window.notify(said, tx);
                Ok(())
            };
            bring(state, address, file, app_host, show, tx)
        }
    }
}

/// The home reads the editor tile's file, and refuses a large one, one whose name starts with a dot
/// and one in attn's data folder, where it keeps its modules.
fn editor_tile_reads(state: &State, file: &OpenedFile, place: &PathAddress) -> bool {
    file.bytes <= MAX_EDITOR_TILE_FILE_BYTES
        && !file.name.starts_with('.')
        && !is_module_source(state, place)
}

fn is_module_source(state: &State, place: &PathAddress) -> bool {
    place.host.is_none()
        && (state.facts.module_folders.values())
            .any(|folder| Path::new(&place.path).starts_with(&folder.path))
}

fn show_in_folder(path: &str, tx: &mut Tx) -> Result<(), String> {
    tx.reveal_path(path).map_err(|why| why.to_string())
}

fn bring(
    state: &mut State,
    address: FileAddress,
    file: OpenedFile,
    host: String,
    then: impl FnOnce(&mut State, String, &mut Tx) -> Result<(), String> + 'static,
    tx: &mut Tx,
) {
    let from = file.place.and_then(|place| place.host).unwrap_or_default();
    let machine = Machines::of(&state.facts).place(Some(&from));
    let saying = format!("Bringing {} from {machine}", file.name);
    if from != host {
        state.window.notify(format!("{saying}…"), tx);
    }
    let heard = {
        let saying = saying.clone();
        move |state: &mut State, done, total, tx: &mut Tx| {
            let percent = super::percent(done, total);
            state.window.notify(format!("{saying}: {percent}%"), tx);
        }
    };
    let brought = move |state: &mut State, brought: Result<String, String>, tx: &mut Tx| {
        state.window.end_notice(&saying);
        if let Err(why) = brought.and_then(|path| then(state, path, tx)) {
            could_not_open(state, &file.name, &why, tx);
        }
    };
    super::bring(state, address, host, heard, brought, tx);
}

fn named(state: &State, address: &FileAddress) -> String {
    if let Some(at) = &address.path {
        return match Machines::of(&state.facts).away(at.host.as_deref()) {
            Some(machine) => format!("{} from {machine}", at.path),
            None => at.path.clone(),
        };
    }
    let file = address.seed_file.as_ref().map(|at| at.filename.clone());
    file.unwrap_or_else(|| "the file".to_owned())
}

fn could_not_open(state: &mut State, named: &str, why: &str, tx: &mut Tx) {
    let said = format!("Could not open {named}: {why}");
    state.window.notify(said, tx);
}
