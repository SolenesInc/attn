use std::sync::Arc;

use attn_rt::CancelCtx;
use serde::Serialize;

use super::opt::{Obj, Raw, Record, to_raw};
use super::{McpServerInstance, Options, PINNED, mcp_delivery_is_argv, mcp_servers, optional};

// recordings/mcp/sdk-tool's fake server echoes it as sdkMcpServerManifests.notes.initializeResult.protocolVersion.
const MCP_PROTOCOL_VERSION: &str = "2025-11-25";

pub(super) fn init_mcp_servers(o: &Options) -> Option<Raw> {
    if mcp_delivery_is_argv(o) {
        return None;
    }
    let (process, _) = mcp_servers(o);
    (!process.is_empty()).then(|| to_raw(&process))
}

pub(super) fn init_sdk_mcp_servers(o: &Options) -> Option<Raw> {
    let (_, in_process) = mcp_servers(o);
    let names: Vec<&String> = in_process.iter().map(|(name, _)| name).collect();
    (!names.is_empty()).then(|| to_raw(&names))
}

pub(super) fn init_sdk_mcp_server_configs(o: &Options) -> Option<Raw> {
    let (_, in_process) = mcp_servers(o);
    let mut configs = Record::new();
    for (name, server) in in_process.iter() {
        let entry = Obj::lossy(server.json.as_ref().map_or("{}", |json| json.get()));
        let mut config: Record<Raw> = Record::new();
        for key in ["timeout", "tools"] {
            if let Some(value) = entry.raw(key) {
                config.push(key, value.clone());
            }
        }
        if !config.is_empty() {
            configs.push(name.clone(), config);
        }
    }
    (!configs.is_empty()).then(|| to_raw(&configs))
}

#[derive(Debug, Clone, Serialize)]
pub struct McpServerManifest {
    #[serde(rename = "initializeResult")]
    pub initialize_result: Raw,
    #[serde(rename = "toolsListResult", skip_serializing_if = "Option::is_none")]
    pub tools_list_result: Option<Raw>,
}

pub(super) async fn init_sdk_mcp_server_manifests(o: &Options) -> Option<Raw> {
    let (_, in_process) = mcp_servers(o);
    let mut manifests = Record::new();
    for (name, server) in in_process.iter() {
        let Some(instance) = &server.instance else {
            continue;
        };
        if let Some(manifest) = handshake(instance).await {
            manifests.push(name.clone(), manifest);
        }
    }
    (!manifests.is_empty()).then(|| to_raw(&manifests))
}

async fn handshake(server: &Arc<dyn McpServerInstance>) -> Option<McpServerManifest> {
    #[derive(Serialize)]
    struct ClientInfo {
        name: &'static str,
        version: &'static str,
    }
    #[derive(Serialize)]
    struct Initialize {
        capabilities: Record<Raw>,
        #[serde(rename = "clientInfo")]
        client_info: ClientInfo,
        #[serde(rename = "protocolVersion")]
        protocol_version: &'static str,
    }
    let ctx = CancelCtx::background();
    let hello = to_raw(&Initialize {
        capabilities: Record::new(),
        client_info: ClientInfo {
            name: "claudesdk",
            version: PINNED.sdk,
        },
        protocol_version: MCP_PROTOCOL_VERSION,
    });
    let initialize = mcp_result(
        server
            .answer(ctx.clone(), mcp_request(Some(0), "initialize", Some(hello)))
            .await,
    )?;
    let _ = server
        .answer(
            ctx.clone(),
            mcp_request(None, "notifications/initialized", None),
        )
        .await;
    let mut manifest = McpServerManifest {
        initialize_result: initialize,
        tools_list_result: None,
    };
    let offers_tools = Obj::lossy(manifest.initialize_result.get())
        .get::<Record<Raw>>("capabilities")
        .is_some_and(|capabilities| capabilities.contains("tools"));
    if !offers_tools {
        return Some(manifest);
    }
    let list = mcp_result(
        server
            .answer(ctx, mcp_request(Some(1), "tools/list", None))
            .await,
    );
    manifest.tools_list_result = list
        .filter(|list| Obj::read(list.get()).is_some_and(|page| page.raw("nextCursor").is_none()));
    Some(manifest)
}

fn mcp_request(id: Option<i64>, method: &str, params: Option<Raw>) -> Raw {
    #[derive(Serialize)]
    struct Message<'a> {
        jsonrpc: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<i64>,
        method: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        params: Option<Raw>,
    }
    to_raw(&Message {
        jsonrpc: "2.0",
        id,
        method,
        params,
    })
}

fn mcp_result(response: Result<Option<Raw>, String>) -> Option<Raw> {
    let response = response.ok()??;
    Obj::read(response.get())?.raw("result").cloned()
}

pub(super) fn init_supported_dialog_kinds(o: &Options) -> Option<Raw> {
    optional(&o.supported_dialog_kinds)
}
