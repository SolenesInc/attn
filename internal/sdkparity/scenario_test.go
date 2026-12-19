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
		{`{"mcp": {"notes": {"transport": "sse", "tools": []}}, ` + query(`{"mcpServers": {"notes": "$mcp:notes"}}`) + `}`, "$.mcp.notes.transport: transport is stdio or http"},
		{`{"mcp": {"notes": {"transport": "http", "tools": [{"name": "lookup", "inputSchema": "object", "result": {}}]}}, ` + query(`{"mcpServers": {"notes": "$mcp:notes"}}`) + `}`, "inputSchema is a JSON Schema object"},
		{`{"mcp": {"no tes": ` + server + `}, ` + query(`{"mcpServers": {"x": "$mcp:no tes"}}`) + `}`, "a server name is letters"},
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
