use std::future::Future;

use attn_foundation::command::HandlerError;
use attn_protocol::DelegationOperation;

use crate::prelude::*;
use attnd_base::delegation::delegation_operation::{WaitEnded, settled};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Reads the operation again after each change until `until` accepts it.
    async fn watch_delegation<F>(
        &self,
        gone: impl Future<Output = ()>,
        read: impl Fn() -> F,
        until: impl Fn(&DelegationOperation) -> bool,
    ) -> Result<DelegationOperation, WaitEnded>
    where
        F: Future<Output = Result<DelegationOperation, HandlerError>>,
    {
        tokio::pin!(gone);
        loop {
            let changed = self.delegation_changes().changed();
            let operation = read().await?;
            let telling = &self.delegation.operations.telling;
            let telling = telling.lock().contains(&operation.operation_id);
            if !telling && until(&operation) {
                return Ok(operation);
            }
            tokio::select! {
                biased;
                () = self.life.done().cancelled() => return Err(attnd_state::daemon::STOPPING.into()),
                () = changed => {}
                () = &mut gone => return Err(WaitEnded::CallerGone),
            }
        }
    }

    pub async fn await_delegation_settled(
        &self,
        profile: &str,
        id: &str,
        gone: impl Future<Output = ()>,
    ) -> Result<DelegationOperation, WaitEnded> {
        let read = || self.delegation_operation(profile, id);
        self.watch_delegation(gone, read, settled).await
    }
}
