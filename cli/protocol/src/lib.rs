#[rustfmt::skip]
mod generated;
#[rustfmt::skip]
pub mod go_values;
#[rustfmt::skip]
mod view_parts;
pub use view_parts::{AttnCommand, Runs, ViewParts, attn_command};
pub mod session_id;

pub use generated::*;

impl HarnessAdapter {
    /// Whether a launch may try the adapter: installed, or still being checked.
    #[must_use]
    pub fn available(&self) -> bool {
        self.installation != "missing"
    }
}
