use attn_garden::garden::Seeds;

use crate::garden::read::GardenRead;

#[derive(Debug, Clone, Default)]
pub struct ListAsked {
    pub profile: String,
    pub plot: String,
    pub stale: bool,
    pub stale_window_seconds: i64,
    pub waiting: bool,
    pub bed: String,
}

impl GardenRead {
    /// The children of a plot, the oldest first.
    pub fn plot_children(&self, plot: &str) -> Seeds {
        self.plots().children(plot).rev().cloned().collect()
    }
}
