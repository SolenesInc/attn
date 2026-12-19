package main_test

import (
	"encoding/base64"
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
	"github.com/victorarias/attn/internal/testworld"
)

func TestVisionCheckAnswersAsTheHeadlessRecordingShows(t *testing.T) {
	t.Parallel()
	const scenario = "headless/vision-check"
	var e corpus.Entry
	for _, entry := range corpus.Load(t) {
		if entry.Name == scenario {
			e = entry
		}
	}
	if e.Recording == nil {
		t.Fatalf("the corpus has no recording of %s", scenario)
	}
	var sc struct {
		Queries []struct {
			Options struct {
				Model string `json:"model"`
			} `json:"options"`
			Steps []struct {
				Send struct {
					Content []struct {
						Text   string `json:"text"`
						Source struct {
							Data string `json:"data"`
						} `json:"source"`
					} `json:"content"`
				} `json:"send"`
			} `json:"steps"`
		} `json:"queries"`
	}
	if err := json.Unmarshal(e.Data, &sc); err != nil || len(sc.Queries) != 1 || len(sc.Queries[0].Steps) == 0 || len(sc.Queries[0].Steps[0].Send.Content) != 2 {
		t.Fatalf("%s is not one query that sends a question and an image: %v", scenario, err)
	}
	q := sc.Queries[0]
	question, image := q.Steps[0].Send.Content[0].Text, q.Steps[0].Send.Content[1].Source.Data
	png, err := base64.StdEncoding.DecodeString(image)
	if err != nil {
		t.Fatal(err)
	}

	s := testworld.NewStack(t)
	root := t.TempDir()
	bin, tap, shot := filepath.Join(root, "bin"), filepath.Join(root, "tap"), filepath.Join(root, "shot.png")
	for _, dir := range []string{bin, tap} {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.WriteFile(shot, png, 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(testworld.FakeAgentBinary(t), filepath.Join(bin, "claude")); err != nil {
		t.Fatal(err)
	}
	corpusDir, err := filepath.Abs("../../internal/sdkparity/corpus")
	if err != nil {
		t.Fatal(err)
	}
	if err := fakeagent.WriteClaudeStream(bin, fakeagent.ClaudeStream{
		Scenario:  filepath.Join(corpusDir, "scenarios", scenario+".json"),
		Recording: filepath.Join(corpusDir, "recordings", scenario),
		Out:       tap,
	}); err != nil {
		t.Fatal(err)
	}

	run := s.Run(testworld.Invocation{
		Args: []string{"vision-check", shot, question, "--model", q.Options.Model, "--json"},
		Env:  []string{"PATH=" + bin + string(os.PathListSeparator) + "/usr/bin:/bin"},
	})
	var answer struct {
		Answer   string  `json:"answer"`
		Model    string  `json:"model"`
		CostUSD  float64 `json:"cost_usd"`
		NumTurns int     `json:"num_turns"`
	}
	if run.Code != 0 || json.Unmarshal([]byte(run.Stdout), &answer) != nil {
		t.Fatalf("vision-check = %+v, want one JSON answer", run)
	}
	var want struct {
		Type         string  `json:"type"`
		Result       string  `json:"result"`
		TotalCostUSD float64 `json:"total_cost_usd"`
		NumTurns     int     `json:"num_turns"`
	}
	for _, line := range e.Recording.Yielded {
		if json.Unmarshal(line, &want) == nil && want.Type == "result" {
			break
		}
	}
	if answer.Answer != want.Result || answer.CostUSD != want.TotalCostUSD || answer.NumTurns != want.NumTurns || answer.Model != q.Options.Model {
		t.Errorf("vision-check answered %+v, want the recorded %q at $%v in %d turns on %s", answer, want.Result, want.TotalCostUSD, want.NumTurns, q.Options.Model)
	}
	spawns, wires, err := sdkparity.ReadProcessLogs(tap)
	if err != nil || len(spawns) != 1 {
		t.Fatalf("claude started %d times (%v), want once", len(spawns), err)
	}
	if got := spawns[0].Argv[1:]; !slices.Equal(got, e.Recording.Spawns[0].Argv) {
		t.Errorf("claude started as %q, want the reference's %q", got, e.Recording.Spawns[0].Argv)
	}
	if !slices.Contains(spawns[0].Env, "CLAUDE_CODE_ENTRYPOINT=attn") {
		t.Errorf("claude started without naming attn as its entrypoint")
	}
	initialize := slices.IndexFunc(wires[0], func(e sdkparity.WireEvent) bool {
		return e.Dir == sdkparity.DirIn && sdkparity.FrameKind(e.Line) == "control_request/initialize"
	})
	var sent struct {
		Request struct {
			Title string `json:"title"`
		} `json:"request"`
	}
	if initialize < 0 || json.Unmarshal(wires[0][initialize].Line, &sent) != nil || sent.Request.Title == "" {
		t.Errorf("vision-check gave claude no session title, so it asks the model for one beside the question (TestVisionCheckOnRealClaudeAsksTheModelOnce)")
	}
	result := slices.IndexFunc(wires[0], func(e sdkparity.WireEvent) bool {
		var frame struct {
			Type string `json:"type"`
		}
		return e.Dir == sdkparity.DirOut && json.Unmarshal(e.Line, &frame) == nil && frame.Type == "result"
	})
	if end := slices.IndexFunc(wires[0], func(e sdkparity.WireEvent) bool { return e.Dir == sdkparity.DirStdinEnd }); result < 0 || end < result {
		t.Errorf("vision-check ended claude's stdin at event %d, before the result at %d; the reference keeps it open until the result", end, result)
	}
}
