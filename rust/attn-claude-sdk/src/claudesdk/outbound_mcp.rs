use serde::Serialize;
use serde::de::DeserializeOwned;

use super::opt::{Null, Obj, Raw, Record, parse, raw};
use super::{Effects, Error, McpServerConfig, OutboundRequest, State};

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

/// An error counts these methods' arguments from 0, and the ones a method takes are read before another is refused.
fn method_argument<T: DeserializeOwned + Default>(
    method: &str,
    args: &[Raw],
    i: usize,
) -> Result<T, Error> {
    let Some(arg) = args.get(i) else {
        return Ok(T::default());
    };
    parse::<Option<T>>(arg.get())
        .map(Option::unwrap_or_default)
        .map_err(|e| Error::Other(format!("claudesdk: argument {i} of {method}: {e}")))
}

fn no_more_arguments(method: &str, args: &[Raw], count: usize) -> Result<(), Error> {
    if args.len() > count {
        return Err(Error::Other(format!(
            "claudesdk: {method} takes {count} arguments, not {}",
            args.len()
        )));
    }
    Ok(())
}

pub(super) fn call_mcp_server_status(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    no_more_arguments("mcpServerStatus", args, 0)?;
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
    let request = McpReadResourceRequest {
        server_name: method_argument(METHOD, args, 0)?,
        uri: method_argument(METHOD, args, 1)?,
    };
    no_more_arguments(METHOD, args, 2)?;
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
    let server_name = method_argument(METHOD, args, 0)?;
    no_more_arguments(METHOD, args, 1)?;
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
    let request = SetMcpPermissionModeOverrideRequest {
        server_name: method_argument(METHOD, args, 0)?,
        mode: method_argument(METHOD, args, 1)?,
    };
    no_more_arguments(METHOD, args, 2)?;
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
    let servers: Record<McpServerConfig> = method_argument(METHOD, args, 0)?;
    no_more_arguments(METHOD, args, 1)?;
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
    let request = McpToggleRequest {
        server_name: method_argument(METHOD, args, 0)?,
        enabled: method_argument(METHOD, args, 1)?,
    };
    no_more_arguments(METHOD, args, 2)?;
    s.call(reference.into(), request.into(), to);
    Ok(())
}
