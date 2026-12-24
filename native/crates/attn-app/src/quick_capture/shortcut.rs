use std::path::{Path, PathBuf};

use attn_protocol::SetSettingMessage;
use rune::{Shortcut, ShortcutError};

use crate::State;

pub(crate) const SETTING: &str = "capture.shortcut";
pub const DEFAULT: &str = "Control+Alt+Super+Space";
const CACHE: &str = "capture-shortcut.json";
const NEEDS_MODIFIER: &str =
    "Use Command, Control or Option with another key for a system-wide shortcut.";

#[derive(Default)]
pub(crate) struct Global {
    pub data_dir: PathBuf,
    pub active: Option<String>,
    pub error: Option<String>,
    pub named: Option<Option<String>>,
    pub running: bool,
}

pub(crate) fn parse(binding: &str) -> Result<Shortcut, String> {
    let shortcut: Shortcut = binding.parse().map_err(|e: ShortcutError| e.to_string())?;
    shortcut
        .require_modifier()
        .map_err(|_| NEEDS_MODIFIER.to_owned())?;
    Ok(shortcut)
}

pub fn stored(shortcut: &Shortcut) -> String {
    let display = shortcut.to_string();
    let mut parts: Vec<String> = Vec::new();
    let (mods, key) = display.rsplit_once('+').unwrap_or(("", &display));
    let held: Vec<&str> = mods.split('+').collect();
    for (name, stored) in [
        ("super", "Super"),
        ("ctrl", "Control"),
        ("alt", "Alt"),
        ("shift", "Shift"),
    ] {
        if held.contains(&name) {
            parts.push(stored.into());
        }
    }
    parts.push(code(key));
    parts.join("+")
}

fn code(key: &str) -> String {
    let named = match key {
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "bracketleft" => "BracketLeft",
        "bracketright" => "BracketRight",
        _ => "",
    };
    if !named.is_empty() {
        return named.into();
    }
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_lowercase() => format!("Key{}", c.to_ascii_uppercase()),
        (Some(c), None) if c.is_ascii_digit() => format!("Digit{c}"),
        (Some('f'), Some(d)) if d.is_ascii_digit() => key.to_uppercase(),
        _ => {
            let mut chars = key.chars();
            chars
                .next()
                .map(|c| c.to_ascii_uppercase().to_string() + chars.as_str())
                .unwrap_or_default()
        }
    }
}

impl Global {
    fn cached(&self, production: bool) -> Option<String> {
        std::fs::read(self.data_dir.join(CACHE))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Option<String>>(&bytes).ok())
            .unwrap_or_else(|| production.then(|| DEFAULT.to_owned()))
    }

    fn cache(&self, binding: &Option<String>) -> Result<(), String> {
        let bytes = serde_json::to_vec(binding).map_err(|e| e.to_string())?;
        crate::durable::commit(&self.data_dir.join(CACHE), &bytes)
    }
}

impl State {
    pub fn use_quick_capture(
        &mut self,
        window: std::sync::Arc<dyn super::Window>,
        data_dir: &Path,
    ) {
        self.capture = Some(window);
        self.capture_shortcut = Global {
            data_dir: data_dir.to_owned(),
            ..Global::default()
        };
    }

    pub fn quick_capture_runs(&mut self) {
        self.capture_shortcut.running = true;
        follow(self);
    }
}

pub(crate) fn follow(state: &mut State) {
    let Some(window) = state.capture.clone() else {
        return;
    };
    if !state.capture_shortcut.running || !crate::machine::heard(&state.facts, SETTING) {
        return;
    }
    let wanted = match crate::machine::settings(&state.facts).get(SETTING) {
        Some(set) if set.is_empty() => None,
        Some(set) => Some(set.clone()),
        None => state.capture_shortcut.cached(state.instance == "default"),
    };
    let global = &mut state.capture_shortcut;
    if global.named.as_ref() == Some(&wanted) {
        return;
    }
    global.named = Some(wanted.clone());
    match bind(&*window, global.active.as_deref(), wanted.as_deref()) {
        Ok(()) => {
            global.active = wanted.clone();
            global.error = global.cache(&wanted).err();
        }
        Err(why) => global.error = Some(why),
    }
}

fn bind(
    window: &dyn super::Window,
    previous: Option<&str>,
    next: Option<&str>,
) -> Result<(), String> {
    let shortcut = next.map(parse).transpose()?;
    if shortcut == previous.and_then(|p| parse(p).ok()) {
        return Ok(());
    }
    window.bind(shortcut.as_ref()).map_err(|why| match next {
        Some(next) => format!("Cannot register {next}: {why}. Previous shortcut remains active."),
        None => why,
    })
}

pub(crate) fn choose(state: &mut State, next: Option<String>) -> Result<(), String> {
    let Some(window) = state.capture.clone() else {
        return Ok(());
    };
    let previous = state.capture_shortcut.active.clone();
    let result = bind(&*window, previous.as_deref(), next.as_deref()).and_then(|()| {
        let sent = crate::machine::send_setting(
            state,
            SETTING,
            &SetSettingMessage {
                key: SETTING.into(),
                value: next.clone().unwrap_or_default(),
                ..SetSettingMessage::new()
            },
        );
        if let Err(why) = sent {
            let _ = bind(&*window, next.as_deref(), previous.as_deref());
            return Err(why.to_string());
        }
        let global = &mut state.capture_shortcut;
        global.active = next.clone();
        global.cache(&next)
    });
    state.capture_shortcut.error = result.clone().err();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_each_key_as_the_tauri_app_does() {
        for binding in [
            "Super+Control+Alt+Space",
            "Control+Alt+KeyB",
            "Super+Shift+Digit7",
            "Control+Alt+F5",
            "Super+Alt+ArrowLeft",
            "Control+Alt+BracketLeft",
            "Super+Control+Enter",
            "Control+Alt+Minus",
        ] {
            assert_eq!(stored(&parse(binding).unwrap()), binding);
        }
        assert_eq!(stored(&parse(DEFAULT).unwrap()), "Super+Control+Alt+Space");
    }
}
