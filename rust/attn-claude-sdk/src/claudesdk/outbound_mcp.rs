use serde::Serialize;

use super::opt::{Null, Obj, Raw, Record, parse, raw};
use super::{
    Effects, Error, McpServerConfig, OutboundRequest, State, argument, takes, zero_argument,
};

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpReadResourceRequest {
    pub server_name: String,
    pub uri: String,
}

impl OutboundRequest for McpReadResourceRequest {
    const SUBTYPE: &'static str = "mcp_read_resource";
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpReconnectRequest {
    pub server_name: String,
}

impl OutboundRequest for McpReconnectRequest {
    const SUBTYPE: &'static str = "mcp_reconnect";
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct McpSetServersRequest {
    pub servers: Record<McpServerConfig>,
}

impl OutboundRequest for McpSetServersRequest {
    const SUBTYPE: &'static str = "mcp_set_servers";
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct McpStatusRequest {}

impl OutboundRequest for McpStatusRequest {
    const SUBTYPE: &'static str = "mcp_status";
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToggleRequest {
    pub server_name: String,
    pub enabled: bool,
}

impl OutboundRequest for McpToggleRequest {
    const SUBTYPE: &'static str = "mcp_toggle";
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetMcpPermissionModeOverrideRequest {
    pub server_name: String,
    pub mode: Null<String>,
}

impl OutboundRequest for SetMcpPermissionModeOverrideRequest {
    const SUBTYPE: &'static str = "set_mcp_permission_mode_override";
}

pub(super) fn call_mcp_server_status(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    takes("mcpServerStatus", args, 0)?;
    s.call(reference.into(), McpStatusRequest {}.into(), to);
    Ok(())
}

pub(super) fn result_mcp_server_status(response: Option<&Raw>) -> Result<Option<Raw>, Error> {
    response
        .and_then(|r| Obj::read(r.get()))
        .map(|answer| answer.raw("mcpServers").cloned())
        .ok_or_else(|| Error::Other("claudesdk: the mcp_status answer is not an object".into()))
}

pub(super) fn call_read_mcp_resource(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    const METHOD: &str = "readMcpResource";
    takes(METHOD, args, 2)?;
    let request = McpReadResourceRequest {
        server_name: zero_argument(METHOD, args, 0)?,
        uri: zero_argument(METHOD, args, 1)?,
    };
    s.call(reference.into(), request.into(), to);
    Ok(())
}

pub(super) fn call_reconnect_mcp_server(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    const METHOD: &str = "reconnectMcpServer";
    takes(METHOD, args, 1)?;
    let server_name = zero_argument(METHOD, args, 0)?;
    s.call(
        reference.into(),
        McpReconnectRequest { server_name }.into(),
        to,
    );
    Ok(())
}

pub(super) fn call_set_mcp_permission_mode_override(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    const METHOD: &str = "setMcpPermissionModeOverride";
    takes(METHOD, args, 2)?;
    let request = SetMcpPermissionModeOverrideRequest {
        server_name: zero_argument(METHOD, args, 0)?,
        mode: argument(METHOD, args, 1)?.unwrap_or_default(),
    };
    s.call(reference.into(), request.into(), to);
    Ok(())
}

pub(super) fn result_set_mcp_permission_mode_override(
    response: Option<&Raw>,
) -> Result<Option<Raw>, Error> {
    match response {
        Some(response) if response.get() != "null" => Ok(Some(response.clone())),
        _ => Ok(raw("{}")),
    }
}

pub(super) fn call_set_mcp_servers(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    const METHOD: &str = "setMcpServers";
    takes(METHOD, args, 1)?;
    let servers: Record<McpServerConfig> = match args.first() {
        Some(servers) => parse(servers.get())
            .map_err(|e| Error::Other(format!("claudesdk: argument 1 of {METHOD}: {e}")))?,
        None => Record::new(),
    };
    for (name, server) in servers.iter() {
        if server.in_process() && !s.d.mcp.sdk_servers.contains(name) {
            s.d.mcp.sdk_servers.push(name.clone());
            s.touch();
        }
    }
    s.call(
        reference.into(),
        McpSetServersRequest { servers }.into(),
        to,
    );
    Ok(())
}

pub(super) fn call_toggle_mcp_server(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    const METHOD: &str = "toggleMcpServer";
    takes(METHOD, args, 2)?;
    let request = McpToggleRequest {
        server_name: zero_argument(METHOD, args, 0)?,
        enabled: zero_argument(METHOD, args, 1)?,
    };
    s.call(reference.into(), request.into(), to);
    Ok(())
}
