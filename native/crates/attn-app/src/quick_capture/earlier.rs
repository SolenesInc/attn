use std::fs;
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

use super::keeping::form_of;
use crate::draft_local::{LocalCopy, Place};

/// A draft as Quick Capture kept it before every draft was kept the same way, its files beside it.
#[derive(Deserialize)]
struct Stored {
    id: String,
    text: String,
    mailbox: String,
    files: Vec<StoredFile>,
    uncertain: bool,
}

#[derive(Deserialize)]
struct StoredFile {
    id: String,
    name: String,
}

/// Moves the draft an earlier build kept for a profile to where every draft is kept.
pub(super) fn bring_over(data_dir: &Path, profile: &str, place: &Place) {
    let earlier = data_dir.join("quick-capture-drafts").join(profile);
    if !earlier.exists() {
        return;
    }
    if let Err(why) = bring(&earlier, place) {
        eprintln!("attn-app: a quick capture draft was not brought over: {why}");
    }
}

fn bring(earlier: &Path, place: &Place) -> Result<(), String> {
    let at = earlier.join("quick-capture-draft.json");
    let io = |why: std::io::Error| format!("{}: {why}", earlier.display());
    let stored: Stored = match fs::read(&at) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|why| format!("{at:?}: {why}"))?,
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => {
            return fs::remove_dir_all(earlier).map_err(io);
        }
        Err(why) => return Err(io(why)),
    };
    let ids = stored.files.iter().map(|file| file.id.clone()).collect();
    let form = form_of(stored.id, &stored.text, &stored.mailbox, ids);
    let mut copy = LocalCopy::of(&form);
    if stored.uncertain {
        copy.waiting = form;
    }
    for StoredFile { id, name } in stored.files {
        let held = earlier
            .join("capture-draft-files")
            .join(format!("{id}.file"));
        let to = place.file_at(&id, &name);
        if held.exists() {
            fs::create_dir_all(to.parent().unwrap_or(&to)).map_err(io)?;
            fs::rename(&held, &to).map_err(io)?;
        }
        copy.sources.insert(id, to);
    }
    if copy.draft != Value::Null {
        place.write(&copy, [])?;
    }
    fs::remove_dir_all(earlier).map_err(io)
}
