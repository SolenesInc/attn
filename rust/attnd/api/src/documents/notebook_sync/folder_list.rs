use std::sync::Arc;

use attn_links::bridge::{Conn, RECONNECT_INTERVAL, REFUSED_RETRY_INTERVAL, Route};
use attn_protocol::{NotebookFoldersMessage, NotebookSyncFolder};
use attn_rt::CancelCtx;

use crate::prelude::*;
use attnd_base::daemon::route::BRIDGE_CALL;
use attnd_base::documents::notebook_sync::folder_list::{RETRY_TIMER, tells_the_same, wire};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Tells the outpost which folders the Notebook syncs. `told` runs once it knows.
    pub async fn push_notebook_folders(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        conn: &Conn,
        told: impl Fn() + Send,
    ) {
        let sync = self.notebook_sync();
        let mut sent: Option<Vec<NotebookSyncFolder>> = None;
        let (mut failed, mut backoff) = (false, RECONNECT_INTERVAL);
        while self.role.wait_active(ctx).await {
            let mut changed = sync.folders_changed.subscribe();
            let folders = sync.known.lock().folders.as_deref().map(wire);
            let mut retry = None;
            let news = folders.filter(|now| {
                failed || !sent.as_ref().is_some_and(|sent| tells_the_same(sent, now))
            });
            if let Some(folders) = news {
                let message = NotebookFoldersMessage {
                    folders: folders.clone(),
                    ..NotebookFoldersMessage::default()
                };
                match conn.call(ctx, BRIDGE_CALL, &message, &Route::new()).await {
                    Ok(_) => {
                        self.set_notebook_folders_rejection(ctx, conn, "").await;
                        let peer = conn.peer().daemon_id.clone();
                        sync.known.lock().taken.insert(peer, folders.clone());
                        sync.changed.send_replace(());
                        if sent.replace(folders).is_none() {
                            told();
                        }
                        (failed, backoff) = (false, RECONNECT_INTERVAL);
                    }
                    Err(_) if ctx.err().is_some() => return,
                    Err(err) => {
                        self.logf(&format!("Notebook folders for {}: {err}", conn.peer().name));
                        if let Some(rejected) = err.call_rejected() {
                            self.set_notebook_folders_rejection(
                                ctx,
                                conn,
                                &rejected.reason.to_string(),
                            )
                            .await;
                        }
                        failed = true;
                        retry = Some(self.clock.new_timer(RETRY_TIMER, backoff));
                        backoff = (backoff * 2).min(REFUSED_RETRY_INTERVAL);
                    }
                }
            }
            let retried = async {
                match &mut retry {
                    Some(retry) => _ = retry.fired().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                _ = changed.changed() => {}
                () = retried => {}
                _ = ctx.done() => return,
            }
        }
    }
}
