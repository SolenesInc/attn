use std::sync::Arc;

use attn_foundation::protocol::{FRAME_PART, HOME_GATEWAY_PARTS_API};
use attn_network::cloudlink::{MAX_MESSAGE_BYTES, SendError};
use serde::Serialize;

use crate::phones::home_gateway_commands::frame_of;
use attnd_macros::methods;
use attnd_state::phones::home_gateway::{HomeGatewayConns, PhoneConn};
use attnd_state::terminals::pty_size_owner::ClientId;

#[methods]
impl HomeGatewayConns {
    pub fn with_id(&self, id: ClientId) -> Option<Arc<PhoneConn>> {
        self.0.lock().iter().find(|conn| conn.id == id).cloned()
    }
}

#[methods]
impl PhoneConn {
    pub fn api(&self) -> i64 {
        self.api.get().copied().unwrap_or_default()
    }

    pub async fn send(&self, message: &impl Serialize) -> Result<(), String> {
        self.send_frame(&frame_of(message)?).await
    }

    pub async fn send_frame(&self, message: &[u8]) -> Result<(), String> {
        let _sending = self.sending.lock().await;
        self.send_parts(message).await
    }

    async fn send_parts(&self, message: &[u8]) -> Result<(), String> {
        let failed = |err: SendError| err.to_string();
        if message.len() <= MAX_MESSAGE_BYTES || self.api() < HOME_GATEWAY_PARTS_API {
            return self.stream.send(message).await.map_err(failed);
        }
        let mut parts = message.chunks(MAX_MESSAGE_BYTES - 2).peekable();
        while let Some(part) = parts.next() {
            let last = u8::from(parts.peek().is_none());
            let part = [&[FRAME_PART, last], part].concat();
            self.stream.send(&part).await.map_err(failed)?;
        }
        Ok(())
    }
}
