use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use attn_rt::random;
use parking_lot::Mutex;
use tokio::sync::oneshot;

use crate::daemon::websocket::WsClient;

/// Questions of the daemon to one app, each answered by that app, by its leaving or by the end of the wait.
pub struct AppRequests<R> {
    pending: Mutex<HashMap<String, Pending<R>>>,
}

pub struct Pending<R> {
    client: u64,
    reply: oneshot::Sender<R>,
}

pub struct Asked<'a, R> {
    requests: &'a AppRequests<R>,
    request_id: &'a str,
}

impl<R> Drop for Asked<'_, R> {
    fn drop(&mut self) {
        self.requests.pending.lock().remove(self.request_id);
    }
}

impl<R> Default for AppRequests<R> {
    fn default() -> Self {
        Self {
            pending: Mutex::default(),
        }
    }
}

impl<R> AppRequests<R> {
    #[expect(
        clippy::disallowed_methods,
        reason = "it limits an answer over a socket"
    )]
    pub async fn ask(
        &self,
        client: &Arc<WsClient>,
        timeout: Duration,
        send: impl FnOnce(&str) -> bool,
        unavailable: R,
        timed_out: R,
    ) -> R {
        let request_id = format!("app-{}", random::hex(16));
        let (reply, answered) = oneshot::channel();
        let client = client.id;
        let pending = Pending { client, reply };
        self.pending.lock().insert(request_id.clone(), pending);
        let _asked = Asked {
            requests: self,
            request_id: &request_id,
        };
        if !send(&request_id) {
            return unavailable;
        }
        match tokio::time::timeout(timeout, answered).await {
            Ok(Ok(reply)) => reply,
            _ => timed_out,
        }
    }

    pub fn answer(&self, client: &WsClient, request_id: &str, reply: R) {
        let mut pending = self.pending.lock();
        if pending
            .get(request_id)
            .is_some_and(|asked| asked.client == client.id)
            && let Some(asked) = pending.remove(request_id)
        {
            let _ = asked.reply.send(reply);
        }
    }

    pub fn fail_for(&self, client: &WsClient, disconnected: impl Fn() -> R) {
        let mut pending = self.pending.lock();
        for (_, asked) in pending.extract_if(|_, asked| asked.client == client.id) {
            let _ = asked.reply.send(disconnected());
        }
    }
}
