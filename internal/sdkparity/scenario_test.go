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
