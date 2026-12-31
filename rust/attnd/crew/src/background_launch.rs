use std::sync::Arc;

use attn_protocol::{CrewStartResult, SessionID};
use attn_store::StoreError;

use crate::prelude::*;
use attnd_base::daemon::ephemeral_fact::EphemeralFact;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::WsClient;

#[methods]
impl Daemon {
    /// What a start names as the one that asked for it: the session's label, or `otherwise`.
    pub async fn launch_requester(&self, session: &str, otherwise: &str) -> String {
        let label = self
            .store
            .across_profiles("look up requester session label by id")
            .session(session)
            .await
            .map(|asker| asker.label);
        label
            .filter(|label| !label.is_empty())
            .unwrap_or_else(|| otherwise.into())
    }

    pub(super) async fn show_crew_start(
        self: &Arc<Self>,
        started: &CrewStartResult,
        client: &Arc<WsClient>,
        request_id: &str,
    ) -> Result<(), StoreError> {
        let store = self.client_store(client);
        let (profile, _, _) = store
            .show_session(started.session_id.as_str(), None)
            .await?;
        let changed = client.selected_profile() != profile.id.as_str();
        self.select_profile(client, profile.id.to_string()).await;
        self.send_arrangement(client, request_id).await;
        if changed {
            self.send_profile_snapshots(client).await;
        }
        self.publish_arrangement_changed(profile.id.as_str()).await;
        Ok(())
    }

    /// Tells the user that a session of a member or of an automation started where they may not look. `kind` is automation or
    /// crew.
    pub async fn announce_background_launch(
        &self,
        kind: &str,
        item: &str,
        session: &SessionID,
        requested_by: &str,
    ) {
        let Ok(Some(placement)) = self
            .store
            .across_profiles("look up session placement for background launch notice")
            .session_placement(session.as_str())
            .await
        else {
            return;
        };
        let item = match self
            .store
            .for_profile(placement.profile_id.as_str())
            .launch_desktop_item(kind, item)
            .await
        {
            Ok(item) => item,
            Err(err) => return self.logf(&format!("background launch {session}: {err}")),
        };
        let desktop_id = placement.desktop_id;
        let desktop_label = match self.store.launch_desktop_label(&desktop_id).await {
            Ok(label) => label,
            Err(err) => return self.logf(&format!("background launch placement {session}: {err}")),
        };
        self.publish_ephemeral(EphemeralFact::SessionBackgroundLaunch {
            desktop_id,
            desktop_label,
            kind: attn_protocol::LaunchDesktopKind::from_wire(kind),
            name: item.name,
            profile_id: placement.profile_id.into_inner(),
            requested_by: requested_by.into(),
            session_id: session.clone(),
        })
        .await;
    }
}
