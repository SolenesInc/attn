use std::path::Path;

use attn_protocol::go_values::{
    DOCUMENT_FILE_TYPES, MAX_EDITOR_TILE_FILE_BYTES, SCRIPT_FILE_TYPES, VIDEO_FILE_TYPES,
};
use attn_protocol::{
    FileAddress, FileOpenMessage, FileOwner, OpenedFile, PathAddress, SeedFileAddress,
};
use rune::Tx;

use super::place::{self, From, Thing};
use super::videos::Recording;
use crate::State;
use crate::asks::panel::ScreenFile;
use crate::file_openers::{EDITOR, Openers};
use crate::machine::Machines;
use crate::markdown::{gallery, links};
use crate::notebook::file_kind::{FileKind, file_kind};
use crate::requests::Failure;

pub(crate) struct Link {
    pub(crate) address: FileAddress,
    pub(crate) line: Option<u32>,
    pub(crate) start: Option<f64>,
    pub(crate) ask: Option<String>,
    pub(crate) session: Option<String>,
    pub(crate) from: From,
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
            start: None,
            ask: None,
            session: None,
            from: From::Desktop,
            editor: None,
        }
    }

    pub(crate) fn from(self, from: From) -> Link {
        Link { from, ..self }
    }

    fn shown_by(&self) -> Option<FileOwner> {
        match (&self.ask, &self.session) {
            (Some(ask), _) => Some(FileOwner {
                ask_id: Some(ask.clone()),
                ..FileOwner::default()
            }),
            (None, Some(session)) => Some(super::shown_by_chat(session)),
            (None, None) => None,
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
    Player,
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
        } else if openers.plays(name) {
            With::Player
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
        link.shown_by(),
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
        None,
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
        None,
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
    shown_by: Option<FileOwner>,
    then: impl FnOnce(&mut State, Result<OpenedFile, String>, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    state.ask(
        |request_id| FileOpenMessage {
            address,
            shown_by,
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
        start,
        ask: _,
        session,
        from,
        editor,
    } = link;
    if from.is_gone(state) {
        return;
    }
    let Some(place) = file.place.clone() else {
        let why = "it is part of a module and has no place on a disk";
        return could_not_open(state, &file.name, why, tx);
    };
    let copied = (file.copy_made_at.as_deref()).map(|at| super::copy_made(state, at));
    let from_copy = (copied.as_ref()).map(|made| format!("{} opened from the {made}", file.name));
    let with = With::of(&file.name, &state.readings.openers);
    let asked_there = address
        .path
        .as_ref()
        .is_some_and(|at| at.host == place.host);
    if let Some(editor) = editor.filter(|_| !from.in_ask())
        && !matches!(with, With::Tile | With::Reader)
        && (with == With::Editor || file.text)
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
    let address = match copied {
        Some(_) => super::on_machine(place.host.clone(), place.path.clone()),
        None => address,
    };
    let text_at = file.leads_to.as_deref().unwrap_or(&place.path);
    let at_home = String::new();
    let app_host = Machines::of(&state.facts).app_host().unwrap_or_default();
    let with = match with {
        With::Tile if state.readings.openers.tile(&file.name) == Some(EDITOR) => With::Editor,
        with => with,
    };
    let with = match with {
        With::Editor if editor_tile_reads(state, &file, &place, text_at) => With::Editor,
        With::Editor if links::is_one_of(&file.name, SCRIPT_FILE_TYPES) => With::ItsFolder,
        With::Editor => With::SystemApp,
        with => with,
    };
    match with {
        With::Reader => {
            let thing = Thing::Markdown {
                host: place.host,
                path: place.path,
                session,
            };
            place::show(state, thing, from, tx);
            say(state, from_copy, tx);
        }
        With::Gallery => gallery::open_file(state, place.host, place.path, copied, tx),
        With::Player => {
            let recording = Recording {
                host: place.host,
                path: place.path,
            };
            place::show(state, Thing::Video { recording, start }, from, tx);
            say(state, from_copy, tx);
        }
        With::Tile => {
            let opener = state.readings.openers.tile(&file.name);
            if let Some(opener) =
                opener.filter(|opener| state.readings.openers.takes_remote(opener))
            {
                let file = ScreenFile {
                    opener: opener.to_owned(),
                    host: place.host,
                    brought: false,
                    path: place.path,
                };
                place::show(state, Thing::ModuleScreen(file), from, tx);
                return say(state, from_copy, tx);
            }
            let host = place.host;
            let show = move |state: &mut State, path: String, tx: &mut Tx| match state
                .readings
                .openers
                .tile(&path)
                .map(str::to_owned)
            {
                Some(opener) => {
                    let file = ScreenFile {
                        opener,
                        host,
                        brought: true,
                        path,
                    };
                    place::show(state, Thing::ModuleScreen(file), from, tx);
                    say(state, from_copy, tx);
                    Ok(())
                }
                None => Err("the tile that opens it is gone".to_owned()),
            };
            bring(state, address, file, at_home, show, tx)
        }
        With::Editor => {
            let thing = Thing::Text {
                host: place.host,
                path: text_at.to_owned(),
                line,
            };
            place::show(state, thing, from, tx);
            say(state, from_copy, tx);
        }
        With::SystemApp => {
            let show = move |state: &mut State, path: String, tx: &mut Tx| {
                crate::system_links::open(&attn_term::links::file_url(&path), tx)
                    .map_err(|why| why.to_string())?;
                say(state, from_copy, tx);
                Ok(())
            };
            bring(state, address, file, app_host, show, tx)
        }
        With::ItsFolder => {
            let name = file.name.clone();
            let show = move |state: &mut State, path: String, tx: &mut Tx| {
                show_in_folder(&path, tx)?;
                let from = copied.map_or_else(String::new, |made| format!(", from the {made}"));
                let why = if links::is_one_of(&name, SCRIPT_FILE_TYPES) {
                    format!("{name} could run if opened")
                } else {
                    format!("attn knows no app for {name}")
                };
                let said = format!("{why}, so it is shown in its folder{from}");
                state.window.notify(said, tx);
                Ok(())
            };
            bring(state, address, file, app_host, show, tx)
        }
    }
}

/// An editor tile takes text up to a size. The home's own file also needs a name that starts with no
/// dot, and a place outside attn's data folder, where the home keeps its modules.
fn editor_tile_reads(state: &State, file: &OpenedFile, place: &PathAddress, text_at: &str) -> bool {
    let elsewhere = place.host.is_some();
    let hidden = text_at
        .rsplit('/')
        .next()
        .unwrap_or(text_at)
        .starts_with('.');
    file.text
        && file.bytes <= MAX_EDITOR_TILE_FILE_BYTES
        && (elsewhere || !hidden && !is_module_source(state, place))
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
    let brought = move |state: &mut State, brought: Result<String, Failure>, tx: &mut Tx| {
        state.window.end_notice(&saying);
        let brought = brought.map_err(String::from);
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

fn say(state: &mut State, said: Option<String>, tx: &mut Tx) {
    if let Some(said) = said {
        state.window.notify(said, tx);
    }
}

fn could_not_open(state: &mut State, named: &str, why: &str, tx: &mut Tx) {
    let said = format!("Could not open {named}: {why}");
    state.window.notify(said, tx);
}
