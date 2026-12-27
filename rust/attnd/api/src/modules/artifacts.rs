use std::sync::Arc;

use attn_store::Artifact;
use bytes::Bytes;
use tokio::sync::mpsc;

use attnd_base::modules::artifact_comments::ReceiverSaid;
use attnd_state::daemon::Daemon;

pub struct ArtifactEvents {
    pub d: Arc<Daemon>,
    pub profile: String,
    pub id: String,
    pub page: mpsc::Sender<Bytes>,
    pub receiver: Option<ReceiverSaid>,
}

impl ArtifactEvents {
    pub async fn artifact(&self) -> Option<Artifact> {
        let store = self.d.store.for_profile(&self.profile);
        store.artifact(&self.id).await.ok()
    }
}
