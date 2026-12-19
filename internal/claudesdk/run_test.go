package claudesdk_test

import (
	"context"
	"encoding/json"
	"maps"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
)

func allowAll(context.Context, string, json.RawMessage, claudesdk.ToolPermissionOptions) (*claudesdk.PermissionResult, error) {
	return nil, nil
}

// runEffects steps the core over each CLI process of a recording, on the recording's clock, with a string prompt's
// end of input where the SDK takes it, and returns each process's run and stdin-end effects in order.
func runEffects(t *testing.T, e corpus.Entry) [][]string {
	t.Helper()
	var procs [][]string
	for proc, spec := range e.Scenario.Queries {
		var o claudesdk.Options
		if len(e.Scenario.Callbacks.CanUseTool) > 0 {
			o.CanUseTool = allowAll
		}
		l, err := claudesdk.Prepare(o, nil)
		if err != nil {
			t.Fatal(err)
		}
		log := &effectLog{}
		stringPrompt := spec.Prompt == sdkparity.PromptString
		s := claudesdk.Begin(l, claudesdk.Beginning{StringPrompt: stringPrompt}, log)
		s = claudesdk.Step(s, claudesdk.Send{Message: claudesdk.StringPrompt("x")}, log)
		if stringPrompt {
			s = claudesdk.Step(s, claudesdk.EndInput{}, log)
		}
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
		procs = append(procs, slices.DeleteFunc(log.lines, func(l string) bool {
			return !strings.HasPrefix(l, "run-") && l != "close-input"
		}))
	}
	return procs
}

// runEnds is where docs/internal/sdk-contract/frames.md says each run of these recordings ends, and so stdin under a
// string prompt; a turn the CLI starts on its own opens as the CLI's.
var runEnds = map[string][]string{
	"frames/keep-alive":                      {"run-opened false", "run-ended idle"},
	"frames/self-started-turn":               {"run-opened false", "run-ended idle", "run-opened true", "run-ended idle"},
	"frames/probe-run-end-self-started-turn": {"run-opened false", "run-ended idle", "run-opened true", "run-ended idle"},
	"frames/requires-action-after-result":    {"run-opened false", "run-ended idle"},
	"frames/probe-run-end-without-running":   {"run-opened false", "run-ended result", "close-input"},
	"frames/error-result-without-idle":       {"run-opened false", "run-ended result", "close-input"},
	"frames/probe-run-end-error-result-exit": {"run-opened false", "run-ended exit"},
	"frames/result-without-idle":             {"run-opened false", "run-ended ceiling", "close-input"},
}

// TestRunsOpenAndEndInTurnOverEveryRecording: in every recording each run the core opens ends once before the next
// opens, and a CLI that exited leaves no run open, so a driver that turns runs into rows never folds two runs into
// one; the runs of the recordings in runEnds end where the spec says.
func TestRunsOpenAndEndInTurnOverEveryRecording(t *testing.T) {
	unseen := maps.Clone(runEnds)
	for _, e := range corpus.Load(t) {
		if e.Recording == nil {
			continue
		}
		procs := runEffects(t, e)
		for proc, effects := range procs {
			exited := slices.ContainsFunc(e.Recording.Wire, func(ev sdkparity.WireEvent) bool {
				return ev.Proc == proc && (ev.Dir == sdkparity.DirExit || ev.Dir == sdkparity.DirDeath)
			})
			open := false
			for i, l := range effects {
				if l == "close-input" {
					continue
				}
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
		if want, ok := runEnds[e.Name]; ok {
			delete(unseen, e.Name)
			if !slices.Equal(procs[0], want) {
				t.Errorf("%s: %q, want %q", e.Name, procs[0], want)
			}
		}
	}
	for name := range unseen {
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
			l, err := claudesdk.Prepare(claudesdk.Options{Env: tc.env, CanUseTool: allowAll}, nil)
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
