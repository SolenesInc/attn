//! Which server's tool a call is of, from what each agent that speaks ACP reports of it.

use attn_adapters::chatdef::{Protocol, ServerTool, definitions};
use attn_network::acp::ToolCall;
use serde_json::{Value, json};

type Named = Option<(&'static str, &'static str)>;

const SAY: Named = Some(("attn", "say"));

/// What the agent reports of a call to a server's tool, in each form that attn meets. None where the agent makes the call
/// within a program of its own, and reports the program.
fn reports(agent: &str) -> Vec<(Value, Named)> {
    let said = json!({"markdown": "hello"});
    match agent {
        // McpToolReporter of codex-acp 2.13.0.
        "codex" => vec![
            (
                json!({"title": "attn: say", "kind": "execute", "rawInput": {"server": "attn", "tool": "say", "arguments": said}}),
                SAY,
            ),
            (
                json!({"title": "other: say", "kind": "execute", "rawInput": {"server": "other", "tool": "say", "arguments": {"server": "attn", "tool": "say"}}}),
                Some(("other", "say")),
            ),
            (
                json!({"title": "ls", "kind": "execute", "rawInput": {"command": "ls"}}),
                None,
            ),
        ],
        // agy 1.5.27, then 1.5.25, as in internal/fakeagent/journals/agy.journal.
        "agy" => vec![
            (
                json!({"name": "call_mcp_tool", "title": "MCP Tool say", "kind": "execute", "rawInput": {"Arguments": said, "ServerName": "attn", "ToolName": "say"}}),
                SAY,
            ),
            (
                json!({"name": "mcp_attn_say", "title": "Run mcp_attn_say", "kind": "other", "rawInput": said}),
                SAY,
            ),
            (
                json!({"name": "run_command", "title": "ls", "kind": "execute", "rawInput": {"CommandLine": "ls"}}),
                None,
            ),
        ],
        // tools.rs of the acp crate of OpenCode 2.4.5.
        "opencode" => vec![(
            json!({"name": "execute", "title": "execute", "kind": "other", "rawInput": {"code": "tools.attn.say({})"}}),
            None,
        )],
        // pi-acp 0.0.36 gives a call the name of pi's tool as its title.
        "pi" => vec![(
            json!({"title": "codemode", "kind": "other", "rawInput": {"code": "mcp__attn__say({})"}}),
            None,
        )],
        new => panic!("write down what {new} reports of a call to attn's say"),
    }
}

#[test]
fn each_agent_tells_which_servers_tool_it_calls() {
    for def in definitions() {
        if def.protocol != Protocol::Acp {
            continue;
        }
        for (report, named) in reports(def.id()) {
            let call: ToolCall = serde_json::from_value(report.clone()).unwrap();
            let want = named.map(|(server, tool)| ServerTool {
                server: server.into(),
                tool: tool.into(),
            });
            let got = (def.server_tool)(&call);
            assert_eq!(got, want, "{} reports {report}", def.id());
        }
    }
}
