package corpus_test

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"io/fs"
	"maps"
	"net/http"
	"net/http/httptest"
	"reflect"
	"regexp"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/fakeclaudeapi"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
)

func TestEveryScenarioIsValid(t *testing.T) {
	names, err := corpus.ScenarioNames()
	if err != nil {
		t.Fatal(err)
	}
	m, err := corpus.Manifest()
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
		sc, err := sdkparity.ParseScenario(path, data, m)
		if err != nil {
			t.Error(err)
			continue
		}
		if _, err := fakeclaudeapi.ScenarioScript(sc); err != nil {
			t.Error(err)
		}
	}
}

// unsentBodyBytes is the most of a response body go1.27.1's net/http holds back until the handler returns: 3,947
// bytes written at once, 4,096 in small writes. The longest scripted reply streams 1,529.
const unsentBodyBytes = 3947

func TestEveryUnheldReplyReachesTheCLIInOneWrite(t *testing.T) {
	for _, e := range corpus.Load(t) {
		rules, err := fakeclaudeapi.ScenarioScript(e.Scenario)
		if err != nil {
			t.Fatal(err)
		}
		for i, rule := range rules {
			if rule.Reply.Hold != nil || rule.Reply.Error != nil {
				continue
			}
			m := fakeclaudeapi.New()
			m.Script([]fakeclaudeapi.Rule{rule})
			m.RecordRequests()
			body, _ := json.Marshal(map[string]any{"model": "claude-opus-5-5", "stream": true, "tools": []map[string]string{{"name": "Bash"}},
				"messages": []map[string]any{{"role": "user", "content": rule.When.Prompt}}})
			reply := httptest.NewRecorder()
			m.ServeHTTP(reply, httptest.NewRequest(http.MethodPost, "/v1/messages", bytes.NewReader(body)))
			var answered struct {
				By string `json:"answered_by"`
			}
			if err := json.Unmarshal(m.Requests(nil)[0], &answered); err != nil || answered.By != "rule:0" {
				t.Fatalf("%s: model[%d] answered its own prompt as %q (%v), want rule:0", e.Name, i, answered.By, err)
			}
			if n := reply.Body.Len(); n > unsentBodyBytes {
				t.Errorf("%s: model[%d]'s reply streams %d bytes, more than the %d net/http sends in one write, so the CLI can run its tool before it reads message_delta; shorten the reply or hold it after content_block_stop:<last index>", e.Name, i, n, unsentBodyBytes)
			}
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

func TestEveryFixtureIsRecordedAndScrubbed(t *testing.T) {
	names, err := corpus.FixtureNames()
	if err != nil {
		t.Fatal(err)
	}
	for _, name := range names {
		spec, err := corpus.FS.ReadFile("fixtures/" + name + ".json")
		if err != nil {
			t.Fatal(err)
		}
		rec, err := sdkparity.ReadRecording(corpus.FS, "fixtures/"+name)
		if err != nil {
			t.Errorf("fixtures/%s has no recording; run go run ./scripts/sdk-parity fixture %s: %v", name, name, err)
			continue
		}
		sum := sha256.Sum256(spec)
		if got := hex.EncodeToString(sum[:]); rec.Meta.ScenarioSHA256 != got || rec.Meta.Scenario != name {
			t.Errorf("fixtures/%s changed after it was recorded; run go run ./scripts/sdk-parity fixture %s", name, name)
		}
		for _, long := range sdkparity.LongStrings(rec, scenarioText(t, spec)) {
			t.Errorf("fixtures/%s/%s %s holds a %d-byte string the scrub missed: %.80q", name, long.File, long.Path, len(long.Value), long.Value)
		}
	}
}

func TestEveryManifestRowIsClassified(t *testing.T) {
	m, err := corpus.Manifest()
	if err != nil {
		t.Fatal(err)
	}
	pin, err := corpus.FS.ReadFile("pin.json")
	if err != nil {
		t.Fatal(err)
	}
	var p struct{ SDK string }
	if err := json.Unmarshal(pin, &p); err != nil {
		t.Fatal(err)
	}
	if m.SDK != p.SDK {
		t.Fatalf("manifest.json is SDK %s and pin.json names %s; run go run ./scripts/sdk-parity manifest %s", m.SDK, p.SDK, p.SDK)
	}
	files, err := corpus.ClassificationFiles()
	if err != nil {
		t.Fatal(err)
	}
	c := sdkparity.Classify(m, files)
	for _, problem := range c.Problems {
		t.Error(problem)
	}
	recorded := map[string]bool{}
	for _, e := range corpus.Load(t) {
		recorded[e.Name] = e.Recording != nil
	}
	for name, l := range c.PlannedScenarios {
		if !recorded[name] {
			t.Errorf("%s: %s is no recorded scenario; delete the line", l, name)
		}
	}
}

func TestManifestHoldsWhatTheRecordingsExercise(t *testing.T) {
	m, err := corpus.Manifest()
	if err != nil {
		t.Fatal(err)
	}
	var recordings []sdkparity.Recording
	for _, e := range corpus.Load(t) {
		if e.Recording == nil {
			continue
		}
		recordings = append(recordings, *e.Recording)
		for _, id := range m.Exercised(e.Scenario, *e.Recording) {
			if !m.Declares(id) {
				t.Errorf("recordings/%s exercises %s, which manifest.json lacks; run go run ./scripts/sdk-parity manifest %s", e.Name, id, m.SDK)
			}
		}
	}
	shown := map[string]bool{}
	for _, row := range m.CaptureRows(recordings) {
		shown[row.ID] = true
	}
	for _, row := range m.Rows {
		if row.Kind == "capture" && !shown[row.ID] {
			t.Errorf("manifest.json holds %s and no recording shows it; run go run ./scripts/sdk-parity manifest %s", row.ID, m.SDK)
		}
		delete(shown, row.ID)
	}
	for id := range shown {
		t.Errorf("the recordings show %s and manifest.json lacks it; run go run ./scripts/sdk-parity manifest %s", id, m.SDK)
	}
}

// TestEveryRuleProbeIsGenerated ties the probes to the manifest: each stdout kind gets a run-end probe and each
// control request the CLI may send gets an answer probe, so a row a bump adds fails here until sdk-parity probes
// writes its probe.
func TestEveryRuleProbeIsGenerated(t *testing.T) {
	m, err := corpus.Manifest()
	if err != nil {
		t.Fatal(err)
	}
	files, err := corpus.ClassificationFiles()
	if err != nil {
		t.Fatal(err)
	}
	want, err := sdkparity.ProbeNames(m, sdkparity.Classify(m, files))
	if err != nil {
		t.Fatal(err)
	}
	names, err := corpus.ScenarioNames()
	if err != nil {
		t.Fatal(err)
	}
	have := slices.DeleteFunc(names, func(name string) bool { return !sdkparity.IsProbe(name) })
	for _, name := range want {
		if !slices.Contains(have, name) {
			t.Errorf("the manifest calls for %s; run go run ./scripts/sdk-parity probes", name)
		}
	}
	for _, name := range have {
		if !slices.Contains(want, name) {
			t.Errorf("%s is a probe the manifest no longer calls for; run go run ./scripts/sdk-parity probes", name)
		}
	}

	bumped := m
	bumped.Rows = append(slices.Clone(m.Rows),
		sdkparity.ManifestRow{ID: "wire.stdout:system/new_kind"},
		sdkparity.ManifestRow{ID: "capture.stdout:new_frame"},
		sdkparity.ManifestRow{ID: "capture.control_inbound:new_request"},
	)
	bumped.Sort()
	files = maps.Clone(files)
	files["mcp"] = append(slices.Clone(files["mcp"]), "capture.control_inbound:new_request planned\n"...)
	after, err := sdkparity.ProbeNames(bumped, sdkparity.Classify(bumped, files))
	if err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{"frames/probe-wire.stdout-system-new_kind", "frames/probe-capture.stdout-new_frame", "mcp/probe-capture.control_inbound-new_request"} {
		if !slices.Contains(after, name) || slices.Contains(want, name) {
			t.Errorf("a manifest with a new row does not call for the new probe %s", name)
		}
	}
	if len(after) != len(want)+3 {
		t.Errorf("three new rows call for %d probes instead of %d", len(after), len(want)+3)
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

var machinePath = regexp.MustCompile(`/tmp/(claude-\d+|attn-sdk-parity)`)

func TestEveryRecordingIsPortable(t *testing.T) {
	err := fs.WalkDir(corpus.FS, "recordings", func(p string, d fs.DirEntry, err error) error {
		if err != nil || d.IsDir() {
			return err
		}
		data, err := corpus.FS.ReadFile(p)
		if err != nil {
			return err
		}
		if found := machinePath.Find(data); found != nil {
			t.Errorf("%s holds the machine path %s, so it compares only on the machine that recorded it; make sdkparity.PortableText replace it", p, found)
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
}

// TestScriptedFramesHaveARealExample ties every frame a cli script writes to what the real CLI sends: its kind occurs
// in a recording of the real CLI and each of its key paths occurs in some real frame of that kind, unless the step
// cites the sdk.d.ts declaration row of a frame no real recording shows.
func TestScriptedFramesHaveARealExample(t *testing.T) {
	entries := corpus.Load(t)
	real := map[string]map[string]bool{}
	for _, e := range entries {
		if e.Scenario.CLI != nil || e.Recording == nil {
			continue
		}
		for _, line := range e.Recording.Lines(sdkparity.DirOut) {
			kind := sdkparity.FrameKind(line)
			if real[kind] == nil {
				real[kind] = map[string]bool{}
			}
			for _, p := range keyPaths(t, line) {
				real[kind][p] = true
			}
		}
	}
	for _, e := range entries {
		if e.Scenario.CLI == nil {
			continue
		}
		for i, step := range e.Scenario.CLI.Steps {
			frame := step.Frame()
			if step.Cancel {
				frame = json.RawMessage(`{"type":"control_cancel_request","request_id":""}`)
			}
			if frame == nil || step.Declared != "" {
				continue
			}
			kind := sdkparity.FrameKind(frame)
			paths, ok := real[kind]
			if !ok {
				t.Errorf("%s: cli[%d] writes %s, which no recording of the real CLI shows; cite its sdk.d.ts row with \"declared\"", e.Name, i, kind)
				continue
			}
			for _, p := range keyPaths(t, frame) {
				if !paths[p] {
					t.Errorf("%s: cli[%d] writes %s with %s, which no real %s frame has", e.Name, i, kind, p, kind)
				}
			}
		}
	}
}

func keyPaths(t *testing.T, line json.RawMessage) []string {
	t.Helper()
	var v any
	if err := json.Unmarshal(line, &v); err != nil {
		t.Fatal(err)
	}
	var paths []string
	var walk func(string, any)
	walk = func(at string, v any) {
		switch v := v.(type) {
		case map[string]any:
			for k, e := range v {
				paths = append(paths, at+"."+k)
				walk(at+"."+k, e)
			}
		case []any:
			for _, e := range v {
				walk(at+"[]", e)
			}
		}
	}
	walk("", v)
	return paths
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
