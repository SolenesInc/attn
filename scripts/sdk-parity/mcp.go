package main

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/sdkparity"
)

const fakeMCPName = "fake-mcp"

// startMCPServers starts the scenario's HTTP MCP servers before the CLI spawns, so the first request's
// tool list does not depend on a connection race, and links the stdio ones for the CLI to spawn. It
// returns each server's mcpServers entry by name.
func startMCPServers(sc sdkparity.Scenario, root, self string) (map[string]any, func(), error) {
	configs := map[string]any{}
	if len(sc.MCP) == 0 {
		return configs, func() {}, nil
	}
	mux := http.NewServeMux()
	var server *httptest.Server
	for name, spec := range sc.MCP {
		switch spec.Transport {
		case sdkparity.MCPHTTP:
			if server == nil {
				server = httptest.NewServer(mux)
			}
			mux.Handle("/mcp/"+name, fakeagent.MCPHandler(name, spec))
			config := map[string]any{"type": "http", "url": server.URL + "/mcp/" + name}
			if len(spec.Headers) > 0 {
				config["headers"] = spec.Headers
			}
			configs[name] = config
		case sdkparity.MCPSSE:
			if server == nil {
				server = httptest.NewServer(mux)
			}
			mux.Handle("/mcp/"+name, fakeagent.MCPSSEHandler(name, spec))
			configs[name] = map[string]any{"type": "sse", "url": server.URL + "/mcp/" + name}
		case sdkparity.MCPStdio:
			command := filepath.Join(root, "bin", fakeMCPName)
			if _, err := os.Lstat(command); err != nil {
				if err := os.Symlink(self, command); err != nil {
					return nil, nil, err
				}
			}
			specPath := filepath.Join(root, "mcp", name+".json")
			if err := os.MkdirAll(filepath.Dir(specPath), 0o755); err != nil {
				return nil, nil, err
			}
			if err := writeJSON(specPath, spec); err != nil {
				return nil, nil, err
			}
			configs[name] = map[string]any{"type": "stdio", "command": command, "args": []string{name, specPath}}
		}
	}
	stop := func() {}
	if server != nil {
		stop = server.Close
	}
	return configs, stop, nil
}

func fakeMCP(args []string) int {
	if len(args) != 2 {
		fmt.Fprintln(os.Stderr, "usage: fake-mcp <name> <server.json>")
		return 2
	}
	data, err := os.ReadFile(args[1])
	if err != nil {
		fmt.Fprintln(os.Stderr, "fake-mcp:", err)
		return 2
	}
	var spec sdkparity.MCPServer
	if err := json.Unmarshal(data, &spec); err != nil {
		fmt.Fprintln(os.Stderr, "fake-mcp:", err)
		return 2
	}
	if err := fakeagent.ServeMCP(args[0], spec, os.Stdin, os.Stdout); err != nil {
		fmt.Fprintln(os.Stderr, "fake-mcp:", err)
		return 1
	}
	return 0
}
