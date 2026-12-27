use std::sync::Arc;

use crate::prelude::*;
use attnd_base::daemon::projections::HoldingArrangements;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::WsClient;

#[methods]
impl Daemon {
    pub async fn holding_arrangements<T>(
        &self,
        client: &Arc<WsClient>,
        work: impl Future<Output = T>,
    ) -> T {
        client.arrangements.lock().held += 1;
        let holding = HoldingArrangements(client);
        let done = work.await;
        drop(holding);
        let missed = {
            let mut known = client.arrangements.lock();
            known.held == 0 && std::mem::take(&mut known.missed)
        };
        if missed {
            self.send_arrangement(client, "").await;
        }
        done
    }
}
