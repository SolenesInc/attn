//! Files a person drags out of a tile into another app.

use std::path::PathBuf;

use rune::{DragItem, El};

use crate::screen::Screen;

/// `el`, dragged out as a copy of the file at `path` where the host lets files out. The file is
/// looked at as the drag starts: one that is not a regular file at an absolute path starts none.
pub(crate) fn dragged_out<S: 'static>(el: El, screen: &Screen, path: &str) -> El {
    if !screen.lets_files_out() {
        return el;
    }
    let path = PathBuf::from(path);
    el.drag_out(move |_: &S| {
        let regular = std::fs::symlink_metadata(&path).is_ok_and(|file| file.is_file());
        (path.is_absolute() && regular).then(|| DragItem::new().file(&path))
    })
}
