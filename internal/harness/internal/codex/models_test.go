package codex

import (
	"bytes"
	"encoding/json"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
)

func TestCodexModelDiscoveryPaginatesAndKeepsEffortMetadata(t *testing.T) {
	output := `{"method":"notice"}
{"id":1,"result":{}}
{"id":2,"result":{"data":[{"id":"alias","model":"configured-model","displayName":"Configured model","supportedReasoningEfforts":[{"reasoningEffort":"high"},{"reasoningEffort":"max"}]}],"nextCursor":"page2"}}
{"id":3,"result":{"data":[{"id":"unknown-effort"},{"id":"no-effort","supportedReasoningEfforts":[]}],"nextCursor":null}}
`
	var input bytes.Buffer
	models, err := readCodexModels(strings.NewReader(output), &input)
	if err != nil {
		t.Fatal(err)
	}
	if len(models) != 3 || models[0].ID != "configured-model" || len(models[0].EffortLevels) != 2 || models[1].EffortSupport != protocol.ModelCapabilitySupportUnknown || models[2].EffortSupport != protocol.ModelCapabilitySupportUnsupported {
		t.Fatalf("models: %+v", models)
	}
	decoder := json.NewDecoder(&input)
	methods := []string{}
	for decoder.More() {
		var request struct {
			Method string `json:"method"`
		}
		if err := decoder.Decode(&request); err != nil {
			t.Fatal(err)
		}
		methods = append(methods, request.Method)
	}
	if strings.Join(methods, ",") != "initialize,initialized,model/list,model/list,config/read" {
		t.Fatalf("unexpected calls: %v", methods)
	}
}

func TestCodexModelDiscoveryRefusesBrokenResponses(t *testing.T) {
	for _, output := range []string{
		`{"id":1,"error":{"message":"denied"}}`,
		`{"id":1,"result":{}} {"id":2,"result":{}}`,
		`{"id":1,"result":{}} {"id":2,"result":{"data":[{}]}}`,
		`{"id":1,"result":{}} {"id":2,"result":{"data":[],"nextCursor":"a"}} {"id":3,"result":{"data":[],"nextCursor":"a"}}`,
	} {
		var input bytes.Buffer
		if _, err := readCodexModels(strings.NewReader(output), &input); err == nil {
			t.Fatalf("accepted %s", output)
		}
	}
}

func TestCodexMarksTheModelItRunsWithNoModelNamed(t *testing.T) {
	const listed = `{"id":1,"result":{}}
{"id":2,"result":{"data":[
{"id":"sol","supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"high"}],"defaultReasoningEffort":"low","isDefault":true},
{"id":"luna","supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"medium"}],"defaultReasoningEffort":"medium"}
],"nextCursor":null}}
`
	for _, test := range []struct {
		name, config, wantDefault string
		wantEfforts               map[string]string
	}{
		{"config/read fails", `{"id":3,"error":{"message":"unknown method"}}`, "sol", map[string]string{"sol": "low", "luna": "medium"}},
		{"nothing configured", `{"id":3,"result":{"config":{"model":null,"model_reasoning_effort":null}}}`, "sol", map[string]string{"sol": "low", "luna": "medium"}},
		{"config.toml names a listed model", `{"id":3,"result":{"config":{"model":"luna","model_reasoning_effort":null}}}`, "luna", map[string]string{"sol": "low", "luna": "medium"}},
		{"config.toml names an unlisted model", `{"id":3,"result":{"config":{"model":"private-model","model_reasoning_effort":null}}}`, "", map[string]string{"sol": "low", "luna": "medium"}},
		{"config.toml sets an effort", `{"id":3,"result":{"config":{"model":null,"model_reasoning_effort":"high"}}}`, "sol", map[string]string{"sol": "high", "luna": "medium"}},
	} {
		t.Run(test.name, func(t *testing.T) {
			var input bytes.Buffer
			models, err := readCodexModels(strings.NewReader(listed+test.config), &input)
			if err != nil {
				t.Fatal(err)
			}
			defaults := []string{}
			for _, m := range models {
				if protocol.Deref(m.Default) {
					defaults = append(defaults, m.ID)
				}
				if got := protocol.Deref(m.DefaultEffort); got != test.wantEfforts[m.ID] {
					t.Errorf("%s default effort = %q, want %q", m.ID, got, test.wantEfforts[m.ID])
				}
			}
			if want := []string{test.wantDefault}; test.wantDefault == "" && len(defaults) != 0 || test.wantDefault != "" && strings.Join(defaults, ",") != strings.Join(want, ",") {
				t.Errorf("default models = %v, want %q", defaults, test.wantDefault)
			}
		})
	}
}
