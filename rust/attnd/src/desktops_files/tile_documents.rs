//! The documents that tiles read and save.

use attn_rt::files::{Fs, outside};
use attn_rt::golang::filepath;

use crate::daemon::{Daemon, canonicalize_for_comparison, normalize_external_root};

const DOCUMENT_OF_NO_PROFILE: &str =
    "attn reads and saves a document only for a profile, and this request names none";

/// Whether the path is below the folder once the links of both are resolved.
fn resolves_under(fs: &Fs, folder: &str, path: &str) -> bool {
    let [folder, path] = [folder, path].map(|path| canonicalize_for_comparison(fs, path));
    let rel = filepath::rel(&folder, &path);
    rel.is_ok_and(|rel| rel != "." && filepath::is_local(&rel))
}

impl Daemon {
    /// Refuses a path in another profile's Notebook, and one in attn's data folder that is not in the profile's own.
    pub async fn allowed_document_write(&self, profile: &str, path: &str) -> Result<(), String> {
        if profile.is_empty() {
            return Err(DOCUMENT_OF_NO_PROFILE.to_owned());
        }
        self.refuse_other_profiles_notebook(profile, path).await?;
        let (root, path) = (self.notebook_root(profile).await.ok(), path.to_owned());
        let allowed = move |fs: &Fs| {
            let Err(outside) = normalize_external_root(fs, &filepath::dir(&path)) else {
                return Ok(());
            };
            match root {
                Some(root) if resolves_under(fs, &root, &path) => Ok(()),
                _ => Err(format!("{path} {outside}")),
            }
        };
        outside(allowed).await
    }
}
