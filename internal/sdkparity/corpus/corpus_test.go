package corpus_test

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"reflect"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
)

func TestEveryScenarioIsValid(t *testing.T) {
	names, err := corpus.ScenarioNames()
	if err != nil {
		t.Fatal(err)
	}
	if len(names) == 0 {
		t.Fatal("the corpus has no scenarios")
	}
	for _, name := range names {
		path := "scenarios/" + name + ".json"
		data, err := corpus.FS.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := sdkparity.ParseScenario(path, data, sdkparity.Manifest{}); err != nil {
			t.Error(err)
		}
	}
}

func TestEveryScenarioHasItsRecording(t *testing.T) {
	scenarios, err := corpus.ScenarioNames()
	if err != nil {
		t.Fatal(err)
	}
	recordings, err := corpus.RecordingNames()
	if err != nil {
		t.Fatal(err)
	}
	for _, name := range recordings {
		if !slices.Contains(scenarios, name) {
			t.Errorf("recordings/%s has no scenario; delete it or restore scenarios/%s.json", name, name)
		}
	}
	for _, e := range corpus.Load(t) {
		if e.Recording == nil {
			t.Errorf("%s has no recording; run go run ./scripts/sdk-parity record %s", e.Name, e.Name)
			continue
		}
		sum := sha256.Sum256(e.Data)
		if got := hex.EncodeToString(sum[:]); e.Recording.Meta.ScenarioSHA256 != got || e.Recording.Meta.Scenario != e.Name {
			t.Errorf("%s changed after it was recorded; run go run ./scripts/sdk-parity record %s", e.Name, e.Name)
		}
	}
}

func TestEveryDeviationNamesAScenario(t *testing.T) {
	names, err := corpus.ScenarioNames()
	if err != nil {
		t.Fatal(err)
	}
	for _, d := range sdkparity.Deviations() {
		if !slices.ContainsFunc(names, d.Applies) {
			t.Errorf("deviation %s: scenario glob %q matches no scenario; scenario names are <family>/<name>", d.Name, d.Scenarios)
		}
	}
}

func TestEveryRecordingYieldsItsStdout(t *testing.T) {
	for _, e := range corpus.Load(t) {
		if e.Recording == nil {
			continue
		}
		for _, d := range sdkparity.CheckYielded(*e.Recording) {
			t.Errorf("recordings/%s yielded what its stdout does not hold: %s", e.Name, d)
		}
	}
}

func TestEveryRecordingIsScrubbed(t *testing.T) {
	for _, e := range corpus.Load(t) {
		if e.Recording == nil {
			continue
		}
		for _, long := range sdkparity.LongStrings(*e.Recording, scenarioText(t, e.Data)) {
			t.Errorf("recordings/%s/%s %s holds a %d-byte string the scrub missed, longer than sdkparity.ScrubThreshold (%d); add its key to the scrub list: %.80q",
				e.Name, long.File, long.Path, len(long.Value), sdkparity.ScrubThreshold, long.Value)
		}
		scrubbed := sdkparity.Scrub(*e.Recording)
		for i, ev := range e.Recording.Wire {
			unscrubbed(t, e.Name, "wire.jsonl", i, ev.Line, scrubbed.Wire[i].Line)
		}
		for _, c := range []struct {
			file          string
			have, rescrub []json.RawMessage
		}{
			{"yielded.jsonl", e.Recording.Yielded, scrubbed.Yielded},
			{"callbacks.jsonl", e.Recording.Callbacks, scrubbed.Callbacks},
			{"calls.jsonl", e.Recording.Calls, scrubbed.Calls},
			{"errors.jsonl", e.Recording.Errors, scrubbed.Errors},
			{"api.jsonl", e.Recording.API, scrubbed.API},
		} {
			for i := range c.have {
				unscrubbed(t, e.Name, c.file, i, c.have[i], c.rescrub[i])
			}
		}
	}
}

func unscrubbed(t *testing.T, name, file string, i int, have, rescrubbed json.RawMessage) {
	t.Helper()
	if have == nil {
		return
	}
	var a, b any
	if json.Unmarshal(have, &a) != nil || json.Unmarshal(rescrubbed, &b) != nil {
		return
	}
	if !reflect.DeepEqual(a, b) {
		t.Errorf("recordings/%s/%s line %d holds text the scrub now replaces; run go run ./scripts/sdk-parity record %s", name, file, i+1, name)
	}
}

func scenarioText(t *testing.T, data []byte) []string {
	t.Helper()
	var v any
	if err := json.Unmarshal(data, &v); err != nil {
		t.Fatal(err)
	}
	var text []string
	var walk func(any)
	walk = func(v any) {
		switch v := v.(type) {
		case string:
			text = append(text, v)
		case []any:
			for _, e := range v {
				walk(e)
			}
		case map[string]any:
			for _, e := range v {
				walk(e)
			}
		}
	}
	walk(v)
	return text
}
