package claudesdk_test

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"os"
	"testing"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/portdriver"
)

// TestSweepCasesPrepareOnTheRustKernelAsOnGo: for every case of the SDK's options sweep, the Rust core starts the CLI
// with the argv and env the Go core gives, or refuses the options as it does, and both write the same first lines.
func TestSweepCasesPrepareOnTheRustKernelAsOnGo(t *testing.T) {
	bin := os.Getenv(rustCoreEnv)
	if bin == "" {
		t.Skipf("%s names no Rust core; make test-rust-claude-sdk builds one", rustCoreEnv)
	}
	data, err := os.ReadFile("../sdkparity/corpus/sweep.jsonl")
	if err != nil {
		t.Fatal(err)
	}
	host := []string{"PATH=/usr/bin:/bin", "HOME=/sweep", "USER=sdk-parity", "CLAUDE_CODE_ENTRYPOINT=attn"}
	checked := 0
	lines := bufio.NewScanner(bytes.NewReader(data))
	lines.Buffer(nil, 64<<20)
	for lines.Scan() {
		var c struct {
			Case    string                     `json:"case"`
			Options map[string]json.RawMessage `json:"options"`
		}
		if err := json.Unmarshal(lines.Bytes(), &c); err != nil {
			t.Fatal(err)
		}
		raw, err := json.Marshal(c.Options)
		if err != nil {
			t.Fatal(err)
		}
		raw = bytes.ReplaceAll(raw, []byte(`"$claude"`), []byte(`"claude"`))
		raw = bytes.ReplaceAll(raw, []byte(`"$missing"`), []byte(`"/missing/claude"`))
		if raw, err = portdriver.ResolveMarkers(raw, host); err != nil {
			t.Fatal(err)
		}
		var o claudesdk.Options
		if err := json.Unmarshal(raw, &o); err != nil {
			continue
		}
		sweepCallbacks(t, c.Options, &o)
		checked++
		t.Run(c.Case, func(t *testing.T) {
			core := startRustCore(t, bin, sdkparity.Scenario{})
			if _, err := core.prepare(sdkparity.EntryQuery, o, host); err != nil {
				return
			}
			core.begin(claudesdk.Beginning{Seed: 1, StringPrompt: true}, &effectList{})
			core.step(claudesdk.Send{At: 1, Message: claudesdk.StringPrompt("sweep")}, &effectList{})
		})
	}
	if checked == 0 {
		t.Fatal("no sweep case reads as options")
	}
	t.Logf("%d sweep cases", checked)
}

func sweepCallbacks(t *testing.T, options map[string]json.RawMessage, o *claudesdk.Options) {
	if _, ok := options["canUseTool"]; ok {
		o.CanUseTool = func(context.Context, string, json.RawMessage, claudesdk.ToolPermissionOptions) (*claudesdk.PermissionResult, error) {
			return nil, nil
		}
	}
	if _, ok := options["onElicitation"]; ok {
		o.OnElicitation = func(context.Context, json.RawMessage) (json.RawMessage, error) { return nil, nil }
	}
	if _, ok := options["onUserDialog"]; ok {
		o.OnUserDialog = func(context.Context, json.RawMessage) (json.RawMessage, error) { return nil, nil }
	}
	raw, ok := options["hooks"]
	if !ok {
		return
	}
	var events claudesdk.Record[[]struct {
		Matcher   claudesdk.Opt[string]  `json:"matcher"`
		Hooks     []string               `json:"hooks"`
		Timeout   claudesdk.Opt[float64] `json:"timeout"`
		OnFailure claudesdk.Opt[string]  `json:"onFailure"`
	}]
	if err := json.Unmarshal(raw, &events); err != nil {
		t.Fatal(err)
	}
	hooks := claudesdk.Record[[]claudesdk.HookCallbackMatcher]{}
	for _, e := range events {
		groups := []claudesdk.HookCallbackMatcher{}
		for _, g := range e.Value {
			m := claudesdk.HookCallbackMatcher{Matcher: g.Matcher, Timeout: g.Timeout, OnFailure: g.OnFailure, Hooks: make([]claudesdk.HookCallback, len(g.Hooks))}
			groups = append(groups, m)
		}
		hooks = append(hooks, claudesdk.Field[[]claudesdk.HookCallbackMatcher]{Key: e.Key, Value: groups})
	}
	o.Hooks = claudesdk.Value(hooks)
}
