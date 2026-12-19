package fakeagent

import (
	"bufio"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"slices"

	"github.com/victorarias/attn/internal/sdkparity"
)

const mcpProtocolVersion = "2025-06-18"

type mcpRequest struct {
	ID     json.RawMessage `json:"id"`
	Method string          `json:"method"`
	Params json.RawMessage `json:"params"`
}

type mcpResponse struct {
	JSONRPC string          `json:"jsonrpc"`
	ID      json.RawMessage `json:"id"`
	Result  any             `json:"result,omitempty"`
	Error   *mcpError       `json:"error,omitempty"`
}

type mcpError struct {
	Code    int    `json:"code"`
	Message string `json:"message"`
}

// MCPHandler serves a scenario's MCP server over the streamable HTTP transport, answering each
// request with one JSON body and refusing the optional GET stream.
func MCPHandler(name string, spec sdkparity.MCPServer) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPost {
			w.Header().Set("Allow", http.MethodPost)
			http.Error(w, "the fake MCP server answers POST only", http.StatusMethodNotAllowed)
			return
		}
		var req mcpRequest
		if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)
			return
		}
		reply, ok := answerMCP(name, spec, req)
		if !ok {
			w.WriteHeader(http.StatusAccepted)
			return
		}
		w.Header().Set("Content-Type", "application/json")
		_ = json.NewEncoder(w).Encode(reply)
	})
}

// ServeMCP serves a scenario's MCP server over the stdio transport until in ends.
func ServeMCP(name string, spec sdkparity.MCPServer, in io.Reader, out io.Writer) error {
	scanner := bufio.NewScanner(in)
	scanner.Buffer(make([]byte, 0, 64<<10), 64<<20)
	enc := json.NewEncoder(out)
	for scanner.Scan() {
		var req mcpRequest
		if err := json.Unmarshal(scanner.Bytes(), &req); err != nil {
			return fmt.Errorf("a stdio MCP message is one JSON-RPC line: %w", err)
		}
		if reply, ok := answerMCP(name, spec, req); ok {
			if err := enc.Encode(reply); err != nil {
				return err
			}
		}
	}
	return scanner.Err()
}

func answerMCP(name string, spec sdkparity.MCPServer, req mcpRequest) (mcpResponse, bool) {
	if len(req.ID) == 0 {
		return mcpResponse{}, false
	}
	reply := mcpResponse{JSONRPC: "2.0", ID: req.ID}
	fail := func(code int, format string, args ...any) (mcpResponse, bool) {
		reply.Error = &mcpError{Code: code, Message: fmt.Sprintf(format, args...)}
		return reply, true
	}
	var params struct {
		ProtocolVersion string          `json:"protocolVersion"`
		Name            string          `json:"name"`
		URI             string          `json:"uri"`
		Arguments       json.RawMessage `json:"arguments"`
	}
	if len(req.Params) > 0 {
		if err := json.Unmarshal(req.Params, &params); err != nil {
			return fail(-32602, "params: %v", err)
		}
	}
	switch req.Method {
	case "initialize":
		version := params.ProtocolVersion
		if version == "" {
			version = mcpProtocolVersion
		}
		capabilities := map[string]any{}
		if len(spec.Tools) > 0 {
			capabilities["tools"] = map[string]any{}
		}
		if len(spec.Resources) > 0 {
			capabilities["resources"] = map[string]any{}
		}
		reply.Result = map[string]any{"protocolVersion": version, "capabilities": capabilities, "serverInfo": map[string]string{"name": name, "version": "0.0.0"}}
	case "ping":
		reply.Result = map[string]any{}
	case "tools/list":
		tools := make([]map[string]any, 0, len(spec.Tools))
		for _, t := range spec.Tools {
			tool := map[string]any{"name": t.Name, "inputSchema": t.InputSchema}
			if t.Description != "" {
				tool["description"] = t.Description
			}
			tools = append(tools, tool)
		}
		reply.Result = map[string]any{"tools": tools}
	case "tools/call":
		i := slices.IndexFunc(spec.Tools, func(t sdkparity.MCPTool) bool { return t.Name == params.Name })
		if i < 0 {
			return fail(-32602, "the fake MCP server %s has no tool %q", name, params.Name)
		}
		reply.Result = spec.Tools[i].Result
	case "resources/list":
		resources := make([]map[string]string, 0, len(spec.Resources))
		for _, r := range spec.Resources {
			resource := map[string]string{"uri": r.URI, "name": r.Name}
			if r.MimeType != "" {
				resource["mimeType"] = r.MimeType
			}
			resources = append(resources, resource)
		}
		reply.Result = map[string]any{"resources": resources}
	case "resources/templates/list":
		reply.Result = map[string]any{"resourceTemplates": []any{}}
	case "resources/read":
		i := slices.IndexFunc(spec.Resources, func(r sdkparity.MCPResource) bool { return r.URI == params.URI })
		if i < 0 {
			return fail(-32602, "the fake MCP server %s has no resource %q", name, params.URI)
		}
		r := spec.Resources[i]
		reply.Result = map[string]any{"contents": []map[string]string{{"uri": r.URI, "mimeType": r.MimeType, "text": r.Text}}}
	default:
		return fail(-32601, "the fake MCP server %s does not serve %s", name, req.Method)
	}
	return reply, true
}
