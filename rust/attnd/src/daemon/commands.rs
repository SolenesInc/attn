use std::sync::Arc;

use attn_protocol::SocketCaller as CallerFields;
use attn_rt::receive::{Arrival, Client, Commands, Host, SocketCaller};
use attn_rt::socket::Conn;
use attn_rt::{KeyedOrder, Lifetime};
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

use super::Daemon;
use super::websocket::WsClient;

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
        frame: &'a [u8],
    ) -> std::pin::Pin<Box<dyn Future<Output = SocketCaller> + Send + 'a>> {
        Box::pin(async move {
            let fields: CallerFields = serde_json::from_slice(frame).unwrap_or_default();
            let session = fields
                .caller_id
                .and_then(|terminal| self.terminals.showing(terminal.trim()))
                .unwrap_or_default();
            let profile = self.session_profile_owner(&session).await;
            SocketCaller { session, profile }
        })
    }

    fn session_profile<'a>(
        &'a self,
        session: &'a str,
    ) -> std::pin::Pin<Box<dyn Future<Output = String> + Send + 'a>> {
        Box::pin(self.session_profile_owner(session))
    }

    fn forward_socket<'a>(
        &'a self,
        cmd: &'a str,
        frame: &'a [u8],
        conn: &'a mut Conn,
    ) -> std::pin::Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
        Box::pin(self.forward_to_home(cmd, frame, conn))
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
}
