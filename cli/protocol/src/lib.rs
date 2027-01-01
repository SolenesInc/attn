mod checkout;
pub mod display_reason;
#[rustfmt::skip]
mod generated;
#[rustfmt::skip]
pub mod go_values;
mod object;
#[rustfmt::skip]
mod placements;
mod saved_path;
pub mod session_id;
mod wire_types;

pub use checkout::PathPresence;
pub use display_reason::DisplayReason;
pub use generated::*;
pub use placements::*;
pub use saved_path::{SavedPath, tilde_path};

impl HarnessAdapter {
    /// Whether a launch may try the adapter: installed, or still being checked.
    #[must_use]
    pub fn available(&self) -> bool {
        !matches!(self.installation, HarnessInstallation::Missing)
    }
}
