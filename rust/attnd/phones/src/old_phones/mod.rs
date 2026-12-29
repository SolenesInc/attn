//! Retired Home Gateway commands and fields kept only for installed older phones.
//! Do not replicate these patterns or call them from new features.

pub(crate) mod ask_seed_mentions;
pub(crate) mod chat_go_back;

use std::sync::Arc;

use attn_links::homegateway::OLDEST_API_VERSION;
use serde::de::DeserializeOwned;

use attnd_api::daemon::features::FeaturesMethods as _;
use attnd_base::phones::home_gateway_commands::Unread;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::phones::home_gateway::PhoneConn;

pub(crate) fn register(f: &mut Features) {
    ask_seed_mentions::register(f);
    chat_go_back::register(f);
}

pub(crate) fn gateway<const UNTIL_API: i64, M, F>(
    f: &mut Features,
    cmd: &'static str,
    unread: Unread,
    run: impl Fn(Arc<Daemon>, Arc<PhoneConn>, M) -> F + Send + Sync + 'static,
) where
    M: DeserializeOwned + Send + 'static,
    F: Future<Output = Result<(), String>> + Send + 'static,
{
    until::<UNTIL_API>();
    f.gateway(cmd, unread, run);
}

pub(crate) const fn until<const UNTIL_API: i64>() {
    const {
        assert!(
            UNTIL_API >= OLDEST_API_VERSION,
            "old-phone compatibility shim is past OLDEST_API_VERSION; delete it"
        );
    }
}
