use crate::{CheckoutInspection, SavedPath};

/// Observed filesystem presence of a [`CheckoutInspection`]'s path.
///
/// Direct reads of `exists`/`is_directory` and partial struct-update construction outside
/// `attn-protocol` are rejected at compile time:
///
/// ```compile_fail,E0616
/// use attn_protocol::{CheckoutInspection, PathPresence, SavedPath};
/// let inspection = CheckoutInspection::new(SavedPath::new("/work"), PathPresence::Directory);
/// let _ = inspection.exists;
/// ```
///
/// ```compile_fail,E0616
/// use attn_protocol::{CheckoutInspection, PathPresence, SavedPath};
/// let inspection = CheckoutInspection::new(SavedPath::new("/work"), PathPresence::Directory);
/// let _ = inspection.is_directory;
/// ```
///
/// ```compile_fail,E0451
/// use attn_protocol::{CheckoutInspection, SavedPath};
/// let _ = CheckoutInspection {
///     cwd: SavedPath::new("/work"),
///     ..CheckoutInspection::default()
/// };
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathPresence {
    Missing,
    NotDirectory,
    Directory,
}

impl CheckoutInspection {
    #[must_use]
    pub fn new(cwd: SavedPath, presence: PathPresence) -> Self {
        let (exists, is_directory) = match presence {
            PathPresence::Missing => (false, false),
            PathPresence::NotDirectory => (true, false),
            PathPresence::Directory => (true, true),
        };
        Self {
            cwd,
            exists,
            is_directory,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn presence(&self) -> PathPresence {
        match (self.exists, self.is_directory) {
            (false, _) => PathPresence::Missing,
            (true, false) => PathPresence::NotDirectory,
            (true, true) => PathPresence::Directory,
        }
    }
}
