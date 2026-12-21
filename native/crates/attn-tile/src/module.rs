//! The home's check of a module's folder before it applies it: every script compiles, and each
//! screen starts once, as a tile starts it, against empty data.

use std::path::Path;
use std::rc::Rc;

use rune_luau::{Script, Sources};

use crate::doors::SharedDoors;
use crate::host;
use crate::screen::Screen;

/// The problems in the module named `module` at `folder` whose screens start from `screens`, paths
/// relative to the folder: none when every script compiles and every screen starts.
pub fn check(folder: &Path, module: &str, screens: &[String]) -> Vec<String> {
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
        .filter_map(|screen| start(&sources, module, screen).err())
        .collect()
}

fn start(sources: &Sources, module: &str, screen: &str) -> Result<(), String> {
    let doors = SharedDoors::default();
    let bound = Screen::new(Rc::default(), doors.clone(), module.to_owned());
    let options = host::options::<()>(screen, &doors, Some(&bound), None, None);
    let script = Script::with_options(screen, sources.clone().entry(screen), options);
    match script.error() {
        Some(error) => Err(format!("{screen}: {}", host::failed_start(error.summary()))),
        None => Ok(()),
    }
}
