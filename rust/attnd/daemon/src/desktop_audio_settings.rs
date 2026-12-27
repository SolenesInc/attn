//! What the settings of the desktop's sounds must be.

use std::collections::BTreeMap;

use attn_foundation::setting::{
    DESKTOP_AUDIO_CHANNELS, DESKTOP_AUDIO_PACK, DESKTOP_AUDIO_VOLUME, Setting,
};
use attn_rt::golang::quote;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::value::RawValue;

use crate::settings_registry::{check_choice, check_text};
use attnd_state::daemon::features::Features;

const PACKS: [&str; 3] = ["subtle", "crisp", "system"];

const CHANNELS: [&str; 5] = ["approval", "error", "ask", "turn_owed", "delegate_done"];

const GATES: [&str; 4] = ["off", "blurred", "focused", "always"];

pub fn register(f: &mut Features) {
    check_text(f, &DESKTOP_AUDIO_CHANNELS, check_channels);
    check_text(f, &DESKTOP_AUDIO_PACK, |value| {
        check_choice("desktop audio pack", value, &PACKS)
    });
    check_text(f, &DESKTOP_AUDIO_VOLUME, check_volume);
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ChannelOverride {
    when: Option<String>,
    sound: Option<String>,
    volume: Option<f64>,
}

fn check_volume(value: &str) -> Result<(), String> {
    const KEY: &Setting = &DESKTOP_AUDIO_VOLUME;
    let volume = value.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    let Some(volume) = volume else {
        return Err(format!(
            "{KEY} must be a number between 0.0 and 1.0, got {}",
            quote(value)
        ));
    };
    if !(0.0..=1.0).contains(&volume) {
        return Err(format!(
            "{KEY} must be between 0.0 and 1.0, got {}",
            quote(value)
        ));
    }
    Ok(())
}

enum NotOne {
    Unreadable(String),
    Trailing(String),
}

/// The one JSON value of the text.
fn read_one<T: DeserializeOwned>(text: &str) -> Result<T, NotOne> {
    let mut values = serde_json::Deserializer::from_str(text).into_iter::<Box<RawValue>>();
    let value = match values.next() {
        Some(value) => value.map_err(|err| NotOne::Unreadable(err.to_string()))?,
        None => return Err(NotOne::Unreadable("EOF".into())),
    };
    let read = serde_json::from_str(value.get());
    let read = read.map_err(|err| NotOne::Unreadable(err.to_string()))?;
    match values.next() {
        None => Ok(read),
        Some(Ok(_)) => Err(NotOne::Trailing("unexpected trailing JSON".into())),
        Some(Err(err)) => Err(NotOne::Trailing(err.to_string())),
    }
}

fn check_channels(value: &str) -> Result<(), String> {
    const KEY: &Setting = &DESKTOP_AUDIO_CHANNELS;
    let value = value.trim();
    if value.is_empty() {
        return Ok(());
    }
    let channels: Option<BTreeMap<String, Box<RawValue>>> =
        read_one(value).map_err(|err| match err {
            NotOne::Unreadable(err) => format!("{KEY} must be a JSON object: {err}"),
            NotOne::Trailing(err) => format!("{KEY} must be a single JSON object: {err}"),
        })?;
    let channels = channels.ok_or_else(|| format!("{KEY} must be a JSON object, not null"))?;
    for (channel, entry) in &channels {
        if !CHANNELS.contains(&channel.as_str()) {
            return Err(format!(
                "{KEY}: unknown channel {} (must be one of {})",
                quote(channel),
                CHANNELS.join(", ")
            ));
        }
        check_channel(entry.get())
            .map_err(|problem| format!("{KEY}: channel {}{problem}", quote(channel)))?;
    }
    Ok(())
}

fn check_channel(entry: &str) -> Result<(), String> {
    if !entry.starts_with('{') {
        return Err(" must be a JSON object".into());
    }
    let config: ChannelOverride = serde_json::from_str(entry).map_err(|err| format!(": {err}"))?;
    if let Some(when) = config.when.filter(|when| !GATES.contains(&when.as_str())) {
        return Err(format!(
            " when must be one of {}, got {}",
            GATES.join(", "),
            quote(&when)
        ));
    }
    if config.sound.is_some_and(|sound| sound.contains('\0')) {
        return Err(" sound must not contain NUL bytes".into());
    }
    if config
        .volume
        .is_some_and(|volume| !(0.0..=1.0).contains(&volume))
    {
        return Err(" volume must be between 0.0 and 1.0".into());
    }
    Ok(())
}
