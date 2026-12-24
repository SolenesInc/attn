use std::sync::Arc;

use attn_claude_sdk::claudesdk::*;
use attn_rt::CancelCtx;
use serde_json::{Value, json};

use crate::driver::Driver;
use crate::scenario::McpServer;

const MCP_PROTOCOL_VERSION: &str = "2025-06-18";

/// The scenario's fake server answering in this process.
pub struct FakeMcpServer {
    pub d: Arc<Driver>,
    pub name: String,
    pub spec: McpServer,
}

impl McpServerInstance for FakeMcpServer {
    fn answer(&self, _: CancelCtx, message: Raw) -> Answered<Option<Raw>> {
        let (d, name, spec) = (self.d.clone(), self.name.clone(), self.spec.clone());
        Box::pin(async move {
            let request: Value = serde_json::from_str(message.get()).map_err(|e| e.to_string())?;
            let (Some(method), Some(run)) = (request["method"].as_str(), d.current()) else {
                return Ok(answer(&name, &spec, &request));
            };
            let mut taken = None;
            if let Some(label) = spec.wait.get(method) {
                let waiter = run.waiter(label);
                if let Err(error) = run.wait_for(label, &waiter).await {
                    waiter.taken.cancel();
                    return Err(error);
                }
                taken = Some(waiter.taken.clone());
            }
            let reply = answer(&name, &spec, &request);
            run.event(&format!("mcp:{name}/{method}"));
            if let Some(taken) = taken {
                taken.cancel();
            }
            Ok(reply)
        })
    }
}

fn answer(name: &str, spec: &McpServer, request: &Value) -> Option<Raw> {
    let id = request.get("id")?;
    let params = &request["params"];
    let text = |key: &str| params[key].as_str().unwrap_or_default().to_string();
    let raw_value = |raw: &Option<Raw>| {
        raw.as_ref()
            .and_then(|raw| serde_json::from_str::<Value>(raw.get()).ok())
            .unwrap_or_default()
    };
    let refused = |code: i64, message: String| Err(json!({ "code": code, "message": message }));
    let result: Result<Value, Value> = match request["method"].as_str().unwrap_or_default() {
        "initialize" => {
            let mut version = text("protocolVersion");
            if version.is_empty() {
                version = MCP_PROTOCOL_VERSION.to_string();
            }
            let mut capabilities = json!({});
            if !spec.tools.is_empty() {
                capabilities["tools"] = json!({});
            }
            if !spec.resources.is_empty() {
                capabilities["resources"] = json!({});
            }
            Ok(json!({
                "protocolVersion": version,
                "capabilities": capabilities,
                "serverInfo": { "name": name, "version": "0.0.0" },
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => {
            let tools: Vec<Value> = spec
                .tools
                .iter()
                .map(|t| {
                    let mut tool =
                        json!({ "name": t.name, "inputSchema": raw_value(&t.input_schema) });
                    if !t.description.is_empty() {
                        tool["description"] = json!(t.description);
                    }
                    tool
                })
                .collect();
            Ok(json!({ "tools": tools }))
        }
        "tools/call" => match spec.tools.iter().find(|t| t.name == text("name")) {
            Some(tool) => Ok(raw_value(&tool.result)),
            None => refused(
                -32602,
                format!("the fake MCP server {name} has no tool {:?}", text("name")),
            ),
        },
        "resources/list" => {
            let resources: Vec<Value> = spec
                .resources
                .iter()
                .map(|r| {
                    let mut resource = json!({ "uri": r.uri, "name": r.name });
                    if !r.mime_type.is_empty() {
                        resource["mimeType"] = json!(r.mime_type);
                    }
                    resource
                })
                .collect();
            Ok(json!({ "resources": resources }))
        }
        "resources/templates/list" => Ok(json!({ "resourceTemplates": [] })),
        "resources/read" => match spec.resources.iter().find(|r| r.uri == text("uri")) {
            Some(r) => Ok(
                json!({ "contents": [{ "uri": r.uri, "mimeType": r.mime_type, "text": r.text }] }),
            ),
            None => refused(
                -32602,
                format!(
                    "the fake MCP server {name} has no resource {:?}",
                    text("uri")
                ),
            ),
        },
        method => refused(
            -32601,
            format!("the fake MCP server {name} does not serve {method}"),
        ),
    };
    let mut reply: Record<Raw> = Record::new();
    reply.push("jsonrpc", to_raw("2.0"));
    reply.push("id", to_raw(id));
    match result {
        Ok(result) => reply.push("result", to_raw(&result)),
        Err(error) => reply.push("error", to_raw(&error)),
    }
    Some(to_raw(&reply))
}
