use std::sync::Arc;

use attn_harness::Error;
use attn_rt::CancelCtx;

use crate::daemon::Daemon;
use crate::daemon::websocket::{Outbound, WsClient};

impl Daemon {
    /// The harnesses that Go names for a machine where none is installed.
    pub fn send_harness_catalog(&self, client: &Arc<WsClient>) {
        self.send_outbound(
            client,
            Outbound::Text(include_str!("harness_catalog.json").to_string()),
        );
    }
}

/// The models of the harnesses, none of which is connected yet.
impl Daemon {
    pub async fn resolve_tier_model(
        &self,
        _: &CancelCtx,
        _: &str,
        _: &str,
        _: &str,
        explicit: &str,
        fallback: &str,
    ) -> String {
        match explicit.trim() {
            "" => fallback.into(),
            explicit => explicit.into(),
        }
    }

    pub async fn one_shot_model_refused(
        &self,
        _: &CancelCtx,
        _: &str,
        _: &str,
        _: &str,
    ) -> Result<(), Error> {
        Ok(())
    }
}
