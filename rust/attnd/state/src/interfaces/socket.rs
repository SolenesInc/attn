use std::sync::Arc;

use attn_rt::CancelCtx;
use attn_rt::receive::SocketCaller;
use attn_rt::socket::Conn;

use crate::daemon::Daemon;
use crate::daemon::websocket::WsClient;
use attnd_macros::interface;

#[interface(socket)]
pub trait SocketInterface {
    async fn session_profile_owner(&self, id: &str) -> String;
    async fn socket_caller_of(&self, ctx: &CancelCtx, frame: &[u8]) -> SocketCaller;
    fn is_recovering(&self) -> bool;
    async fn answer_elsewhere(
        &self,
        ctx: &CancelCtx,
        cmd: &str,
        frame: &[u8],
        conn: &mut Conn,
    ) -> bool;
    fn send_command_error(&self, client: &Arc<WsClient>, cmd: &str, error: &str);
    async fn converse_with_plugin(self: Arc<Self>, frame: &[u8], conn: Conn) -> Option<Conn>;
}
