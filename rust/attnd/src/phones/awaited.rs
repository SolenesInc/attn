use attn_foundation::command::HandlerError;
use attn_rt::golang::quote;
use attn_store::PairedSender;
use sha2::{Digest, Sha256};

use crate::daemon::Daemon;

/// The connection of a phone through the Home Gateway. None connects yet.
pub enum PhoneConn {}

/// What follows the name of a picture in the name of its copy for phones.
pub const PHONE_PICTURE_SUFFIX: &str = ".phone.jpg";

impl Daemon {
    /// Tells the phones that a chat's draft changed. None is connected yet.
    pub fn phone_draft_changed(&self, _profile: &str, _session: &str) {}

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

/// Which agents a phone hears of, and whether every ask tells it.
pub struct PhonePushRules {
    roles: String,
    pub asks_always: bool,
}

impl PhonePushRules {
    pub fn roles_value(&self) -> String {
        self.roles.clone()
    }
}

impl Daemon {
    /// The profile's rules. No phone is told anything yet and nothing changes them, so they are the ones attn begins with.
    pub async fn phone_push_rules(&self, _: &str) -> PhonePushRules {
        PhonePushRules {
            roles: "all".into(),
            asks_always: true,
        }
    }
}