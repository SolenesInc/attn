use std::collections::HashMap;
use std::sync::Arc;

use serde::Deserialize;

use super::Query;
use crate::claudesdk::*;

#[derive(Default)]
pub(super) struct McpInstances(HashMap<String, Arc<dyn McpServerInstance>>);

impl McpInstances {
    pub(super) fn add(&mut self, servers: &Record<McpServerConfig>) {
        for (name, server) in servers.iter() {
            if server.in_process()
                && let Some(instance) = &server.instance
            {
                self.0.insert(name.clone(), instance.clone());
            }
        }
    }
}

// recordings/mcp/set-servers-in-process answers notifications/initialized with it.
const MCP_ACK: &str = r#"{"jsonrpc":"2.0","result":{},"id":0}"#;

impl Query {
    pub(super) fn mcp_message(
        &self,
    ) -> Box<dyn FnOnce(attn_rt::CancelCtx, Raw) -> Answered<Option<Raw>> + Send> {
        let q = self.clone();
        Box::new(move |ctx, input| {
            Box::pin(async move {
                #[derive(Deserialize)]
                struct Addressed {
                    #[serde(rename = "serverName", default)]
                    server_name: String,
                    message: Option<Raw>,
                }
                let addressed: Addressed = parse(input.get()).map_err(|e| e.to_string())?;
                let server = {
                    let shared = q.inner.shared.lock();
                    shared.rest.instances.0.get(&addressed.server_name).cloned()
                };
                let Some(server) = server else {
                    return Err(format!(
                        "SDK MCP server not found: {}",
                        addressed.server_name
                    ));
                };
                let message = addressed.message.unwrap_or_else(null_raw);
                let reply = server.answer(ctx, message).await?;
                Ok(reply.or_else(|| crate::claudesdk::raw(MCP_ACK)))
            })
        })
    }
}
