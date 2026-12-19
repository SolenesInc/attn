package claudesdk

import (
	"bytes"
	"context"
	"encoding/json"
	"strconv"
)

// McpServerConfig is one entry of Options.mcpServers. JSON is the entry as the caller wrote it, which reaches the CLI
// unchanged: a stdio, sse or http server the CLI runs or dials, or an in-process server's {type: "sdk", name}.
// Instance is an in-process server's MCP server, the instance createSdkMcpServer returns.
type McpServerConfig struct {
	JSON     json.RawMessage
	Instance McpServerInstance
}

// McpServerInstance is an in-process MCP server: it answers one JSON-RPC message from the CLI, with nil for a
// notification or a response, which get no answer.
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

// InProcess says the entry is an in-process server, which the SDK runs itself and names to the CLI in
// sdkMcpServers.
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

// mcpServers splits Options.mcpServers, in the caller's order, into the servers the CLI runs or dials and the
// in-process ones.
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
	return []string{"--mcp-config", stringifyJSON(config)}
}

func argvStrictMcpConfig(o *Options) []string {
	if strict, _ := o.StrictMcpConfig.Get(); strict {
		return []string{"--strict-mcp-config"}
	}
	return nil
}

// argvAwaitInitialize tells the CLI to read the initialize request at launch, which it needs for every field it
// reads only then: mcpServers, plugins and settings (sdk.d.ts on SDKControlInitializeRequest). The options sweep
// shows the flag exactly when one of the three is in the request, in all 2347 cases.
func argvAwaitInitialize(o *Options) []string {
	for _, field := range []func(*Options) (any, bool){initMcpServers, initPlugins, initSettings} {
		if _, ok := field(o); ok {
			return []string{"--await-initialize"}
		}
	}
	return nil
}

// refuseMcp refuses what the SDK refuses at option intake: a delivery other than initialize or argv
// (sweep mcpServersDelivery#2), and dialog kinds declared without onUserDialog to answer them (sdk.d.ts on
// supportedDialogKinds, sweep supportedDialogKinds#2).
func refuseMcp(o *Options) error {
	if d := mcpDelivery(o); d != mcpDeliveryInitialize && d != mcpDeliveryArgv {
		return &OptionError{Option: "mcpServersDelivery", Reason: strconv.Quote(d) + " is not initialize or argv"}
	}
	if kinds, _ := o.SupportedDialogKinds.Get(); len(kinds) > 0 && o.OnUserDialog == nil {
		return &OptionError{Option: "supportedDialogKinds", Reason: "needs onUserDialog to answer the dialogs it declares"}
	}
	return nil
}

// stringifyJSON writes a JSON value the way JavaScript's JSON.stringify writes what JSON.parse made of it: compact,
// object keys in their order, and <, > and & as themselves rather than Go's \u escapes.
func stringifyJSON(raw []byte) string {
	var b bytes.Buffer
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.UseNumber()
	if err := writeJSONValue(&b, dec); err != nil {
		return string(raw)
	}
	return b.String()
}

func writeJSONValue(b *bytes.Buffer, dec *json.Decoder) error {
	t, err := dec.Token()
	if err != nil {
		return err
	}
	switch v := t.(type) {
	case json.Delim:
		b.WriteRune(rune(v))
		for first := true; dec.More(); first = false {
			if !first {
				b.WriteByte(',')
			}
			if v == '{' {
				key, err := dec.Token()
				if err != nil {
					return err
				}
				writeJSONString(b, key.(string))
				b.WriteByte(':')
			}
			if err := writeJSONValue(b, dec); err != nil {
				return err
			}
		}
		end, err := dec.Token()
		if err != nil {
			return err
		}
		b.WriteRune(rune(end.(json.Delim)))
	case string:
		writeJSONString(b, v)
	case json.Number:
		b.WriteString(v.String())
	case bool:
		b.WriteString(strconv.FormatBool(v))
	case nil:
		b.WriteString("null")
	}
	return nil
}

func writeJSONString(b *bytes.Buffer, s string) {
	enc := json.NewEncoder(b)
	enc.SetEscapeHTML(false)
	_ = enc.Encode(s)
	b.Truncate(b.Len() - 1)
}
