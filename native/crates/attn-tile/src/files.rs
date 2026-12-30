//! Files a person drags out of a tile into another app, and parsing the `file` prop of parts.

use std::path::PathBuf;

use rune::{DragItem, El};
use rune_luau::Data;

use crate::screen::Screen;
use crate::video::VideoFile;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocatedKind {
    File,
    Folder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocatedRef<'a> {
    pub kind: LocatedKind,
    pub path: &'a str,
    pub machine: Option<&'a str>,
}

enum Field<'a> {
    Missing,
    Text(&'a str),
    Other,
}

fn read_located<'a>(field: impl Fn(&str) -> Field<'a>) -> Option<LocatedRef<'a>> {
    let kind = match field("attn") {
        Field::Text("file") => LocatedKind::File,
        Field::Text("folder") => LocatedKind::Folder,
        _ => return None,
    };
    let Field::Text(path) = field("path") else {
        return None;
    };
    if !path.starts_with('/') {
        return None;
    }
    let machine = match field("machine") {
        Field::Missing => None,
        Field::Text(text) if !text.is_empty() => Some(text),
        _ => return None,
    };
    Some(LocatedRef {
        kind,
        path,
        machine,
    })
}

pub fn read_located_data(value: &Data) -> Option<LocatedRef<'_>> {
    let Data::Map(fields) = value else {
        return None;
    };
    read_located(|key| match fields.get(key) {
        None => Field::Missing,
        Some(Data::String(text)) => Field::Text(text),
        Some(_) => Field::Other,
    })
}

pub fn read_located_json(value: &serde_json::Value) -> Option<LocatedRef<'_>> {
    let serde_json::Value::Object(fields) = value else {
        return None;
    };
    read_located(|key| match fields.get(key) {
        None => Field::Missing,
        Some(serde_json::Value::String(text)) => Field::Text(text),
        Some(_) => Field::Other,
    })
}

pub fn collect_located_json<'a>(value: &'a serde_json::Value, out: &mut Vec<LocatedRef<'a>>) {
    match value {
        serde_json::Value::Array(items) => {
            for item in items {
                collect_located_json(item, out);
            }
        }
        serde_json::Value::Object(fields) => {
            if let Some(located) = read_located_json(value) {
                out.push(located);
                return;
            }
            for child in fields.values() {
                collect_located_json(child, out);
            }
        }
        _ => {}
    }
}

pub fn read_file_prop(file: Option<&Data>, bad: &str) -> Result<VideoFile, String> {
    match file {
        Some(Data::String(path)) if path.starts_with('/') => Ok(VideoFile {
            machine: None,
            path: path.clone(),
        }),
        Some(value) => match read_located_data(value) {
            Some(LocatedRef {
                kind: LocatedKind::File,
                path,
                machine: Some(machine),
            }) => Ok(VideoFile {
                machine: Some(machine.to_owned()),
                path: path.to_owned(),
            }),
            _ => Err(bad.to_owned()),
        },
        None => Err(bad.to_owned()),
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
