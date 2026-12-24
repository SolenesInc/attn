mod assistant_window;
mod discovery;
mod events;
mod follower;
mod lines;
mod parser;
mod slice;
mod usage;
mod usage_sources;
mod version;

pub use assistant_window::*;
pub use discovery::*;
pub use events::*;
pub use follower::*;
pub use parser::*;
pub use slice::*;
pub use usage::*;
pub use usage_sources::*;
pub use version::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    #[default]
    None,
    Claude,
    Codex,
}

impl Format {
    pub fn supports_usage(self) -> bool {
        self != Format::None
    }
}
