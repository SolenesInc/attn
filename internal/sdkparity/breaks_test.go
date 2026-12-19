package sdkparity_test

import (
	"encoding/json"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/sdkparity"
)

func TestNewBreaksAreErrorAnswersAndSilencesTheRecordingLacks(t *testing.T) {
	line := func(dir, text string) sdkparity.WireEvent {
		return sdkparity.WireEvent{Dir: dir, Line: json.RawMessage(text)}
	}
	ask := func(dir, id, subtype string) sdkparity.WireEvent {
		return line(dir, `{"type":"control_request","request_id":"`+id+`","request":{"subtype":"`+subtype+`"}}`)
	}
	answer := func(dir, id, subtype string) sdkparity.WireEvent {
		return line(dir, `{"type":"control_response","response":{"subtype":"`+subtype+`","request_id":"`+id+`"}}`)
	}
	cancel := func(dir, id string) sdkparity.WireEvent {
		return line(dir, `{"type":"control_cancel_request","request_id":"`+id+`"}`)
	}
	result := func(subtype string, isError bool) sdkparity.WireEvent {
		return line(sdkparity.DirOut, `{"type":"result","subtype":"`+subtype+`","is_error":`+map[bool]string{true: "true", false: "false"}[isError]+`}`)
	}
	wire := func(events ...sdkparity.WireEvent) sdkparity.Recording { return sdkparity.Recording{Wire: events} }
	in, out := sdkparity.DirIn, sdkparity.DirOut
	cases := []struct {
		name      string
		want, got sdkparity.Recording
		added     []string
	}{
		{"an error answer the recording holds too",
			wire(ask(in, "1", "background_tasks"), answer(out, "1", "error")),
			wire(ask(in, "1", "background_tasks"), answer(out, "1", "error")), nil},
		{"the CLI refuses a request it answered at the pin",
			wire(ask(in, "1", "initialize"), answer(out, "1", "success")),
			wire(ask(in, "1", "initialize"), answer(out, "1", "error")),
			[]string{"the CLI answered initialize with an error (1 in this run, 0 in the recording)"}},
		{"the SDK refuses a request the CLI newly sends",
			wire(),
			wire(ask(out, "a", "new_request"), answer(in, "a", "error")),
			[]string{"the SDK answered new_request with an error (1 in this run, 0 in the recording)"}},
		{"the CLI never answers a request",
			wire(ask(in, "1", "mcp_status"), answer(out, "1", "success")),
			wire(ask(in, "1", "mcp_status")),
			[]string{"the CLI never answered mcp_status (1 in this run, 0 in the recording)"}},
		{"the SDK never answers a request the CLI sends",
			wire(),
			wire(ask(out, "a", "can_use_tool")),
			[]string{"the SDK never answered can_use_tool (1 in this run, 0 in the recording)"}},
		{"a cancelled request needs no answer",
			wire(),
			wire(ask(out, "a", "can_use_tool"), cancel(out, "a")), nil},
		{"one request id in two processes",
			wire(sdkparity.WireEvent{Proc: 0, Dir: in, Line: ask(in, "1", "initialize").Line}, sdkparity.WireEvent{Proc: 0, Dir: out, Line: answer(out, "1", "success").Line},
				sdkparity.WireEvent{Proc: 1, Dir: in, Line: ask(in, "1", "initialize").Line}, sdkparity.WireEvent{Proc: 1, Dir: out, Line: answer(out, "1", "success").Line}),
			wire(sdkparity.WireEvent{Proc: 0, Dir: in, Line: ask(in, "1", "initialize").Line}, sdkparity.WireEvent{Proc: 0, Dir: out, Line: answer(out, "1", "success").Line},
				sdkparity.WireEvent{Proc: 1, Dir: in, Line: ask(in, "1", "initialize").Line}),
			[]string{"the CLI never answered initialize (1 in this run, 0 in the recording)"}},
		{"an error result",
			wire(result("success", false)),
			wire(result("error_during_execution", true)),
			[]string{"the CLI reported an error result error_during_execution (1 in this run, 0 in the recording)"}},
		{"a refusal the recording holds once happens twice",
			wire(result("success", true)),
			wire(result("success", true), result("success", true)),
			[]string{"the CLI reported an error result success (2 in this run, 1 in the recording)"}},
		{"the query ends with an error",
			sdkparity.Recording{Errors: []json.RawMessage{json.RawMessage(`{"source":"query","name":"AbortError"}`)}},
			sdkparity.Recording{Errors: []json.RawMessage{json.RawMessage(`{"source":"query","name":"AbortError"}`), json.RawMessage(`{"source":"startup","name":"Error"}`)}},
			[]string{"startup ended with Error (1 in this run, 0 in the recording)"}},
		{"a break the run no longer shows",
			wire(ask(in, "1", "initialize"), answer(out, "1", "error")),
			wire(ask(in, "1", "initialize"), answer(out, "1", "success")), nil},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			if added := sdkparity.NewBreaks(c.want, c.got); !slices.Equal(added, c.added) {
				t.Errorf("new breaks %q, want %q", added, c.added)
			}
		})
	}
}
