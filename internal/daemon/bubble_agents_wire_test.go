package daemon_test

import (
	"fmt"
	"os"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func inBubbleWithAgents(t *testing.T, script func(t *testing.T, w *world)) {
	t.Helper()
	inBubbleWithFakeTerminals(t, prepareWorld(t), script)
}

type typedAgent struct {
	t      *testing.T
	w      *world
	id     string
	term   *testworld.Terminal
	driver *driverPeer
	run    driverLaunch
	seq    uint64
}

// typedAgent starts an idle agent that attn types into: a plugin harness that reports its state and takes no input itself.
func (w *world) typedAgent(t *testing.T, app *testworld.Peer) *typedAgent {
	t.Helper()
	driver := connectDriver(t, w, "typed-plugin", "typed", map[string]bool{"state_reporting": true})
	id, run := spawnDriven(w, app, driver, w.Path("shop"))
	agent := &typedAgent{t: t, w: w, id: id, term: w.terminal(id), driver: driver, run: run}
	agent.reports(protocol.StateIdle)
	return agent
}

func (a *typedAgent) reports(state string) {
	a.t.Helper()
	a.seq++
	if err := a.driver.state(a.run, a.seq, state); err != nil {
		a.t.Fatalf("%s reports %s: %v", a.id, state, err)
	}
	a.w.settle()
}

type bubbleClaude struct {
	t          *testing.T
	w          *world
	id         string
	self       string
	cli        *client.Client
	term       *testworld.Terminal
	transcript *fakeagent.ClaudeTranscript

	takeMu   sync.Mutex
	taken    []string
	tookWait chan struct{}
}

func (w *world) terminal(sessionID string) *testworld.Terminal {
	w.T.Helper()
	return w.terms.Terminal(w.Terminal(sessionID))
}

func (w *world) bubbleClaude(t *testing.T, app *testworld.Peer, dir string) *bubbleClaude {
	t.Helper()
	id := w.Spawn(app, fakeagent.Claude, w.Path(dir))
	booting := len(app.Log())
	agent := w.bootBubbleClaude(t, id)
	if booted := testworld.AwaitSessionSince(app, booting, id, func(s protocol.Session) bool { return s.State != protocol.SessionStateLaunching }); booted.State != protocol.SessionStateIdle {
		t.Fatalf("%s booted %s, want idle", id, booted.State)
	}
	return agent
}

func (w *world) bootBubbleClaude(t *testing.T, id string) *bubbleClaude {
	t.Helper()
	return w.bootBubbleClaudeWithItsMod(t, id, true)
}

// bootBubbleClaudeWithItsMod boots the Claude of a terminal spawned after StartNextClaudeLate. With polls false its mod
// has not polled yet, as in the seconds after Claude Code draws its prompt.
func (w *world) bootBubbleClaudeWithItsMod(t *testing.T, id string, polls bool) *bubbleClaude {
	t.Helper()
	term := w.terminal(id)
	if term == nil {
		t.Fatalf("session %s has no terminal", id)
	}
	cwd := term.Options.CWD
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	conversation := string(term.Options.ID)
	if i := slices.Index(term.Options.AgentArgv, "-r"); i >= 0 && i+1 < len(term.Options.AgentArgv) && !strings.HasPrefix(term.Options.AgentArgv[i+1], "-") {
		conversation = term.Options.AgentArgv[i+1]
	}
	agent := &bubbleClaude{t: t, w: w, id: id, self: string(term.Options.ID), cli: w.Client(), term: term, transcript: fakeagent.WriteClaudeTranscript(t, cwd, conversation), tookWait: make(chan struct{})}
	term.OnSubmit(agent.take)
	if polls {
		term.ClaudeStarted()
	}
	if err := agent.cli.ObserveAgentConversation(protocol.TerminalID(agent.self), agent.transcript.ConversationID, agent.transcript.Path, ""); err != nil {
		t.Fatalf("session start of %s: %v", id, err)
	}
	term.Heartbeat("not_busy", "Claude Code")
	for i, arg := range term.Options.AgentArgv {
		if (arg == "--" || arg == "--initial-prompt") && i+1 < len(term.Options.AgentArgv) {
			agent.take(term.Options.AgentArgv[i+1])
			break
		}
	}

	w.settle()
	return agent
}

func (a *bubbleClaude) take(prompt string) {
	a.term.TurnStarted()
	a.transcript.Prompt(prompt)
	if err := a.cli.UpdateStateFromHookEvidence(protocol.TerminalID(a.self), protocol.StateWorking, "", "user_prompt_submit", prompt); err != nil {
		a.t.Errorf("%s reports its prompt taken: %v", a.id, err)
	}
	a.takeMu.Lock()
	a.taken = append(a.taken, prompt)
	close(a.tookWait)
	a.tookWait = make(chan struct{})
	a.takeMu.Unlock()
}

func (a *bubbleClaude) takenCount() int {
	a.takeMu.Lock()
	defer a.takeMu.Unlock()
	return len(a.taken)
}

func (a *bubbleClaude) awaitTaken(want int, what string) {
	a.t.Helper()
	guard := time.NewTimer(fakeagent.HangGuard)
	defer guard.Stop()
	for {
		a.takeMu.Lock()
		done := len(a.taken) >= want
		wait := a.tookWait
		a.takeMu.Unlock()
		if done {
			return
		}
		select {
		case <-wait:
		case <-guard.C:
			a.t.Fatalf("%s did not take %s within %s", a.id, what, fakeagent.HangGuard)
		}
	}
}

// typePrompt sends text into the terminal through app and waits until the fake Claude has finished reporting
// UserPromptSubmit to the daemon, matching real Claude Code's synchronous UserPromptSubmit hook before a turn runs.
func (a *bubbleClaude) typePrompt(app *testworld.Peer, text string) {
	a.t.Helper()
	want := a.takenCount() + 1
	app.TypeLine(a.id, text)
	a.awaitTaken(want, fmt.Sprintf("prompt %q", text))
}

func (a *bubbleClaude) reply(text string) {
	a.t.Helper()
	a.w.settle()
	a.transcript.Answer(text)
	a.reportStop(client.StopFacts{})
	a.w.settle()
	a.term.TurnEnded()
	a.w.settle()
}

func (a *bubbleClaude) stop(facts client.StopFacts) {
	a.t.Helper()
	a.reportStop(facts)
	a.term.TurnEnded()
}

func (a *bubbleClaude) reportStop(facts client.StopFacts) {
	a.t.Helper()
	running := make([]map[string]string, 0, len(facts.BackgroundTasks))
	for _, task := range facts.BackgroundTasks {
		running = append(running, map[string]string{
			"status": "running", "id": protocol.Deref(task.ID), "type": protocol.Deref(task.Kind), "description": protocol.Deref(task.Description),
			"command": protocol.Deref(task.Command), "agent_type": protocol.Deref(task.AgentType), "name": protocol.Deref(task.Name),
			"server": protocol.Deref(task.Server), "tool": protocol.Deref(task.Tool),
		})
	}
	a.term.ReportTurnEnd(a.transcript.Path, running, facts.ScheduledWork)
}

func (a *bubbleClaude) keepWorkingFor(w *world, d time.Duration) {
	a.t.Helper()
	for range int(d / time.Minute) {
		if err := a.cli.UpdateState(protocol.TerminalID(a.self), protocol.StateWorking); err != nil {
			a.t.Fatalf("%s reports its tool use: %v", a.id, err)
		}
		w.advance(time.Minute)
	}
}

func (a *bubbleClaude) tookDoorbells(want int) {
	a.t.Helper()
	a.w.settle()
	if got := a.promptsContaining(inboxDoorbell); got != want {
		a.t.Fatalf("%s took the prompts %q, want %d of them the inbox doorbell", a.id, a.prompts(), want)
	}
}

func (a *bubbleClaude) prompts() []string {
	return a.term.Submitted()
}

func (a *bubbleClaude) givenContaining(text string) int {
	given := append(a.prompts(), a.term.HeldByMod()...)
	return len(slices.DeleteFunc(given, func(p string) bool { return !strings.Contains(p, text) }))
}

func (a *bubbleClaude) promptsContaining(text string) int {
	return len(slices.DeleteFunc(a.prompts(), func(p string) bool { return !strings.Contains(p, text) }))
}
