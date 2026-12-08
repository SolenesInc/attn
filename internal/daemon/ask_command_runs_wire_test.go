package daemon_test

import (
	"fmt"
	"maps"
	"regexp"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func askHeldTerminal(app *testworld.Peer, session protocol.SessionID) protocol.TerminalID {
	held := testworld.Await(app, protocol.EventTerminalBindingsUpdated, func(m protocol.TerminalBindingsUpdatedMessage) bool {
		return slices.ContainsFunc(m.TerminalBindings, func(b protocol.TerminalBinding) bool { return b.SessionID == session })
	})
	return held.TerminalBindings[slices.IndexFunc(held.TerminalBindings, func(b protocol.TerminalBinding) bool { return b.SessionID == session })].TerminalID
}

const commandsAsk = `Check the shop on this machine.

~~~sh home:%[1]s shell=bash
echo ok
~~~

~~~sh home:%[1]s shell=bash report=tail
echo building; sh -c 'exit 3'
~~~

~~~sh home:%[1]s shell=bash
echo "a" )
~~~

~~~sh home:%[1]s shell=bash report=tail
false; printf '%%s: ' code; read -r code; echo "got $code"
~~~

~~~sh home:%[1]s shell=bash
sleep 600
~~~

~~~sh home:%[1]s shell=bash
(exit 4)
~~~

:::question
Which store should keep the cache?
- [ ] Postgres — already deployed
- [ ] Redis — one more service
Recommended: Postgres
:::
`

func TestTheAskingAgentHearsOnceHowEachRunOfABlockEndedAndTheAnswerListsEveryRun(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")
	asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"), func(m *protocol.SpawnSessionMessage) { m.InitialPrompt = protocol.Ptr("check the shop") })
	agent := w.Launched(asker)
	agent.Prompted()
	asked, err := cli.AskOpen(protocol.SessionID(asker), "", fmt.Sprintf(commandsAsk, w.Path("shop")), "", w.Path("shop"))
	if err != nil {
		t.Fatalf("ask: %v", err)
	}
	if _, err := cli.AskAmend(protocol.SessionID(asker), asked.ID, "```sh home:"+w.Path("shop")+" run=now\necho hi\n```\n", w.Path("shop")); err == nil || !strings.Contains(err.Error(), "attn does not know run=now") {
		t.Errorf("amending the ask with a block word attn does not know was answered %v; want a refusal naming run=now", err)
	}

	openShowing := func(block int) (protocol.SessionID, protocol.SessionID) {
		t.Helper()
		result, _, _ := w.RequestSpawn(app, shellHarness, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
			m.Cwd = ""
			m.Placement = &protocol.SessionPlacement{AskID: protocol.Ptr(asked.ID), AskCommand: protocol.Ptr(block)}
		})
		if !result.Success {
			t.Fatalf("opening block %d: %s", block, protocol.Deref(result.Error))
		}
		return result.ID, protocol.Deref(result.Shown)
	}
	open := func(block int) protocol.SessionID {
		t.Helper()
		opened, shown := openShowing(block)
		if shown != "" {
			t.Fatalf("opening block %d showed shell %s; want a new run", block, shown)
		}
		return opened
	}
	showsAgain := func(block int, shell protocol.SessionID) {
		t.Helper()
		if _, shown := openShowing(block); shown != shell {
			t.Errorf("opening block %d again while its shell %s is open showed %q; want that shell, and no run", block, shell, shown)
		}
	}
	runsOf := func(block int) func(protocol.AsksUpdatedMessage) []protocol.AskCommandRun {
		return func(m protocol.AsksUpdatedMessage) []protocol.AskCommandRun {
			for _, a := range m.Asks {
				if a.ID == asked.ID && len(a.Commands) >= block {
					return a.Commands[block-1].Runs
				}
			}
			return nil
		}
	}
	awaitRuns := func(block int, want ...protocol.AskCommandRunState) []protocol.AskCommandRun {
		t.Helper()
		var runs []protocol.AskCommandRun
		testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool {
			runs = runsOf(block)(m)
			states := make([]protocol.AskCommandRunState, len(runs))
			for i, run := range runs {
				states[i] = run.State
			}
			return slices.Equal(states, want)
		})
		return runs
	}

	first := open(1)
	awaitRuns(1, protocol.AskCommandRunStateEnded)
	showsAgain(1, first)
	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: first})
	awaitClosed(app, string(first))
	open(1)
	ended := awaitRuns(1, protocol.AskCommandRunStateEnded, protocol.AskCommandRunStateEnded)
	for _, run := range ended {
		if protocol.Deref(run.ExitCode) != 0 || run.ExitCode == nil || run.DurationMs == nil {
			t.Errorf("block 1 run %d reads %+v; want exit 0 with a duration", run.Run, run)
		}
	}
	failed := open(2)
	if run := awaitRuns(2, protocol.AskCommandRunStateEnded)[0]; protocol.Deref(run.ExitCode) != 3 {
		t.Errorf("block 2 reads %+v; want exit 3, the status of its last statement", run)
	}
	if _, err := cli.AskAmend(protocol.SessionID(asker), asked.ID, "Fixed:\n\n~~~sh home:"+w.Path("shop")+" shell=bash\necho fixed\n~~~\n", w.Path("shop")); err != nil {
		t.Fatalf("amending the ask with a fixed block: %v", err)
	}
	showsAgain(2, failed)
	fixed := open(7)
	if fixed == failed {
		t.Errorf("the fixed block opened the failed block's shell %s; want a shell of its own", failed)
	}
	awaitRuns(7, protocol.AskCommandRunStateEnded)
	open(3)
	awaitRuns(3, protocol.AskCommandRunStateRefused)
	waiting := open(4)
	terminal := askHeldTerminal(app, waiting)
	app.AwaitTerminalScreen(string(terminal), "code: ")
	app.Send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: terminal, Data: "1234\r", Source: protocol.Ptr("user")})
	if run := awaitRuns(4, protocol.AskCommandRunStateEnded)[0]; protocol.Deref(run.ExitCode) != 0 {
		t.Errorf("block 4 reads %+v; want exit 0 once its line ended after the input", run)
	}
	machine := ended[0].Machine
	showsAgain(5, open(5))
	if typed, _, _ := w.RequestSpawn(app, shellHarness, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.Cwd, m.Typed = "", protocol.Ptr("echo something else")
		m.Placement = &protocol.SessionPlacement{AskID: protocol.Ptr(asked.ID), AskCommand: protocol.Ptr(1)}
	}); typed.Success {
		t.Errorf("opening block 1 with text it does not hold ran it; want a refusal")
	}
	failing := open(6)
	if run := awaitRuns(6, protocol.AskCommandRunStateEnded)[0]; protocol.Deref(run.ExitCode) != 4 {
		t.Errorf("block 6, a line only a subshell runs, reads %+v; want exit 4", run)
	}
	app.Send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: askHeldTerminal(app, failing), Data: "exit 7\r", Source: protocol.Ptr("user")})
	testworld.Await(app, protocol.EventSessionExited, func(e protocol.SessionExitedMessage) bool { return e.SessionID == failing })
	open(6)
	awaitRuns(6, protocol.AskCommandRunStateEnded, protocol.AskCommandRunStateEnded)

	items := readInbox(t, cli, asker, 50).Items
	told := map[string]int{}
	for _, item := range items {
		if m := regexp.MustCompile(`block (\d) of your ask`).FindStringSubmatch(item.Content); m != nil {
			told[m[1]]++
		}
	}
	if want := map[string]int{"1": 2, "2": 1, "3": 1, "4": 1, "6": 2, "7": 1}; !maps.Equal(told, want) {
		t.Errorf("the agent was told %v times per block; want %v (once per run, never for the block that never ends):\n%s", told, want, inboxContents(items))
	}
	contents := inboxContents(items)
	for _, want := range []string{
		"ran block 2 of your ask",
		": exit 3 after",
		"> building",
		"but nothing ran. bash refused it:",
		"syntax error near unexpected token",
		"got 1234",
		"This was run 2 of the block.",
	} {
		if !strings.Contains(contents, want) {
			t.Errorf("the agent's inbox does not say %q:\n%s", want, contents)
		}
	}
	for _, item := range items {
		if strings.Contains(item.Content, "ran block 1 of your ask") && strings.Contains(item.Content, "Its last lines") {
			t.Errorf("block 1 asks for no last lines, but the agent received them:\n%s", item.Content)
		}
	}
	agent.Reply("Asked about the shop. <!-- attn:state=waiting_input -->")
	answerCacheAsk(t, app, asked.ID)
	answer := agent.Prompted()
	for _, want := range []string{
		"- Block 1, run 1 on " + machine + ": exit 0 after",
		"- Block 1, run 2 on " + machine + ": exit 0 after",
		"- Block 2, run 1 on " + machine + ": exit 3 after",
		"- Block 3, run 1 on " + machine + ": refused, so nothing ran:",
		"- Block 4, run 1 on " + machine + ": exit 0 after",
		"- Block 5, run 1 on " + machine + ": still running when they answered",
		"- Block 6, run 1 on " + machine + ": exit 4 after",
	} {
		if !strings.Contains(answer, want) {
			t.Errorf("the answer does not list %q:\n%s", want, answer)
		}
	}
}
