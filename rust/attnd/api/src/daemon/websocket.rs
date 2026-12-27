use std::sync::Arc;

use attn_network::answers::{HttpBody, answer};
use hyper::body::Incoming;
use hyper::header::{
    CONNECTION, HOST, HeaderValue, ORIGIN, SEC_WEBSOCKET_ACCEPT, SEC_WEBSOCKET_KEY, UPGRADE,
};
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde::Serialize;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};

use crate::prelude::*;
use attnd_base::daemon::websocket::{Socket, header_of, origin_allowed};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::{Outbound, WsClient};

#[methods]
impl Daemon {
    /// Takes the request for a WebSocket. The second is the socket once the answer is on the wire.
    pub fn accept_websocket(
        &self,
        request: &mut Request<Incoming>,
        limits: WebSocketConfig,
    ) -> Result<
        (
            Response<HttpBody>,
            impl Future<Output = Option<Socket>> + Send + 'static,
        ),
        Response<HttpBody>,
    > {
        let Some(key) = header_of(request, SEC_WEBSOCKET_KEY) else {
            return Err(answer(
                StatusCode::UPGRADE_REQUIRED,
                "WebSocket protocol violation: Connection header does not contain Upgrade\n",
            ));
        };
        let host = header_of(request, HOST).unwrap_or_default();
        let origin = header_of(request, ORIGIN);
        if !origin_allowed(origin.as_deref(), &host) {
            self.logf(&format!("WebSocket accept error: request Origin {origin:?} is not authorized for Host {host:?}"));
            return Err(answer(
                StatusCode::FORBIDDEN,
                "request Origin is not authorized\n",
            ));
        }
        let mut response = answer(StatusCode::SWITCHING_PROTOCOLS, "");
        let headers = response.headers_mut();
        headers.insert(CONNECTION, HeaderValue::from_static("Upgrade"));
        headers.insert(UPGRADE, HeaderValue::from_static("websocket"));
        if let Ok(accept) = HeaderValue::from_str(&derive_accept_key(key.as_bytes())) {
            headers.insert(SEC_WEBSOCKET_ACCEPT, accept);
        }
        let upgrading = hyper::upgrade::on(request);
        let accepted = async move {
            let upgraded = TokioIo::new(upgrading.await.ok()?);
            Some(WebSocketStream::from_raw_socket(upgraded, Role::Server, Some(limits)).await)
        };
        Ok((response, accepted))
    }

    pub fn send_to_client(&self, client: &Arc<WsClient>, message: &impl Serialize) -> bool {
        match serde_json::to_string(message) {
            Ok(text) => self.send_outbound(client, Outbound::Text(text)),
            Err(err) => {
                self.logf(&format!("encoding a message for the app: {err}"));
                false
            }
        }
    }
}
