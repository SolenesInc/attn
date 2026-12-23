package daemon_test

import (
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

func inWorldWithFakeTerminals(t *testing.T, script func(t *testing.T, w *world)) {
	t.Helper()
	inPreparedWorldWithFakeTerminals(t, prepareWorld(t), script)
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

type terminalClaude struct {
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

func (w *world) terminalClaude(t *testing.T, app *testworld.Peer, dir string) *terminalClaude {
	t.Helper()
	id := w.Spawn(app, fakeagent.Claude, w.Path(dir))
	agent := w.bootTerminalClaude(t, id)
	if booted := queriedSession(t, agent.cli, id); booted.State != protocol.SessionStateIdle {
		t.Fatalf("%s booted %s, want idle", id, booted.State)
	}
	return agent
}

func (w *world) bootTerminalClaude(t *testing.T, id string) *terminalClaude {
	t.Helper()
	return w.bootTerminalClaudeWithItsMod(t, id, true)
}

// bootTerminalClaudeWithItsMod boots the Claude of a terminal spawned after StartNextClaudeLate. With polls false its mod
// has not polled yet, as in the seconds after Claude Code draws its prompt.
func (w *world) bootTerminalClaudeWithItsMod(t *testing.T, id string, polls bool) *terminalClaude {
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
	agent := &terminalClaude{t: t, w: w, id: id, self: string(term.Options.ID), cli: w.Client(), term: term, transcript: fakeagent.WriteClaudeTranscript(t, w.wall, cwd, conversation), tookWait: make(chan struct{})}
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

func (a *terminalClaude) take(prompt string) {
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

func (a *terminalClaude) takenCount() int {
	a.takeMu.Lock()
	defer a.takeMu.Unlock()
	return len(a.taken)
}

func (a *terminalClaude) awaitTaken(want int, what string) {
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

func (a *terminalClaude) reply(text string) {
	a.t.Helper()
	a.w.settle()
	a.transcript.Answer(text)
	a.reportStop(client.StopFacts{})
	a.w.settle()
	a.term.TurnEnded()
	a.w.settle()
}

func (a *terminalClaude) stop(facts client.StopFacts) {
	a.t.Helper()
	a.reportStop(facts)
	a.term.TurnEnded()
}

func (a *terminalClaude) reportStop(facts client.StopFacts) {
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

func (a *terminalClaude) keepWorkingFor(w *world, d time.Duration) {
	a.t.Helper()
	for range int(d / time.Minute) {
		if err := a.cli.UpdateState(protocol.TerminalID(a.self), protocol.StateWorking); err != nil {
			a.t.Fatalf("%s reports its tool use: %v", a.id, err)
		}
		w.advance(time.Minute)
	}
}

func (a *terminalClaude) tookDoorbells(want int) {
	a.t.Helper()
	a.w.settle()
	if got := a.promptsContaining(inboxDoorbell); got != want {
		a.t.Fatalf("%s took the prompts %q, want %d of them the inbox doorbell", a.id, a.prompts(), want)
	}
}

func (a *terminalClaude) prompts() []string {
	return a.term.Submitted()
}

func (a *terminalClaude) givenContaining(text string) int {
	given := append(a.prompts(), a.term.HeldByMod()...)
	return len(slices.DeleteFunc(given, func(p string) bool { return !strings.Contains(p, text) }))
}

func (a *terminalClaude) promptsContaining(text string) int {
	return len(slices.DeleteFunc(a.prompts(), func(p string) bool { return !strings.Contains(p, text) }))
}
