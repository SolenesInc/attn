use std::sync::Arc;

use attn_protocol::{
    LiveDocCloseMessage, LiveDocOpMessage, LiveDocOpenMessage, LiveDocRefusedMessage,
    LiveDocRevertMessage, LiveDocReviewMessage, LiveDocSnapshotMessage,
};
use attn_rt::golang::filepath;
use attn_rt::receive::From;

use crate::live_doc::Joining;
use crate::live_docs::LEFT_PROFILE;
use crate::prelude::*;
use attnd_base::documents::live_docs::{Holder, Opening};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::WsClient;
use attnd_state::documents::live_doc::{Actor, Borrowed};

const APP_ONLY: &str =
    "opening a document outside the Notebook requires the authenticated attn app client";

#[methods]
impl Daemon {
    pub async fn live_doc_open(self: Arc<Self>, from: From<Self>, msg: LiveDocOpenMessage) {
        let (client, profile_id) = (from.client, from.profile);
        let trusted = client.is_trusted();
        let request_id = msg.request_id.clone();
        if let Err(err) = self.open_live_doc(&client, profile_id, trusted, msg).await {
            let message = LiveDocSnapshotMessage {
                request_id,
                error: Some(err),
                ..LiveDocSnapshotMessage::default()
            };
            self.send_to_client(&client, &message);
        }
    }

    async fn open_live_doc(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        profile_id: String,
        trusted: bool,
        msg: LiveDocOpenMessage,
    ) -> Result<(), String> {
        let host = msg.host.as_deref().unwrap_or_default().trim();
        let path = msg.path.trim();
        if !trusted && (!host.is_empty() || filepath::is_abs(path)) {
            return Err(APP_ONLY.to_owned());
        }
        let backing = self
            .resolve_doc_backing(&profile_id, host, path, "")
            .await?;
        if !trusted && !backing.is_notebook() {
            return Err(APP_ONLY.to_owned());
        }
        if backing.is_notebook() {
            self.ensure_notebook_watcher(backing.local_root()).await;
        }
        let stopping = || "the daemon is stopping".to_owned();
        let opening = Opening {
            client,
            profile_id: &profile_id,
        };
        let acquired = self.acquire_live_doc(&backing, Some(opening), true).await;
        let Some((doc, Holder::Client(client_id))) = acquired else {
            return Err(if opening.is_over() {
                LEFT_PROFILE.to_owned()
            } else {
                stopping()
            });
        };
        let pending = msg.pending_op_id.as_deref().unwrap_or_default().trim();
        let joining = Joining {
            request_id: msg.request_id.unwrap_or_default(),
            profile_id,
            since_rev: msg.since_rev,
            pending_op_id: pending.to_owned(),
        };
        let joined =
            doc.post(move |actor| Box::pin(async move { actor.join(&client_id, joining).await }));
        if joined.await {
            Ok(())
        } else {
            Err(stopping())
        }
    }

    pub async fn live_doc_close(self: Arc<Self>, from: From<Self>, msg: LiveDocCloseMessage) {
        let client = from.client;
        let live = &self.open_documents.live;
        if let Some(doc) = live.member_doc(&client, &msg.doc, &msg.client) {
            self.release_live_doc(&doc, Holder::Client(msg.client))
                .await;
        }
    }

    async fn route_live_doc(
        &self,
        client: &Arc<WsClient>,
        doc: &str,
        client_id: &str,
        op_id: &str,
        work: impl for<'a> FnOnce(&'a mut Actor) -> Borrowed<'a, ()> + Send + 'static,
    ) {
        let is_open = match self.open_documents.live.member_doc(client, doc, client_id) {
            Some(open) => open.post(work).await,
            None => false,
        };
        if !is_open {
            let message = LiveDocRefusedMessage {
                doc: doc.to_owned(),
                client: client_id.to_owned(),
                op_id: Some(op_id.to_owned()),
                error: "this client has not opened the document".to_owned(),
                ..LiveDocRefusedMessage::default()
            };
            self.send_to_client(client, &message);
        }
    }

    pub async fn live_doc_op(self: Arc<Self>, from: From<Self>, msg: LiveDocOpMessage) {
        let client = from.client;
        let LiveDocOpMessage {
            doc,
            client: id,
            op,
            ..
        } = msg;
        let (member, op_id) = (id.clone(), op.id.clone());
        self.route_live_doc(&client, &doc, &id, &op_id, move |actor| {
            Box::pin(async move { actor.receive_op(&member, op).await })
        })
        .await;
    }

    pub async fn live_doc_review(self: Arc<Self>, from: From<Self>, msg: LiveDocReviewMessage) {
        let client = from.client;
        let member = msg.client.clone();
        self.route_live_doc(&client, &msg.doc, &msg.client, "", move |actor| {
            Box::pin(async move { actor.receive_review(&member, msg.edits).await })
        })
        .await;
    }

    pub async fn live_doc_revert(self: Arc<Self>, from: From<Self>, msg: LiveDocRevertMessage) {
        let client = from.client;
        let member = msg.client.clone();
        self.route_live_doc(&client, &msg.doc, &msg.client, "", move |actor| {
            Box::pin(async move { actor.receive_revert(&member, msg.edit).await })
        })
        .await;
    }
}
