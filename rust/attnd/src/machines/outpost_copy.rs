//! What a home sends to each outpost of the rows that the outpost keeps a copy of.

use std::time::Duration;

use attn_links::bridge::{Conn, Error, MAX_CALL_REQUEST, Route};
use attn_machine::jobs::{BACKOFF_BASE, BACKOFF_CAP};
use attn_protocol::CopyRow;
use attn_rt::{CancelCtx, golang, pausepoint};

use crate::daemon::Daemon;
use crate::pausepoints::OUTBOX_SESSION_READ;

const COPY: &str = "copy";
const RETRY_TIMER: &str = "outpost-copy-retry";
const SESSIONS: &str = "sessions";

fn carries_session(rows: &[CopyRow]) -> bool {
    rows.iter().any(|row| row.table == SESSIONS)
}

impl Daemon {
    /// Sends each change until the bridge or `ctx` ends.
    pub async fn send_outpost_copy(&self, ctx: &CancelCtx, host: &str, conn: &Conn) {
        let mut retry: Option<Duration> = None;
        loop {
            if !self.role.wait_active(ctx).await {
                return;
            }
            let Some(home) = self.role.context() else {
                continue;
            };
            let changed = self.store.home().outbox_changed();
            let sent = self.send_outpost_copy_batch(ctx, Some(&home), host, conn);
            let mut again = None;
            match sent.await {
                Ok(true) => {
                    retry = None;
                    continue;
                }
                Ok(false) => {}
                Err(_) if ctx.err().is_some() => return,
                Err(_) if !self.role.active() => {
                    retry = None;
                    continue;
                }
                Err(err) => {
                    let wait = retry.map_or(BACKOFF_BASE, |last| (last * 2).min(BACKOFF_CAP));
                    retry = Some(wait);
                    let shown = golang::duration_string(wait);
                    self.logf(&format!(
                        "outpost {host} copy: {err}; sending again in {shown}"
                    ));
                    again = Some(self.clock.new_timer(RETRY_TIMER, wait));
                }
            }
            let due = async {
                match &mut again {
                    Some(timer) => {
                        timer.fired().await;
                    }
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = changed => {}
                () = due => {}
                () = conn.done() => return,
                _ = ctx.done() => return,
            }
        }
    }

    /// Whether there was something to send. `home` ends the call as well as `ctx`.
    pub async fn send_outpost_copy_batch(
        &self,
        ctx: &CancelCtx,
        home: Option<&CancelCtx>,
        host: &str,
        conn: &Conn,
    ) -> Result<bool, Error> {
        let failed = |err: attn_store::StoreError| Error::new(err.to_string());
        let store = self.store.home();
        let batch = store
            .outbox_batch(host, MAX_CALL_REQUEST)
            .await
            .map_err(failed)?;
        if batch.ids.is_empty() {
            return Ok(false);
        }
        if carries_session(&batch.rows) {
            pausepoint::at(OUTBOX_SESSION_READ).await;
        }
        let route = Route::new();
        let call = conn.call(ctx, COPY, &batch.rows, &route);
        match home {
            Some(home) => home.wait(call).await??,
            None => call.await?,
        };
        store.ack_outbox(batch.ids).await.map_err(failed)?;
        Ok(true)
    }
}
