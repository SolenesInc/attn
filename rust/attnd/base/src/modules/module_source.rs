use std::borrow::Cow;

use attn_foundation::command::{HandlerError, refuse};
use attn_modules::modules;
use attn_modules::modules::{Error, Source, valid_name};
use attn_rt::golang::quote;
use attn_rt::{gojson, golang};

gojson::from_json! {
    pub struct ModuleTile {
        pub module: String,
        pub screen: String,
        | pub subject,
    }

    pub struct ModuleTileSubject {
        pub path: String,
    }
}

impl ModuleTile {
    /// The screen, and the file that it shows.
    pub fn title(&self) -> String {
        let subject = gojson::read::<ModuleTileSubject>(self.subject.text().as_bytes());
        let path = subject.unwrap_or_default().path;
        let file = match path.is_empty() {
            true => "",
            false => golang::filepath::base(&path),
        };
        let shown = format!("{}/{} {file}", self.module, self.screen);
        shown.trim().into()
    }
}

/// What the tile of a module shows, or None when its params are not a module's.
pub fn module_tile_of(params: &str) -> Option<ModuleTile> {
    gojson::parse_in_any_case(params.as_bytes()).ok()
}

pub fn refused_module(err: Error) -> HandlerError {
    match err.refusal() {
        Some(refusal) => refuse(refusal.code, refusal.message.clone()).into(),
        None => err.into(),
    }
}

/// Whether what runs is attn's own version of one of its modules.
pub fn is_shipped(source: &Source) -> bool {
    source.version == 0 && source.plugin.is_empty() && modules::built_in(&source.name)
}

pub fn parse_module_screen(value: &str) -> Result<(&str, &str), String> {
    let (module, screen) = value.trim().split_once('/').unwrap_or((value.trim(), ""));
    if valid_name(module) && valid_name(screen) {
        return Ok((module, screen));
    }
    Err(format!(
        "a module screen is <module>/<screen>, such as sessions/sessions, not {}",
        quote(value)
    ))
}
