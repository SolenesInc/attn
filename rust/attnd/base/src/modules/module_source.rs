use attn_documents::bot::Bot;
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
}

impl ModuleTile {
    /// The screen, and the file, folder, or bot that it was opened for.
    pub fn title(&self, bots: &[Bot]) -> String {
        let parsed: Option<serde_json::Value> = serde_json::from_str(self.subject.text()).ok();
        let shown = if let Some(located) = parsed.as_ref().and_then(modules::read_tagged_json) {
            golang::filepath::base(&located.path).to_owned()
        } else if let Some(bot_id) = parsed
            .as_ref()
            .and_then(|v| v.get("bot"))
            .and_then(serde_json::Value::as_str)
        {
            bots.iter()
                .find(|bot| bot.id == bot_id)
                .map_or_else(String::new, |bot| bot.name.clone())
        } else {
            String::new()
        };
        let shown = format!("{}/{} {shown}", self.module, self.screen);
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
