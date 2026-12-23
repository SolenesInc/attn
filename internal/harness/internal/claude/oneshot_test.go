package claude

import (
	"bytes"
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/headless"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
)

func TestMain(m *testing.M) {
	switch filepath.Base(os.Args[0]) {
	case "claude", fakeagent.ClaudeExitObserverName:
		fakeagent.Main()
	}
	os.Exit(m.Run())
}

func TestOneShotsAnswerAsTheHeadlessRecordingsShow(t *testing.T) {
	t.Setenv(headless.EnvVar, "on")
	for _, name := range []string{"headless/one-shot-text", "headless/one-shot-output-schema"} {
		t.Run(name, func(t *testing.T) {
			e := corpusEntry(t, name)
			claude, tap, work := recordedClaude(t, name)
			got, err := headless.RunOneShot(context.Background(), claudeCLI{}, claude, []string{"PATH=/usr/bin:/bin", "HOME=" + work}, oneShotOf(t, e))
			if err != nil {
				t.Fatalf("the one-shot failed: %v\n%s", err, got.FailureOutput)
			}
			want := recordedResult(t, *e.Recording)
			if got.Text != strings.TrimSpace(want.Result) || !sameJSON(got.Structured, want.StructuredOutput) {
				t.Errorf("the one-shot answered %q with %s, want the recorded %q with %s", got.Text, got.Structured, want.Result, want.StructuredOutput)
			}
			wantUsage := harness.OneShotUsage{
				In: want.Usage.allInputTokens(), Out: want.Usage.OutputTokens, CacheRead: want.Usage.CacheReadInputTokens,
				CacheWrite: want.Usage.CacheCreationInputTokens, CostUSD: want.TotalCostUSD,
				ModelTime: time.Duration(want.DurationAPIMs) * time.Millisecond, Turns: want.NumTurns,
			}
			if got.Usage != wantUsage {
				t.Errorf("the one-shot reported %+v, want the recorded %+v", got.Usage, wantUsage)
			}
			spawn := onlySpawn(t, tap)
			if !slices.Equal(spawn.Argv[1:], e.Recording.Spawns[0].Argv) {
				t.Errorf("claude started as %q, want the reference's %q", spawn.Argv[1:], e.Recording.Spawns[0].Argv)
			}
			for _, pair := range []string{"CLAUDE_CODE_ENTRYPOINT=attn", "CLAUDE_AGENT_SDK_VERSION=" + claudesdk.Pinned.SDK} {
				if !slices.Contains(spawn.Env, pair) {
					t.Errorf("claude started without %s", pair)
				}
			}
			if title := initializeTitle(t, tap); title == "" {
				t.Errorf("claude was given no session title, so it asks the model for one beside the one-shot")
			}
		})
	}
}

type recordedOneShot struct {
	Options struct {
		Model        string `json:"model"`
		Effort       string `json:"effort"`
		MaxTurns     int    `json:"maxTurns"`
		SystemPrompt string `json:"systemPrompt"`
		OutputFormat struct {
			Schema json.RawMessage `json:"schema"`
		} `json:"outputFormat"`
	} `json:"options"`
	Steps []struct {
		Send string `json:"send"`
	} `json:"steps"`
}

func oneShotOf(t *testing.T, e corpus.Entry) harness.OneShotRequest {
	t.Helper()
	var sc struct {
		Queries []recordedOneShot `json:"queries"`
	}
	if err := json.Unmarshal(e.Data, &sc); err != nil || len(sc.Queries) != 1 || len(sc.Queries[0].Steps) == 0 {
		t.Fatalf("%s is not one query that sends a prompt: %v", e.Name, err)
	}
	q := sc.Queries[0]
	return harness.OneShotRequest{
		Model: q.Options.Model, Effort: q.Options.Effort, System: q.Options.SystemPrompt, Input: q.Steps[0].Send,
		Schema: q.Options.OutputFormat.Schema, Bound: harness.Bound{MaxTurns: q.Options.MaxTurns},
	}
}

func corpusEntry(t *testing.T, name string) corpus.Entry {
	t.Helper()
	for _, e := range corpus.Load(t) {
		if e.Name == name && e.Recording != nil {
			return e
		}
	}
	t.Fatalf("the corpus has no recording of %s", name)
	return corpus.Entry{}
}

// recordedClaude links this test binary as claude, set to play the reference's recording of scenario, and returns
// its path, the folder its process logs go to and a work folder.
func recordedClaude(t *testing.T, scenario string) (claude, tap, work string) {
	t.Helper()
	self, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	corpusDir, err := filepath.Abs("../../../sdkparity/corpus")
	if err != nil {
		t.Fatal(err)
	}
	root := t.TempDir()
	bin, tap, work := filepath.Join(root, "bin"), filepath.Join(root, "tap"), filepath.Join(root, "work")
	for _, dir := range []string{bin, tap, work} {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
	}
	claude = filepath.Join(bin, "claude")
	if err := os.Symlink(self, claude); err != nil {
		t.Fatal(err)
	}
	stream := fakeagent.ClaudeStream{
		Scenario:  filepath.Join(corpusDir, "scenarios", scenario+".json"),
		Recording: filepath.Join(corpusDir, "recordings", scenario),
		Out:       tap,
	}
	if err := fakeagent.WriteClaudeStream(bin, stream); err != nil {
		t.Fatal(err)
	}
	return claude, tap, work
}

type recordedResultFrame struct {
	Type   string `json:"type"`
	Result string `json:"result"`
	claudeResultMeta
}

func recordedResult(t *testing.T, rec sdkparity.Recording) recordedResultFrame {
	t.Helper()
	for _, line := range slices.Backward(rec.Yielded) {
		var frame recordedResultFrame
		if json.Unmarshal(line, &frame) == nil && frame.Type == "result" {
			return frame
		}
	}
	t.Fatalf("the recording of %s yields no result", rec.Meta.Scenario)
	return recordedResultFrame{}
}

func onlySpawn(t *testing.T, tap string) sdkparity.ProcessSpawn {
	t.Helper()
	spawns, _, err := sdkparity.ReadProcessLogs(tap)
	if err != nil || len(spawns) != 1 {
		t.Fatalf("claude started %d times (%v), want once", len(spawns), err)
	}
	return spawns[0]
}

// initializeTitle is the session title in the initialize request the one claude process logged to tap read. Without
// one, Claude Code 2.1.353 asks the model for a title beside the query (TestARealClaudeOneShotAsksTheModelOnce).
func initializeTitle(t *testing.T, tap string) string {
	t.Helper()
	_, wires, err := sdkparity.ReadProcessLogs(tap)
	if err != nil || len(wires) != 1 {
		t.Fatalf("claude logged %d wires (%v), want one", len(wires), err)
	}
	for _, e := range wires[0] {
		var frame struct {
			Request struct {
				Title string `json:"title"`
			} `json:"request"`
		}
		if e.Dir == sdkparity.DirIn && sdkparity.FrameKind(e.Line) == "control_request/initialize" && json.Unmarshal(e.Line, &frame) == nil {
			return frame.Request.Title
		}
	}
	t.Fatal("claude read no initialize request")
	return ""
}

func sameJSON(a, b json.RawMessage) bool {
	var x, y bytes.Buffer
	if len(a) == 0 || len(b) == 0 {
		return len(a) == len(b)
	}
	return json.Compact(&x, a) == nil && json.Compact(&y, b) == nil && bytes.Equal(x.Bytes(), y.Bytes())
}
