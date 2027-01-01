use std::io::{Read, Write};

use attn_protocol::HarnessCatalogMessage;
use attn_testworld::{App, CLAUDE, CODEX, PLUG, World};
use serde_json::{Value, json};

use super::mcp::{mcp_endpoint as run_mcp_endpoint, mcp_tool_call, mcp_tool_response};

#[test]
fn a_launch_without_attns_tools_lists_a_features_commands_only_while_its_setting_is_on() {
    let mut w = World::with_env(
        &[PLUG],
        &[("ATTN_FAKE_PLUG_CAPABILITIES", "launch_instructions")],
    );
    let app = w.app();
    await_terminal_offered(&app, PLUG);

    let features: [(&str, &[&str]); 1] = [("bots_enabled", &["`attn bot <new|set|remove>`"])];

    let check = |folder: &str, on: &str| {
        let session = w.spawn(&app, PLUG, &w.path(folder), |_| {});
        let launch = w.launched(&session).instructions();
        assert!(
            launch.contains("`attn seed <ready|show|tend>`"),
            "the launch lists no shell commands:\n{launch}"
        );
        assert!(
            !launch.contains("`attn chat place`"),
            "with {on:?} on, a terminal launch must omit chat-only attn chat place:\n{launch}"
        );
        for (setting, commands) in features {
            for command in commands {
                let listed = launch.contains(command);
                assert_eq!(
                    listed,
                    setting == on,
                    "with only {on:?} on, the launch lists {command}: {listed}"
                );
            }
        }
    };

    check("none", "");
    for (setting, _) in features {
        app.set(setting, "true");
        check(setting, setting);
        app.set(setting, "false");
    }
}

fn await_terminal_offered(app: &App, agent: &str) {
    let offered = |catalog: &HarnessCatalogMessage| {
        catalog.harnesses.iter().any(|harness| {
            harness.id == agent
                && harness.terminal.as_ref().is_some_and(|t| {
                    t.offered && t.installation == attn_protocol::HarnessInstallation::Installed
                })
        })
    };
    app.await_event::<HarnessCatalogMessage>("harness_catalog", offered);
}

#[test]
fn mcp_initialize_and_launch_scope_chat_place_to_chats() {
    let mut w = World::new(&[CLAUDE, CODEX]);
    let app = w.app();

    let terminal_session = w.spawn(&app, CLAUDE, &w.path("term"), |_| {});
    let terminal_run = w.launched(&terminal_session);
    let terminal_launch = terminal_run.instructions();
    let terminal_mcp = terminal_run
        .flag("--mcp-config")
        .expect("terminal --mcp-config");

    w.codex_chat(&app);
    let (chat_launch, chat_servers) = w.next_chat_open();

    assert!(
        terminal_launch.contains("seed_ready") && terminal_launch.contains("surface_open"),
        "terminal launch misses expected tools:\n{terminal_launch}"
    );
    assert!(
        !terminal_launch.contains("chat_place")
            && !terminal_launch.contains("attn chat place")
            && !terminal_launch.contains("## Presenting in chat"),
        "terminal launch leaked chat-only guidance:\n{terminal_launch}"
    );
    assert!(
        chat_launch.contains("## Presenting in chat")
            && chat_launch.contains("chat_place")
            && chat_launch.contains("surface_open"),
        "chat launch misses chat presentation or chat_place:\n{chat_launch}"
    );

    let (term_addr, term_auth) = mcp_endpoint(terminal_mcp, |name| terminal_run.env(name));
    let (chat_addr, chat_auth) = acp_mcp_endpoint(&chat_servers);

    let term_init = mcp_initialize(&term_addr, "/mcp", &term_auth);
    assert!(
        term_init.contains("surface_open") && !term_init.contains("chat_place"),
        "terminal /mcp initialize leaked chat_place:\n{term_init}"
    );
    assert_eq!(
        mcp_initialize(&term_addr, "/mcp?map=launch", &term_auth),
        ""
    );
    let term_record = mcp_record_description(&term_addr, &term_auth);
    let term_record_intro = term_record.lines().next().unwrap_or("");
    assert!(
        !term_record.contains("chat_place")
            && !term_record_intro.contains(", ,")
            && !term_record_intro.contains("  "),
        "terminal tools/list attn_record leaked chat_place or broke punctuation:\n{term_record}"
    );

    let chat_init = mcp_initialize(&chat_addr, "/mcp", &chat_auth);
    assert!(
        chat_init.contains("surface_open") && chat_init.contains("chat_place"),
        "chat /mcp initialize omitted chat_place:\n{chat_init}"
    );
    assert_eq!(
        mcp_initialize(&chat_addr, "/mcp?map=launch", &chat_auth),
        ""
    );
    let chat_record = mcp_record_description(&chat_addr, &chat_auth);
    assert!(
        chat_record.contains("chat_place"),
        "chat tools/list attn_record omitted chat_place:\n{chat_record}"
    );
}

fn mcp_endpoint<'a>(raw_config: &str, env: impl Fn(&str) -> Option<&'a str>) -> (String, String) {
    let config: Value = serde_json::from_str(raw_config).expect("valid mcp-config json");
    let server = &config["mcpServers"]["attn"];
    let url = server["url"].as_str().expect("mcp server url");
    let stripped = url.strip_prefix("http://").expect("http url");
    let addr = stripped.split('/').next().expect("host:port").to_string();
    let raw_auth = server["headers"]["Authorization"]
        .as_str()
        .expect("Authorization header");
    let auth = match raw_auth
        .strip_prefix("Bearer ${")
        .and_then(|s| s.strip_suffix('}'))
    {
        Some(var) => format!(
            "Bearer {}",
            env(var).unwrap_or_else(|| panic!("missing env {var}"))
        ),
        None => raw_auth.to_string(),
    };
    (addr, auth)
}

pub fn acp_mcp_endpoint(servers: &[Value]) -> (String, String) {
    let server = servers
        .iter()
        .find(|server| server["name"] == "attn")
        .unwrap_or_else(|| panic!("no attn MCP server in {servers:?}"));
    let url = server["url"].as_str().expect("acp mcp server url");
    let stripped = url.strip_prefix("http://").expect("http url");
    let addr = stripped.split('/').next().expect("host:port").to_string();
    let auth = server["authorization"]
        .as_str()
        .expect("acp authorization header")
        .to_string();
    (addr, auth)
}

#[expect(
    clippy::disallowed_types,
    reason = "sync wire test calling the daemon's /mcp endpoint"
)]
fn mcp_call(addr: &str, path: &str, authorization: &str, body: Value) -> Value {
    let body = body.to_string();
    let mut stream = std::net::TcpStream::connect(addr).expect("connect to daemon mcp");
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: {authorization}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (head, body) = response.split_once("\r\n\r\n").expect("http response");
    assert!(
        head.starts_with("HTTP/1.1 200"),
        "POST {path} failed: {head}\n{body}"
    );
    let payload = body
        .lines()
        .find_map(|line| line.strip_prefix("data: "))
        .unwrap_or(body.trim());
    serde_json::from_str(payload).expect("json-rpc mcp response")
}

pub fn mcp_initialize(addr: &str, path: &str, authorization: &str) -> String {
    let parsed = mcp_call(
        addr,
        path,
        authorization,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": {"name": "wire-test", "version": "1"}
            }
        }),
    );
    parsed["result"]["instructions"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

fn mcp_record_description(addr: &str, authorization: &str) -> String {
    let parsed = mcp_call(
        addr,
        "/mcp",
        authorization,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": {}
        }),
    );
    let tools = parsed["result"]["tools"]
        .as_array()
        .expect("tools/list tools array");
    tools
        .iter()
        .find(|tool| tool["name"] == "attn_record")
        .expect("attn_record in tools/list")["description"]
        .as_str()
        .expect("attn_record description")
        .to_string()
}

const ONLY_IN_A_CHAT: &str = "Put a card in your chat";

#[test]
fn the_intent_map_names_every_reference_the_cli_map_names() {
    let mut w = World::with_env(
        &[CLAUDE, PLUG],
        &[("ATTN_FAKE_PLUG_CAPABILITIES", "launch_instructions")],
    );
    let app = w.app();
    await_terminal_offered(&app, PLUG);
    let claude = w.spawn(&app, CLAUDE, &w.path("shop"), |_| {});
    let (addr, auth) = run_mcp_endpoint(&w.launched(&claude));
    let tool = |name: &str, args: Value| mcp_tool_call(&addr, "/mcp", &auth, name, args);
    let bundled = tool("skill", json!({"list": true}));
    let bundled: Vec<&str> = bundled.split_whitespace().collect();

    let plug = w.spawn(&app, PLUG, &w.path("shell"), |_| {});
    let shell_launch = w.launched(&plug).instructions();
    let instructions = mcp_initialize(&addr, "/mcp", &auth);
    let intent_map = references(&instructions);
    assert!(!intent_map.is_empty(), "no reference in:\n{instructions}");
    let cli_map = references(&shell_launch);
    for name in &intent_map {
        assert!(
            cli_map.contains(name),
            "the intent map names {name:?} and a launch without attn's tools does not: {cli_map:?}"
        );
    }
    for name in &cli_map {
        match name.strip_prefix("guide ") {
            Some(topic) => {
                let page =
                    mcp_tool_response(&addr, "/mcp", &auth, "guide", json!({"topic": topic}));
                assert_ne!(page["result"]["isError"], true, "guide {topic:?}: {page}");
            }
            None => assert!(
                bundled.contains(&name.as_str()),
                "the map names reference {name:?}, which attn does not bundle: {bundled:?}"
            ),
        }
    }

    app.set("artifacts_enabled", "false");
    let want = needs(&mcp_initialize(&addr, "/mcp", &auth));
    assert!(!want.is_empty());
    let through_tools = "seed_ready, seed_show, seed_tend (garden)";
    let in_a_shell = "`attn seed <ready|show|tend>` (garden)";
    for (by, text, spelling, other) in [
        (
            "skill()",
            tool("skill", json!({})),
            through_tools,
            in_a_shell,
        ),
        (
            "attn skill",
            w.attn(&["skill"], "").stdout,
            in_a_shell,
            through_tools,
        ),
    ] {
        let mut got = needs(&text);
        got.retain(|need| need != ONLY_IN_A_CHAT);
        assert_eq!(got, want, "{by} lists other needs than the intent map");
        assert!(
            text.contains(spelling) && !text.contains(other),
            "{by} does not spell its commands as {spelling:?}:\n{text}"
        );
    }
}

fn references(map: &str) -> Vec<String> {
    let rows = map.lines().filter_map(|line| line.strip_prefix("- "));
    let named = rows.filter_map(|row| {
        let mut closed = row.rmatch_indices(')').filter_map(|(end, _)| {
            let rest = &row[end + 1..];
            if !(rest.is_empty() || rest.starts_with(". ")) {
                return None;
            }
            let (_, inside) = row[..end].rsplit_once('(')?;
            let names = inside
                .chars()
                .all(|c| c.is_ascii_lowercase() || ", -".contains(c));
            (names && !inside.is_empty()).then_some(inside)
        });
        closed.next()
    });
    named
        .flat_map(|names| names.split(", "))
        .map(str::to_owned)
        .collect()
}

fn needs(map: &str) -> Vec<String> {
    let paragraphs = map.split("\n\n").filter(|p| p.contains("(garden)"));
    let rows = paragraphs.flat_map(str::lines);
    rows.filter_map(|line| {
        let (need, _) = line.strip_prefix("- ")?.split_once(": ")?;
        need.starts_with(|c: char| c.is_ascii_uppercase())
            .then(|| need.to_owned())
    })
    .collect()
}
