package claudesdk_test

import (
	"encoding/json"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
	"github.com/victorarias/attn/internal/sdkparity/portdriver"
)

// TestInForceScenariosReplayOnTheKernel is the kernel replay tier: the contract core alone, stepped over each
// recording in force, writes the reference's stdin and yields what the reference yielded. Signals are the driver's
// timers, not the core's, so both sides leave them out.
func TestInForceScenariosReplayOnTheKernel(t *testing.T) {
	for _, e := range corpus.InForce(t) {
		t.Run(e.Name, func(t *testing.T) {
			want := withoutSignals(*e.Recording)
			sdkparity.Compare(t, want, kernelReplay(t, e.Scenario, want), sdkparity.Replay)
		})
	}
}

func withoutSignals(r sdkparity.Recording) sdkparity.Recording {
	r.Wire = slices.DeleteFunc(slices.Clone(r.Wire), func(e sdkparity.WireEvent) bool { return e.Dir == sdkparity.DirSignal })
	return r
}

// kernel steps one query's core over the recorded CLI and records what the core did as a recording.
type kernel struct {
	t       *testing.T
	state   claudesdk.State
	proc    int
	pending []sdkparity.WireEvent
	at      int64
	got     *sdkparity.Recording
	seen    map[string]int
}

func kernelReplay(t *testing.T, sc sdkparity.Scenario, rec sdkparity.Recording) sdkparity.Recording {
	t.Helper()
	got := sdkparity.Recording{Meta: rec.Meta}
	host := portdriver.HostEnv(sc)
	for proc, spec := range sc.Queries {
		var o claudesdk.Options
		if len(spec.Options) > 0 {
			options, err := portdriver.ResolveMarkers(spec.Options, host)
			if err != nil {
				t.Fatal(err)
			}
			if err := json.Unmarshal(options, &o); err != nil {
				t.Fatal(err)
			}
		}
		l, err := claudesdk.Prepare(o, host)
		if err != nil {
			t.Fatal(err)
		}
		got.Spawns = append(got.Spawns, sdkparity.Spawn{Argv: l.Args, Env: sdkparity.EnvDelta(host, l.Env), Cwd: rec.Spawns[proc].Cwd})
		k := &kernel{t: t, proc: proc, got: &got, seen: map[string]int{}}
		for _, ev := range rec.Wire {
			if ev.Proc == proc {
				k.pending = append(k.pending, ev)
			}
		}
		k.state = claudesdk.Begin(l, claudesdk.Beginning{Seed: uint64(proc), StringPrompt: spec.Prompt == sdkparity.PromptString}, k)
		steps := spec.Steps
		if spec.Prompt == sdkparity.PromptString {
			k.step(claudesdk.Send{Message: claudesdk.StringPrompt(steps[0].Send.Text)})
			k.step(claudesdk.EndInput{})
			steps = steps[1:]
		}
		awaited := map[string]int{}
		for _, s := range steps {
			switch {
			case s.Send != nil:
				k.step(claudesdk.Send{Message: streamed(*s.Send)})
			case s.Await != "":
				awaited[s.Await]++
				for k.seen[s.Await] < awaited[s.Await] && k.feed() {
				}
			case s.End == sdkparity.EndInput:
				k.step(claudesdk.EndInput{})
			case s.End == sdkparity.EndThrow || s.End == sdkparity.EndAbort:
				k.step(claudesdk.Abort{})
			case s.End == sdkparity.EndClose || s.End == sdkparity.EndReturn:
				k.step(claudesdk.Close{})
			default:
				t.Fatalf("kernel replay has no step %+v", s)
			}
		}
		for k.feed() {
		}
	}
	return got
}

func streamed(s sdkparity.Send) claudesdk.UserMessage {
	if len(s.Message) > 0 {
		return claudesdk.UserMessage{Raw: s.Message}
	}
	line, _ := json.Marshal(struct {
		Type    string `json:"type"`
		Message struct {
			Role    string `json:"role"`
			Content string `json:"content"`
		} `json:"message"`
		ParentToolUseID *string `json:"parent_tool_use_id"`
	}{Type: "user", Message: struct {
		Role    string `json:"role"`
		Content string `json:"content"`
	}{"user", s.Text}})
	return claudesdk.UserMessage{Raw: line}
}

func (k *kernel) step(ev claudesdk.Event) { k.state = claudesdk.Step(k.state, ev, k) }

// feed gives the core the next thing the recorded CLI did, and reports whether there was one.
func (k *kernel) feed() bool {
	if len(k.pending) == 0 {
		return false
	}
	ev := k.pending[0]
	k.pending = k.pending[1:]
	k.at = int64(ev.T * 1e6)
	switch ev.Dir {
	case sdkparity.DirOut:
		k.got.Wire = append(k.got.Wire, ev)
		if ev.Unterminated {
			return true
		}
		text := []byte(ev.Line)
		if ev.Raw != nil {
			text = []byte(*ev.Raw)
		}
		k.step(claudesdk.Line{At: k.at, Text: text})
	case sdkparity.DirStderr:
		k.got.Wire = append(k.got.Wire, ev)
	case sdkparity.DirExit:
		k.got.Wire = append(k.got.Wire, ev)
		exit := claudesdk.Exited{At: k.at}
		if ev.Code != nil {
			exit.Code = claudesdk.Value(*ev.Code)
		}
		k.step(exit)
	case sdkparity.DirDeath:
		k.got.Wire = append(k.got.Wire, ev)
		k.step(claudesdk.Exited{At: k.at, Signal: "SIGKILL"})
	}
	return true
}

func (k *kernel) event(name string) { k.seen[name]++ }

func (k *kernel) Write(w claudesdk.Write) {
	k.got.Wire = append(k.got.Wire, sdkparity.WireEvent{Proc: k.proc, Dir: sdkparity.DirIn, Line: w.Line})
}

func (k *kernel) Yield(y claudesdk.Yield) {
	k.got.Yielded = append(k.got.Yielded, portdriver.YieldedLine(y.Message))
	k.event("message:" + y.Message.Type)
	if y.Message.Subtype != "" {
		k.event("message:" + y.Message.Type + "/" + y.Message.Subtype)
	}
	if y.Message.Type == "result" {
		k.event("result")
	}
}

func (k *kernel) Ask(a claudesdk.Ask) {
	k.t.Fatalf("kernel replay has no answer for %s", a.Request.Subtype())
}

func (k *kernel) Cancel(claudesdk.Cancel)       {}
func (k *kernel) Resolve(claudesdk.Resolve)     {}
func (k *kernel) RunOpened(claudesdk.RunOpened) {}
func (k *kernel) RunEnded(claudesdk.RunEnded)   {}

func (k *kernel) CloseInput() {
	k.got.Wire = append(k.got.Wire, sdkparity.WireEvent{Proc: k.proc, Dir: sdkparity.DirStdinEnd})
}

func (k *kernel) Refused(r claudesdk.Refused) { k.t.Fatalf("the core refused a step: %v", r.Err) }

func (k *kernel) Ended(e claudesdk.Ended) {
	if e.Err != nil {
		line, _ := json.Marshal(portdriver.ErrorLine("query", e.Err))
		k.got.Errors = append(k.got.Errors, line)
		k.event("error")
	}
	k.event("end")
}
