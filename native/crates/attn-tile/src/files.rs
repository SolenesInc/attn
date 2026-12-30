//! Files a person drags out of a tile into another app, and parsing the `file` prop of parts.

use std::path::PathBuf;

use rune::{DragItem, El};
use rune_luau::Data;

use crate::screen::Screen;
use crate::video::VideoFile;

pub(crate) fn file_prop(file: Option<Data>, bad: &str) -> Result<VideoFile, String> {
    match file {
        Some(Data::String(path)) if path.starts_with('/') => Ok(VideoFile {
            machine: None,
            path,
        }),
        Some(Data::Map(fields)) => {
            let text = |name: &str| fields.get(name).and_then(Data::as_str);
            let is_file = text("attn") == Some("file");
            let path = text("path").filter(|path| path.starts_with('/'));
            let machine = text("machine").filter(|machine| !machine.is_empty());
            match (is_file, path, machine) {
                (true, Some(path), Some(machine)) => Ok(VideoFile {
                    machine: Some(machine.to_owned()),
                    path: path.to_owned(),
                }),
                _ => Err(bad.to_owned()),
            }
        }
        _ => Err(bad.to_owned()),
    }
}

/// `el`, dragged out as a copy of the file at `path` where the file is on this computer. The file
/// is looked at as the drag starts: one that is not a regular file at an absolute path starts none.
pub(crate) fn dragged_out<S: 'static>(
    el: El,
    screen: &Screen,
    machine: Option<&str>,
    path: &str,
) -> El {
    if !screen.is_local_machine(machine) {
        return el;
    }
    let path = PathBuf::from(path);
    el.drag_out(move |_: &S| {
        let regular = std::fs::symlink_metadata(&path).is_ok_and(|file| file.is_file());
        (path.is_absolute() && regular).then(|| DragItem::new().file(&path))
    })
}
