package sdkparity_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/sdkparity"
)

func TestAScenarioDeclaresEachMCPServerItsQueriesUse(t *testing.T) {
	server := `{"transport": "stdio", "tools": [{"name": "lookup", "inputSchema": {"type": "object"}, "result": {"content": []}}]}`
	query := func(options string) string {
		return `"queries": [{"prompt": "string", "options": ` + options + `, "steps": [{"send": "go"}, {"await": "result"}]}]`
	}
	cases := []struct{ scenario, want string }{
		{`{"mcp": {"notes": ` + server + `}, ` + query(`{"mcpServers": {"notes": "$mcp:notes"}}`) + `}`, ""},
		{`{` + query(`{"mcpServers": {"notes": "$mcp:notes"}}`) + `}`, `$mcp:notes names no server in $.mcp`},
		{`{"mcp": {"notes": ` + server + `}, ` + query(`{}`) + `}`, `$.mcp.notes: no query uses this server`},
		{`{"mcp": {"notes": {"transport": "websocket", "tools": []}}, ` + query(`{"mcpServers": {"notes": "$mcp:notes"}}`) + `}`, "$.mcp.notes.transport: transport is stdio, http, sse or sdk"},
		{`{"mcp": {"notes": {"transport": "http", "tools": [{"name": "ask", "inputSchema": {"type": "object"}, "result": {}, "elicit": {"message": "?"}}]}}, ` + query(`{"mcpServers": {"notes": "$mcp:notes"}}`) + `}`, "only a stdio server asks the client for input"},
		{`{"mcp": {"notes": {"transport": "sdk", "resources": [{"uri": "fake://a", "name": "a", "text": "a"}]}}, ` + query(`{"mcpServers": {"notes": "$mcp:notes"}}`) + `}`, "an sdk server built with createSdkMcpServer offers tools only"},
		{`{"mcp": {"notes": {"transport": "http", "tools": [{"name": "lookup", "inputSchema": "object", "result": {}}]}}, ` + query(`{"mcpServers": {"notes": "$mcp:notes"}}`) + `}`, "inputSchema is a JSON Schema object"},
		{`{"mcp": {"no tes": ` + server + `}, ` + query(`{"mcpServers": {"x": "$mcp:no tes"}}`) + `}`, "a server name is letters"},
		{`{"mcp": {"notes": {"transport": "sdk", "createSdkMcpServer": true, "tools": [{"name": "lookup", "inputSchema": {"type": "object", "properties": {"word": {"type": "string"}}, "required": ["word"]}, "throw": "no"}]}}, ` + query(`{"mcpServers": {"notes": "$mcp:notes"}}`) + `}`, ""},
		{`{"mcp": {"notes": {"transport": "stdio", "createSdkMcpServer": true, "tools": [{"name": "lookup", "inputSchema": {"type": "object"}, "result": {}}]}}, ` + query(`{"mcpServers": {"notes": "$mcp:notes"}}`) + `}`, "only an sdk server is built with createSdkMcpServer"},
		{`{"mcp": {"notes": {"transport": "sdk", "tools": [{"name": "lookup", "inputSchema": {"type": "object"}, "throw": "no"}]}}, ` + query(`{"mcpServers": {"notes": "$mcp:notes"}}`) + `}`, "only a createSdkMcpServer tool has a handler that throws"},
		{`{"mcp": {"notes": {"transport": "sdk", "createSdkMcpServer": true, "tools": [{"name": "lookup", "inputSchema": {"type": "object"}, "result": {}, "throw": "no"}]}}, ` + query(`{"mcpServers": {"notes": "$mcp:notes"}}`) + `}`, "a tool either throws or returns its result"},
		{`{"mcp": {"notes": {"transport": "sdk", "createSdkMcpServer": true, "tools": [{"name": "lookup", "inputSchema": {"type": "object", "properties": {"words": {"type": "array"}}}, "result": {}}]}}, ` + query(`{"mcpServers": {"notes": "$mcp:notes"}}`) + `}`, "the shapes the driver builds in zod"},
		{`{"mcp": {"notes": {"transport": "sdk", "createSdkMcpServer": true, "tools": [{"name": "lookup", "inputSchema": {"type": "object", "required": ["word"]}, "result": {}}]}}, ` + query(`{"mcpServers": {"notes": "$mcp:notes"}}`) + `}`, "the shapes the driver builds in zod"},
	}
	for _, c := range cases {
		_, err := sdkparity.ParseScenario("scenarios/mcp/case.json", []byte(c.scenario), sdkparity.Manifest{})
		switch {
		case c.want == "" && err != nil:
			t.Errorf("ParseScenario(%s) = %v, want it valid", c.scenario, err)
		case c.want != "" && (err == nil || !strings.Contains(err.Error(), c.want)):
			t.Errorf("ParseScenario(%s) = %v, want an error naming %q", c.scenario, err, c.want)
		}
	}
}

func TestSpareStepsActOnlyOnAPrewarmEntrysSpare(t *testing.T) {
	prewarm := func(prompt, claim, steps string) string {
		return `{"queries": [{"entry": "prewarm", "prompt": "` + prompt + `", "options": {}, "claim": ` + claim + `, "steps": [` + steps + `]}]}`
	}
	cases := []struct{ scenario, want string }{
		{prewarm("string", `{}`, `{"send": "go"}, {"await": "result"}`), ""},
		{prewarm("string", `{"cwd": "work/sub"}`, `{"send": "go"}, {"await": "result"}`), ""},
		{prewarm("string", `{"cwd": "/tmp"}`, `{"send": "go"}, {"await": "result"}`), "a claim's cwd is a folder under work/"},
		{prewarm("string", `{"cwd": "work/../home"}`, `{"send": "go"}, {"await": "result"}`), "a claim's cwd is a folder under work/"},
		{prewarm("stream", `{}`, `{"spare": "close"}, {"await": "spare:exited"}`), ""},
		{prewarm("string", `{}`, `{"send": "go"}, {"kill": "SIGKILL"}, {"await": "spare:exited"}, {"spare": "claim"}`), ""},
		{prewarm("string", `{}`, `{"send": "go"}, {"spare": "claim"}, {"spare": "claim"}, {"await": "result"}`), ""},
		{prewarm("string", `{}`, `{"send": "go"}, {"await": "result"}, {"spare": "claim"}`), "has a query only after its spare claim step"},
		{prewarm("stream", `{}`, `{"spare": "close"}, {"end": "input"}`), "has a query only after its spare claim step"},
		{prewarm("stream", `{}`, `{"spare": "claim"}, {"send": "go"}`), "a stream prompt ends with an end step"},
		{prewarm("string", `{}`, `{"send": "go"}, {"spare": "park"}`), "spare is claim or close"},
		{prewarm("string", `{}`, `{"send": "go"}, {"kill": "SIGINT"}, {"await": "result"}`), "kill is SIGTERM or SIGKILL"},
		{`{"queries": [{"prompt": "string", "steps": [{"send": "go"}, {"spare": "close"}]}]}`, "only a prewarm entry has a spare"},
		{`{"queries": [{"prompt": "string", "steps": [{"send": "go"}, {"await": "spare:exited"}]}]}`, "only a prewarm entry has a spare"},
	}
	for _, c := range cases {
		_, err := sdkparity.ParseScenario("scenarios/lifecycle/case.json", []byte(c.scenario), sdkparity.Manifest{})
		switch {
		case c.want == "" && err != nil:
			t.Errorf("ParseScenario(%s) = %v, want it valid", c.scenario, err)
		case c.want != "" && (err == nil || !strings.Contains(err.Error(), c.want)):
			t.Errorf("ParseScenario(%s) = %v, want an error naming %q", c.scenario, err, c.want)
		}
	}
}

func TestOnlyAnSdkServerTheDriverBuildsIsAwaitedOrHeld(t *testing.T) {
	tools := `"tools": [{"name": "lookup", "inputSchema": {"type": "object"}, "result": {"content": []}}]`
	scenario := func(server, steps string) string {
		return `{"mcp": {"notes": ` + server + `}, "queries": [{"prompt": "stream", "options": {"mcpServers": {"notes": "$mcp:notes"}}, "steps": [{"send": "go"}, ` + steps + `{"end": "input"}]}]}`
	}
	sdk := `{"transport": "sdk", ` + tools + `}`
	held := `{"transport": "sdk", "wait": {"initialize": "handshake"}, ` + tools + `}`
	cases := []struct{ scenario, want string }{
		{scenario(sdk, `{"await": "mcp:notes/tools/list"}, `), ""},
		{scenario(sdk, `{"await": "mcp:notes/notifications/initialized"}, `), ""},
		{scenario(sdk, `{"await": "mcp:other/tools/list"}, `), "on an sdk server the driver builds"},
		{scenario(sdk, `{"await": "mcp:notes"}, `), "on an sdk server the driver builds"},
		{scenario(`{"transport": "stdio", `+tools+`}`, `{"await": "mcp:notes/tools/list"}, `), "on an sdk server the driver builds"},
		{scenario(`{"transport": "sdk", "createSdkMcpServer": true, `+tools+`}`, `{"await": "mcp:notes/tools/list"}, `), "not one built with createSdkMcpServer"},
		{scenario(held, `{"resolve": "handshake"}, `), ""},
		{scenario(held, ``), `the wait "handshake" is never resolved`},
		{scenario(sdk, `{"resolve": "handshake"}, `), "no callback entry or MCP server waits on"},
		{scenario(`{"transport": "stdio", "wait": {"initialize": "handshake"}, `+tools+`}`, `{"resolve": "handshake"}, `), "only an sdk server the driver builds"},
		{scenario(`{"transport": "sdk", "createSdkMcpServer": true, "wait": {"initialize": "handshake"}, `+tools+`}`, `{"resolve": "handshake"}, `), "only an sdk server the driver builds"},
		{scenario(`{"transport": "sdk", "wait": {"initialize": "hand shake"}, `+tools+`}`, `{"resolve": "hand shake"}, `), "wait maps a JSON-RPC method to a label"},
	}
	for _, c := range cases {
		_, err := sdkparity.ParseScenario("scenarios/mcp/case.json", []byte(c.scenario), sdkparity.Manifest{})
		switch {
		case c.want == "" && err != nil:
			t.Errorf("ParseScenario(%s) = %v, want it valid", c.scenario, err)
		case c.want != "" && (err == nil || !strings.Contains(err.Error(), c.want)):
			t.Errorf("ParseScenario(%s) = %v, want an error naming %q", c.scenario, err, c.want)
		}
	}
}
