use attnd_macros::methods;
use attnd_state::documents::sync_engine::SyncEngine;

#[methods]
impl SyncEngine {
    /// Returns once the program has ended.
    pub async fn gone(&self) {
        self.gone.cancelled().await;
    }
}
