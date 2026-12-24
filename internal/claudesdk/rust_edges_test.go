package claudesdk_test

import (
	"context"
	"encoding/json"
	"os"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/sdkparity"
)

// TestTheRustKernelDecidesAsGoOnOddInput steps both cores over input that the corpus does not hold and that a reader
// found handled differently. startRustCore fails on any difference in effects or state.
func TestTheRustKernelDecidesAsGoOnOddInput(t *testing.T) {
	bin := os.Getenv(rustCoreEnv)
	if bin == "" {
		t.Skipf("%s names no Rust core; make test-rust-claude-sdk builds one", rustCoreEnv)
	}
	const ask = `{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"t1",`
	// serde_json reads 128 levels into a value, and Go 10,000.
	deep := strings.Repeat("[", 9_000) + strings.Repeat("]", 9_000)
	lines := map[string]string{
		"deeply nested tool input":   ask + `"input":{"a":` + deep + `}}}`,
		"a deeply nested message":    `{"type":"assistant","message":{"content":` + deep + `}}`,
		"null suggestions":           ask + `"input":{},"permission_suggestions":null}}`,
		"a suggestion of null rules": ask + `"input":{},"permission_suggestions":[{"type":"addRules","rules":null,"directories":null}]}}`,
		"half a surrogate in input":  ask + `"input":{"command":"a\ud800b"}}}`,
		"a null task":                `{"type":"system","subtype":"background_tasks_changed","tasks":[null]}`,
		"null tasks":                 `{"type":"system","subtype":"background_tasks_changed","tasks":null}`,
		"no list of waiting tasks":   `{"type":"system","subtype":"session_state_changed","state":"idle","waiting_task_ids":null}`,
		"a null MCP message":         `{"type":"control_request","request_id":"r2","request":{"subtype":"mcp_message","server_name":"s","message":null}}`,
	}
	calls := map[string]struct {
		method string
		args   []string
	}{
		"stopTask of a number":            {"stopTask", []string{`1`}},
		"stopTask with nothing":           {"stopTask", []string{}},
		"setPermissionMode of an object":  {"setPermissionMode", []string{`{}`}},
		"setPermissionMode with too many": {"setPermissionMode", []string{`"plan"`, `"plan"`}},
		"rewindFiles of a number":         {"rewindFiles", []string{`1`}},
		"rewindFiles with a list":         {"rewindFiles", []string{`"u"`, `[]`}},
		"interrupt with a list":           {"interrupt", []string{`[]`}},
		"interrupt with a number":         {"interrupt", []string{`1`}},
		"readFile of numbers":             {"readFile", []string{`1`, `2`}},
		"readFile with a list":            {"readFile", []string{`"p"`, `[]`}},
		"mcpServerStatus with one":        {"mcpServerStatus", []string{`1`}},
		"reconnectMcpServer of a number":  {"reconnectMcpServer", []string{`1`}},
		"reloadPlugins with a list":       {"reloadPlugins", []string{`[]`}},
	}
	start := func(t *testing.T) *rustCore {
		c := startRustCore(t, bin, sdkparity.Scenario{})
		o := claudesdk.Options{CanUseTool: func(context.Context, string, json.RawMessage, claudesdk.ToolPermissionOptions) (*claudesdk.PermissionResult, error) {
			return nil, nil
		}}
		if _, err := c.prepare(sdkparity.EntryQuery, o, []string{"HOME=/home/x"}); err != nil {
			t.Fatal(err)
		}
		c.begin(claudesdk.Beginning{Seed: 1}, &effectList{})
		return c
	}
	for name, line := range lines {
		t.Run(name, func(t *testing.T) {
			start(t).step(claudesdk.Line{At: 1, Text: []byte(line)}, &effectList{})
		})
	}
	for name, call := range calls {
		t.Run(name, func(t *testing.T) {
			args := []json.RawMessage{}
			for _, a := range call.args {
				args = append(args, json.RawMessage(a))
			}
			if err := start(t).call(call.method, "#0", args, &effectList{}); err != nil {
				t.Log(err)
			}
		})
	}
}
