use std::sync::Arc;

use attn_foundation::command::{
    Caller, HandlerError, SettingsGetArgs, SettingsListArgs, SettingsSetArgs, Then,
};
use attn_protocol::{GetSettingsMessage, SetSettingMessage};
use attn_rt::CancelCtx;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.catalog_legacy("settings list", Daemon::run_settings_list);
    f.catalog_legacy("settings get", Daemon::run_settings_get);
    f.catalog_legacy("settings set", Daemon::run_settings_set);
}

fn given(text: String) -> Option<String> {
    Some(text).filter(|text| !text.is_empty())
}

fn query(caller: Caller) -> GetSettingsMessage {
    GetSettingsMessage {
        source_session_id: given(caller.session).map(attn_protocol::SessionID::new),
        profile_id: given(caller.profile).map(attn_protocol::ProfileRef::new),
        ..GetSettingsMessage::new()
    }
}

#[methods]
impl Daemon {
    async fn run_settings_list(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SettingsListArgs,
    ) -> Result<Then, HandlerError> {
        let asked = query(caller);
        Then::answer(&self.settings_list(&asked, args.all).await?)
    }

    async fn run_settings_get(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SettingsGetArgs,
    ) -> Result<Then, HandlerError> {
        let asked = query(caller);
        if args.key.is_empty() {
            return Ok(Then::default());
        }
        Then::answer(&self.settings_entry(&asked, &args.key).await?)
    }

    async fn run_settings_set(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SettingsSetArgs,
    ) -> Result<Then, HandlerError> {
        let asked = SetSettingMessage {
            source_session_id: given(caller.session).map(attn_protocol::SessionID::new),
            profile_id: given(caller.profile).map(attn_protocol::ProfileRef::new),
            key: args.key,
            value: args.value.unwrap_or_default(),
            ..SetSettingMessage::new()
        };
        Then::answer(&self.set_setting(&ctx, asked).await?)
    }
}
