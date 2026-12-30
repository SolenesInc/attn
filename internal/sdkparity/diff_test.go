package sdkparity_test

import (
	"encoding/json"
	"strconv"
	"strings"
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

func TestReferenceRunsAreIdenticalUnlessTheCLIsWordsDiffer(t *testing.T) {
	notification := func(text string) sdkparity.Recording {
		line := json.RawMessage(`{"type":"user","message":{"role":"user","content":[{"type":"text","text":` + strconv.Quote(text) + `}]},"tool_result_meta":[{"parts":[{"kind":"wording","length":` + strconv.Itoa(len(text)) + `}]}]}`)
		request := json.RawMessage(`{"body":{"messages":[{"role":"user","content":` + strconv.Quote(text) + `}]}}`)
		return sdkparity.Recording{Wire: []sdkparity.WireEvent{sdkparity.LineEvent(sdkparity.DirOut, line)}, Yielded: []json.RawMessage{line}, API: []json.RawMessage{request}}
	}
	digest := func(c string) string { return strings.Repeat(c, 64) }
	today := " Today's date is 2026-12-19."
	run := notification("<task-notification><usage><duration_ms>812</duration_ms></usage> wrote " + digest("a") + "</task-notification> elapsed_ms: 40" + today)
	cases := []struct {
		name        string
		other       sdkparity.Recording
		differences int
	}{
		{"the same text", run, 0},
		{"other durations and another digest", notification("<task-notification><usage><duration_ms>1203</duration_ms></usage> wrote " + digest("b") + "</task-notification> elapsed_ms: 70" + today), 0},
		{"another day", notification("<task-notification><usage><duration_ms>812</duration_ms></usage> wrote " + digest("a") + "</task-notification> elapsed_ms: 40 Today's date is 2026-12-20."), 0},
		{"other words", notification("<task-notification><usage><duration_ms>812</duration_ms></usage> read " + digest("a") + "</task-notification> elapsed_ms: 40" + today), 3},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			diffs := sdkparity.Diff("background/task-notification", sdkparity.Normalize(run), sdkparity.Normalize(c.other), sdkparity.Live, nil)
			if len(diffs) != c.differences {
				t.Errorf("%d differences, want %d: %v", len(diffs), c.differences, diffs)
			}
		})
	}
}

func TestTheAccountsTierComparesWhatEachCallReturned(t *testing.T) {
	accountInfo := json.RawMessage(`{"call":"accountInfo","result":{"tokenSource":"CLAUDE_CODE_OAUTH_TOKEN","apiProvider":"firstParty"}}`)
	models := func(efforts string) json.RawMessage {
		return json.RawMessage(`{"call":"supportedModels","result":[{"value":"haiku","resolvedModel":"claude-haiku-5-5","supportedEffortLevels":[` + efforts + `]}]}`)
	}
	reference := sdkparity.Recording{Calls: []json.RawMessage{accountInfo, models(`"low","medium","high","xhigh","max"`)}}
	cases := []struct {
		name        string
		got         []json.RawMessage
		differences int
	}{
		{"the port returns the reference's answers", []json.RawMessage{accountInfo, models(`"low","medium","high","xhigh","max"`)}, 0},
		{"the port drops effort levels from the model list", []json.RawMessage{accountInfo, models(`"low"`)}, 1},
		{"the port returns no account", []json.RawMessage{json.RawMessage(`{"call":"accountInfo","result":{}}`), models(`"low","medium","high","xhigh","max"`)}, 1},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			diffs := sdkparity.Diff("control/sign-in-and-models", sdkparity.Normalize(reference), sdkparity.Normalize(sdkparity.Recording{Calls: c.got}), sdkparity.Accounts, nil)
			if len(diffs) != c.differences {
				t.Errorf("%d differences, want %d: %v", len(diffs), c.differences, diffs)
			}
		})
	}
}

func TestTheAccountsTierComparesTheKindsEachThreadYielded(t *testing.T) {
	assistant := func(text string, parent string) json.RawMessage {
		parentID := "null"
		if parent != "" {
			parentID = `"` + parent + `"`
		}
		return json.RawMessage(`{"type":"assistant","parent_tool_use_id":` + parentID + `,"message":{"content":[{"type":"text","text":"` + text + `"}]}}`)
	}
	result := json.RawMessage(`{"type":"result","subtype":"success","result":"ok"}`)
	rateLimit := json.RawMessage(`{"type":"rate_limit_event","rate_limit_info":{"status":"allowed"}}`)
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
		{"the CLI writes the rate limit event before the reply in one run and after it in the other",
			[]json.RawMessage{rateLimit, assistant("ok", ""), result},
			[]json.RawMessage{assistant("ok", ""), rateLimit, result}, 0},
		{"the model thinks in one run, so its reply comes in two assistant messages",
			[]json.RawMessage{assistant("ok", ""), result},
			[]json.RawMessage{assistant("thinking", ""), assistant("ok", ""), result}, 0},
		{"the port yields no rate limit event",
			[]json.RawMessage{assistant("ok", ""), rateLimit, result},
			[]json.RawMessage{assistant("ok", ""), result}, 1},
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

func TestNormalizeMasksOnlyTheRecordingsOwnSDKVersion(t *testing.T) {
	recording := func(metaSDK, envEntry string) sdkparity.Recording {
		return sdkparity.Recording{
			Meta:   sdkparity.Meta{SDK: metaSDK},
			Spawns: []sdkparity.Spawn{{Env: []string{envEntry}}},
		}
	}
	want := recording("0.3.356", "+CLAUDE_AGENT_SDK_VERSION=0.3.356")
	cases := []struct {
		name        string
		got         sdkparity.Recording
		differences int
	}{
		{"a newer SDK or port sending its own version matches", recording("0.3.358", "+CLAUDE_AGENT_SDK_VERSION=0.3.358"), 0},
		{"a port that sends the old recording's version instead of its own still differs", recording("0.3.358", "+CLAUDE_AGENT_SDK_VERSION=0.3.356"), 1},
		{"a port that sends an unrelated version still differs", recording("0.3.358", "+CLAUDE_AGENT_SDK_VERSION=0.3.357"), 1},
		{"a port that adds a prefix to its version still differs", recording("0.3.358", "+CLAUDE_AGENT_SDK_VERSION=v0.3.358"), 1},
		{"an SDK that renames the identity variable still differs", recording("0.3.358", "+CLAUDE_SDK_VERSION=0.3.358"), 1},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			diffs := sdkparity.Diff("turns/plain-turn", sdkparity.Normalize(want), sdkparity.Normalize(c.got), sdkparity.Replay, nil)
			if len(diffs) != c.differences {
				t.Errorf("%d differences, want %d: %v", len(diffs), c.differences, diffs)
			}
		})
	}
}

func TestNormalizeDropsPlatformEnvFromSpawnCallback(t *testing.T) {
	cb := func(env string) sdkparity.Recording {
		return sdkparity.Recording{
			Callbacks: []json.RawMessage{
				json.RawMessage(`{"callback":"spawnClaudeCodeProcess","input":{"command":"<root>/bin/claude","env":[` + env + `],"signal":true}}`),
			},
		}
	}
	want := cb(`"HOME","PATH","USER"`)
	cases := []struct {
		name        string
		got         sdkparity.Recording
		differences int
	}{
		{"macOS platform env variable is dropped", cb(`"HOME","PATH","USER","__CF_USER_TEXT_ENCODING"`), 0},
		{"a new SDK env variable still differs", cb(`"HOME","PATH","USER","CLAUDE_SDK_EXTRA"`), 1},
		{"a missing env variable still differs", cb(`"HOME","PATH"`), 1},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			diffs := sdkparity.Diff("spawn/spawn-hook", sdkparity.Normalize(want), sdkparity.Normalize(c.got), sdkparity.Replay, nil)
			if len(diffs) != c.differences {
				t.Errorf("%d differences, want %d: %v", len(diffs), c.differences, diffs)
			}
		})
	}
}
