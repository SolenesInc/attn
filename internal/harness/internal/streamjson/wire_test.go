package streamjson_test

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"reflect"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
	timelinepkg "github.com/victorarias/attn/internal/timeline"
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
		"response": map[string]any{"claude_code_version": version, "models": []any{map[string]any{"value": "opus", "resolvedModel": "claude-opus-5-5"}}, "mcp_servers_applied": true},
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

// lifecycle says what became of the user message the script read last.
func lifecycle(state string) step {
	return emit(map[string]any{"type": "command_lifecycle", "command_uuid": "", "state": state})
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
		case chatlog.Attn:
			out = append(out, "attn "+d.Text)
		case chatlog.End:
			line := strings.TrimSpace("end " + string(d.Outcome) + " " + d.StopReason + " " + d.Reason)
			if d.NotStarted {
				line += " not started"
			}
			out = append(out, line)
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
	requireKinds(t, w, "user build it", "assistant", "end answered completed", "assistant", "end answered completed")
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

func TestWordsWhileBackgroundWorkRunsReachClaudeAndTheRunEndsOnce(t *testing.T) {
	w := scripted(t,
		expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user"),
		state("running"), systemInit(), assistant("started a subagent"), backgroundTasks("agent-1"), result("started a subagent", 0.01),
		expect("user"), lifecycle("queued"), lifecycle("started"), assistant("here is the answer"), result("here is the answer", 0.02), backgroundTasks(), state("idle"),
	)
	w.deliver("first", "look around", harness.VoiceUser)
	w.release(1)
	w.passed(2)
	w.release(5)
	w.until("Claude answers and its subagent works on", "", func(j journalRead) bool { return j.written >= 6 })
	w.deliver("more", "and the tests too", harness.VoiceUser)
	w.passed(3)
	w.release(6)
	w.until("the run ends", "", func(j journalRead) bool { return j.written >= 12 })
	requireKinds(t, w, "user look around", "assistant", "user and the tests too", "assistant", "end answered completed")
}

func TestWhatAttnHasWaitingReachesAClaudeThatWaitsOnItsBackgroundWorkOnceAsOnePrompt(t *testing.T) {
	w := scripted(t,
		expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user"),
		state("running"), systemInit(), assistant("started a subagent"), backgroundTasks("agent-1"), result("started a subagent", 0.01),
		expect("user"), lifecycle("queued"), lifecycle("started"), assistant("here is the answer"), result("here is the answer", 0.02), backgroundTasks(), state("idle"),
	)
	w.deliver("first", "look around", harness.VoiceUser)
	w.release(1)
	w.passed(2)
	w.release(4)
	w.until("Claude started its subagent", "", func(j journalRead) bool { return j.written >= 5 })
	w.deliver("ring-1", "the build is red", harness.VoiceAttn)
	w.deliver("ring-2", "the review is in", harness.VoiceAttn)
	w.release(1)
	w.passed(3)
	w.release(6)
	w.until("the run ends", "", func(j journalRead) bool { return j.written >= 12 })
	requireKinds(t, w, "user look around", "assistant", "attn the build is red", "attn the review is in", "assistant", "end answered completed")
	users := slices.DeleteFunc(w.stdin(), func(line json.RawMessage) bool { return sdkparity.FrameKind(line) != "user" })
	if len(users) != 2 || !strings.Contains(string(users[1]), "the build is red") || !strings.Contains(string(users[1]), "the review is in") {
		t.Fatalf("Claude read the prompts %s, want the person's and one with both of attn's", users)
	}
}

func TestStopGivesBackWordsClaudeHasNotReadInATurnItsBackgroundWorkBegan(t *testing.T) {
	w := scripted(t,
		expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user"),
		state("running"), systemInit(), assistant("started two subagents"), backgroundTasks("agent-1", "agent-2"), result("started two subagents", 0.01),
		backgroundTasks("agent-2"), systemInit(), toolUse("toolu_make", "Bash", map[string]any{"command": "make"}),
		expect("user"), lifecycle("queued"),
		expect("control_request/interrupt"), lifecycle("cancelled"), result("stopped", 0.02), backgroundTasks(), state("idle"),
	)
	w.deliver("first", "look around", harness.VoiceUser)
	w.release(1)
	w.passed(2)
	w.release(8)
	w.until("a subagent's end starts a turn of Claude's own", "", func(j journalRead) bool { return j.written >= 9 })
	w.deliver("words", "do not push yet", harness.VoiceUser)
	w.passed(3)
	w.release(1)
	w.until("Claude queues the words", "", func(j journalRead) bool { return j.written >= 10 })
	if err := w.h.Interrupt(context.Background(), session, "stop", nil); err != nil {
		t.Fatal(err)
	}
	w.release(4)
	w.until("the run ends", "", func(j journalRead) bool { return j.written >= 14 })
	var back []string
	for _, e := range w.entries() {
		if n, ok := e.Data.(chatlog.Notice); ok && n.Event == chatlog.NoticeInterrupted {
			for _, in := range n.Withdrawn {
				back = append(back, in.Text)
			}
		}
	}
	if !slices.Equal(back, []string{"do not push yet"}) || slices.Contains(kinds(w.entries()), "user do not push yet") {
		t.Fatalf("the stop gives back %q and the chat holds %q, want the words Claude never read given back and not shown as said", back, kinds(w.entries()))
	}
}

func TestASteerClaudeDiedWithoutTakingReachesTheNextAgentOnce(t *testing.T) {
	w := scripted(t, expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user"),
		state("running"), systemInit(), toolUse("toolu_make", "Bash", map[string]any{"command": "make"}), expect("user"), step{"exit": 1})
	w.deliver("first", "build it", harness.VoiceUser)
	w.release(4)
	w.until("the command runs", "", func(j journalRead) bool { return j.written >= 4 })
	w.deliver("steer", "and the tests too", harness.VoiceUser)
	first := w.until("the agent exits", "", func(j journalRead) bool { return j.exited }).Journal.Host
	w.release(1)
	w.until("the next agent reads the words", first, func(j journalRead) bool { return j.written >= 1 })
	w.passed(2)
	requireKinds(t, w, "user build it", "call", "end cut_short", "user and the tests too")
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
	requireKinds(t, w, "user say hello", "assistant", "end answered completed", "user say it again", "assistant", "end answered completed")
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
	requireKinds(t, w, "user say hello", "assistant", "end answered completed", "user say it again", "assistant", "end answered completed")
	spawns, _, err := sdkparity.ReadProcessLogs(w.tap)
	if err != nil || len(spawns) != 2 {
		t.Fatalf("read %d spawns: %v", len(spawns), err)
	}
	if !slices.Contains(spawns[1].Argv, "--resume="+scriptedSession) {
		t.Fatalf("the next agent started as %q, want it to resume the conversation", spawns[1].Argv)
	}
}

// A YOLO chat's Claude bypasses permissions, so no call waits on the person's PermissionRequest hooks. Claude refuses a
// later switch to YOLO unless every chat starts with --allow-dangerously-skip-permissions.
func TestAChatsClaudeStartsInItsWordForTheChatsPermissionMode(t *testing.T) {
	for _, c := range []struct {
		name   string
		picked protocol.ChatPermissionMode
		flag   string
	}{
		{"no pick, so YOLO", "", "--permission-mode=bypassPermissions"},
		{"Accept edits", protocol.ChatPermissionModeAcceptEdits, "--permission-mode=acceptEdits"},
		{"Auto", protocol.ChatPermissionModeAuto, "--permission-mode=auto"},
	} {
		t.Run(c.name, func(t *testing.T) {
			steps := []step{expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user")}
			w := scripted(t, append(steps, answered("hello", 0.01)...)...)
			if c.picked != "" {
				if err := w.h.PermissionMode(context.Background(), session, c.picked); err != nil {
					t.Fatal(err)
				}
			}
			w.deliver("first", "say hello", harness.VoiceUser)
			w.release(6)
			w.until("the turn ends", "", func(j journalRead) bool { return j.written >= 6 })
			spawns, _, err := sdkparity.ReadProcessLogs(w.tap)
			if err != nil || len(spawns) != 1 {
				t.Fatalf("read %d spawns: %v", len(spawns), err)
			}
			for _, flag := range []string{c.flag, "--allow-dangerously-skip-permissions"} {
				if !slices.Contains(spawns[0].Argv, flag) {
					t.Fatalf("Claude started as %q, want %s", spawns[0].Argv, flag)
				}
			}
		})
	}
}

func TestAPickedPermissionModeReachesClaudeWhileItWorks(t *testing.T) {
	const refusal = "Cannot set permission mode to auto: auto mode unavailable for this model"
	for _, c := range []struct {
		name     string
		from, to protocol.ChatPermissionMode
		words    []string
		refusal  string
	}{
		{"YOLO to Accept edits", protocol.ChatPermissionModeYolo, protocol.ChatPermissionModeAcceptEdits, []string{"acceptEdits"}, ""},
		{"YOLO to Auto", protocol.ChatPermissionModeYolo, protocol.ChatPermissionModeAuto, []string{"acceptEdits", "auto"}, ""},
		{"YOLO to an Auto that Claude refuses", protocol.ChatPermissionModeYolo, protocol.ChatPermissionModeAuto, []string{"acceptEdits", "auto"}, refusal},
		{"Accept edits to YOLO", protocol.ChatPermissionModeAcceptEdits, protocol.ChatPermissionModeYolo, []string{"bypassPermissions"}, ""},
	} {
		t.Run(c.name, func(t *testing.T) {
			steps := []step{expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user"), state("running")}
			for i, word := range c.words {
				answer := map[string]any{"subtype": "success", "response": map[string]any{"mode": word}}
				if c.refusal != "" && i == len(c.words)-1 {
					answer = map[string]any{"subtype": "error", "error": c.refusal}
				}
				steps = append(steps, expect("control_request/set_permission_mode"), switchAnswer(answer))
			}
			w := scripted(t, steps...)
			if err := w.h.PermissionMode(context.Background(), session, c.from); err != nil {
				t.Fatal(err)
			}
			w.deliver("first", "say hello", harness.VoiceUser)
			w.release(2)
			w.until("Claude works", "", func(j journalRead) bool { return j.written >= 2 })
			if err := w.h.PermissionMode(context.Background(), session, c.to); err != nil {
				t.Fatal(err)
			}
			w.release(len(c.words))
			w.until("Claude answers the switch", "", func(j journalRead) bool { return j.written >= 2+len(c.words) })
			var asked []string
			for _, line := range w.stdin()[2:] {
				var sent struct {
					Request struct{ Subtype, Mode string }
				}
				if err := json.Unmarshal(line, &sent); err != nil || sent.Request.Subtype != "set_permission_mode" {
					t.Fatalf("Claude read %s, want only mode switches: %v", line, err)
				}
				asked = append(asked, sent.Request.Mode)
			}
			if !slices.Equal(asked, c.words) {
				t.Fatalf("Claude was asked for %v, want %v", asked, c.words)
			}
			entries := w.entries()
			last, _ := entries[len(entries)-1].Data.(chatlog.Notice)
			if refused := strings.Contains(last.Text, refusal); refused != (c.refusal != "") {
				t.Fatalf("the chat's last notice says %q, want a refusal: %v", last.Text, c.refusal != "")
			}
		})
	}
}

func TestAnAgentThatDiesMidTurnEndsTheRunCutShort(t *testing.T) {
	w := scripted(t, expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user"),
		state("running"), assistant("half an answer"), toolUse("toolu_make", "Bash", map[string]any{"command": "make"}), step{"exit": 1})
	w.deliver("first", "say hello", harness.VoiceUser)
	w.release(4)
	w.until("the agent exits", "", func(j journalRead) bool { return j.exited })
	requireKinds(t, w, "user say hello", "assistant", "call", "end cut_short")
	entries := w.entries()
	if end := entries[len(entries)-1].Data.(chatlog.End); !slices.Equal(end.Calls, []string{entries[2].ID}) {
		t.Fatalf("the run was cut short naming calls %v, want the command that never returned, %s", end.Calls, entries[2].ID)
	}
}

// TestAClaudeThatDiesWithARequestOpenShowsNoRefusal: Claude exits 1 before it answers what attn asked, and the chat
// shows only that it died, not that it refused the model, the mode or the chat.
func TestAClaudeThatDiesWithARequestOpenShowsNoRefusal(t *testing.T) {
	start := []step{expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user")}
	exited := func(j journalRead) bool { return j.exited }

	t.Run("a model switch", func(t *testing.T) {
		w := scripted(t, slices.Concat(start, answered("hello", 0.01), []step{expect("control_request/set_model"), {"exit": 1}})...)
		w.deliver("first", "say hello", harness.VoiceUser)
		w.release(6)
		w.until("the turn ends", "", func(j journalRead) bool { return j.written >= 6 })
		if _, err := w.h.Model(context.Background(), session, "opus", ""); err != nil {
			t.Fatal(err)
		}
		w.until("the agent exits", "", exited)
		requireKinds(t, w, "user say hello", "assistant", "end answered completed", "notice model")
		if model := w.head().Desired.Model; model != "opus" {
			t.Fatalf("the chat's next agent runs %q, want the model picked before the crash, opus", model)
		}
	})

	t.Run("a permission mode", func(t *testing.T) {
		w := scripted(t, slices.Concat(start, []step{state("running"), expect("control_request/set_permission_mode"), {"exit": 1}})...)
		w.deliver("first", "say hello", harness.VoiceUser)
		w.release(2)
		w.until("Claude works", "", func(j journalRead) bool { return j.written >= 2 })
		if err := w.h.PermissionMode(context.Background(), session, protocol.ChatPermissionModeAuto); err != nil {
			t.Fatal(err)
		}
		w.until("the agent exits", "", exited)
		requireKinds(t, w, "user say hello", "notice info", "end cut_short")
	})

	t.Run("initialize", func(t *testing.T) {
		w := scripted(t, expect("control_request/initialize"), step{"exit": 1})
		w.deliver("first", "say hello", harness.VoiceUser)
		w.until("the agent exits", "", exited)
		requireKinds(t, w, "user say hello", "end failed unsent not started")
		const want = "claudesdk: Claude Code exited with code 1"
		if end := w.entries()[1].Data.(chatlog.End); end.Message != want {
			t.Fatalf("the prompt failed saying %q, want %q", end.Message, want)
		}
	})

	t.Run("initialize, with no conversation to resume", func(t *testing.T) {
		w := scripted(t, expect("control_request/initialize"),
			emit(map[string]any{"type": "result", "subtype": "error_during_execution", "is_error": true, "startup_failure_reason": "resume_target_not_found"}), step{"exit": 1})
		w.deliver("first", "say hello", harness.VoiceUser)
		w.release(1)
		w.until("the agent exits", "", exited)
		requireKinds(t, w, "user say hello", "end failed unsent not started", "notice reset")
		const want = "Claude Code had no conversation to resume"
		if end := w.entries()[1].Data.(chatlog.End); end.Message != want {
			t.Fatalf("the prompt failed saying %q, want %q", end.Message, want)
		}
	})
}

func TestALineThatIsNoFrameEndsTheRunAndStopsClaude(t *testing.T) {
	w := scripted(t, expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user"),
		state("running"), assistant("half an answer"), step{"emit_raw": "42"})
	w.deliver("first", "say hello", harness.VoiceUser)
	w.release(4)
	w.until("Claude is stopped", "", func(j journalRead) bool { return j.exited })
	requireKinds(t, w, "user say hello", "assistant", "end cut_short")
}

func TestAnInterruptBeforeTheInitializeAnswerSendsNoInterrupt(t *testing.T) {
	w := scripted(t, expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI))
	w.deliver("first", "say hello", harness.VoiceUser)
	if err := w.h.Interrupt(context.Background(), session, "stop", nil); err != nil {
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
	requireKinds(t, w, "user say hello", "end failed unsent not started")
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
	requireKinds(t, w, "user say hello", "end failed unsent not started")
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
	requireKinds(t, w, "user say hello", "assistant", "end answered completed", "notice model", "user say it again", "assistant", "end answered completed")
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
	head := w.head()
	if head.Desired.Harness != claudeChat.ID() || head.Desired.Model != "opus" || head.Desired.Effort != "high" {
		t.Fatalf("desired settled as %+v, want opus at high", head.Desired)
	}
	if head.Applied.Harness != claudeChat.ID() || head.Applied.Model != "opus" || head.Applied.Effort != "high" {
		t.Fatalf("applied settled as %+v, want opus at high", head.Applied)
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
	requireKinds(t, w, "user say hello", "assistant", "end answered completed", "notice model", "notice model", "user say it again", "assistant", "end answered completed")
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
	requireKinds(t, w, "user say hello", "assistant", "end answered completed")
	head := w.head()
	if head.Desired.Harness != claudeChat.ID() || head.Desired.Model != "claude-opus-5-5" || head.Desired.Effort != "" {
		t.Fatalf("the launch settled desired as %+v, want claude-opus-5-5", head.Desired)
	}
	if head.Applied.Harness != claudeChat.ID() || head.Applied.Model != "claude-opus-5-5" || head.Applied.Effort != "" {
		t.Fatalf("the launch settled applied as %+v, want claude-opus-5-5", head.Applied)
	}
}

func systemInitWith(model string, effort any) step {
	return emit(map[string]any{"type": "system", "subtype": "init", "model": model, "effort": effort})
}

func toolUse(id, name string, input map[string]any) step {
	return emit(map[string]any{"type": "assistant", "parent_tool_use_id": nil, "message": map[string]any{
		"id": "msg_" + id, "type": "message", "role": "assistant", "model": "claude-opus-5-5",
		"content": []any{map[string]any{"type": "tool_use", "id": id, "name": name, "input": input}}, "stop_reason": nil, "usage": map[string]any{"input_tokens": 1, "output_tokens": 1},
	}})
}

func toolResult(id, text string) step {
	return emit(map[string]any{"type": "user", "parent_tool_use_id": nil, "message": map[string]any{
		"role": "user", "content": []any{map[string]any{"type": "tool_result", "tool_use_id": id, "content": text, "is_error": false}},
	}})
}

func callsByName(w *world) map[string]chatlog.Call {
	calls := map[string]chatlog.Call{}
	for _, c := range dataOf[chatlog.Call](w.entries()) {
		calls[c.Name] = c
	}
	return calls
}

// TestACallsOutputIsBoundedAsTheACPChatBoundedIt keeps 4,096 characters of a call's output: a command's last ones,
// where it says how it went, and any other call's first ones.
func TestACallsOutputIsBoundedAsTheACPChatBoundedIt(t *testing.T) {
	var long strings.Builder
	for i := range 1000 {
		fmt.Fprintf(&long, "line %03d\n", i)
	}
	out := long.String()
	steps := []step{expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user"), state("running"), systemInit(),
		toolUse("toolu_bash", "Bash", map[string]any{"command": "make", "description": "Build the app"}), toolResult("toolu_bash", out),
		toolUse("toolu_read", "Read", map[string]any{"file_path": "build.log"}), toolResult("toolu_read", out),
		toolUse("toolu_glob", "Glob", map[string]any{"pattern": "*.go"}), toolResult("toolu_glob", "main.go"),
		assistant("built it"), result("built it", 0.01), state("idle")}
	w := scripted(t, steps...)
	w.deliver("first", "build it", harness.VoiceUser)
	w.release(len(steps) - 3)
	w.until("the turn ends", "", func(j journalRead) bool { return j.written >= len(steps)-3 })
	calls := callsByName(w)
	if got := calls["Bash"].Output; !got.Truncated || got.Text != out[len(out)-4096:] {
		t.Errorf("the command shows %d characters ending %q, want its last 4,096 and a cut", len(got.Text), got.Text[max(len(got.Text)-20, 0):])
	}
	if got := calls["Bash"]; got.Subject != "make" || got.Title != "Build the app" {
		t.Errorf("the command is %q, said to %q, want make, said to Build the app", got.Subject, got.Title)
	}
	if got := calls["Read"].Output; !got.Truncated || got.Text != out[:4096] {
		t.Errorf("the read shows %d characters starting %q, want its first 4,096 and a cut", len(got.Text), got.Text[:min(len(got.Text), 20)])
	}
	if got := calls["Glob"]; got.Output != (chatlog.Output{Text: "main.go"}) || got.Tool != chatlog.ToolSearch || got.Subject != "*.go" {
		t.Errorf("the search shows %+v, want a search of *.go with its whole output", got)
	}
}

// TestAWriteShowsItsDiffAndAMarkdownFileItChangesIsReported holds a Write to the row ACP showed, the file as its
// subject and its content as added lines, and tells attn which markdown file a call changed, as the ACP chat did.
func TestAWriteShowsItsDiffAndAMarkdownFileItChangesIsReported(t *testing.T) {
	steps := []step{expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user"), state("running"), systemInit(),
		toolUse("toolu_write", "Write", map[string]any{"file_path": "notes.md", "content": "# Notes\nshipped\n"}), toolResult("toolu_write", "File created"),
		toolUse("toolu_edit", "Edit", map[string]any{"file_path": "main.go", "old_string": "a", "new_string": "b"}), toolResult("toolu_edit", "File updated"),
		assistant("wrote it"), result("wrote it", 0.01), state("idle")}
	w := scripted(t, steps...)
	w.deliver("first", "write the notes", harness.VoiceUser)
	w.release(len(steps) - 3)
	w.until("the turn ends", "", func(j journalRead) bool { return j.written >= len(steps)-3 })
	write := callsByName(w)["Write"]
	if want := (chatlog.Diff{Added: 2, Patch: "+# Notes\n+shipped"}); write.Tool != chatlog.ToolEdit || write.Subject != "notes.md" || write.Diff == nil || *write.Diff != want {
		t.Errorf("the write shows %+v, want an edit of notes.md with diff %+v", write, want)
	}
	want := []harness.ToolUse{{EditedFiles: []string{filepath.Join(w.work, "notes.md")}}}
	if got := w.reports.toolsNow(); !reflect.DeepEqual(got, want) {
		t.Errorf("attn was told the calls did %+v, want %+v", got, want)
	}
}

// TestAModelClaudeMovesToByItselfShowsInTheChat follows the model and effort Claude's own init reports, as a /model
// typed into the chat makes it, without switching Claude back before the next prompt.
func TestAModelClaudeMovesToByItselfShowsInTheChat(t *testing.T) {
	steps := []step{expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user")}
	steps = append(steps, answered("hello", 0.01)...)
	steps = append(steps, expect("user"), state("running"), systemInitWith("claude-sonnet-5-5", "low"), assistant("switched"), result("switched", 0.02), state("idle"))
	steps = append(steps, expect("user"), state("running"), systemInitWith("claude-sonnet-5-5", "low"), assistant("hello again"), result("hello again", 0.03), state("idle"))
	w := scripted(t, steps...)
	if _, err := w.h.Model(context.Background(), session, "opus", "high"); err != nil {
		t.Fatal(err)
	}
	w.deliver("first", "say hello", harness.VoiceUser)
	w.release(6)
	w.until("the first turn ends", "", func(j journalRead) bool { return j.written >= 6 })
	w.deliver("second", "/model sonnet", harness.VoiceUser)
	w.release(5)
	w.until("the second turn ends", "", func(j journalRead) bool { return j.written >= 11 })
	w.deliver("third", "say it again", harness.VoiceUser)
	w.release(5)
	w.until("the third turn ends", "", func(j journalRead) bool { return j.written >= 16 })
	head := w.head()
	if head.Desired.Harness != claudeChat.ID() || head.Desired.Model != "claude-sonnet-5-5" || head.Desired.Effort != "low" {
		t.Fatalf("the chat desires %+v, want claude-sonnet-5-5 at low as Claude reported", head.Desired)
	}
	if head.Applied.Harness != claudeChat.ID() || head.Applied.Model != "claude-sonnet-5-5" || head.Applied.Effort != "low" {
		t.Fatalf("the chat applied %+v, want claude-sonnet-5-5 at low as Claude reported", head.Applied)
	}
	if notices := modelNotices(w); len(notices) != 1 {
		t.Errorf("the chat holds %d model notices, want only the user's pick", len(notices))
	}
	if got, want := stdinKinds(w), []string{"control_request/initialize", "user", "user", "user"}; !slices.Equal(got, want) {
		t.Fatalf("Claude read %v, want the prompts alone: %v", got, want)
	}
}

func streamEvent(event map[string]any) step {
	return emit(map[string]any{"type": "stream_event", "parent_tool_use_id": nil, "event": event})
}

// TestTextStreamedAcrossARestartReadsAsOneRow streams Claude's words into one row as they come, and a daemon that
// restarts between two pieces of them goes on writing the same row instead of starting another or repeating them.
func TestTextStreamedAcrossARestartReadsAsOneRow(t *testing.T) {
	steps := []step{expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user"), state("running"), systemInit(),
		streamEvent(map[string]any{"type": "message_start", "message": map[string]any{"id": "msg_1", "usage": map[string]any{"input_tokens": 10, "output_tokens": 1}}}),
		streamEvent(map[string]any{"type": "content_block_start", "index": 0, "content_block": map[string]any{"type": "text", "text": ""}}),
		streamEvent(map[string]any{"type": "content_block_delta", "index": 0, "delta": map[string]any{"type": "text_delta", "text": "Hel"}}),
		streamEvent(map[string]any{"type": "content_block_delta", "index": 0, "delta": map[string]any{"type": "text_delta", "text": "lo"}}),
		emit(map[string]any{"type": "assistant", "parent_tool_use_id": nil, "message": map[string]any{"id": "msg_1", "type": "message", "role": "assistant", "content": []any{map[string]any{"type": "text", "text": "Hello"}}}}),
		streamEvent(map[string]any{"type": "content_block_stop", "index": 0}),
		result("Hello", 0.01), state("idle")}
	w := scripted(t, steps...)
	w.deliver("first", "say hello", harness.VoiceUser)
	w.release(6)
	w.until("the first piece shows", "", func(j journalRead) bool { return j.written >= 6 })
	if said := dataOf[chatlog.Assistant](w.entries()); len(said) != 1 || said[0].Text != "Hel" {
		t.Fatalf("Claude's words so far read %+v, want one row holding Hel", said)
	}
	w.life.end()
	w.release(5)
	w.written(11)
	w.start()
	w.until("the turn ends", "", func(j journalRead) bool { return j.written >= 11 })
	requireKinds(t, w, "user say hello", "assistant", "end answered completed")
	if said := dataOf[chatlog.Assistant](w.entries()); said[0].Text != "Hello" {
		t.Fatalf("Claude's words read %q, want Hello once", said[0].Text)
	}
}

func resultWithContext(text string, cost float64, usage map[string]any) step {
	return emit(map[string]any{"type": "result", "subtype": "success", "is_error": false, "result": text, "num_turns": 1,
		"terminal_reason": "completed", "total_cost_usd": cost, "usage": usage,
		"modelUsage": map[string]any{"claude-opus-5-5": map[string]any{"contextWindow": 1_000_000}}, "permission_denials": []any{}})
}

// TestARunsEndShowsHowFullItsOwnLastModelCallLeftTheContext counts the last model call's input, cached and output
// tokens as the context used, as ACP's usage_update did (spike journal claude-a: 2 + 4 + 19,234 + 75 = 19,315 of
// 1,000,000), and a later run that calls no model, such as /compact, shows no context instead of the earlier run's.
func TestARunsEndShowsHowFullItsOwnLastModelCallLeftTheContext(t *testing.T) {
	noTokens := map[string]any{"input_tokens": 0, "output_tokens": 0}
	steps := []step{expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user"), state("running"), systemInit(),
		streamEvent(map[string]any{"type": "message_start", "message": map[string]any{"id": "msg_1", "usage": map[string]any{
			"input_tokens": 2, "cache_creation_input_tokens": 4, "cache_read_input_tokens": 19_234, "output_tokens": 1}}}),
		streamEvent(map[string]any{"type": "message_delta", "delta": map[string]any{"stop_reason": "end_turn"}, "usage": map[string]any{"output_tokens": 75}}),
		resultWithContext("hello", 0.01, map[string]any{"input_tokens": 2, "cache_creation_input_tokens": 4, "cache_read_input_tokens": 19_234, "output_tokens": 75}),
		state("idle"),
		expect("user"), state("running"), resultWithContext("", 0.01, noTokens), state("idle")}
	w := scripted(t, steps...)
	w.deliver("first", "say hello", harness.VoiceUser)
	w.release(7)
	w.until("the first turn ends", "", func(j journalRead) bool { return j.written >= 7 })
	w.deliver("second", "/compact", harness.VoiceUser)
	w.release(3)
	w.until("the second turn ends", "", func(j journalRead) bool { return j.written >= 10 })
	var got []*chatlog.Context
	for _, end := range dataOf[chatlog.End](w.entries()) {
		got = append(got, end.Context)
	}
	if want := []*chatlog.Context{{Used: 19_315, Size: 1_000_000}, nil}; !reflect.DeepEqual(got, want) {
		t.Fatalf("the runs end with context %s, want %s", jsonOf(t, got), jsonOf(t, want))
	}
}

func taskFrame(subtype string, fields map[string]any) step {
	fields["type"], fields["subtype"] = "system", subtype
	return emit(fields)
}

func subagentSaid(parent string, content map[string]any) step {
	return emit(map[string]any{"type": "assistant", "parent_tool_use_id": parent, "message": map[string]any{
		"id": "msg_sub_" + parent, "type": "message", "role": "assistant", "model": "claude-opus-5-5",
		"content": []any{content}, "stop_reason": nil, "usage": map[string]any{"input_tokens": 1, "output_tokens": 1},
	}})
}

func subagentResult(parent, id, text string) step {
	return emit(map[string]any{"type": "user", "parent_tool_use_id": parent, "message": map[string]any{
		"role": "user", "content": []any{map[string]any{"type": "tool_result", "tool_use_id": id, "content": text, "is_error": false}},
	}})
}

func entryOf(t *testing.T, w *world, name string) chatlog.Entry {
	t.Helper()
	for _, e := range w.entries() {
		if c, ok := e.Data.(chatlog.Call); ok && c.Name == name {
			return e
		}
	}
	t.Fatalf("the chat holds no %s call", name)
	return chatlog.Entry{}
}

// TestASubagentIsTheAgentCallThatStartedItWithItsCallsUnderIt drives the Agent call from the task frames, as
// background/task-progress records them: it stays running past the placeholder result a background subagent's call
// returns, shows the task's progress line, and ends with the task's status, report and duration, while each call the
// subagent makes is recorded under it.
func TestASubagentIsTheAgentCallThatStartedItWithItsCallsUnderIt(t *testing.T) {
	steps := []step{expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user"), state("running"), systemInit(),
		toolUse("toolu_agent", "Agent", map[string]any{"description": "Read the readme", "prompt": "read the readme", "subagent_type": "general-purpose"}),
		taskFrame("task_started", map[string]any{"task_id": "task-1", "tool_use_id": "toolu_agent", "description": "Read the readme", "subagent_type": "general-purpose", "is_backgrounded": true, "task_type": "local_agent"}),
		toolResult("toolu_agent", "Async agent launched successfully."),
		subagentSaid("toolu_agent", map[string]any{"type": "tool_use", "id": "toolu_read", "name": "Read", "input": map[string]any{"file_path": "README.md"}}),
		taskFrame("task_progress", map[string]any{"task_id": "task-1", "tool_use_id": "toolu_agent", "description": "Reading README.md", "summary": "Reading the readme",
			"usage": map[string]any{"total_tokens": 1213, "tool_uses": 1, "duration_ms": 21}, "last_tool_name": "Read"}),
		subagentResult("toolu_agent", "toolu_read", "A file the subagent reads."),
		taskFrame("task_notification", map[string]any{"task_id": "task-1", "tool_use_id": "toolu_agent", "status": "completed", "output_file": "",
			"summary": "The readme is one line long.", "usage": map[string]any{"duration_ms": 84, "tool_uses": 1, "total_tokens": 1202}}),
		assistant("Noted."), result("Noted.", 0.01), state("idle")}
	w := scripted(t, steps...)
	w.deliver("first", "ask a subagent about the readme", harness.VoiceUser)
	w.release(6)
	w.until("the subagent's call returns its placeholder", "", func(j journalRead) bool { return j.written >= 6 })
	if agent := entryOf(t, w, "Agent").Data.(chatlog.Call); agent.Status != chatlog.CallRunning || agent.Task != "task-1" || agent.Output.Text != "" {
		t.Fatalf("the subagent shows %s while it works, want it running as task-1 with no output yet", jsonOf(t, agent))
	}
	w.release(7)
	w.until("the turn ends", "", func(j journalRead) bool { return j.written >= 13 })
	requireKinds(t, w, "user ask a subagent about the readme", "call", "call", "assistant", "end answered completed")
	parent := entryOf(t, w, "Agent")
	agent := parent.Data.(chatlog.Call)
	want := chatlog.Call{Tool: chatlog.ToolAgent, Name: "Agent", Title: "Reading the readme", Subject: "Read the readme", Status: chatlog.CallDone, Output: chatlog.Output{Text: "The readme is one line long."}, Task: "task-1"}
	if got := shown(agent); !reflect.DeepEqual(got, want) {
		t.Errorf("the subagent shows %s, want %s", jsonOf(t, got), jsonOf(t, want))
	}
	if took := agent.Ended - agent.Started; took != 84 {
		t.Errorf("the subagent ran %d ms, want the 84 ms its task_notification counts", took)
	}
	read := shown(entryOf(t, w, "Read").Data.(chatlog.Call))
	if wantRead := (chatlog.Call{Tool: chatlog.ToolRead, Name: "Read", Subject: "README.md", Status: chatlog.CallDone, Output: chatlog.Output{Text: "A file the subagent reads."}, Parent: parent.ID}); !reflect.DeepEqual(read, wantRead) {
		t.Errorf("the subagent's read shows %s, want %s", jsonOf(t, read), jsonOf(t, wantRead))
	}
}

// recorded is what the reference's CLI wrote in a corpus recording once it answered initialize, frame by frame.
func recorded(t *testing.T, name string) []map[string]any {
	t.Helper()
	rec, err := sdkparity.ReadRecording(corpus.FS, "recordings/"+name)
	if err != nil {
		t.Fatal(err)
	}
	var frames []map[string]any
	for _, e := range outsOf(rec, 0) {
		if strings.HasPrefix(sdkparity.FrameKind(e.Line), "control_response") {
			continue
		}
		var frame map[string]any
		if err := json.Unmarshal(e.Line, &frame); err != nil {
			t.Fatal(err)
		}
		frames = append(frames, frame)
	}
	if len(frames) == 0 {
		t.Fatalf("%s holds no frame after initialize", name)
	}
	return frames
}

func emitted(frames ...map[string]any) []step {
	var steps []step
	for _, f := range frames {
		steps = append(steps, emit(f))
	}
	return steps
}

func recordedOf(t *testing.T, frames []map[string]any, kind string) map[string]any {
	t.Helper()
	for _, f := range frames {
		if strings.TrimSuffix(fmt.Sprint(f["type"])+"/"+fmt.Sprint(f["subtype"]), "/<nil>") == kind {
			return f
		}
	}
	t.Fatalf("the recording holds no %s frame", kind)
	return nil
}

// TestARefusalFallbackSaysWhatClaudeCodeSwitchedTo plays errors/refusal-fallback's turn to attn's chat: the chat shows
// the lines Claude Code wrote of itself as it retried the refused response and then switched to its fallback model.
func TestARefusalFallbackSaysWhatClaudeCodeSwitchedTo(t *testing.T) {
	turn := recorded(t, "errors/refusal-fallback")
	want := []string{recordedOf(t, turn, "system/informational")["content"].(string), recordedOf(t, turn, "system/model_refusal_fallback")["content"].(string)}
	steps := append([]step{expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user")}, emitted(turn...)...)
	w := scripted(t, steps...)
	w.deliver("first", "ask for something refused", harness.VoiceUser)
	w.release(len(turn) + 1)
	w.until("the turn ends", "", func(j journalRead) bool { return j.written >= len(turn)+1 })
	var got []string
	for _, n := range dataOf[chatlog.Notice](w.entries()) {
		if n.Event == chatlog.NoticeInfo {
			got = append(got, n.Text)
		}
	}
	if !slices.Equal(got, want) {
		t.Fatalf("the chat notes %q, want Claude Code's own lines %q", got, want)
	}
	if ends := dataOf[chatlog.End](w.entries()); len(ends) != 1 || ends[0].Outcome != chatlog.Answered {
		t.Errorf("the run ends %s, want it answered on the fallback model", jsonOf(t, ends))
	}
}

// TestARunAUsageLimitStoppedNamesTheLimitAndWhenItResets plays errors/rate-limit-event's turn to attn's chat, as it
// recorded it and with its rate_limit_info changed, and names, in the end of a run that failed, the limit a rejected
// status reported and when it resets, as D11 reads the rate_limit_event and an assistant error's rate_limit_info: only
// when overage neither is allowed nor in use, and not after an allowed status for the same limit. No other failure, and
// no later run, gets the reason.
func TestARunAUsageLimitStoppedNamesTheLimitAndWhenItResets(t *testing.T) {
	type turn struct{ event, reply map[string]any }
	with := func(event map[string]any, info map[string]any) map[string]any {
		limit := event["rate_limit_info"].(map[string]any)
		for k, v := range info {
			limit[k] = v
		}
		return event
	}
	allowed := func(event map[string]any, limit string) map[string]any {
		event["rate_limit_info"] = map[string]any{"status": "allowed", "rateLimitType": limit}
		return event
	}
	named := &chatlog.RateLimit{Name: "Five-hour limit", ResetsAt: 4102444800}
	cases := []struct {
		name   string
		signal func(r turn) []map[string]any
		want   *chatlog.RateLimit
	}{
		{"a rejected status", func(r turn) []map[string]any { return []map[string]any{r.event, r.reply} }, named},
		{"an assistant error carrying the limit", func(r turn) []map[string]any {
			r.reply["api_error_params"] = map[string]any{"rate_limit_info": map[string]any{"status": "rejected", "resetsAt": 4102444900, "rateLimitType": "seven_day"}}
			return []map[string]any{r.reply}
		}, &chatlog.RateLimit{Name: "Weekly limit", ResetsAt: 4102444900}},
		{"a limit with a type attn has no name for", func(r turn) []map[string]any {
			r.event["rate_limit_info"] = map[string]any{"status": "rejected", "rateLimitType": "a_new_limit"}
			return []map[string]any{r.event, r.reply}
		}, &chatlog.RateLimit{Name: "Usage limit"}},
		{"overage allowed", func(r turn) []map[string]any {
			return []map[string]any{with(r.event, map[string]any{"overageStatus": "allowed_warning"}), r.reply}
		}, nil},
		{"overage in use", func(r turn) []map[string]any {
			return []map[string]any{with(r.event, map[string]any{"overageInUse": true}), r.reply}
		}, nil},
		{"an allowed status after it", func(r turn) []map[string]any {
			return []map[string]any{r.event, allowed(recordedOf(t, recorded(t, "errors/rate-limit-event"), "rate_limit_event"), "five_hour"), r.reply}
		}, nil},
		{"an allowed status of another limit", func(r turn) []map[string]any {
			return []map[string]any{r.event, allowed(recordedOf(t, recorded(t, "errors/rate-limit-event"), "rate_limit_event"), "seven_day"), r.reply}
		}, named},
		{"no signal", func(r turn) []map[string]any { return []map[string]any{r.reply} }, nil},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			first, again := recorded(t, "errors/rate-limit-event"), recorded(t, "errors/rate-limit-event")
			signal := c.signal(turn{event: recordedOf(t, first, "rate_limit_event"), reply: recordedOf(t, first, "assistant")})
			steps := []step{expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user"), state("running"), systemInit()}
			steps = append(steps, emitted(signal...)...)
			steps = append(steps, emit(recordedOf(t, first, "result/success")), state("idle"), expect("user"), state("running"), emit(recordedOf(t, again, "result/success")), state("idle"))
			w := scripted(t, steps...)
			firstLines := 5 + len(signal)
			w.deliver("first", "answer past the usage limit", harness.VoiceUser)
			w.release(firstLines)
			w.until("the turn ends", "", func(j journalRead) bool { return j.written >= firstLines })
			w.deliver("second", "try again", harness.VoiceUser)
			w.release(3)
			w.until("the next turn ends", "", func(j journalRead) bool { return j.written >= firstLines+3 })
			ends := dataOf[chatlog.End](w.entries())
			if len(ends) != 2 || ends[0].Outcome != chatlog.Failed || ends[1].Outcome != chatlog.Failed {
				t.Fatalf("the runs end %s, want two failed runs", jsonOf(t, ends))
			}
			if got := ends[0].RateLimit; !reflect.DeepEqual(got, c.want) {
				t.Errorf("the run's end names limit %s, want %s", jsonOf(t, got), jsonOf(t, c.want))
			}
			if wantReason := map[bool]string{true: chatlog.ReasonRateLimited}[c.want != nil]; ends[0].Reason != wantReason {
				t.Errorf("the run's end gives reason %q, want %q", ends[0].Reason, wantReason)
			}
			if ends[1].Reason != "" || ends[1].RateLimit != nil {
				t.Errorf("the next run's end %s names a limit its own run never reported", jsonOf(t, ends[1]))
			}
		})
	}
}

func noticeLines(t *testing.T, entries []chatlog.Entry) []string {
	t.Helper()
	var lines []string
	for _, row := range timelinepkg.Rows(entries, timelinepkg.Options{Over: true}) {
		var notice struct {
			Tag  string `json:"_tag"`
			Text string `json:"text"`
		}
		if err := json.Unmarshal(row.JSON, &notice); err != nil {
			t.Fatal(err)
		}
		if notice.Tag == "notice" {
			lines = append(lines, notice.Text)
		}
	}
	return lines
}

// TestAClaudeChatThatCompactsByItselfNotesOneCompactionWithItsSizes plays context/automatic-compact to attn's chat:
// its first reply fills the context to 980,000 tokens, and at the second prompt Claude Code compacts by itself with
// status compacting, compact_result success and compact_boundary's sizes.
func TestAClaudeChatThatCompactsByItselfNotesOneCompactionWithItsSizes(t *testing.T) {
	frames := recorded(t, "context/automatic-compact")
	second := -1
	for i, f := range frames {
		if f["subtype"] == "session_state_changed" && f["state"] == "running" && i > 0 {
			second = i
			break
		}
	}
	if second < 0 {
		t.Fatal("the recording holds no second turn")
	}
	steps := append([]step{expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user")}, emitted(frames[:second]...)...)
	steps = append(append(steps, expect("user")), emitted(frames[second:]...)...)
	w := scripted(t, steps...)
	w.deliver("first", "fill the context", harness.VoiceUser)
	w.release(second + 1)
	w.until("the first turn ends", "", func(j journalRead) bool { return j.written >= second+1 })
	w.deliver("second", "say the second line", harness.VoiceUser)
	starts := second + slices.IndexFunc(frames[second:], func(f map[string]any) bool { return f["status"] == "compacting" })
	w.release(starts - second + 1)
	if got, want := w.reports.compactingAfter(t, 1), []string{"true"}; !slices.Equal(got, want) {
		t.Fatalf("once Claude Code said it compacts, the chat told attn %q, want %q", got, want)
	}
	w.release(len(frames) - starts - 1)
	w.until("the second turn ends", "", func(j journalRead) bool { return j.written >= len(frames)+1 })

	var compactions []chatlog.Notice
	for _, n := range dataOf[chatlog.Notice](w.entries()) {
		if n.Compaction != nil {
			compactions = append(compactions, n)
		}
	}
	want := chatlog.Compaction{Trigger: chatlog.CompactFull, Before: 980009, After: 2901}
	if len(compactions) != 1 || compactions[0].Event != chatlog.NoticeCompacted || *compactions[0].Compaction != want {
		t.Fatalf("the chat notes the compactions %s, want one compacted with %+v", jsonOf(t, compactions), want)
	}
	if got, want := noticeLines(t, w.entries()), []string{"Compacted when full · 980k → 2.9k tokens"}; !slices.Equal(got, want) {
		t.Fatalf("the timeline's notices read %q, want %q", got, want)
	}
	if got, want := w.reports.compactingAfter(t, 2), []string{"true", "false"}; !slices.Equal(got, want) {
		t.Fatalf("the chat told attn of its compaction as %q, want %q", got, want)
	}
}

func compactionStatus(fields map[string]any) step {
	frame := map[string]any{"type": "system", "subtype": "status", "status": nil}
	for k, v := range fields {
		frame[k] = v
	}
	return emit(frame)
}

// A compaction ends failed when Claude Code says so, and when its run ends or its agent exits before Claude Code
// says how it ended.
func TestAClaudeCompactionThatFailsOrNeverEndsIsNotedAsFailed(t *testing.T) {
	compacting := compactionStatus(map[string]any{"status": "compacting"})
	for _, tc := range []struct {
		name  string
		steps []step
		lines int
		line  string
		end   string
	}{
		{"failed", []step{state("running"), systemInit(), compacting, compactionStatus(map[string]any{"compact_result": "failed", "compact_error": "prompt is too long"}), assistant("done"), result("done", 0.01), state("idle")}, 7, "Compaction failed: prompt is too long", "end answered completed"},
		{"its run ended", []step{state("running"), systemInit(), compacting, assistant("done"), result("done", 0.01), state("idle")}, 6, "Compaction failed", "end answered completed"},
		{"its agent exited", []step{state("running"), systemInit(), compacting, {"exit": 1}}, 3, "Compaction failed", "end cut_short"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			w := scripted(t, append([]step{expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user")}, tc.steps...)...)
			w.deliver("first", "say hello", harness.VoiceUser)
			w.release(4)
			w.reports.compactingAfter(t, 1)
			w.release(tc.lines - 3)
			w.until("the run ends", "", func(j journalRead) bool {
				ends := dataOf[chatlog.End](w.entries())
				return len(ends) > 0
			})
			var compactions []chatlog.Notice
			for _, n := range dataOf[chatlog.Notice](w.entries()) {
				if n.Compaction != nil {
					compactions = append(compactions, n)
				}
			}
			if len(compactions) != 1 || compactions[0].Event != chatlog.NoticeCompactionFailed {
				t.Fatalf("the chat notes the compactions %s, want one that failed", jsonOf(t, compactions))
			}
			if got := noticeLines(t, w.entries()); !slices.Equal(got, []string{tc.line}) {
				t.Fatalf("the timeline's notices read %q, want %q", got, tc.line)
			}
			if got := kinds(w.entries()); got[len(got)-1] != tc.end {
				t.Fatalf("the chat holds %q, want it to end %q", got, tc.end)
			}
			if got, want := w.reports.compactingAfter(t, 2), []string{"true", "false"}; !slices.Equal(got, want) {
				t.Fatalf("the chat told attn of its compaction as %q, want %q", got, want)
			}
		})
	}
}

// TestACompactInputReachesClaudeAloneWithoutClientComposedAndLeavesCatchUpOwed checks invariant I2 on Claude's stream:
// a compact input goes to Claude as a user message "/compact" with no client_composed even when a catch-up is owed,
// leaves the catch-up owed for the next input, writes no user row, and shows one compaction line.
func TestACompactInputReachesClaudeAloneWithoutClientComposedAndLeavesCatchUpOwed(t *testing.T) {
	ctx := context.Background()
	compaction := recorded(t, "attn-chat/compaction")
	second := -1
	for i, f := range compaction {
		if f["subtype"] == "session_state_changed" && f["state"] == "running" && i > 0 {
			second = i
			break
		}
	}
	if second < 0 {
		t.Fatal("attn-chat/compaction holds no second turn")
	}
	compactFrames := compaction[second:]
	steps := append([]step{expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user")}, emitted(compactFrames...)...)
	steps = append(append(steps, expect("user")), answered("caught up", 0.02)...)
	w := scripted(t, steps...)

	if _, err := w.chat().Commit(ctx, chatlog.Batch{Leaving: &harness.Choice{Harness: "codex"}}); err != nil {
		t.Fatal(err)
	}
	if _, _, err := w.chat().Park(ctx, claudeChat.ID()); err != nil {
		t.Fatal(err)
	}
	if _, held, err := w.chat().Hold(ctx, "codex"); err != nil || !held {
		t.Fatalf("hold codex: held=%v err=%v", held, err)
	}
	if _, err := w.chat().Commit(ctx, chatlog.Batch{
		Entries: []chatlog.Change{
			chatlog.Add{ID: "u/other", Data: chatlog.User{Input: "other", Author: chatlog.Author{ID: "u", Name: "u"}, Text: "from codex", At: 1}},
			chatlog.Add{ID: "a/other", Data: chatlog.Assistant{Text: "codex answered", At: 2}},
			chatlog.Add{ID: "end/other", Data: chatlog.End{Outcome: chatlog.Answered, At: 3}},
		},
		Leaving: &harness.Choice{Harness: claudeChat.ID()},
	}); err != nil {
		t.Fatal(err)
	}
	if _, _, err := w.chat().Park(ctx, "codex"); err != nil {
		t.Fatal(err)
	}
	if _, held, err := w.chat().Hold(ctx, claudeChat.ID()); err != nil || !held {
		t.Fatalf("hold claude: held=%v err=%v", held, err)
	}
	if w.head().Owed == nil {
		t.Fatal("expected a catch-up to be owed before /compact")
	}

	custody := w.h.Conversation(harness.SessionFacts{Session: session}).Compact(ctx, harness.Input{ID: "compact-1", Voice: harness.VoiceUser})
	if custody.Outcome != harness.Taken {
		t.Fatalf("compact: %+v", custody)
	}
	w.release(1 + len(compactFrames))
	w.until("the compaction run ends", "", func(j journalRead) bool { return j.written >= 1+len(compactFrames) })

	if w.head().Owed == nil {
		t.Fatal("the compact input consumed the owed catch-up; it must stay owed for the next input")
	}
	for _, u := range dataOf[chatlog.User](w.entries()) {
		if u.Input == "compact-1" || u.Text == "/compact" || u.Text == "" {
			t.Fatalf("compact input wrote a user row %+v, want none", u)
		}
	}
	if got, want := noticeLines(t, w.entries()), []string{"Compacted on request · 1.2k → 2.8k tokens"}; !slices.Equal(got, want) {
		t.Fatalf("the timeline's notices read %q, want %q", got, want)
	}

	w.deliver("next", "carry on", harness.VoiceUser)
	w.release(5)
	w.until("the next turn ends", "", func(j journalRead) bool { return j.written >= 6+len(compactFrames) })
	if w.head().Owed != nil {
		t.Fatalf("the next normal input left catch-up owed at %v", *w.head().Owed)
	}

	var users []userLine
	for _, line := range w.stdin() {
		if sdkparity.FrameKind(line) != "user" {
			continue
		}
		var u userLine
		if err := json.Unmarshal(line, &u); err != nil {
			t.Fatal(err)
		}
		users = append(users, u)
	}
	if len(users) != 2 {
		t.Fatalf("Claude read %d user messages, want 2: %+v", len(users), users)
	}
	if users[0].Message.Content != "/compact" || users[0].ClientComposed {
		t.Fatalf("Claude read the compact input as %+v, want \"/compact\" without client_composed", users[0])
	}
	if !users[1].ClientComposed || !strings.Contains(users[1].Message.Content, "from codex") || !strings.HasSuffix(users[1].Message.Content, "carry on") {
		t.Fatalf("Claude read the next input as %+v, want the owed catch-up with client_composed", users[1])
	}
}

// TestACompactInputWaitsForBackgroundWorkInsteadOfSteeringIntoIt ensures a compact input does not go at priority later
// into an open run that has background work, and runs once that run ends.
func TestACompactInputWaitsForBackgroundWorkInsteadOfSteeringIntoIt(t *testing.T) {
	ctx := context.Background()
	w := scripted(t,
		expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI), expect("user"),
		state("running"), systemInit(), assistant("started a subagent"), backgroundTasks("agent-1"), result("started a subagent", 0.01),
		backgroundTasks(), state("idle"),
		expect("user"),
		state("running"), compactionStatus(map[string]any{"status": "compacting"}),
		compactionStatus(map[string]any{"compact_result": "success"}),
		emit(map[string]any{"type": "system", "subtype": "compact_boundary", "compact_metadata": map[string]any{"trigger": "manual", "pre_tokens": 200000, "post_tokens": 12000}}),
		result("", 0.01), state("idle"),
	)
	w.deliver("first", "look around", harness.VoiceUser)
	w.release(6)
	w.until("the first turn replied with background work", "", func(j journalRead) bool { return j.written >= 6 })

	custody := w.h.Conversation(harness.SessionFacts{Session: session}).Compact(ctx, harness.Input{ID: "compact-bg", Voice: harness.VoiceUser})
	if custody.Outcome != harness.Taken {
		t.Fatalf("compact: %+v", custody)
	}
	if got := stdinKinds(w); !slices.Equal(got, []string{"control_request/initialize", "user"}) {
		t.Fatalf("while background work still runs Claude read %v, want /compact to wait for the run's end", got)
	}

	w.release(8)
	w.until("the compaction run ends", "", func(j journalRead) bool { return j.written >= 14 })
	lines := w.stdin()
	var sent struct {
		Priority       string `json:"priority"`
		ClientComposed bool   `json:"client_composed"`
		Message        struct {
			Content string `json:"content"`
		} `json:"message"`
	}
	if err := json.Unmarshal(lines[len(lines)-1], &sent); err != nil {
		t.Fatal(err)
	}
	if sent.Message.Content != "/compact" || sent.Priority != "" || sent.ClientComposed {
		t.Fatalf("Claude read /compact as %s, want plain \"/compact\" with no priority or client_composed", lines[len(lines)-1])
	}
	if got, want := noticeLines(t, w.entries()), []string{"Compacted on request · 200k → 12k tokens"}; !slices.Equal(got, want) {
		t.Fatalf("the timeline's notices read %q, want %q", got, want)
	}
}

func TestSlashCommandsFromInitializeAndCommandsChangedAreNotedQuietly(t *testing.T) {
	initWithCommands := step{"answer": map[string]any{"type": "control_response", "response": map[string]any{
		"subtype": "success", "request_id": "",
		"response": map[string]any{
			"claude_code_version": claudesdk.Pinned.CLI,
			"models":              []any{map[string]any{"value": "opus", "resolvedModel": "claude-opus-5-5"}},
			"mcp_servers_applied": true,
			"commands": []any{
				map[string]any{"name": "compact", "description": "Long description", "menuDescription": "Compact context", "argumentHint": "[instructions]", "builtin": true},
				map[string]any{"name": "__internal", "description": "Hidden internal command"},
			},
		},
	}}}
	commandsChanged := emit(map[string]any{
		"type":    "system",
		"subtype": "commands_changed",
		"commands": []any{
			map[string]any{"name": "compact", "description": "Compact context", "argumentHint": "[instructions]", "builtin": true},
			map[string]any{"name": "review", "description": "Review diff", "argumentHint": "[branch]"},
		},
	})
	w := scripted(t,
		expect("control_request/initialize"), initWithCommands,
		expect("user"), state("running"), systemInit(), commandsChanged, assistant("ok"), result("ok", 0.01), state("idle"),
	)
	w.deliver("first", "hi", harness.VoiceUser)
	w.release(7)
	w.until("the run ends", "", func(j journalRead) bool {
		return len(dataOf[chatlog.End](w.entries())) > 0
	})

	if lines := noticeLines(t, w.entries()); len(lines) != 0 {
		t.Fatalf("commands notices must stay quiet, got visible notices %q", lines)
	}
	var noticed []*chatlog.SlashCommands
	for _, n := range dataOf[chatlog.Notice](w.entries()) {
		if n.Event == chatlog.NoticeCommands {
			noticed = append(noticed, n.Commands)
		}
	}
	wantInit := []chatlog.SlashCommand{
		{Name: "compact", Kind: protocol.ChatSlashCommandKindCommand, Description: "Compact context", Hint: "[instructions]"},
	}
	wantChanged := []chatlog.SlashCommand{
		{Name: "compact", Kind: protocol.ChatSlashCommandKindCommand, Description: "Compact context", Hint: "[instructions]"},
		{Name: "review", Kind: protocol.ChatSlashCommandKindSkill, Description: "Review diff", Hint: "[branch]"},
	}
	if len(noticed) != 2 {
		t.Fatalf("commands notices = %d (%+v), want 2 (initialize + commands_changed)", len(noticed), noticed)
	}
	if noticed[0] == nil || noticed[0].Harness != "claude" || !slices.Equal(noticed[0].Items, wantInit) {
		t.Fatalf("initialize commands = %+v, want harness claude items %+v", noticed[0], wantInit)
	}
	if noticed[1] == nil || noticed[1].Harness != "claude" || !slices.Equal(noticed[1].Items, wantChanged) {
		t.Fatalf("commands_changed = %+v, want harness claude items %+v", noticed[1], wantChanged)
	}
}

func TestMCPCallsAndNumberedReadOutputsAreNormalized(t *testing.T) {
	w := scripted(t,
		expect("control_request/initialize"), initialized(claudesdk.Pinned.CLI),
		expect("user"), state("running"), systemInit(),
		toolUse("toolu_mcp", "mcp__attn__seed_show", map[string]any{"path": "docs/a.md"}),
		toolResult("toolu_mcp", `{"id":"s-1"}`),
		toolUse("toolu_read_num", "Read", map[string]any{"file_path": "main.go"}),
		toolResult("toolu_read_num", "    42→package main\n    43→func main() {}\n"),
		toolUse("toolu_read_tsv", "Read", map[string]any{"file_path": "data.tsv"}),
		toolResult("toolu_read_tsv", "100\talpha\n200\tbeta"),
		assistant("done"), result("done", 0.01), state("idle"),
	)
	w.deliver("first", "inspect", harness.VoiceUser)
	w.release(13)
	w.until("the run ends", "", func(j journalRead) bool {
		return len(dataOf[chatlog.End](w.entries())) > 0
	})

	calls := map[string]chatlog.Call{}
	for _, c := range dataOf[chatlog.Call](w.entries()) {
		calls[c.Subject] = c
	}
	mcp := calls["docs/a.md"]
	if mcp.Name != "mcp__attn__seed_show" || mcp.Server != "attn" || mcp.Title != "seed_show" {
		t.Fatalf("mcp call = %+v, want Server=attn Title=seed_show Name=mcp__attn__seed_show", mcp)
	}
	numRead := calls["main.go"]
	if numRead.Output.FirstLine != 42 || numRead.Output.Text != "package main\nfunc main() {}\n" {
		t.Fatalf("numbered read = %+v, want FirstLine=42 stripped text", numRead.Output)
	}
	tsvRead := calls["data.tsv"]
	if tsvRead.Output.FirstLine != 0 || tsvRead.Output.Text != "100\talpha\n200\tbeta" {
		t.Fatalf("tsv read = %+v, want unstripped TSV text with FirstLine=0", tsvRead.Output)
	}
}
