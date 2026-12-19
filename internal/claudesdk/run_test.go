package claudesdk_test

import (
	"context"
	"encoding/json"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
)

// runs steps the core over each CLI process of a recording, on the recording's clock, and returns the run effects
// of each process in order.
func runs(t *testing.T, e corpus.Entry) [][]string {
	t.Helper()
	var procs [][]string
	for proc, spec := range e.Scenario.Queries {
		var o claudesdk.Options
		if len(e.Scenario.Callbacks.CanUseTool) > 0 {
			o.CanUseTool = func(context.Context, json.RawMessage) (json.RawMessage, error) { return nil, nil }
		}
		l, err := claudesdk.Prepare(o, nil)
		if err != nil {
			t.Fatal(err)
		}
		log := &effectLog{}
		s := claudesdk.Begin(l, claudesdk.Beginning{StringPrompt: spec.Prompt == sdkparity.PromptString}, log)
		s = claudesdk.Step(s, claudesdk.Send{Message: claudesdk.StringPrompt("x")}, log)
		for _, ev := range e.Recording.Wire {
			at := int64(ev.T * float64(time.Millisecond))
			switch {
			case ev.Proc != proc:
			case ev.Dir == sdkparity.DirOut && ev.Line != nil && !ev.Unterminated:
				s = claudesdk.Step(s, claudesdk.Line{At: at, Text: ev.Line}, log)
			case ev.Dir == sdkparity.DirExit && ev.Code != nil:
				s = claudesdk.Step(s, claudesdk.Exited{At: at, Code: claudesdk.Value(*ev.Code)}, log)
			case ev.Dir == sdkparity.DirDeath:
				s = claudesdk.Step(s, claudesdk.Exited{At: at, Signal: "SIGKILL"}, log)
			}
		}
		procs = append(procs, slices.DeleteFunc(log.lines, func(l string) bool { return !strings.HasPrefix(l, "run-") }))
	}
	return procs
}

// TestRunsOpenAndEndInTurnOverEveryRecording: in every recording each run the core opens ends once before the next
// opens, and a CLI that exited leaves no run open, so a driver that turns runs into rows never folds two runs into one.
func TestRunsOpenAndEndInTurnOverEveryRecording(t *testing.T) {
	for _, e := range corpus.Load(t) {
		if e.Recording == nil {
			continue
		}
		for proc, effects := range runs(t, e) {
			exited := slices.ContainsFunc(e.Recording.Wire, func(ev sdkparity.WireEvent) bool {
				return ev.Proc == proc && (ev.Dir == sdkparity.DirExit || ev.Dir == sdkparity.DirDeath)
			})
			open := false
			for i, l := range effects {
				if opens := strings.HasPrefix(l, "run-opened"); opens == open {
					t.Errorf("%s proc %d: effect %d is %q with a run open=%v: %q", e.Name, proc, i, l, open, effects)
					break
				}
				open = !open
			}
			if open && exited {
				t.Errorf("%s proc %d: the CLI exited with a run open: %q", e.Name, proc, effects)
			}
		}
	}
}

// TestRunsEndAsTheSpecSays: each run of a frames recording ends where docs/internal/sdk-contract/frames.md says, and
// a turn the CLI starts on its own opens as the CLI's.
func TestRunsEndAsTheSpecSays(t *testing.T) {
	want := map[string][]string{
		"frames/keep-alive":                      {"run-opened false", "run-ended idle"},
		"frames/self-started-turn":               {"run-opened false", "run-ended idle", "run-opened true", "run-ended idle"},
		"frames/probe-run-end-self-started-turn": {"run-opened false", "run-ended idle", "run-opened true", "run-ended idle"},
		"frames/requires-action-after-result":    {"run-opened false", "run-ended idle"},
		"frames/probe-run-end-without-running":   {"run-opened false", "run-ended result"},
		"frames/error-result-without-idle":       {"run-opened false", "run-ended result"},
		"frames/probe-run-end-error-result-exit": {"run-opened false", "run-ended exit"},
		"frames/result-without-idle":             {"run-opened false", "run-ended ceiling"},
	}
	for _, e := range corpus.Load(t) {
		w, ok := want[e.Name]
		if !ok {
			continue
		}
		delete(want, e.Name)
		if got := runs(t, e)[0]; !slices.Equal(got, w) {
			t.Errorf("%s: runs %q, want %q", e.Name, got, w)
		}
	}
	for name := range want {
		t.Errorf("%s is not recorded", name)
	}
}

// TestTheCeilingEndsARunThatGetsNoIdle: a result with no idle behind it ends the run, and so stdin, at the ceiling
// after the result, or at the milliseconds the CLI's environment sets in RunCeilingEnv.
func TestTheCeilingEndsARunThatGetsNoIdle(t *testing.T) {
	const resultAt = int64(5 * time.Second)
	for _, tc := range []struct {
		name    string
		env     []string
		ceiling time.Duration
	}{
		{"default", nil, claudesdk.RunCeiling},
		{"from the environment", []string{claudesdk.RunCeilingEnv + "=1000"}, time.Second},
	} {
		t.Run(tc.name, func(t *testing.T) {
			l, err := claudesdk.Prepare(claudesdk.Options{
				Env:        tc.env,
				CanUseTool: func(context.Context, json.RawMessage) (json.RawMessage, error) { return nil, nil },
			}, nil)
			if err != nil {
				t.Fatal(err)
			}
			log := &effectLog{}
			s := claudesdk.Begin(l, claudesdk.Beginning{StringPrompt: true}, log)
			for _, ev := range []claudesdk.Event{
				claudesdk.Send{Message: claudesdk.StringPrompt("x")},
				claudesdk.EndInput{},
				claudesdk.Line{At: resultAt - 1, Text: []byte(`{"type":"system","subtype":"session_state_changed","state":"running","sdk_host_only":true}`)},
				claudesdk.Line{At: resultAt, Text: []byte(`{"type":"result","subtype":"success","is_error":false}`)},
				claudesdk.Tick{At: resultAt + int64(tc.ceiling) - 1},
			} {
				s = claudesdk.Step(s, ev, log)
			}
			if slices.Contains(log.lines, "close-input") {
				t.Fatalf("stdin ended before the ceiling: %q", log.lines)
			}
			log.lines = nil
			claudesdk.Step(s, claudesdk.Tick{At: resultAt + int64(tc.ceiling)}, log)
			if want := []string{"run-ended ceiling", "close-input"}; !slices.Equal(log.lines, want) {
				t.Fatalf("at the ceiling the core did %q, want %q", log.lines, want)
			}
		})
	}
}
