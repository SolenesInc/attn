use std::sync::Arc;
use std::sync::atomic::Ordering;

use attn_links::bridge::CourierHold;
use attn_rt::CancelCtx;

use attnd_macros::methods;
use attnd_state::agents::chat_watch::{ChatWatches, Held};

pub const LEFT_PROFILE: &str = "the chat is not in the selected profile";

pub enum Holding {
    ViewerGone(Held),
    OutsideProfile(Held),
    Replacing(Vec<Held>),
}

#[methods]
impl ChatWatches {
    /// Tells under one lock whether the viewer has gone or left the profile, so that neither can happen in between.
    fn hold(&self, id: &str, held: Held, profile_ctx: &CancelCtx) -> Holding {
        let mut couriers = self.0.lock();
        let Some(couriers) = couriers.as_mut() else {
            return Holding::ViewerGone(held);
        };
        if profile_ctx.err().is_some() {
            return Holding::OutsideProfile(held);
        }
        let over = couriers.extract_if(|_, held| held.ended.load(Ordering::Acquire));
        let mut replaced: Vec<Held> = over.map(|(_, held)| held).collect();
        replaced.extend(couriers.insert(id.into(), held));
        Holding::Replacing(replaced)
    }

    fn route(&self, id: &str) -> Option<Arc<dyn CourierHold>> {
        let couriers = self.0.lock();
        Some(couriers.as_ref()?.get(id)?.route.clone())
    }

    fn take(&self, id: &str) -> Option<Held> {
        self.0.lock().as_mut()?.remove(id)
    }

    pub fn leave(&self) {
        let couriers = self.0.lock().take();
        for held in couriers.into_iter().flatten() {
            held.1.route.leave();
        }
    }
}

/// Why no courier was opened, and whether that is because its machine is away.
pub struct NotCarried {
    pub reason: String,
    pub away: bool,
}

pub fn order(courier: &str) -> String {
    format!("courier/{courier}")
}
