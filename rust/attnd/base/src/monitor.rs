pub mod activity;
pub mod activity_settings;
pub mod attention;
pub mod calls;
pub mod headless;
pub mod home;
pub mod index;
pub mod presence;
pub mod saver;
pub mod starts;
pub mod title;
pub mod trace;

use std::collections::HashMap;
use std::sync::Arc;

use crate::garden::parties::ViewLiveness;
use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::monitor::Monitors;

#[methods]
impl Monitors {
    pub fn live_views(&self) -> HashMap<String, ViewLiveness> {
        self.index.live_views()
    }

    pub fn each(&self) -> Vec<Arc<attn_session_monitor::Monitor>> {
        let monitors = self.index.each().into_iter();
        monitors.map(|(_, monitor)| monitor).collect()
    }
}
