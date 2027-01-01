#![expect(
    clippy::disallowed_types,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::io::{Read, Write};
use std::net::TcpStream;

use serde_json::{Value, json};

pub(crate) fn mcp_endpoint(run: &attn_testworld::Run) -> (String, String) {
    let raw_cfg = run.flag("--mcp-config").expect("mcp config");
    let cfg: Value = serde_json::from_str(raw_cfg).unwrap();
    let url = cfg["mcpServers"]["attn"]["url"].as_str().unwrap();
    let addr = url
        .strip_prefix("http://")
        .unwrap()
        .split('/')
        .next()
        .unwrap()
        .to_owned();
    let raw_auth = cfg["mcpServers"]["attn"]["headers"]["Authorization"]
        .as_str()
        .unwrap();
    let auth = match raw_auth
        .strip_prefix("Bearer ${")
        .and_then(|s| s.strip_suffix('}'))
    {
        Some(var) => format!("Bearer {}", run.env(var).unwrap()),
        None => raw_auth.to_owned(),
    };
    (addr, auth)
}

pub(crate) fn mcp_tool_response(
    addr: &str,
    path: &str,
    authorization: &str,
    tool: &str,
    arguments: Value,
) -> Value {
    let params = json!({"name": tool, "arguments": arguments});
    mcp_response(addr, path, authorization, &params)
}

/// The JSON that the daemon serves at the path.
pub(crate) fn served(addr: &str, path: &str) -> Value {
    let mut stream = TcpStream::connect(addr).unwrap();
    let asked = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(asked.as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    assert!(head.starts_with("HTTP/1.1 200"), "{head}\n{body}");
    serde_json::from_str(body).unwrap()
}

/// What a call of a tool with these parameters is answered.
pub(crate) fn mcp_response(addr: &str, path: &str, authorization: &str, params: &Value) -> Value {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params});
    let body = body.to_string();
    let mut stream = TcpStream::connect(addr).unwrap();
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: {authorization}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(req.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (head, payload_body) = response.split_once("\r\n\r\n").unwrap();
    assert!(head.starts_with("HTTP/1.1 200"), "{head}\n{payload_body}");
    let payload = payload_body
        .lines()
        .find_map(|line| line.strip_prefix("data: "))
        .unwrap_or(payload_body.trim());
    serde_json::from_str(payload).unwrap()
}

pub(crate) fn mcp_tool_call(
    addr: &str,
    path: &str,
    authorization: &str,
    tool: &str,
    arguments: Value,
) -> String {
    let parsed = mcp_tool_response(addr, path, authorization, tool, arguments);
    assert!(
        parsed["error"].is_null() && !parsed["result"]["isError"].as_bool().unwrap_or(false),
        "{tool} failed: {parsed}"
    );
    parsed["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_owned()
}

pub(crate) fn mcp_script_response(
    addr: &str,
    authorization: &str,
    tool: &str,
    script: &str,
) -> Value {
    mcp_tool_response(addr, "/mcp", authorization, tool, json!({"script": script}))
}

pub(crate) fn mcp_script_call(addr: &str, authorization: &str, tool: &str, script: &str) -> String {
    mcp_tool_call(addr, "/mcp", authorization, tool, json!({"script": script}))
}
