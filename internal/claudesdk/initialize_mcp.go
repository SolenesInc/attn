package claudesdk

import (
	"context"
	"encoding/json"
)

// recordings/mcp/sdk-tool's fake server echoes it as sdkMcpServerManifests.notes.initializeResult.protocolVersion.
const mcpProtocolVersion = "2025-11-25"

func initMcpServers(o *Options) (any, bool) {
	if mcpDelivery(o) == mcpDeliveryArgv {
		return nil, false
	}
	process, _ := mcpServers(o)
	return process, len(process) > 0
}

func initSdkMcpServers(o *Options) (any, bool) {
	_, inProcess := mcpServers(o)
	names := make([]string, len(inProcess))
	for i, f := range inProcess {
		names[i] = f.Key
	}
	return names, len(names) > 0
}

func initSdkMcpServerConfigs(o *Options) (any, bool) {
	_, inProcess := mcpServers(o)
	var configs Record[Record[json.RawMessage]]
	for _, f := range inProcess {
		var entry struct {
			Timeout json.RawMessage `json:"timeout"`
			Tools   json.RawMessage `json:"tools"`
		}
		_ = json.Unmarshal(f.Value.JSON, &entry)
		var config Record[json.RawMessage]
		if len(entry.Timeout) > 0 {
			config = append(config, Field[json.RawMessage]{Key: "timeout", Value: entry.Timeout})
		}
		if len(entry.Tools) > 0 {
			config = append(config, Field[json.RawMessage]{Key: "tools", Value: entry.Tools})
		}
		if len(config) > 0 {
			configs = append(configs, Field[Record[json.RawMessage]]{Key: f.Key, Value: config})
		}
	}
	return configs, len(configs) > 0
}

type McpServerManifest struct {
	InitializeResult json.RawMessage `json:"initializeResult"`
	ToolsListResult  json.RawMessage `json:"toolsListResult,omitzero"`
}

func initSdkMcpServerManifests(o *Options) (any, bool) {
	_, inProcess := mcpServers(o)
	var manifests Record[McpServerManifest]
	for _, f := range inProcess {
		if f.Value.Instance == nil {
			continue
		}
		if m, ok := handshake(f.Value.Instance); ok {
			manifests = append(manifests, Field[McpServerManifest]{Key: f.Key, Value: m})
		}
	}
	return manifests, len(manifests) > 0
}

func handshake(server McpServerInstance) (McpServerManifest, bool) {
	ctx := context.Background()
	initialize, ok := mcpResult(server.Answer(ctx, mcpRequest(0, "initialize", map[string]any{
		"protocolVersion": mcpProtocolVersion,
		"capabilities":    map[string]any{},
		"clientInfo":      map[string]string{"name": "claudesdk", "version": Pinned.SDK},
	})))
	if !ok {
		return McpServerManifest{}, false
	}
	_, _ = server.Answer(ctx, mcpRequest(nil, "notifications/initialized", nil))
	m := McpServerManifest{InitializeResult: initialize}
	var offered struct {
		Capabilities struct {
			Tools json.RawMessage `json:"tools"`
		} `json:"capabilities"`
	}
	_ = json.Unmarshal(initialize, &offered)
	if len(offered.Capabilities.Tools) == 0 {
		return m, true
	}
	list, ok := mcpResult(server.Answer(ctx, mcpRequest(1, "tools/list", nil)))
	var page struct {
		NextCursor json.RawMessage `json:"nextCursor"`
	}
	if ok && json.Unmarshal(list, &page) == nil && len(page.NextCursor) == 0 {
		m.ToolsListResult = list
	}
	return m, true
}

func mcpRequest(id any, method string, params any) json.RawMessage {
	message := Record[any]{{Key: "jsonrpc", Value: "2.0"}}
	if id != nil {
		message = append(message, Field[any]{Key: "id", Value: id})
	}
	message = append(message, Field[any]{Key: "method", Value: method})
	if params != nil {
		message = append(message, Field[any]{Key: "params", Value: params})
	}
	b, _ := json.Marshal(message)
	return b
}

func mcpResult(response json.RawMessage, err error) (json.RawMessage, bool) {
	if err != nil {
		return nil, false
	}
	var r struct {
		Result json.RawMessage `json:"result"`
	}
	if json.Unmarshal(response, &r) != nil || len(r.Result) == 0 {
		return nil, false
	}
	return r.Result, true
}

func initSdkMcpServerManifestsOrigin(o *Options) (any, bool) { return nil, false }

func initSupportedDialogKinds(o *Options) (any, bool) {
	kinds, ok := o.SupportedDialogKinds.Get()
	return kinds, ok
}
