use std::sync::Arc;

use attn_rt::CancelCtx;
use serde::Deserialize;
use serde::Serialize;

use crate::claudesdk::opt::zero;
use crate::claudesdk::*;

#[derive(Default)]
pub struct CreateSdkMcpServerOptions {
    pub name: String,
    pub version: Option<String>,
    pub instructions: Option<String>,
    pub tools: Vec<SdkMcpToolDefinition>,
    pub always_load: Option<bool>,
    pub timeout: Option<Float>,
}

/// A tool's result is its JSON; an error is the text the result carries.
pub type ToolHandler = Arc<dyn Fn(CancelCtx, Option<Raw>) -> Answered<Option<Raw>> + Send + Sync>;

pub struct SdkMcpToolDefinition {
    pub name: String,
    pub description: String,
    pub input_schema: Raw,
    pub annotations: Option<Raw>,
    pub meta: Record<Raw>,
    pub handler: ToolHandler,
}

pub fn tool(
    name: &str,
    description: &str,
    input_schema: Raw,
    handler: ToolHandler,
) -> SdkMcpToolDefinition {
    SdkMcpToolDefinition {
        name: name.to_string(),
        description: description.to_string(),
        input_schema,
        annotations: None,
        meta: Record::new(),
        handler,
    }
}

pub fn create_sdk_mcp_server(o: CreateSdkMcpServerOptions) -> McpServerConfig {
    let mut entry: Record<Raw> = Record::new();
    entry.push("type", to_raw("sdk"));
    entry.push("name", to_raw(&o.name));
    if let Some(timeout) = &o.timeout {
        entry.push("timeout", to_raw(timeout));
    }
    McpServerConfig {
        json: Some(to_raw(&entry)),
        instance: Some(Arc::new(SdkMcpServer(Arc::new(o)))),
    }
}

const JSON_SCHEMA_DRAFT_07: &str = "http://json-schema.org/draft-07/schema#";

struct SdkMcpServer(Arc<CreateSdkMcpServerOptions>);

#[derive(Default, Deserialize)]
#[serde(default)]
struct SdkMcpMessage {
    #[serde(deserialize_with = "present_raw")]
    id: Option<Raw>,
    #[serde(deserialize_with = "zero")]
    method: String,
    params: Option<Raw>,
}

impl McpServerInstance for SdkMcpServer {
    fn answer(&self, ctx: CancelCtx, message: Raw) -> Answered<Option<Raw>> {
        let options = self.0.clone();
        Box::pin(async move {
            let m = parse::<Option<SdkMcpMessage>>(message.get())
                .map_err(|e| e.to_string())?
                .unwrap_or_default();
            let Some(id) = m.id else {
                return Ok(None);
            };
            let params = m.params.as_ref().map_or("null", |p| p.get());
            let result = match m.method.as_str() {
                "initialize" => initialize(&options, params),
                "tools/list" => list(&options),
                "tools/call" => call(&options, ctx, params).await,
                _ => {
                    let mut error: Record<Raw> = Record::new();
                    error.push("code", to_raw(&-32601));
                    error.push("message", to_raw("Method not found"));
                    return Ok(Some(reply(id, "error", to_raw(&error))));
                }
            };
            Ok(Some(reply(id, "result", result)))
        })
    }
}

fn reply(id: Raw, key: &str, value: Raw) -> Raw {
    let mut reply: Record<Raw> = Record::new();
    reply.push("jsonrpc", to_raw("2.0"));
    reply.push("id", id);
    reply.push(key, value);
    to_raw(&reply)
}

fn object(fields: Vec<(&str, Raw)>) -> Raw {
    let mut record: Record<Raw> = Record::new();
    for (key, value) in fields {
        record.push(key, value);
    }
    to_raw(&record)
}

fn initialize(o: &CreateSdkMcpServerOptions, params: &str) -> Raw {
    let version = o.version.as_deref().unwrap_or("1.0.0");
    let protocol = Obj::lossy(params).text("protocolVersion");
    let list_changed = object(vec![("listChanged", to_raw(&true))]);
    let mut fields = vec![
        ("protocolVersion", to_raw(&protocol)),
        ("capabilities", object(vec![("tools", list_changed)])),
        (
            "serverInfo",
            object(vec![
                ("name", to_raw(&o.name)),
                ("version", to_raw(version)),
            ]),
        ),
    ];
    if let Some(instructions) = &o.instructions {
        fields.push(("instructions", to_raw(instructions)));
    }
    object(fields)
}

#[derive(Serialize)]
struct Tools {
    tools: Vec<Raw>,
}

fn list(o: &CreateSdkMcpServerOptions) -> Raw {
    let tools = o
        .tools
        .iter()
        .map(|t| {
            let mut fields = vec![
                ("name", to_raw(&t.name)),
                ("description", to_raw(&t.description)),
                ("inputSchema", draft07(&t.input_schema)),
            ];
            if let Some(annotations) = &t.annotations {
                fields.push(("annotations", annotations.clone()));
            }
            let mut meta: Record<Raw> = Record::new();
            for (key, value) in t.meta.iter() {
                meta.push(key.clone(), value.clone());
            }
            if o.always_load == Some(true) {
                meta.push("anthropic/alwaysLoad", to_raw(&true));
            }
            if !meta.is_empty() {
                fields.push(("_meta", to_raw(&meta)));
            }
            fields.push((
                "execution",
                object(vec![("taskSupport", to_raw("forbidden"))]),
            ));
            object(fields)
        })
        .collect();
    to_raw(&Tools { tools })
}

fn draft07(schema: &Raw) -> Raw {
    let Ok(fields) = parse::<Record<Raw>>(schema.get()) else {
        return schema.clone();
    };
    if fields.contains("$schema") {
        return to_raw(&fields);
    }
    let mut drafted: Record<Raw> = Record::new();
    drafted.push("$schema", to_raw(JSON_SCHEMA_DRAFT_07));
    for (key, value) in fields.iter() {
        drafted.push(key.clone(), value.clone());
    }
    to_raw(&drafted)
}

async fn call(o: &CreateSdkMcpServerOptions, ctx: CancelCtx, params: &str) -> Raw {
    let params = Obj::lossy(params);
    let name = params.text("name");
    let Some(tool) = o.tools.iter().find(|t| t.name == name) else {
        return error_result(&format!("MCP error -32602: Tool {name} not found"));
    };
    match (tool.handler)(ctx, params.raw("arguments").cloned()).await {
        Ok(result) => result.unwrap_or_else(null_raw),
        Err(error) => error_result(&error),
    }
}

fn error_result(text: &str) -> Raw {
    let content = object(vec![("text", to_raw(text)), ("type", to_raw("text"))]);
    object(vec![
        ("content", to_raw(&[content])),
        ("isError", to_raw(&true)),
    ])
}
