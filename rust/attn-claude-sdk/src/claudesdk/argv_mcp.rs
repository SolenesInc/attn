use std::sync::Arc;

use attn_rt::{CancelCtx, golang};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::opt::{Obj, Raw, Record, marshal};
use super::{
    Answered, Error, Options, init_mcp_servers, init_plugins, init_settings, json_stringify,
};

/// One entry of Options.mcpServers: its JSON, and the server itself when it runs in this process.
#[derive(Clone, Default)]
pub struct McpServerConfig {
    pub json: Option<Raw>,
    pub instance: Option<Arc<dyn McpServerInstance>>,
}

impl std::fmt::Debug for McpServerConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpServerConfig")
            .field("json", &self.json)
            .field("in_this_process", &self.instance.is_some())
            .finish()
    }
}

pub trait McpServerInstance: Send + Sync {
    fn answer(&self, ctx: CancelCtx, message: Raw) -> Answered<Option<Raw>>;
}

impl Serialize for McpServerConfig {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.json.serialize(s)
    }
}

impl<'de> Deserialize<'de> for McpServerConfig {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(McpServerConfig {
            json: Some(Raw::deserialize(d)?),
            instance: None,
        })
    }
}

impl McpServerConfig {
    pub fn in_process(&self) -> bool {
        self.json
            .as_ref()
            .is_some_and(|json| Obj::lossy(json.get()).text("type") == "sdk")
    }
}

const MCP_DELIVERY_INITIALIZE: &str = "initialize";
const MCP_DELIVERY_ARGV: &str = "argv";

fn mcp_delivery(o: &Options) -> &str {
    o.mcp_servers_delivery
        .as_deref()
        .unwrap_or(MCP_DELIVERY_INITIALIZE)
}

pub(super) fn mcp_delivery_is_argv(o: &Options) -> bool {
    mcp_delivery(o) == MCP_DELIVERY_ARGV
}

/// The servers that are processes, and those in this process.
pub(super) fn mcp_servers(o: &Options) -> (Record<McpServerConfig>, Record<McpServerConfig>) {
    let mut process = Record::new();
    let mut in_process = Record::new();
    for (name, server) in o.mcp_servers.iter().flat_map(|servers| servers.iter()) {
        let kind = if server.in_process() {
            &mut in_process
        } else {
            &mut process
        };
        kind.push(name.clone(), server.clone());
    }
    (process, in_process)
}

pub(super) fn argv_mcp_config(o: &Options) -> Vec<String> {
    if !mcp_delivery_is_argv(o) {
        return Vec::new();
    }
    let (process, _) = mcp_servers(o);
    if process.is_empty() {
        return Vec::new();
    }
    #[derive(Serialize)]
    struct Config {
        #[serde(rename = "mcpServers")]
        mcp_servers: Record<McpServerConfig>,
    }
    let config = marshal(&Config {
        mcp_servers: process,
    });
    vec!["--mcp-config".to_string(), json_stringify(&config)]
}

pub(super) fn argv_strict_mcp_config(o: &Options) -> Vec<String> {
    if o.strict_mcp_config.unwrap_or(false) {
        return vec!["--strict-mcp-config".to_string()];
    }
    Vec::new()
}

pub(super) fn argv_await_initialize(o: &Options) -> Vec<String> {
    if init_mcp_servers(o).is_some() || init_plugins(o).is_some() || init_settings(o).is_some() {
        return vec!["--await-initialize".to_string()];
    }
    Vec::new()
}

pub(super) fn refuse_mcp(o: &Options) -> Result<(), Error> {
    let delivery = mcp_delivery(o);
    if delivery != MCP_DELIVERY_INITIALIZE && delivery != MCP_DELIVERY_ARGV {
        return Err(Error::Option {
            option: "mcpServersDelivery".into(),
            reason: format!("{} is not initialize or argv", golang::quote(delivery)),
        });
    }
    let kinds = o
        .supported_dialog_kinds
        .as_ref()
        .is_some_and(|k| !k.is_empty());
    if kinds && o.on_user_dialog.is_none() {
        return Err(Error::Option {
            option: "supportedDialogKinds".into(),
            reason: "needs onUserDialog to answer the dialogs it declares".into(),
        });
    }
    Ok(())
}
