use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_garden::garden::Seed;
use attn_protocol::{ProfileID, Session};
use attn_store::{PairedSender, PhonePushBell};

use attnd_base::desktops_files::file_copies::LinkedFile;
use attnd_base::garden::error::Result as GardenResult;
use attnd_base::phones::module_facts::HarnessNames;
use attnd_base::phones::phone_push_rules::PhonePushRules;
use attnd_macros::interface;
use attnd_state::daemon::Daemon;
use attnd_state::phones::home_gateway::PhoneConn;

#[interface(phones)]
pub trait PhonesInterface {
    async fn cloud_link_profile_removed(&self, profile: &str);
    fn phone_surface_changed(&self, surface: &str);
    fn phone_draft_changed(&self, profile: &str, session: &str);
    fn phone_hold_changed(&self);
    async fn require_paired_sender(&self, token: &str) -> Result<PairedSender, HandlerError>;
    async fn sender_profile(
        &self,
        sender: &PairedSender,
        requested: &attn_protocol::ProfileRef,
    ) -> Result<ProfileID, HandlerError>;
    async fn any_open_seed_wait(&self) -> bool;
    fn card_module_changed(&self, module: &str);
    fn every_card_module_changed(&self);
    async fn home_gateway_profile_seed(&self, conn: &PhoneConn, id: &str) -> GardenResult<Seed>;
    fn surface_shows_file(
        &self,
        profile: &str,
        id: &str,
        target: &str,
    ) -> Result<LinkedFile, HandlerError>;
    async fn module_shows_file(
        self: &Arc<Self>,
        profile: &str,
        module: &str,
        data: &str,
        target: &str,
    ) -> Result<LinkedFile, HandlerError>;
    async fn phone_terminal_error(&self, conn: &PhoneConn, id: &str, message: &str);
    fn harness_names(&self) -> HarnessNames;
    async fn set_session_push_bell(
        self: &Arc<Self>,
        profile: &str,
        bell: PhonePushBell,
    ) -> Result<(), String>;
    async fn clear_session_push_bell(
        self: &Arc<Self>,
        profile: &str,
        phone: &str,
        session: &str,
    ) -> Result<bool, String>;
    async fn show_push_bells(&self, sessions: &mut [Session]);
    async fn phone_push_rules(&self, profile: &str) -> PhonePushRules;
}
