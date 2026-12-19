//! The home's check of a module's folder before it applies it: every script compiles, and each
//! screen starts once, as a tile starts it, against empty data.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use rune_luau::{Script, Sources};

use crate::doors::{self, Doors};
use crate::host;
use crate::timing::luau::{Reader, bind};

/// The problems in the module at `folder` whose screens start from `screens`, paths relative
/// to the folder: none when every script compiles and every screen starts.
pub fn check(folder: &Path, screens: &[String]) -> Vec<String> {
    let sources = match Sources::from_dir(folder) {
        Ok(sources) => sources,
        Err(error) => return vec![format!("reading {}: {error}", folder.display())],
    };
    let any = screens
        .first()
        .map(String::as_str)
        .or_else(|| sources.paths().find(|path| path.ends_with(".luau")));
    let Some(any) = any else {
        return Vec::new();
    };
    if let Err(error) = sources.clone().entry(any).compile() {
        return vec![error.message];
    }
    screens
        .iter()
        .filter_map(|screen| start(&sources, screen).err())
        .collect()
}

fn start(sources: &Sources, screen: &str) -> Result<(), String> {
    let doors = Rc::new(RefCell::new(Doors::default()));
    let reader = Rc::new(Reader::default());
    let bound = doors.clone();
    let options = host::options::<()>(screen, &doors).setup(move |host| {
        doors::bind(host, bound.clone())?;
        host.register_module("@attn/kept", bind(host.lua(), &reader)?)
    });
    let script = Script::with_options(screen, sources.clone().entry(screen), options);
    match script.error() {
        Some(error) => Err(format!("{screen}: {}", error.summary())),
        None => Ok(()),
    }
}
