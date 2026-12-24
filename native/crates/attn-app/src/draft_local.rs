use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

const COPY: &str = "draft.json";

/// A draft as it is on this machine until the daemon confirms all of it: the value the composer
/// shows and the one whose sending has no answer yet, the daemon's generation they follow, and the
/// value last saved there.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct LocalCopy {
    pub(crate) base: i64,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "sent_even_if_empty"
    )]
    pub(crate) sent: Option<Value>,
    pub(crate) draft: Value,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub(crate) waiting: Value,
    /// The pasted files still to reach the daemon, whose bytes are beside the draft.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub(crate) uploading: BTreeSet<String>,
    /// The files still to be brought, which stay where they are on this machine.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) sources: BTreeMap<String, PathBuf>,
}

impl LocalCopy {
    pub(crate) fn of(form: &Value) -> LocalCopy {
        LocalCopy {
            draft: form.clone(),
            ..LocalCopy::default()
        }
    }
}

/// An emptied draft was sent as null, which is not the same as none sent.
fn sent_even_if_empty<'de, D: Deserializer<'de>>(sent: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(sent).map(Some)
}

/// Where an app that keeps its data in `data_dir` holds the drafts the daemon has not confirmed.
pub(crate) fn root(data_dir: &Path) -> PathBuf {
    data_dir.join("drafts")
}

/// One draft's folder on this machine.
#[derive(Clone, Debug)]
pub(crate) struct Place(PathBuf);

impl Place {
    pub(crate) fn of(root: &Path, (profile, kind, id): (&str, &str, &str)) -> Option<Place> {
        let names = [profile, kind, id];
        let safe =
            |name: &&str| !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\']);
        (names.iter().all(safe))
            .then(|| Place(names.iter().fold(root.to_owned(), |at, n| at.join(n))))
    }

    /// The places that hold a copy of the profile's drafts of a kind, with each draft's id.
    pub(crate) fn all(root: &Path, profile: &str, kind: &str) -> Vec<(String, Place)> {
        let Ok(entries) = fs::read_dir(root.join(profile).join(kind)) else {
            return Vec::new();
        };
        (entries.flatten())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter_map(|id| Some((id.clone(), Place::of(root, (profile, kind, &id))?)))
            .collect()
    }

    pub(crate) fn bytes_at(&self, id: &str) -> PathBuf {
        self.0.join(format!("{id}.file"))
    }

    /// Where a file brought in under its own name is, which goes with the draft's folder.
    pub(crate) fn file_at(&self, id: &str, name: &str) -> PathBuf {
        self.0.join(id).join(name)
    }

    pub(crate) fn write<'a>(
        &self,
        copy: &LocalCopy,
        uploads: impl IntoIterator<Item = (&'a str, &'a [u8])>,
    ) -> Result<(), String> {
        fs::create_dir_all(&self.0).map_err(|e| format!("{}: {e}", self.0.display()))?;
        for (id, bytes) in uploads {
            let path = self.bytes_at(id);
            if !path.exists() {
                replace(&path, bytes)?;
            }
        }
        let bytes = serde_json::to_vec(copy).map_err(|e| e.to_string())?;
        replace(&self.0.join(COPY), &bytes)
    }

    pub(crate) fn read(&self) -> Option<LocalCopy> {
        let bytes = fs::read(self.0.join(COPY)).ok()?;
        serde_json::from_slice(&bytes)
            .inspect_err(|why| eprintln!("attn-app: {} was not read: {why}", self.0.display()))
            .ok()
    }

    pub(crate) fn remove(&self) {
        if let Err(why) = fs::remove_dir_all(&self.0)
            && why.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("attn-app: {} was not removed: {why}", self.0.display());
        }
    }
}

/// Puts `bytes` at `path` whole or not at all, and leaves when they reach the disk to the system.
/// Measured on btrfs with 4 KB: 0.03 ms, and 22 ms at worst with an fsync on every change.
fn replace(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let coming = path.with_extension("tmp");
    fs::write(&coming, bytes)
        .and_then(|()| fs::rename(&coming, path))
        .map_err(|e| format!("{}: {e}", path.display()))
}
