package streamjson_test

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/sdkparity"
)

const scriptedSession = "00000000-0000-4000-8000-000000000101"

type step = map[string]any

func expect(kind string) step { return step{"expect": kind} }

func emit(frame map[string]any) step {
	frame["session_id"] = scriptedSession
	return step{"emit": frame}
}

func initialized(version string) step {
	return step{"answer": map[string]any{"type": "control_response", "response": map[string]any{
		"subtype": "success", "request_id": "",
		"response": map[string]any{"claude_code_version": version, "models": []any{map[string]any{"value": "opus"}}, "mcp_servers_applied": true},
	}}}
}

func state(s string) step {
	return emit(map[string]any{"type": "system", "subtype": "session_state_changed", "state": s, "sdk_host_only": true})
}

func systemInit() step {
	return emit(map[string]any{"type": "system", "subtype": "init", "model": "claude-opus-5-5"})
}

func assistant(text string) step {
	return emit(map[string]any{"type": "assistant", "parent_tool_use_id": nil, "message": map[string]any{
		"id": "msg_" + strings.ReplaceAll(text, " ", "_"), "type": "message", "role": "assistant", "model": "claude-opus-5-5",
		"content": []any{map[string]any{"type": "text", "text": text}}, "stop_reason": nil, "usage": map[string]any{"input_tokens": 1, "output_tokens": 1},
	}})
}

func result(text string, cost float64) step {
	return emit(map[string]any{"type": "result", "subtype": "success", "is_error": false, "result": text, "num_turns": 1,
		"terminal_reason": "completed", "total_cost_usd": cost, "usage": map[string]any{"input_tokens": 1, "output_tokens": 1},
		"modelUsage": map[string]any{}, "permission_denials": []any{}})
}

func backgroundTasks(ids ...string) step {
	tasks := []any{}
	for _, id := range ids {
		tasks = append(tasks, map[string]any{"task_id": id, "task_type": "local_agent", "description": "look around"})
	}
	return emit(map[string]any{"type": "system", "subtype": "background_tasks_changed", "tasks": tasks})
}

func keepAlive() step { return step{"emit": map[string]any{"type": "keep_alive"}} }

// scripted is a world whose claude runs a CLI script, gated so the test lets it write one line at a time.
func scripted(t *testing.T, steps ...step) *world {
	t.Helper()
	dir := filepath.Join(t.TempDir(), "attn-chat")
	if err := os.Mkdir(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(dir, "wire.json")
	data, err := json.Marshal(map[string]any{
		"queries": []any{map[string]any{"prompt": "stream", "steps": []any{map[string]any{"end": "input"}}}},
		"cli":     steps,
	})
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, data, 0o644); err != nil {
		t.Fatal(err)
	}
	w := newWorld(t, stand{scenario: path, gated: true}, "")
	w.start()
	return w
}

// answered is the part of a turn the script plays once the CLI reads its prompt.
func answered(text string, cost float64) []step {
	return []step{state("running"), systemInit(), assistant(text), result(text, cost), state("idle")}
}

func kinds(entries []chatlog.Entry) []string {
	var out []string
	for _, e := range entries {
		switch d := e.Data.(type) {
		case chatlog.User:
			out = append(out, "user "+d.Text)
		case chatlog.End:
			out = append(out, strings.TrimSpace("end "+string(d.Outcome)+" "+d.StopReason+" "+d.Reason))
		case chatlog.Notice:
			out = append(out, "notice "+string(d.Event))
		default:
			out = append(out, string(e.Data.Kind()))
		}
	}
	return out
}

func requireKinds(t *testing.T, w *world, want ...string) {
	t.Helper()
	if got := kinds(w.entries()); !slices.Equal(got, want) {
		t.Fatalf("the chat holds\n%s\nwant\n%s", strings.Join(got, "\n"), strings.Join(want, "\n"))
	}
}

func stdinKinds(w *world) []string {
	var out []string
	for _, line := range w.stdin() {
		out = append(out, sdkparity.FrameKind(line))
	}
	return out
}

func TestARestartBatchWithATurnClaudeStartedItselfEndsEachRunInOrder(t *testing.T) {
	steps := []step{expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user")}
	steps = append(steps, answered("built it", 0.01)...)
	steps = append(steps, answered("the build passed", 0.02)...)
	w := scripted(t, steps...)
	w.deliver("first", "build it", harness.VoiceUser)
	w.release(1)
	w.passed(2)
	w.life.end()
	w.release(10)
	w.written(11)
	w.start()
	w.until("both runs end", "", func(j journalRead) bool { return j.written >= 11 })
	requireKinds(t, w, "user build it", "end answered completed", "end answered completed")
	ends := []float64{}
	for _, e := range w.entries() {
		if end, ok := e.Data.(chatlog.End); ok {
			ends = append(ends, end.Cost.Amount)
		}
	}
	if !slices.Equal(ends, []float64{0.01, 0.02}) {
		t.Fatalf("the runs end with costs %v, want the turn's 0.01 first and Claude's own turn's 0.02 after it", ends)
	}
}

func TestASteerWhileBackgroundWorkRunsGoesAtLaterAndTheRunEndsOnce(t *testing.T) {
	w := scripted(t,
		expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user"),
		state("running"), systemInit(), assistant("started a subagent"), backgroundTasks("agent-1"), result("started a subagent", 0.01),
		expect("user"), assistant("here is the answer"), result("here is the answer", 0.02), backgroundTasks(), state("idle"),
	)
	w.deliver("first", "look around", harness.VoiceUser)
	w.release(1)
	w.passed(2)
	w.deliver("steer", "and the tests too", harness.VoiceUser)
	w.release(5)
	w.passed(3)
	w.release(4)
	w.until("the run ends", "", func(j journalRead) bool { return j.written >= 10 })
	requireKinds(t, w, "user look around", "user and the tests too", "end answered completed")
	lines := w.stdin()
	var steer struct {
		Priority string `json:"priority"`
	}
	if err := json.Unmarshal(lines[len(lines)-1], &steer); err != nil || steer.Priority != "later" {
		t.Fatalf("the steer went to Claude as %s, want it at priority later", lines[len(lines)-1])
	}
}

func TestAPromptThatArrivesDuringAnIdleStopStartsTheNextAgent(t *testing.T) {
	steps := []step{expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user")}
	steps = append(steps, answered("hello", 0.01)...)
	steps = append(steps, keepAlive())
	w := scripted(t, steps...)
	w.deliver("first", "say hello", harness.VoiceUser)
	w.release(6)
	first := w.until("the turn ends", "", func(j journalRead) bool { return j.written >= 6 }).Journal.Host
	w.fireIdle()
	w.deliver("second", "say it again", harness.VoiceUser)
	w.release(1)
	w.release(6)
	w.until("the next agent answers", first, func(j journalRead) bool { return j.written >= 6 })
	requireKinds(t, w, "user say hello", "end answered completed", "user say it again", "end answered completed")
	if got, want := stdinKinds(w), []string{"control_request/initialize", "user", "control_request/initialize", "user"}; !slices.Equal(got, want) {
		t.Fatalf("Claude read %v, want each prompt read by its own agent: %v", got, want)
	}
}

func TestAStateThisBuildCannotReadEndsTheAgentAndTheNextPromptResumes(t *testing.T) {
	steps := []step{expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user")}
	steps = append(steps, answered("hello", 0.01)...)
	w := scripted(t, steps...)
	w.deliver("first", "say hello", harness.VoiceUser)
	w.release(6)
	first := w.until("the turn ends", "", func(j journalRead) bool { return j.written >= 6 }).Journal.Host
	w.life.end()
	if _, err := w.chat().Commit(context.Background(), chatlog.Batch{State: []byte(`{"schema":1,"from_a_later_build":true}`)}); err != nil {
		t.Fatal(err)
	}
	w.start()
	w.until("the agent exits", "", func(j journalRead) bool { return j.exited })
	w.deliver("second", "say it again", harness.VoiceUser)
	w.release(6)
	w.until("the next agent answers", first, func(j journalRead) bool { return j.written >= 6 })
	requireKinds(t, w, "user say hello", "end answered completed", "user say it again", "end answered completed")
	spawns, _, err := sdkparity.ReadProcessLogs(w.tap)
	if err != nil || len(spawns) != 2 {
		t.Fatalf("read %d spawns: %v", len(spawns), err)
	}
	if !slices.Contains(spawns[1].Argv, "--resume="+scriptedSession) {
		t.Fatalf("the next agent started as %q, want it to resume the conversation", spawns[1].Argv)
	}
}

func TestAnAgentThatDiesMidTurnEndsTheRunCutShort(t *testing.T) {
	w := scripted(t, expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user"),
		state("running"), assistant("half an answer"), step{"exit": 1})
	w.deliver("first", "say hello", harness.VoiceUser)
	w.release(3)
	w.until("the agent exits", "", func(j journalRead) bool { return j.exited })
	requireKinds(t, w, "user say hello", "end cut_short")
}

func TestAnInterruptBeforeTheInitializeAnswerSendsNoInterrupt(t *testing.T) {
	w := scripted(t, expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI))
	w.deliver("first", "say hello", harness.VoiceUser)
	if err := w.h.Interrupt(context.Background(), session, "stop"); err != nil {
		t.Fatal(err)
	}
	w.release(1)
	w.until("the initialize answer", "", func(j journalRead) bool { return j.written >= 1 })
	w.fireIdle()
	w.until("the agent exits", "", func(j journalRead) bool { return j.exited })
	if got := stdinKinds(w); !slices.Equal(got, []string{"control_request/initialize"}) {
		t.Fatalf("Claude read %v, want only the initialize request", got)
	}
	requireKinds(t, w, "notice interrupted")
}

func TestAClaudeOlderThanTheFloorFailsTheStoredPromptsUnsent(t *testing.T) {
	w := scripted(t, expect("control_request/initialize"), initialized("2.1.0"))
	w.deliver("first", "say hello", harness.VoiceUser)
	w.release(1)
	w.until("the agent exits", "", func(j journalRead) bool { return j.exited })
	requireKinds(t, w, "user say hello", "end failed unsent")
	if got := stdinKinds(w); !slices.Equal(got, []string{"control_request/initialize"}) {
		t.Fatalf("Claude read %v, want only the initialize request", got)
	}
	end := w.entries()[1].Data.(chatlog.End)
	if !strings.Contains(end.Message, "2.1.0") || !strings.Contains(end.Message, claudesdk.Floor) {
		t.Fatalf("the failed run says %q, want it to name the version found and the floor", end.Message)
	}
}

func TestAChatWhoseAgentCannotBePreparedFailsTheStoredPromptsUnsent(t *testing.T) {
	w := newWorld(t, stand{}, "")
	w.noClaude = true
	w.start()
	custody := w.h.Conversation(harness.SessionFacts{Session: session}).Deliver(context.Background(), harness.Input{ID: "first", Text: "say hello", Voice: harness.VoiceUser})
	if custody.Outcome != harness.Taken {
		t.Fatalf("deliver: %+v", custody)
	}
	requireKinds(t, w, "user say hello", "end failed unsent")
	if end := w.entries()[1].Data.(chatlog.End); !strings.Contains(end.Message, errNoClaude.Error()) {
		t.Fatalf("the failed run says %q, want it to say why the agent could not start", end.Message)
	}
}

func switchAnswer(response map[string]any) step {
	response["request_id"] = ""
	return step{"answer": map[string]any{"type": "control_response", "response": response}}
}

func modelNotices(w *world) []chatlog.Notice {
	var out []chatlog.Notice
	for _, e := range w.entries() {
		if n, ok := e.Data.(chatlog.Notice); ok && n.Event == chatlog.NoticeModel {
			out = append(out, n)
		}
	}
	return out
}

func TestAModelPickedInALiveChatReachesClaudeBeforeTheNextPrompt(t *testing.T) {
	steps := []step{expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user")}
	steps = append(steps, answered("hello", 0.01)...)
	steps = append(steps,
		expect("control_request/set_model"), switchAnswer(map[string]any{"subtype": "success", "response": map[string]any{"model": "opus"}}),
		expect("control_request/apply_flag_settings"), switchAnswer(map[string]any{"subtype": "success"}),
		expect("user"))
	steps = append(steps, answered("hello again", 0.02)...)
	w := scripted(t, steps...)
	w.deliver("first", "say hello", harness.VoiceUser)
	w.release(6)
	w.until("the turn ends", "", func(j journalRead) bool { return j.written >= 6 })
	if _, err := w.h.Model(context.Background(), session, "opus", "high"); err != nil {
		t.Fatal(err)
	}
	w.deliver("second", "say it again", harness.VoiceUser)
	w.release(7)
	w.until("the next turn ends", "", func(j journalRead) bool { return j.written >= 13 })
	requireKinds(t, w, "user say hello", "end answered completed", "notice model", "notice model", "user say it again", "end answered completed")
	if got, want := stdinKinds(w), []string{"control_request/initialize", "user", "control_request/set_model", "control_request/apply_flag_settings", "user"}; !slices.Equal(got, want) {
		t.Fatalf("Claude read %v, want the model, then the effort, then the prompt: %v", got, want)
	}
	lines := w.stdin()
	var asked struct {
		Request struct {
			Model    string          `json:"model"`
			Settings json.RawMessage `json:"settings"`
		} `json:"request"`
	}
	if err := json.Unmarshal(lines[2], &asked); err != nil || asked.Request.Model != "opus" {
		t.Fatalf("Claude was asked %s, want set_model to opus", lines[2])
	}
	if err := json.Unmarshal(lines[3], &asked); err != nil || string(asked.Request.Settings) != `{"effortLevel":"high"}` {
		t.Fatalf("Claude was asked %s, want the effort high", lines[3])
	}
	settled := modelNotices(w)[1]
	if want := (chatlog.Model{Harness: claudeChat.ID(), ID: "opus", Effort: "high"}); settled.Model == nil || *settled.Model != want || settled.Text != "" {
		t.Fatalf("the pick settled as %+v, want %+v", settled, want)
	}
}

func TestAModelClaudeRefusesSaysSoAndThePromptStillGoes(t *testing.T) {
	steps := []step{expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user")}
	steps = append(steps, answered("hello", 0.01)...)
	steps = append(steps, expect("control_request/set_model"), switchAnswer(map[string]any{"subtype": "error", "error": "no model opus here"}), expect("user"))
	steps = append(steps, answered("hello again", 0.02)...)
	w := scripted(t, steps...)
	w.deliver("first", "say hello", harness.VoiceUser)
	w.release(6)
	w.until("the turn ends", "", func(j journalRead) bool { return j.written >= 6 })
	if _, err := w.h.Model(context.Background(), session, "opus", ""); err != nil {
		t.Fatal(err)
	}
	w.deliver("second", "say it again", harness.VoiceUser)
	w.release(6)
	w.until("the next turn ends", "", func(j journalRead) bool { return j.written >= 12 })
	requireKinds(t, w, "user say hello", "end answered completed", "notice model", "notice model", "user say it again", "end answered completed")
	if got, want := stdinKinds(w), []string{"control_request/initialize", "user", "control_request/set_model", "user"}; !slices.Equal(got, want) {
		t.Fatalf("Claude read %v, want one switch and then the prompt: %v", got, want)
	}
	if refused := modelNotices(w)[1]; !strings.Contains(refused.Text, "no model opus here") || refused.Model == nil || refused.Model.ID != "claude-opus-5-5" {
		t.Fatalf("the refused pick shows %+v, want Claude's reason and the model the agent kept", refused)
	}
}

func TestAChatLaunchedWithNoModelSettlesOnTheModelClaudeReports(t *testing.T) {
	steps := []step{expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user")}
	steps = append(steps, answered("hello", 0.01)...)
	w := scripted(t, steps...)
	if _, err := w.h.Launch(context.Background(), harness.LaunchRequest{Session: session, Dir: w.work, InitialPrompt: "say hello", Lifecycle: "first"}); err != nil {
		t.Fatal(err)
	}
	w.release(6)
	w.until("the turn ends", "", func(j journalRead) bool { return j.written >= 6 })
	requireKinds(t, w, "notice model", "user say hello", "end answered completed", "notice model")
	settled := modelNotices(w)[1]
	if want := (chatlog.Model{Harness: claudeChat.ID(), ID: "claude-opus-5-5"}); settled.Model == nil || *settled.Model != want || settled.Text != "" {
		t.Fatalf("the launch settled as %+v, want %+v", settled, want)
	}
}
