package daemon_test

import (
	"os"
	"slices"
	"strings"
	"testing"
	"testing/synctest"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func inBubbleWithAgents(t *testing.T, script func(t *testing.T, w *world)) {
	t.Helper()
	prepared := prepareWorld(t)
	synctest.Test(t, func(t *testing.T) {
		bubbled := *prepared
		bubbled.T = t
		w := &world{World: &bubbled, bubbled: true, terms: testworld.NewTerminals(t)}
		w.start()
		script(t, w)
	})
}

type typedAgent struct {
	t      *testing.T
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
	agent := &typedAgent{t: t, id: id, term: w.terminal(id), driver: driver, run: run}
	agent.reports(protocol.StateIdle)
	return agent
}

func (a *typedAgent) reports(state string) {
	a.t.Helper()
	a.seq++
	if err := a.driver.state(a.run, a.seq, state); err != nil {
		a.t.Fatalf("%s reports %s: %v", a.id, state, err)
	}
	synctest.Wait()
}

type bubbleClaude struct {
	t          *testing.T
	id         string
	self       string
	cli        *client.Client
	term       *testworld.Terminal
	transcript *fakeagent.ClaudeTranscript
}

func (w *world) terminal(sessionID string) *testworld.Terminal {
	w.T.Helper()
	return w.terms.Terminal(w.Terminal(sessionID))
}

func (w *world) bubbleClaude(t *testing.T, app *testworld.Peer, dir string) *bubbleClaude {
	t.Helper()
	id := w.Spawn(app, fakeagent.Claude, w.Path(dir))
	agent := w.bootBubbleClaude(t, id)
	if booted := queriedSession(t, agent.cli, id); booted.State != protocol.SessionStateIdle {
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
	conversation := term.Options.ResumeSessionID
	if conversation == "" {
		conversation = string(term.Options.ID)
	}
	agent := &bubbleClaude{t: t, id: id, self: string(term.Options.ID), cli: w.Client(), term: term, transcript: fakeagent.WriteClaudeTranscript(t, cwd, conversation)}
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

	synctest.Wait()
	return agent
}

func (a *bubbleClaude) take(prompt string) {
	a.term.TurnStarted()
	a.transcript.Prompt(prompt)
	if err := a.cli.UpdateStateFromHookEvidence(protocol.TerminalID(a.self), protocol.StateWorking, "", "user_prompt_submit", prompt); err != nil {
		a.t.Errorf("%s reports its prompt taken: %v", a.id, err)
	}
}

func (a *bubbleClaude) reply(text string) {
	a.t.Helper()
	synctest.Wait()
	a.transcript.Answer(text)
	a.reportStop(client.StopFacts{})
	synctest.Wait()
	a.term.TurnEnded()
	synctest.Wait()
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
	synctest.Wait()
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
