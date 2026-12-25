use attn_foundation::command::HandlerError;
use attn_rt::golang::quote;
use attn_store::PairedSender;
use sha2::{Digest, Sha256};

use crate::daemon::Daemon;

/// What follows the name of a picture in the name of its copy for phones.
pub const PHONE_PICTURE_SUFFIX: &str = ".phone.jpg";

impl Daemon {
    /// Cuts the phones that were paired with a profile that is gone.
    pub async fn cloud_link_profile_removed(&self, profile: &str) {
        if let Some(link) = self.cloud_link() {
            link.profile_removed(profile).await;
        }
    }

    /// Sends the cards that show the module to the phones again. No phone shows a card yet.
    pub fn card_module_changed(&self, _module: &str) {}

    /// Sends every card of a module to the phones again. No phone shows a card yet.
    pub fn every_card_module_changed(&self) {}

    /// Sends an open surface to the phones that hold it open.
    pub fn phone_surface_changed(&self, surface: &str) {
        self.phones.conns.surface_changed(surface);
    }

    /// Tells the phones that a chat's draft changed.
    pub fn phone_draft_changed(&self, profile: &str, session: &str) {
        self.phones.conns.draft_changed(profile, session);
    }

    /// The sender that the token was given to.
    pub async fn require_paired_sender(&self, token: &str) -> Result<PairedSender, HandlerError> {
        let token = token.trim();
        if token.is_empty() {
            return Err("sending as the user needs a paired sender's token; pair this program once with attn send pair --name <name>, which the user allows in the attn app".into());
        }
        let digest = Sha256::digest(token.as_bytes());
        let hash: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        let sender = self.store.use_paired_sender(&hash, self.clock.wall());
        sender.await?.ok_or_else(|| {
            "the sender token matches no paired sender; it was unpaired or never allowed. Pair again with attn send pair --name <name>".into()
        })
    }

    /// The profile that the sender is paired with. It sends to no other.
    pub async fn sender_profile(
        &self,
        sender: &PairedSender,
        requested: &str,
    ) -> Result<String, HandlerError> {
        let own = &sender.profile_id;
        if requested.is_empty() || requested == own {
            return Ok(own.clone());
        }
        let name = quote(&sender.sender.name);
        let (own, asked) = (
            self.profile_label(own).await,
            self.profile_label(requested).await,
        );
        Err(format!("sender {name} is paired with profile {own} and cannot send to profile {asked}; pair it again from the app with profile {asked} selected").into())
    }

    async fn profile_label(&self, id: &str) -> String {
        let live = self.store.live_profile(id).await;
        live.map_or(id.into(), |profile| {
            format!("{} ({})", quote(&profile.name), profile.id)
        })
    }
}
