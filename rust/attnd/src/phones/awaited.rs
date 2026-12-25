use attn_harness::Error;
use attn_store::PairedSender;

use crate::daemon::Daemon;

/// The connection of a phone through the Home Gateway. None connects yet.
pub enum PhoneConn {}

/// Paired phones and what is pushed to them. None is paired yet.
impl Daemon {
    pub async fn phone_hold_changed(&self) {}

    pub async fn require_paired_sender(&self, _: &str) -> Result<PairedSender, Error> {
        Err(crate::daemon::not_converted("pairing"))
    }
}
