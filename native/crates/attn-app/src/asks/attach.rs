use std::path::PathBuf;
use std::sync::Arc;

use rune::{ClipboardContent, FileDialogOptions, Image, Tx};

use super::{Draft, Stop};
use crate::State;
use crate::markdown::images::Pictures;
use crate::uploads::{File, TILE, let_go};

/// A file of an answer, on its note or on one of its questions.
pub(crate) struct Attached {
    pub(crate) stop: Stop,
    pub(crate) file: File,
}

pub(super) fn drawn(pictures: &Pictures, png: Arc<[u8]>) -> Option<Image> {
    pictures.of_png(png, TILE.0.max(TILE.1))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Into {
    Field,
    Sheet,
}

pub(crate) fn paste(
    state: &mut State,
    ask: &str,
    to: &Stop,
    content: &ClipboardContent,
    into: Into,
) -> bool {
    if !content.files().is_empty() {
        let files = content.files().iter().map(|p| File::on_disk(p)).collect();
        add(state, ask, to, files);
        return true;
    }
    if into == Into::Field && !content.text().is_empty() {
        return false;
    }
    if let Some(image) = content.image() {
        let png: Arc<[u8]> = image.png().into();
        let picture = drawn(&state.pictures, png.clone());
        add(state, ask, to, vec![Ok(File::pasted(png, picture))]);
        return true;
    }
    false
}

pub(crate) fn dropped(state: &mut State, ask: &str, to: &Stop, paths: &[PathBuf]) {
    let files = paths.iter().map(|p| File::on_disk(p)).collect();
    add(state, ask, to, files);
}

pub(crate) fn pick(ask: &str, to: Stop, tx: &mut Tx) {
    let ask = ask.to_owned();
    let options = FileDialogOptions {
        title: "Attach a file to your answer".into(),
        ..FileDialogOptions::default()
    };
    tx.open_file(options, move |state: &mut State, chosen, _| match chosen {
        Ok(Some(path)) => add(state, &ask, &to, vec![File::on_disk(&path)]),
        Ok(None) => {}
        Err(why) => state.window.asks.error = Some((ask, format!("Cannot choose a file: {why}"))),
    });
}

fn add(state: &mut State, ask: &str, to: &Stop, files: Vec<Result<File, String>>) {
    for file in files {
        match file {
            Ok(file) => state.draft(ask).files.push(Attached {
                stop: to.clone(),
                file,
            }),
            Err(why) => state.window.asks.error = Some((ask.to_owned(), why)),
        }
    }
}

pub(crate) fn remove(state: &mut State, ask: &str, id: &str, tx: &mut Tx) {
    let Some(draft) = state.window.asks.drafts.get_mut(ask) else {
        return;
    };
    let Some(at) = draft.files.iter().position(|at| at.file.id == id) else {
        return;
    };
    let removed = draft.files.remove(at);
    let_go::<Draft>(state, ask, &removed.file, tx);
    super::uploaded(state, ask, tx);
}
