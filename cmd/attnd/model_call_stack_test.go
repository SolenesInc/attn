package main_test

import (
	"encoding/json"
	"fmt"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

type modelCallAnswer struct {
	Text    *string `json:"text"`
	Harness string  `json:"harness"`
	Model   string  `json:"model"`
	ModelMs *int    `json:"model_ms"`
	Error   *string `json:"error"`
	LimitMs *int    `json:"limit_ms"`
}

func modelCallStdin(token string, request map[string]any) string {
	body := map[string]any{"purpose": "test", "system": "Summarize in one line.", "input": "the long text", "limit_ms": 20000}
	for key, value := range request {
		body[key] = value
	}
	encoded, _ := json.Marshal(body)
	return token + "\n" + string(encoded)
}

func callModel(s *testworld.Stack, token string, request map[string]any) *testworld.Running {
	return s.Launch(testworld.Invocation{Args: []string{"model", "call", "--token-stdin"}, Stdin: modelCallStdin(token, request)})
}

func answered(t *testing.T, result testworld.Result) modelCallAnswer {
	t.Helper()
	var answer modelCallAnswer
	if lines := strings.Split(strings.TrimSpace(result.Stdout), "\n"); len(lines) != 1 || json.Unmarshal([]byte(lines[0]), &answer) != nil {
		t.Fatalf("attn model call printed %q, want one JSON line (stderr %q)", result.Stdout, result.Stderr)
	}
	return answer
}

func modelCallStack(t *testing.T) (*testworld.Stack, string) {
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude, fakeagent.Codex))
	s.Vars = append(s.Vars, "ATTN_HEADLESS_TASKS=on")
	s.Start()
	requireStdout(t, s.Attn("settings", "set", "new_session_agent", "claude"), "claude")
	token := pairSender(t, s, "Lens")
	s.TrustedApp().Send(protocol.SetClientPresenceMessage{Cmd: protocol.CmdSetClientPresence, Visible: true, IdleSeconds: protocol.Ptr(0.0)})
	return s, token
}

func TestAPairedSenderCallsAModelThroughTheSpare(t *testing.T) {
	t.Parallel()
	s, token := modelCallStack(t)

	spare := s.Spare()
	if !slices.Contains(spare.Argv, "--await-claim") || !slices.Contains(spare.Argv, "--tools=") ||
		slices.Contains(spare.Argv, "--model") || slices.Contains(spare.Argv, "--system-prompt") {
		t.Fatalf("the spare started as %q, want it prewarmed with no tools, and no model or instructions yet", spare.Argv)
	}

	call := callModel(s, token, nil)
	task := s.HeadlessTask()
	if task.Prompt != "Summarize in one line.\n\nthe long text" || task.Model != "claude-sonnet-fake" || !slices.Equal(task.Argv, spare.Argv) {
		t.Fatalf("the call reached %+v, want the spare given the standard model and the instructions before the input", task)
	}
	if slices.ContainsFunc(task.Argv, func(arg string) bool { return strings.Contains(arg, "the long text") }) {
		t.Fatalf("the input is in the spare's arguments %q; it belongs on stdin", task.Argv)
	}
	next := s.Spare()
	task.Answer("A one-line summary.")
	result := call.Wait()
	answer := answered(t, result)
	if result.Code != 0 || protocol.Deref(answer.Text) != "A one-line summary." || answer.Harness != "claude" ||
		answer.Model != "claude-sonnet-fake" || protocol.Deref(answer.ModelMs) != fakeagent.FakeModelMs || answer.Error != nil {
		t.Fatalf("attn model call = %+v, %+v; want the answer with harness, model and model_ms", result, answer)
	}
	spare.AwaitExited()
	if next.Exited() {
		t.Fatal("the next spare ended after the call; it should wait for the next one")
	}

	for _, named := range []struct {
		request map[string]any
		model   string
	}{
		{map[string]any{"tier": "light"}, "claude-haiku-fake"},
		{map[string]any{"model": "claude-opus-fake"}, "claude-opus-fake"},
	} {
		call := callModel(s, token, named.request)
		task := s.HeadlessTask()
		if task.Model != named.model || !slices.Equal(task.Argv, next.Argv) {
			t.Fatalf("a call naming %v reached %+v, want the spare with %s", named.request, task, named.model)
		}
		taken := next
		next = s.Spare()
		task.Answer("ok")
		if answer := answered(t, call.Wait()); answer.Model != named.model {
			t.Fatalf("a call naming %v answered %+v", named.request, answer)
		}
		taken.AwaitExited()
	}

	codex := callModel(s, token, map[string]any{"harness": "codex", "tier": "light"})
	task = s.HeadlessTask()
	if task.Harness != fakeagent.Codex {
		t.Fatalf("a call naming codex reached %+v", task)
	}
	task.Answer("from codex")
	if answer := answered(t, codex.Wait()); answer.Harness != "codex" || answer.Model != task.Model || protocol.Deref(answer.Text) != "from codex" {
		t.Fatalf("a call naming codex answered %+v, want codex's light model %q", answer, task.Model)
	}
	if next.Exited() {
		t.Fatal("a cold codex call ended the claude spare")
	}

	requireStdout(t, s.Attn("settings", "set", "model_calls.model", "claude-opus-fake"), "claude-opus-fake")
	defaults := callModel(s, token, nil)
	task = s.HeadlessTask()
	if task.Model != "claude-opus-fake" {
		t.Fatalf("with model_calls.model set, a call naming nothing reached %+v", task)
	}
	next = s.Spare()
	task.Answer("ok")
	defaults.Wait()

	requireStdout(t, s.Attn("settings", "set", "model_calls.agent", "codex"), "codex")
	next.AwaitExited()
	defaults = callModel(s, token, nil)
	task = s.HeadlessTask()
	if task.Harness != fakeagent.Codex || task.Model != "claude-opus-fake" {
		t.Fatalf("with model_calls.agent codex, a call naming nothing reached %+v", task)
	}
	task.Answer("ok")
	if answer := answered(t, defaults.Wait()); answer.Harness != "codex" {
		t.Fatalf("with model_calls.agent codex, a call naming nothing answered %+v", answer)
	}
}

func TestACallWhoseSpareDoesNotTakeItsClaimRunsCold(t *testing.T) {
	t.Parallel()
	s, token := modelCallStack(t)

	for _, system := range []string{fakeagent.SpareEndsAtClaim, fakeagent.SpareRefusesClaim} {
		spare := s.Spare()
		call := callModel(s, token, map[string]any{"system": system})
		task := s.HeadlessTask()
		if slices.Contains(task.Argv, "--await-claim") || task.Prompt != system+"\n\nthe long text" {
			t.Fatalf("%q reached %+v, want a cold claude given the instructions and the input", system, task)
		}
		spare.AwaitExited()
		task.Answer("A cold summary.")
		if answer := answered(t, call.Wait()); protocol.Deref(answer.Text) != "A cold summary." || answer.Error != nil {
			t.Fatalf("%q was answered %+v, want the cold answer", system, answer)
		}
	}
}

func TestAModelCallIsRefusedOrEndsAsItsCallerSays(t *testing.T) {
	t.Parallel()
	s, token := modelCallStack(t)
	s.Spare()

	for _, refused := range []struct {
		request map[string]any
		stderr  string
	}{
		{map[string]any{"tier": "light", "model": "claude-opus-fake"}, "model call: name a tier or a model, not both"},
		{map[string]any{"tier": "huge"}, `model call: tier must be light, standard or deep, not "huge"`},
		{map[string]any{"input": ""}, "model call: input must not be empty; send the text the model answers"},
		{map[string]any{"input": " \n", "harness": "codex"}, "model call: input must not be empty; send the text the model answers"},
		{map[string]any{"harness": "gemini"}, `model call: "gemini" does not answer model calls; model calls are answered by claude or codex or opencode`},
		{map[string]any{"harness": "agy"}, `model call: "agy" does not answer model calls; model calls are answered by claude or codex or opencode`},
	} {
		result := s.Run(testworld.Invocation{Args: []string{"model", "call", "--token-stdin"}, Stdin: modelCallStdin(token, refused.request)})
		if result.Code != 1 || result.Stdout != "" || lastLine(result.Stderr) != refused.stderr {
			t.Errorf("a call naming %v = %+v, want exit 1 and %q", refused.request, result, refused.stderr)
		}
	}

	limited := callModel(s, token, map[string]any{"limit_ms": 25000})
	s.AwaitTimer(daemon.ModelCallLimitTimer)
	slow := s.HeadlessTask()
	s.Advance(25 * time.Second)
	result := limited.Wait()
	if answer := answered(t, result); result.Code != 1 || protocol.Deref(answer.LimitMs) != 25000 || answer.Error == nil || answer.Text != nil {
		t.Fatalf("a call past its limit = %+v, %+v; want exit 1 with error and limit_ms 25000", result, answer)
	}
	slow.AwaitExited()
	slow.Answer("too late")

	stopped := callModel(s, token, nil)
	abandoned := s.HeadlessTask()
	stopped.Kill()
	abandoned.AwaitExited()
	abandoned.Answer("never read")

	for _, stranger := range []string{"not-a-paired-token", ""} {
		sent := s.Run(testworld.Invocation{Args: []string{"send", "sessions", "--token-stdin"}, Stdin: stranger + "\n"})
		refused := s.Run(testworld.Invocation{Args: []string{"model", "call", "--token-stdin"}, Stdin: modelCallStdin(stranger, nil)})
		sendError := strings.TrimPrefix(lastLine(sent.Stderr), "send sessions: ")
		if refused.Code != sent.Code || refused.Stdout != "" || lastLine(refused.Stderr) != "model call: "+sendError {
			t.Errorf("attn model call with token %q = %+v; attn send refuses it with %+v", stranger, refused, sent)
		}
	}

	var running []*testworld.Running
	var tasks []*fakeagent.HeadlessTask
	for i := range 8 {
		running = append(running, callModel(s, token, map[string]any{"input": fmt.Sprintf("call %d", i)}))
		tasks = append(tasks, s.HeadlessTask())
	}
	ninth := s.Run(testworld.Invocation{Args: []string{"model", "call", "--token-stdin"}, Stdin: modelCallStdin(token, nil)})
	if ninth.Code != 1 || lastLine(ninth.Stderr) != "model call: 8 model calls are already running, attn's limit; retry when one answers" {
		t.Fatalf("a ninth call while eight run = %+v", ninth)
	}
	for i, task := range tasks {
		task.Answer("ok")
		if result := running[i].Wait(); result.Code != 0 {
			t.Fatalf("running call %d = %+v", i, result)
		}
	}
}

func TestAColdModelCallTakesMebibyteInstructionsAndInputOutsideItsArguments(t *testing.T) {
	t.Parallel()
	s, token := modelCallStack(t)
	spare := s.Spare()
	requireStdout(t, s.Attn("settings", "set", "model_calls.agent", "codex"), "codex")
	system := strings.Repeat("An instruction for the call, past the kernel's argument limit.\n", 1<<20/63+1)[:1<<20]
	input := strings.Repeat("A line of a long changelog, past the kernel's argument limit.\n", 1<<20/62+1)[:1<<20]

	for _, harness := range []fakeagent.Harness{fakeagent.Claude, fakeagent.Codex} {
		call := callModel(s, token, map[string]any{"harness": string(harness), "system": system, "input": input})
		task := s.HeadlessTask()
		if task.Harness != harness || slices.Equal(task.Argv, spare.Argv) {
			t.Fatalf("a call naming %s reached %+v, want a cold %s", harness, task.Argv, harness)
		}
		if task.Prompt != strings.TrimSpace(system)+"\n\n"+input {
			t.Fatalf("cold %s got a prompt of %d bytes, want the %d-byte instructions and the %d-byte input", harness, len(task.Prompt), len(system), len(input))
		}
		if slices.ContainsFunc(task.Argv, func(arg string) bool {
			return strings.Contains(arg, "A line of a long changelog") || strings.Contains(arg, "An instruction for the call")
		}) {
			t.Fatalf("the instructions or the input are in cold %s's arguments", harness)
		}
		task.Answer("summarized")
		if result := call.Wait(); result.Code != 0 || protocol.Deref(answered(t, result).Text) != "summarized" {
			t.Fatalf("a cold %s call with %d-byte instructions and a %d-byte input = %+v", harness, len(system), len(input), result)
		}
	}
}

func TestTheSpareEndsWhenModelCallsAreOutOfUse(t *testing.T) {
	t.Parallel()
	s, _ := modelCallStack(t)
	spare := s.Spare()
	s.Advance(4 * time.Hour)
	spare.AwaitExited()

	s.TrustedApp().Send(protocol.SetClientPresenceMessage{Cmd: protocol.CmdSetClientPresence, Visible: true, IdleSeconds: protocol.Ptr(0.0)})
	spare = s.Spare()
	s.Attn("send", "unpair", "Lens")
	spare.AwaitExited()
}

func lastLine(text string) string {
	lines := strings.Split(strings.TrimSpace(text), "\n")
	return lines[len(lines)-1]
}

func TestACodexModelCallRunsOnTheSharedAppServerWhileItRuns(t *testing.T) {
	t.Parallel()
	s, token := modelCallStack(t)
	s.AddCodexMCPServer("users-own")
	s.Spare()

	cold := callModel(s, token, map[string]any{"harness": "codex"})
	task := s.HeadlessTask()
	if task.Harness != fakeagent.Codex || !slices.Contains(task.Argv, "exec") {
		t.Fatalf("with no shared app-server running, a Codex call reached %+v, want a cold codex exec", task)
	}
	task.Answer("Cold.")
	answered(t, cold.Wait())

	app := s.App()
	s.Spawn(app, fakeagent.Codex, s.Path("shop"))
	s.CodexServer()
	call := callModel(s, token, map[string]any{"harness": "codex", "tier": "light"})
	task = s.HeadlessTask()
	if task.Harness != fakeagent.Codex || !slices.Contains(task.Argv, "--listen") ||
		task.Model != "gpt-6-luna" || task.Prompt != "Summarize in one line.\n\nthe long text" {
		t.Fatalf("with the shared app-server running, a Codex call reached %+v, want a tool-free conversation on that server with the light model, the instructions and the input", task)
	}
	task.Answer("A one-line summary.")
	if answer := answered(t, call.Wait()); protocol.Deref(answer.Text) != "A one-line summary." || answer.Harness != "codex" || answer.Model != "gpt-6-luna" {
		t.Fatalf("attn model call = %+v", answer)
	}
	if servers := s.CodexServers(); len(servers) != 1 {
		t.Fatalf("Codex app-servers launched = %v, want only the shared one", servers)
	}
}
