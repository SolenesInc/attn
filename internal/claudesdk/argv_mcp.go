package claudesdk

import (
	"context"
	"encoding/json"
	"strconv"
)

type McpServerConfig struct {
	JSON     json.RawMessage
	Instance McpServerInstance
}

type McpServerInstance interface {
	Answer(ctx context.Context, message json.RawMessage) (json.RawMessage, error)
}

func (c McpServerConfig) MarshalJSON() ([]byte, error) {
	if len(c.JSON) == 0 {
		return []byte("null"), nil
	}
	return c.JSON, nil
}

func (c *McpServerConfig) UnmarshalJSON(b []byte) error {
	c.JSON = append(json.RawMessage(nil), b...)
	return nil
}

func (c McpServerConfig) InProcess() bool {
	var head struct {
		Type string `json:"type"`
	}
	_ = json.Unmarshal(c.JSON, &head)
	return head.Type == "sdk"
}

const (
	mcpDeliveryInitialize = "initialize"
	mcpDeliveryArgv       = "argv"
)

func mcpDelivery(o *Options) string { return o.McpServersDelivery.Or(mcpDeliveryInitialize) }

func mcpServers(o *Options) (process, inProcess Record[McpServerConfig]) {
	servers, _ := o.McpServers.Get()
	for _, f := range servers {
		if f.Value.InProcess() {
			inProcess = append(inProcess, f)
		} else {
			process = append(process, f)
		}
	}
	return process, inProcess
}

func argvMcpConfig(o *Options) []string {
	if mcpDelivery(o) != mcpDeliveryArgv {
		return nil
	}
	process, _ := mcpServers(o)
	if len(process) == 0 {
		return nil
	}
	config, err := json.Marshal(struct {
		McpServers Record[McpServerConfig] `json:"mcpServers"`
	}{process})
	if err != nil {
		return nil
	}
	return []string{"--mcp-config", jsonStringify(config)}
}

func argvStrictMcpConfig(o *Options) []string {
	if strict, _ := o.StrictMcpConfig.Get(); strict {
		return []string{"--strict-mcp-config"}
	}
	return nil
}

func argvAwaitInitialize(o *Options) []string {
	for _, field := range []func(*Options) (any, bool){initMcpServers, initPlugins, initSettings} {
		if _, ok := field(o); ok {
			return []string{"--await-initialize"}
		}
	}
	return nil
}

func refuseMcp(o *Options) error {
	if d := mcpDelivery(o); d != mcpDeliveryInitialize && d != mcpDeliveryArgv {
		return &OptionError{Option: "mcpServersDelivery", Reason: strconv.Quote(d) + " is not initialize or argv"}
	}
	if kinds, _ := o.SupportedDialogKinds.Get(); len(kinds) > 0 && o.OnUserDialog == nil {
		return &OptionError{Option: "supportedDialogKinds", Reason: "needs onUserDialog to answer the dialogs it declares"}
	}
	return nil
}
