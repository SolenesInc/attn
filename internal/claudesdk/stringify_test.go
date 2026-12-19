package claudesdk_test

import (
	"encoding/json"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/claudesdk"
)

// stringifyInput and stringified are a JSON text and what JavaScript's JSON.stringify(JSON.parse(text)) gives for it,
// as node v26.12.1 printed it.
const (
	stringifyInput = `{"a":1.0,"b":1e2,"c":"x\u2028y","a":2,"d":"<&>","e":-0.0,"f":1e21,"g":1.5e-7}`
	stringified    = "{\"a\":2,\"b\":100,\"c\":\"x\u2028y\",\"d\":\"<&>\",\"e\":0,\"f\":1e+21,\"g\":1.5e-7}"
)

func TestJSONArgumentsAreWrittenAsJSONStringifyWritesThem(t *testing.T) {
	cases := []struct {
		name, options, flag, want string
	}{
		{"mcp-config", `{"mcpServers":{"s":` + stringifyInput + `},"mcpServersDelivery":"argv"}`, "--mcp-config", `{"mcpServers":{"s":` + stringified + `}}`},
		{"managed-settings", `{"managedSettings":` + stringifyInput + `}`, "--managed-settings", stringified},
		{"settings", `{"settings":` + stringifyInput + `}`, "--settings", stringified},
		{"json-schema", `{"outputFormat":{"type":"json_schema","schema":` + stringifyInput + `}}`, "--json-schema", stringified},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			var o claudesdk.Options
			if err := json.Unmarshal([]byte(tc.options), &o); err != nil {
				t.Fatal(err)
			}
			l, err := claudesdk.Prepare(o, nil)
			if err != nil {
				t.Fatal(err)
			}
			got, ok := flagValue(l.Args, tc.flag)
			if !ok {
				t.Fatalf("no %s in %q", tc.flag, l.Args)
			}
			if got != tc.want {
				t.Errorf("%s\n got %s\nwant %s", tc.flag, got, tc.want)
			}
		})
	}
}

func flagValue(args []string, flag string) (string, bool) {
	for i, a := range args {
		if value, ok := strings.CutPrefix(a, flag+"="); ok {
			return value, true
		}
		if a == flag && i+1 < len(args) {
			return args[i+1], true
		}
	}
	return "", slices.Contains(args, flag)
}
