use std::sync::Arc;

use attn_protocol::SocketCaller as CallerFields;
use attn_rt::receive::{Arrival, Client, Commands, Host, SocketCaller};
use attn_rt::socket::Conn;
use attn_rt::{CancelCtx, KeyedOrder, Lifetime};
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

use super::Daemon;
use super::websocket::WsClient;
use crate::machines::machine_ws;

impl Host for Daemon {
    type Client = WsClient;

    fn commands(&self) -> &Commands<Daemon> {
        &self.features.commands
    }

    fn life(&self) -> &Lifetime {
        &self.life
    }

    fn logf(&self, line: &str) {
        self.log.info(line);
    }

    fn recovering(&self) -> bool {
        self.is_recovering()
    }

    fn serves_whole_machine(&self) -> bool {
        self.enrollment_status().is_outpost()
    }

    fn command_error(&self, client: &Arc<WsClient>, cmd: &str, error: &str) {
        self.send_command_error(client, cmd, error);
    }

    fn hang_up_unannounced(&self, client: &Arc<WsClient>, reason: &str) {
        client.close_send_channel_with_status(CloseCode::Policy, reason);
    }

    fn socket_caller<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        frame: &'a [u8],
    ) -> std::pin::Pin<Box<dyn Future<Output = SocketCaller> + Send + 'a>> {
        Box::pin(self.socket_caller_of(ctx, frame))
    }

    fn session_profile<'a>(
        &'a self,
        session: &'a str,
    ) -> std::pin::Pin<Box<dyn Future<Output = String> + Send + 'a>> {
        Box::pin(self.session_profile_owner(session))
    }

    fn converse<'a>(
        self: &'a Arc<Self>,
        frame: &'a [u8],
        conn: Conn,
    ) -> std::pin::Pin<Box<dyn Future<Output = Option<Conn>> + Send + 'a>> {
        Box::pin(self.clone().converse_with_plugin(frame, conn))
    }

    fn forward_socket<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        cmd: &'a str,
        frame: &'a [u8],
        conn: &'a mut Conn,
    ) -> std::pin::Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
        Box::pin(self.answer_elsewhere(ctx, cmd, frame, conn))
    }
}

impl Daemon {
    /// The session whose terminal sent the frame. Another machine says itself which one of its own it was.
    pub async fn socket_caller_of(&self, ctx: &CancelCtx, frame: &[u8]) -> SocketCaller {
        let (session, profile) = match self.origin_of(ctx) {
            Some(origin) => (origin.caller.clone(), origin.caller_profile.clone()),
            None => {
                let fields: CallerFields = serde_json::from_slice(frame).unwrap_or_default();
                let terminal = fields.caller_id.unwrap_or_default();
                self.terminal_identity(&terminal).await
            }
        };
        SocketCaller {
            session,
            profile,
            ctx: ctx.clone(),
        }
    }
}

impl Client for WsClient {
    fn announced(&self) -> bool {
        self.identity.lock().said_hello
    }

    fn arrival(&self) -> Arrival {
        let (profile, ctx) = self.profile_scope();
        Arrival { profile, ctx }
    }

    fn order(&self) -> &KeyedOrder<String> {
        &self.terminal_order
    }

    fn refusal(&self, cmd: &str, frame: &[u8]) -> Option<String> {
        if !self.machine_link {
            return None;
        }
        machine_ws::refusal(cmd, &serde_json::from_slice(frame).unwrap_or_default())
    }

    fn shows_whole_machine(&self) -> bool {
        self.machine_link
    }
}
