use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use attn_modules::catalog::{Effect, Receipt, SearchIndex};
use attn_network::json::Raw;
use attn_network::mcpserver::{Schema, Server};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::Value;

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ToolDefinition {
    pub command: String,
    pub name: String,
    pub title: String,
    pub description: String,
    /// Whether it is a tool of its own, and not only a function of a script.
    pub tool: bool,
    pub signature: String,
    pub effect: Effect,
    /// Whether clients outside attn may run it.
    pub external: bool,
    pub clients_only: bool,
    pub input_schema: Raw,
    /// The type of each argument by its name, which ends with a question mark when it is optional.
    pub args: BTreeMap<String, Value>,
    /// The type of what it answers.
    pub result: Option<Value>,
    pub setting: String,
    pub receipt: Vec<String>,
    pub picture: String,
    /// Whether only the agents of a bot's chats are offered it: its own chat, and for some its routines' chats.
    pub bots_only: bool,
}

/// A command as the agents' tools and scripts run it.
#[derive(Clone)]
pub struct AgentTool {
    pub def: Arc<ToolDefinition>,
    pub effect: Effect,
    pub input: Arc<Schema>,
    pub receipt: Arc<Receipt>,
}

/// Whom a set of commands is offered to.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Audience {
    Agents,
    Clients,
}

/// The commands that the settings now offer.
pub struct OfferedTools {
    pub tools: HashMap<String, AgentTool>,
    pub names: Vec<String>,
    pub search: SearchIndex,
}

#[derive(Default)]
pub struct AgentToolServers {
    /// By the names of the launch tools that a server offers beside the tools of every agent.
    pub servers: Mutex<HashMap<String, Arc<Server>>>,
    pub offered: Mutex<HashMap<(Audience, String), Arc<OfferedTools>>>,
}
