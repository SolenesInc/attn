use std::fs::File;

use attn_rt::files::Fs;
use serde::de::DeserializeOwned;

use super::lines::{first_line_within, last_newline, open, read_range};
use crate::gojson::{self, from_json};

const CLAUDE_VERSION_TAIL: u64 = 4 << 20;
const FIRST_LINE_SIZE_LIMIT: u64 = 1 << 20;

from_json! {
    struct SessionMeta {
        #[serde(rename = "type")]
        kind: String,
        payload: MetaPayload,
    }

    struct MetaPayload {
        cli_version: String,
    }

    struct Stamped {
        version: String,
    }
}

pub fn codex_version(fs: &Fs, path: &str) -> String {
    match read_first_line::<SessionMeta>(fs, path) {
        Some(line) if line.kind == "session_meta" => line.payload.cli_version,
        _ => String::new(),
    }
}

/// The version that the last stamped line names.
pub fn claude_version(fs: &Fs, path: &str) -> String {
    let tail = open(fs, path).ok().and_then(|file| tail_of(&file).ok());
    let mut tail = tail.unwrap_or_default();
    while !tail.is_empty() {
        let text = tail.iter().rposition(|byte| *byte != b'\n');
        let cut = last_newline(&tail[..text.map_or(0, |last| last + 1)]);
        let line = &tail[cut.map_or(0, |cut| cut + 1)..];
        if let Some(stamped) = gojson::read::<Stamped>(line)
            && !stamped.version.is_empty()
        {
            return stamped.version;
        }
        tail.truncate(cut.unwrap_or(0));
    }
    String::new()
}

fn tail_of(file: &File) -> std::io::Result<Vec<u8>> {
    let size = file.metadata()?.len();
    read_range(file, size.saturating_sub(CLAUDE_VERSION_TAIL), size)
}

fn read_first_line<T: DeserializeOwned>(fs: &Fs, path: &str) -> Option<T> {
    let file = open(fs, path).ok()?;
    gojson::read(&first_line_within(&file, FIRST_LINE_SIZE_LIMIT).ok()?)
}
