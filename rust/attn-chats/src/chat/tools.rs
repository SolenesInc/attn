use std::collections::BTreeMap;

use attn_harness::harness::{AgentTools, expand_env_map, user_env_lookup};
use attn_rt::golang::text::equal_fold;

use super::Chat;

#[derive(Clone, Debug, Default)]
pub struct Tools {
    pub attn: Option<AgentTools>,
    pub launch_map: String,
    pub plugins: Vec<McpServer>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpServer {
    pub name: String,
    pub reach: Reach,
}

/// How an agent reaches a server. What a value takes from the user's environment is in the expanded ones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reach {
    Url {
        url: String,
        headers: BTreeMap<String, String>,
        expanded_headers: BTreeMap<String, String>,
    },
    Command {
        command: String,
        args: Vec<String>,
        env: BTreeMap<String, String>,
        expanded_env: BTreeMap<String, String>,
    },
}

impl Chat {
    pub async fn tools(&self, shows: &str) -> Tools {
        let (host, http) = (self.host(), self.h.def().http_tools);
        let mut tools = Tools::default();
        if http && let Some(attn) = host.chat_tools(&self.id, shows).await {
            let (served, map) = match self.h.def().map_at_launch {
                true => attn.map_at_launch(),
                false => (attn, String::new()),
            };
            (tools.attn, tools.launch_map) = (Some(served), map);
        }
        let mut plugins = host.plugin_mcp_servers();
        if plugins.is_empty() {
            return tools;
        }
        let lookup = user_env_lookup(&**host).await;
        plugins.sort_by(|a, b| a.name.cmp(&b.name));
        for server in plugins {
            if server.name.is_empty() || equal_fold(&server.name, "attn") {
                continue;
            }
            let reach = if !server.url.is_empty() {
                if !http {
                    continue;
                }
                Reach::Url {
                    expanded_headers: expand_env_map(&server.headers, &lookup),
                    url: server.url,
                    headers: server.headers,
                }
            } else if !server.command.is_empty() {
                Reach::Command {
                    expanded_env: expand_env_map(&server.env, &lookup),
                    command: server.command,
                    args: server.args,
                    env: server.env,
                }
            } else {
                continue;
            };
            tools.plugins.push(McpServer {
                name: server.name,
                reach,
            });
        }
        tools
    }
}
