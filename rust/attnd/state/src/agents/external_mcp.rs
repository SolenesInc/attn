use std::sync::OnceLock;

use attn_network::mcpserver::Server;

#[derive(Default)]
pub struct ExternalServer(pub OnceLock<Server>);
