package sdkparity_test

import (
	"encoding/json"
	"testing"

	"github.com/victorarias/attn/internal/sdkparity"
)

func TestDeviationsHoldOnEveryProcess(t *testing.T) {
	devs, err := sdkparity.ParseDeviations(`
double-sigterm  */*  lifecycle  repeated-sigterm   -  reason
error-text      */*  errors     message-text       -  reason
group-kill      */*  lifecycle  signal-after-exit  -  reason
`)
	if err != nil {
		t.Fatal(err)
	}
	signal := func(proc int, name string) sdkparity.WireEvent {
		return sdkparity.WireEvent{Proc: proc, Dir: sdkparity.DirSignal, Signal: name}
	}
	exit := func(proc, code int) sdkparity.WireEvent {
		return sdkparity.WireEvent{Proc: proc, Dir: sdkparity.DirExit, Code: &code}
	}
	errorLine := func(name, message string) json.RawMessage {
		return json.RawMessage(`{"source":"query","name":"` + name + `","message":"` + message + `"}`)
	}
	cases := []struct {
		name        string
		want, got   sdkparity.Recording
		differences int
	}{
		{"reference sends SIGTERM twice on the first process",
			sdkparity.Recording{Wire: []sdkparity.WireEvent{signal(0, "SIGTERM"), signal(0, "SIGTERM"), exit(0, 0)}},
			sdkparity.Recording{Wire: []sdkparity.WireEvent{signal(0, "SIGTERM"), exit(0, 0)}}, 0},
		{"reference sends SIGTERM twice on a later process",
			sdkparity.Recording{Wire: []sdkparity.WireEvent{exit(0, 0), signal(1, "SIGTERM"), signal(1, "SIGTERM"), exit(1, 0)}},
			sdkparity.Recording{Wire: []sdkparity.WireEvent{exit(0, 0), signal(1, "SIGTERM"), exit(1, 0)}}, 0},
		{"one SIGTERM to each of two processes is not repeated",
			sdkparity.Recording{Wire: []sdkparity.WireEvent{signal(0, "SIGTERM"), signal(1, "SIGTERM"), exit(0, 0), exit(1, 0)}},
			sdkparity.Recording{Wire: []sdkparity.WireEvent{signal(0, "SIGTERM"), exit(0, 0), exit(1, 0)}}, 1},
		{"port kills the group after the first process exits",
			sdkparity.Recording{Wire: []sdkparity.WireEvent{exit(0, 0)}},
			sdkparity.Recording{Wire: []sdkparity.WireEvent{exit(0, 0), signal(0, "SIGKILL")}}, 0},
		{"port kills the group after a later process exits",
			sdkparity.Recording{Wire: []sdkparity.WireEvent{exit(0, 0), exit(1, 0)}},
			sdkparity.Recording{Wire: []sdkparity.WireEvent{exit(0, 0), exit(1, 0), signal(1, "SIGKILL")}}, 0},
		{"a live process is signalled after another process exited",
			sdkparity.Recording{Wire: []sdkparity.WireEvent{exit(0, 0), signal(1, "SIGTERM"), exit(1, 0)}},
			sdkparity.Recording{Wire: []sdkparity.WireEvent{exit(0, 0), signal(1, "SIGTERM"), exit(1, 0)}}, 0},
		{"port never signals a process the reference signalled",
			sdkparity.Recording{Wire: []sdkparity.WireEvent{exit(0, 0), signal(1, "SIGTERM"), exit(1, 0)}},
			sdkparity.Recording{Wire: []sdkparity.WireEvent{exit(0, 0), exit(1, 0)}}, 1},
		{"port words an error its own way",
			sdkparity.Recording{Errors: []json.RawMessage{errorLine("AbortError", "Operation aborted")}},
			sdkparity.Recording{Errors: []json.RawMessage{errorLine("AbortError", "the query was aborted")}}, 0},
		{"port reports another kind of error",
			sdkparity.Recording{Errors: []json.RawMessage{errorLine("AbortError", "Operation aborted")}},
			sdkparity.Recording{Errors: []json.RawMessage{errorLine("Error", "Operation aborted")}}, 1},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			diffs := sdkparity.Diff("lifecycle/abort", sdkparity.Normalize(c.want), sdkparity.Normalize(c.got), sdkparity.Replay, devs)
			if len(diffs) != c.differences {
				t.Errorf("%d differences, want %d: %v", len(diffs), c.differences, diffs)
			}
		})
	}
}

func TestTheAccountsTierComparesYieldedMessagesByKindInEachThread(t *testing.T) {
	assistant := func(text string, parent string) json.RawMessage {
		parentID := "null"
		if parent != "" {
			parentID = `"` + parent + `"`
		}
		return json.RawMessage(`{"type":"assistant","parent_tool_use_id":` + parentID + `,"message":{"content":[{"type":"text","text":"` + text + `"}]}}`)
	}
	result := json.RawMessage(`{"type":"result","subtype":"success","result":"ok"}`)
	cases := []struct {
		name        string
		want, got   []json.RawMessage
		differences int
	}{
		{"the model words its reply another way",
			[]json.RawMessage{assistant("ok", ""), result},
			[]json.RawMessage{assistant("Ok.", ""), result}, 0},
		{"a subagent's message comes before the main thread's",
			[]json.RawMessage{assistant("main", ""), assistant("sub", "toolu_1"), result},
			[]json.RawMessage{assistant("sub", "toolu_1"), assistant("main", ""), result}, 0},
		{"the model thinks long enough to report its thinking tokens in one run only",
			[]json.RawMessage{json.RawMessage(`{"type":"system","subtype":"thinking_tokens"}`), assistant("ok", ""), result},
			[]json.RawMessage{assistant("ok", ""), result}, 0},
		{"the port yields a message more",
			[]json.RawMessage{assistant("ok", ""), result},
			[]json.RawMessage{assistant("ok", ""), assistant("ok", ""), result}, 1},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			diffs := sdkparity.Diff("turns/one-word-reply", sdkparity.Normalize(sdkparity.Recording{Yielded: c.want}), sdkparity.Normalize(sdkparity.Recording{Yielded: c.got}), sdkparity.Accounts, nil)
			if len(diffs) != c.differences {
				t.Errorf("%d differences, want %d: %v", len(diffs), c.differences, diffs)
			}
		})
	}
}
