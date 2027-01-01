use std::sync::Arc;

use attn_protocol::DesktopResetHomeMessage;
use attn_rt::receive::From;

use crate::prelude::*;
use attnd_api::profile_action;
use attnd_base::daemon::profile_action::ProfileActionOutcome;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    profile_action!(
        f,
        Daemon::desktop_reset_home,
        Served,
        |d, profile, m: DesktopResetHomeMessage| {
            d.require_client_profile(profile, &m.profile_id)
        }
    );
}

#[methods]
impl Daemon {
    async fn desktop_reset_home(self: Arc<Self>, from: From<Self>, m: DesktopResetHomeMessage) {
        let client = &from.client;
        self.run_profile_action(client, &m.cmd, &m.request_id, async {
            let profile_id = client.selected_profile();
            let store = self.store.for_profile(&profile_id);
            Ok(ProfileActionOutcome {
                desktops: store.reset_home_desktop().await?,
                arranges: true,
                publish: self.publishing_arrangement(&profile_id, Vec::new()),
                ..ProfileActionOutcome::default()
            })
        })
        .await;
    }
}
