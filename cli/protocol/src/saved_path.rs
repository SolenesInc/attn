use std::fmt;

use serde::{Deserialize, Serialize};

/// A filesystem path whose owning machine has not been verified on this host.
///
/// Does not coerce to `&str` or `&Path` and exposes no `.trim() -> &str`:
///
/// ```compile_fail,E0308
/// use attn_protocol::SavedPath;
/// let path = SavedPath::new("/work");
/// let _: &str = &path;
/// ```
///
/// ```compile_fail,E0277
/// use std::path::Path;
/// use attn_protocol::SavedPath;
/// fn needs_path(_: impl AsRef<Path>) {}
/// needs_path(SavedPath::new("/work"));
/// ```
///
/// ```compile_fail,E0599
/// use attn_protocol::SavedPath;
/// let path = SavedPath::new("/work");
/// let _ = path.trim();
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SavedPath(String);

impl SavedPath {
    #[must_use]
    pub fn new(path: impl Into<String>) -> Self {
        Self(path.into())
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    #[must_use]
    pub fn trimmed(&self) -> Self {
        Self(self.0.trim().to_string())
    }

    #[must_use]
    pub fn as_unverified_str(&self) -> &str {
        &self.0
    }

    #[must_use]
    pub fn into_unverified_string(self) -> String {
        self.0
    }

    /// Whether the path is `folder` or under it. A leading `~` in `folder` is anybody's home folder, and an empty one
    /// holds every path.
    #[must_use]
    pub fn is_within(&self, folder: &str) -> bool {
        let folder = folder.trim_end_matches('/');
        let holds = |path: &str| {
            path.strip_prefix(folder)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        folder.is_empty() || holds(&self.0) || holds(&tilde_path(&self.0))
    }
}

/// The path with a `~` in place of the home folder it starts with, whoever has it.
#[must_use]
pub fn tilde_path(path: &str) -> String {
    for home in ["/Users/", "/home/"] {
        if let Some(rest) = path.strip_prefix(home) {
            let user_end = rest.find('/').unwrap_or(rest.len());
            if user_end > 0 {
                return format!("~{}", &rest[user_end..]);
            }
        }
    }
    path.to_owned()
}

impl From<String> for SavedPath {
    fn from(path: String) -> Self {
        Self(path)
    }
}

impl From<&str> for SavedPath {
    fn from(path: &str) -> Self {
        Self(path.to_string())
    }
}

impl fmt::Display for SavedPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
