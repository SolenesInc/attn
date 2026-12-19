package claudesdk_test

import (
	"encoding/json"
	"reflect"
	"strings"
	"testing"
	"unicode/utf8"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
)

// kindsViews are the typed views of the kinds family, by the kind each one reads.
var kindsViews = map[string]func(claudesdk.Message) (any, error){
	"active_goal":                     func(m claudesdk.Message) (any, error) { return m.ActiveGoal() },
	"conversation_reset":              func(m claudesdk.Message) (any, error) { return m.ConversationReset() },
	"prompt_suggestion":               func(m claudesdk.Message) (any, error) { return m.PromptSuggestion() },
	"system/control_request_progress": func(m claudesdk.Message) (any, error) { return m.ControlRequestProgress() },
	"system/files_persisted":          func(m claudesdk.Message) (any, error) { return m.FilesPersisted() },
	"system/informational":            func(m claudesdk.Message) (any, error) { return m.Informational() },
	"system/memory_recall":            func(m claudesdk.Message) (any, error) { return m.MemoryRecall() },
	"system/mirror_error":             func(m claudesdk.Message) (any, error) { return m.MirrorError() },
	"system/notification":             func(m claudesdk.Message) (any, error) { return m.Notification() },
	"system/thinking_tokens":          func(m claudesdk.Message) (any, error) { return m.ThinkingTokens() },
	"system/worker_shutting_down":     func(m claudesdk.Message) (any, error) { return m.WorkerShuttingDown() },
	"tool_progress":                   func(m claudesdk.Message) (any, error) { return m.ToolProgress() },
	"tool_use_summary":                func(m claudesdk.Message) (any, error) { return m.ToolUseSummary() },
}

type kindsYields struct {
	effectLog
	got []claudesdk.Message
}

func (k *kindsYields) Yield(y claudesdk.Yield) { k.got = append(k.got, y.Message) }

// TestEveryRecordedKindReadsThroughItsView: each line of a viewed kind a scenario recorded reaches the caller as a
// message its view reads, holding the CLI's value for every field the view names, and every other view refuses it.
func TestEveryRecordedKindReadsThroughItsView(t *testing.T) {
	read := map[string]int{}
	for _, e := range corpus.Load(t) {
		if e.Recording == nil || strings.Contains(e.Name, "/probe-") {
			continue
		}
		for _, ev := range e.Recording.Wire {
			if ev.Dir != sdkparity.DirOut || ev.Line == nil || ev.Unterminated || !utf8.Valid(ev.Line) {
				continue
			}
			l, err := claudesdk.Prepare(claudesdk.Options{}, nil)
			if err != nil {
				t.Fatal(err)
			}
			fx := &kindsYields{}
			s := claudesdk.Begin(l, claudesdk.Beginning{}, fx)
			claudesdk.Step(s, claudesdk.Line{Text: ev.Line}, fx)
			for _, m := range fx.got {
				if _, viewed := kindsViews[m.Kind()]; !viewed {
					continue
				}
				read[m.Kind()]++
				for kind, view := range kindsViews {
					v, err := view(m)
					if kind != m.Kind() {
						if err == nil {
							t.Errorf("%s seq %d: the %s view read a %s message", e.Name, ev.Seq, kind, m.Kind())
						}
						continue
					}
					if err != nil {
						t.Errorf("%s seq %d: %v", e.Name, ev.Seq, err)
						continue
					}
					assertViewHoldsTheLine(t, e.Name, ev.Seq, v, m.Raw)
				}
			}
		}
	}
	for kind := range kindsViews {
		if read[kind] == 0 {
			t.Errorf("no recording shows a %s line", kind)
		}
	}
}

func assertViewHoldsTheLine(t *testing.T, scenario string, seq int, view any, raw json.RawMessage) {
	t.Helper()
	encoded, err := json.Marshal(view)
	if err != nil {
		t.Fatal(err)
	}
	var viewed map[string]any
	if err := json.Unmarshal(encoded, &viewed); err != nil {
		t.Fatal(err)
	}
	var line map[string]json.RawMessage
	if err := json.Unmarshal(raw, &line); err != nil {
		t.Fatal(err)
	}
	for key, got := range viewed {
		written, ok := line[key]
		if !ok {
			t.Errorf("%s seq %d: the view holds %s, which the CLI did not write", scenario, seq, key)
			continue
		}
		var want any
		if err := json.Unmarshal(written, &want); err != nil {
			t.Fatal(err)
		}
		if !reflect.DeepEqual(got, want) {
			t.Errorf("%s seq %d: the view holds %s %v, the CLI wrote %v", scenario, seq, key, got, want)
		}
	}
}
