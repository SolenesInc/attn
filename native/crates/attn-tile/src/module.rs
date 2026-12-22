//! The home's check of a module's folder before it runs it: every script compiles, and each
//! screen starts once, as a tile starts it, against empty data.

use std::path::Path;
use std::rc::Rc;

use rune_luau::{Script, Sources};
use serde_json::{Value, json};

use crate::doors::SharedDoors;
use crate::host;
use crate::screen::Screen;

/// What is wrong in one of a module's files: the file by its path in the folder and the line, where
/// the error names them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub file: Option<String>,
    pub line: Option<u32>,
    pub text: String,
}

impl Problem {
    /// The line the home reads: `{"file", "line", "text"}`, without what is not known.
    pub fn json(&self) -> Value {
        let mut out = json!({ "text": self.text });
        if let Some(file) = &self.file {
            out["file"] = json!(file);
        }
        if let Some(line) = self.line {
            out["line"] = json!(line);
        }
        out
    }

    /// An error of `screen`, or of the script of `sources` that `error` places it in.
    fn of(sources: &Sources, screen: Option<&str>, error: &str) -> Problem {
        let placed = (sources.paths())
            .filter_map(|path| {
                let at = error.find(&format!("{path}:"))?;
                Some((at, path, host::line_of(&error[at..])?))
            })
            .min_by_key(|(at, _, _)| *at);
        let Some((at, path, line)) = placed else {
            return Problem {
                file: screen.map(str::to_owned),
                line: None,
                text: error.to_owned(),
            };
        };
        let text = match at {
            0 => error.trim_start_matches(&format!("{path}:{line}:")).trim(),
            _ => error,
        };
        Problem {
            file: Some(path.to_owned()),
            line: Some(line),
            text: text.to_owned(),
        }
    }
}

/// The problems in the module named `module` at `folder` whose screens start from `screens`, paths
/// relative to the folder: none when every script compiles and every screen starts.
pub fn check(folder: &Path, module: &str, screens: &[String]) -> Vec<Problem> {
    let sources = match Sources::from_dir(folder) {
        Ok(sources) => sources,
        Err(error) => {
            return vec![Problem {
                file: None,
                line: None,
                text: format!("reading the scripts: {error}"),
            }];
        }
    };
    let any = screens
        .first()
        .map(String::as_str)
        .or_else(|| sources.paths().find(|path| path.ends_with(".luau")));
    let Some(any) = any else {
        return Vec::new();
    };
    if let Err(error) = sources.clone().entry(any).compile() {
        return vec![Problem::of(&sources, None, &error.message)];
    }
    screens
        .iter()
        .filter_map(|screen| start(&sources, module, screen).err())
        .collect()
}

fn start(sources: &Sources, module: &str, screen: &str) -> Result<(), Problem> {
    let doors = SharedDoors::default();
    screen.clone_into(&mut doors.borrow_mut().name);
    let bound = Screen::new(Rc::default(), doors.clone(), module.to_owned());
    let options = host::options::<()>(screen, &doors, Some(&bound), None, None);
    let script = Script::with_options(screen, sources.clone().entry(screen), options);
    match script.error() {
        Some(error) => {
            let why = host::failed_start(error.summary());
            Err(Problem::of(sources, Some(screen), &why))
        }
        None => Ok(()),
    }
}
