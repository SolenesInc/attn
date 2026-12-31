package daemon_test

import (
	"fmt"
	"os"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

// workerWorld has an idle bot whose chat shows on a desktop. Every chat and headless task answers at once.
type workerWorld struct {
	*world
	t   *testing.T
	app *testworld.Peer
	cli *client.Client
	bot protocol.Bot
	cwd string

	answered map[string]int64
	screens  int
}

func newWorkerWorld(t *testing.T, others ...fakeagent.Harness) *workerWorld {
	t.Helper()
	w := newTitlingWorld(t, append(others, fakeagent.Claude, fakeagent.Codex)...)
	w.AnswerHeadlessTasks(answersAtOnce)
	b := &workerWorld{world: w, t: t, cwd: w.Path("shop"), answered: map[string]int64{}}
	if err := os.MkdirAll(b.cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	w.SetCodexFolderTrust(b.cwd, "trusted")
	b.app, b.cli, b.bot = idleBot(t, w, fakeagent.Claude)
	b.shows(string(b.bot.SessionID))
	return b
}

func answersAtOnce(task *fakeagent.HeadlessTask) {
	if task.JudgesATurn() {
		verdict := "DONE"
		if strings.Contains(task.Prompt, "Which column") {
			verdict = "WAITING"
		}
		task.Answer(`{"verdict":"` + verdict + `"}`)
		return
	}
	task.Answer("Done.")
}

func (b *workerWorld) starts(dispatcher, task string, kind protocol.SessionKind) string {
	b.t.Helper()
	return b.startsOn(fakeagent.Claude, dispatcher, task, kind)
}

func (b *workerWorld) startsOn(harness fakeagent.Harness, dispatcher, task string, kind protocol.SessionKind) string {
	b.t.Helper()
	request := delegateFrom(dispatcher, b.cwd, task, harness)
	request.Kind = protocol.Ptr(kind)
	delegated, err := b.cli.Delegate(request)
	if err != nil {
		b.t.Fatalf("delegate %q: %v", task, err)
	}
	return string(delegated.SessionID)
}

func (b *workerWorld) shows(session string) {
	b.t.Helper()
	if shown := requestShowSession(b.app, session); !shown.Success {
		b.t.Fatalf("showing %s: %s", session, protocol.Deref(shown.Error))
	}
}

// tilesOf are the desktops and panes that show the session, as an app that connects now sees them.
func (b *workerWorld) tilesOf(session string) (desktops []string, panes []protocol.DesktopPane) {
	b.t.Helper()
	for _, desktop := range b.App().Initial.Desktops {
		for _, pane := range desktop.Panes {
			if string(pane.SessionID) == session {
				desktops, panes = append(desktops, desktop.ID), append(panes, pane)
			}
		}
	}
	return desktops, panes
}

func hiddenIs(want bool) func(protocol.Session) bool {
	return func(s protocol.Session) bool { return protocol.Deref(s.Hidden) == want }
}

func TestAWorkerStartsWithoutATileAndIsInNoListWhileItWorks(t *testing.T) {
	for _, kind := range []protocol.SessionKind{protocol.SessionKindTerminal, protocol.SessionKindChat} {
		t.Run(string(kind), func(t *testing.T) {
			b := newWorkerWorld(t)
			setSetting(t, b.app, "phone_access_enabled", "true")
			plain := b.Spawn(b.app, fakeagent.Claude, b.Path("plain"))
			b.Launched(plain)
			next := b.NextLaunch()
			first := b.starts(string(b.bot.SessionID), "Migrate the first table", kind)
			rests := protocol.SessionStateIdle
			if kind == protocol.SessionKindTerminal {
				agent := next()
				agent.Prompted()
				agent.Reply("Which column comes first?")
				rests = protocol.SessionStateWaitingInput
			}
			second := b.starts(first, "Check the second table", kind)
			for _, worker := range []string{first, second} {
				seen := testworld.AwaitSession(b.app, worker, func(s protocol.Session) bool {
					return protocol.Deref(s.WorkerOf) == b.bot.ID && protocol.Deref(s.Hidden) && (worker != first || s.State == rests)
				})
				if protocol.Deref(seen.TurnOwed) {
					t.Errorf("the worker %q owes the user a turn", seen.Label)
				}
				if desktops, _ := b.tilesOf(worker); len(desktops) != 0 {
					t.Errorf("the worker %q shows on %q", seen.Label, desktops)
				}
			}

			phone := connectPhone(t, b.world, "phone", b.app.SelectedProfile())
			phone.hello(homegateway.APIVersion)
			frame := phone.sessionsFrameUntil(func(homegateway.HomeGatewaySessions) bool { return true })
			ids := func(sessions []homegateway.HomeGatewaySession) (ids []string) {
				for _, session := range sessions {
					ids = append(ids, session.ID)
				}
				return ids
			}
			onPhone, forBots := ids(frame.Sessions), ids(frame.ForBots)
			if !slices.Contains(onPhone, plain) || slices.Contains(onPhone, first) || slices.Contains(onPhone, second) {
				t.Errorf("the phone lists %q, want %s and neither worker, %s or %s", onPhone, plain, first, second)
			}
			if len(forBots) != 2 || !slices.Contains(forBots, first) || !slices.Contains(forBots, second) {
				t.Errorf("the phone can open %q for the bot, want both workers, %s and %s", forBots, first, second)
			}
			for _, worker := range frame.ForBots {
				if of := protocol.Deref(worker.WorkerOf); of != b.bot.ID {
					t.Errorf("the phone has %s as a worker of %q, want %s", worker.ID, of, b.bot.ID)
				}
			}
			before := connectPhone(t, b.world, "before", b.app.SelectedProfile())
			before.hello(52)
			frame = before.sessionsFrameUntil(func(homegateway.HomeGatewaySessions) bool { return true })
			if onPhone := ids(frame.Sessions); len(frame.ForBots) != 0 || slices.Contains(onPhone, first) || slices.Contains(onPhone, second) {
				t.Errorf("a phone of api 52 has %q and %q for bots, want no worker in either", onPhone, ids(frame.ForBots))
			}
			listed, err := b.cli.Query("")
			if err != nil {
				t.Fatal(err)
			}
			for _, worker := range []string{first, second} {
				if !slices.ContainsFunc(listed, func(s protocol.Session) bool { return string(s.ID) == worker }) {
					t.Errorf("attn list leaves out the worker %s", worker)
				}
			}
		})
	}
}

func TestABotsDelegateAnswersBeforeItsWorkersFirstTurn(t *testing.T) {
	b := newWorkerWorld(t)
	b.AskFolderTrustAtNextBoot()
	tools := agentToolsCaller{w: b.world, bearer: agentCredential(t, b.world, "c."+string(b.bot.SessionID))}
	script := fmt.Sprintf(`delegate({brief: "Migrate the first table", cwd: %q, agent: "claude", model: "default", desktop: "1"})`, t.TempDir())
	text, failed := tools.script(t, "attn_do", script)
	if failed || !strings.Contains(text, `state: "preparing"`) || !strings.Contains(text, `session_id: "`) {
		t.Errorf("delegate answered %s, want the worker's session while it is still starting", text)
	}
	if !strings.Contains(text, `off_desktop: true`) {
		t.Errorf("delegate to desktop 1 answered %s, want it to say that the worker is on no desktop", text)
	}
}

func TestAWorkerThatOpensItsTurnRingsNoPhone(t *testing.T) {
	w, app, cli, phone := phonePushWorld(t, true, true)
	_, _, bot := idleBot(t, w, fakeagent.Claude)
	cwd := registerDelegationCaller(t, w, cli, "shop")
	launched := w.NextLaunch()
	delegated, err := cli.Delegate(delegateFrom(string(bot.SessionID), cwd, "Migrate the first table", fakeagent.Claude))
	if err != nil {
		t.Fatal(err)
	}
	agent := launched()
	agent.Prompted()
	if opened, err := cli.AgentTurn(delegated.SessionID, protocol.AgentTurnActionOpen); err != nil || opened.Outcome != protocol.AgentTurnOutcomeOpensAtStop {
		t.Fatalf("attn turn open from a working worker = %+v, %v; want it to open at the stop", opened, err)
	}
	agent.Reply("Which column comes first? <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(app, string(delegated.SessionID), func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
	askFrom(t, cli, "reviewer", "", ":::question\nStill here?\n- [ ] Yes\n- [ ] No\n:::\n", "", w.Path("reviewer"))
	phone.expect("ask", "Still here?")
}

func TestAWorkerRunsOnWithoutItsTileAndOpensAgainBesideItsBotsChat(t *testing.T) {
	for _, kind := range []protocol.SessionKind{protocol.SessionKindTerminal, protocol.SessionKindChat} {
		t.Run(string(kind), func(t *testing.T) {
			b := newWorkerWorld(t)
			worker := b.starts(string(b.bot.SessionID), "Migrate the first table", kind)
			b.shows(worker)
			var agent *fakeagent.Run
			if kind == protocol.SessionKindTerminal {
				agent = b.Launched(worker)
				agent.Prompted()
			}
			_, before := b.tilesOf(worker)
			botDesktops, _ := b.tilesOf(string(b.bot.SessionID))

			onlooker := b.App()
			desktop, pane := placedPane(t, b.world, worker)
			if closed := closeTileFromApp(b.app, desktop.ID, pane); !closed.Success || closed.ClosedSessionID != nil {
				t.Fatalf("closing the worker's tile = %+v, want the tile gone and the worker kept", closed)
			}
			testworld.AwaitSession(onlooker, worker, hiddenIs(true))
			testworld.Await(onlooker, protocol.EventProfileArrangementChanged, func(e protocol.ProfileArrangementChangedMessage) bool {
				return !slices.ContainsFunc(e.Desktops, func(d protocol.Desktop) bool {
					return slices.ContainsFunc(d.Panes, func(p protocol.DesktopPane) bool { return string(p.SessionID) == worker })
				})
			})
			b.restart()
			b.app = b.App()
			if desktops, _ := b.tilesOf(worker); len(desktops) != 0 {
				t.Fatalf("after a restart the closed tile shows on %q", desktops)
			}
			if agent != nil {
				agent.Reply("Half of the table is migrated. <!-- attn:state=idle -->")
				testworld.AwaitSession(b.app, worker, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			}
			elsewhere := createDesktop(b.app, string(desktop.ProfileID))
			switchDesktop(b.app, string(desktop.ProfileID), elsewhere.ID)
			b.shows(worker)
			testworld.AwaitSession(b.app, worker, hiddenIs(false))
			desktops, after := b.tilesOf(worker)
			if !slices.Equal(desktops, botDesktops) || after[0].RuntimeID != before[0].RuntimeID || after[0].Kind != before[0].Kind {
				t.Errorf("the worker opened on %q in %+v, want its own %+v beside its bot on %q", desktops, after, before, botDesktops)
			}
		})
	}
}

func TestClosingADesktopLeavesTheWorkersOnItRunning(t *testing.T) {
	b := newWorkerWorld(t)
	worker := b.starts(string(b.bot.SessionID), "Migrate the first table", protocol.SessionKindTerminal)
	b.shows(worker)
	agent := b.Launched(worker)
	agent.Prompted()
	desktop, pane := placedPane(t, b.world, worker)
	elsewhere := createDesktop(b.app, string(desktop.ProfileID))
	moved := mustProfileRequest(b.app, protocol.DesktopMoveLeafMessage{Cmd: protocol.CmdDesktopMoveLeaf, RequestID: "move", SourceDesktopID: desktop.ID, LeafID: pane, TargetDesktopID: protocol.Ptr(elsewhere.ID)}, "move")
	at := slices.IndexFunc(moved.Desktops, func(d protocol.Desktop) bool { return d.ID == elsewhere.ID })
	mustProfileRequest(b.app, protocol.DesktopCloseMessage{Cmd: protocol.CmdDesktopClose, RequestID: "close", DesktopID: elsewhere.ID, ExpectedRevision: moved.Desktops[at].Revision}, "close")
	if desktops, _ := b.tilesOf(worker); len(desktops) != 0 {
		t.Fatalf("the worker still shows on %q", desktops)
	}
	b.shows(worker)
	b.app.TypeLine(worker, "go on")
	agent.Prompted()
}

func TestAWorkerWithoutATileComesBackFromARebootWithoutOne(t *testing.T) {
	for _, harness := range []fakeagent.Harness{fakeagent.Claude, fakeagent.Codex} {
		t.Run(string(harness), func(t *testing.T) {
			terminalsEndWithDaemon(t)
			b := newWorkerWorld(t)
			worker := b.startsOn(harness, string(b.bot.SessionID), "Migrate the first table", protocol.SessionKindTerminal)
			b.shows(worker)
			agent := b.Launched(worker)
			agent.Prompted()
			agent.Reply("Half of the table is migrated. <!-- attn:state=idle -->")
			testworld.AwaitSession(b.app, worker, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			terminal := b.Terminal(worker)
			desktop, pane := placedPane(t, b.world, worker)
			if closed := closeTileFromApp(b.app, desktop.ID, pane); !closed.Success {
				t.Fatalf("closing the worker's tile: %s", protocol.Deref(closed.Error))
			}

			b.restart()
			b.app = b.App()
			revived := b.LaunchedCarrying(terminal)
			if !revived.Resumed {
				t.Error("the worker came back without its conversation")
			}
			testworld.AwaitSessionFromConnect(b.app, worker, func(s protocol.Session) bool {
				return s.State != protocol.SessionStateRecoverable && s.State != protocol.SessionStateLaunching
			})
			if desktops, _ := b.tilesOf(worker); len(desktops) != 0 {
				t.Fatalf("the worker came back with a tile on %q", desktops)
			}
			b.shows(worker)
			b.app.TypeLine(worker, "go on")
			revived.Prompted()
		})
	}
}

func TestWhatAWorkerReportsAndAWorkerThatNeverStartsReachTheBotAndNotTheUser(t *testing.T) {
	harvests := func(b *workerWorld, launched func() *fakeagent.Run, started *protocol.DelegationOperation) {
		launched().Prompted()
		done, err := b.cli.AwaitDelegation(started, func(*protocol.DelegationOperation) {})
		if err != nil {
			b.t.Fatal(err)
		}
		moveDelegationSeed(b.t, b.cli, string(done.SessionID), done.Result.SeedID, "harvest", "The first table is migrated.")
	}
	for _, tc := range []struct {
		name, role, says string
		happens          func(*workerWorld, func() *fakeagent.Run, *protocol.DelegationOperation)
	}{
		{"a Builder harvests", "builder", "The first table is migrated.", harvests},
		{"a Pathfinder harvests", "pathfinder", "The first table is migrated.", harvests},
		{"an Orchestrator harvests", "orchestrator", "The first table is migrated.", harvests},
		{"it exits before its first turn", "builder", "before starting its first turn", func(b *workerWorld, launched func() *fakeagent.Run, started *protocol.DelegationOperation) {
			launched().Exit(1)
			if failed, err := b.cli.AwaitDelegation(started, func(*protocol.DelegationOperation) {}); err != nil || failed.State != protocol.DelegationOperationStateFailed {
				b.t.Fatalf("the delegation of a worker that exited ended as %+v, %v; want it failed", failed, err)
			}
		}},
		{"it stops at a question only a person can answer", "builder", "Nothing here is being worked on", func(b *workerWorld, _ func() *fakeagent.Run, started *protocol.DelegationOperation) {
			b.awaitTimer("delegation-first-turn")
			b.shows(string(started.SessionID))
			b.app.AwaitScreen(string(started.SessionID), folderTrustChoice)
			b.advance(90 * time.Second)
		}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			b := newWorkerWorld(t)
			setSetting(t, b.app, "queue_mode_enabled", "true")
			turnRolesOn(t, b.app)
			b.AskFolderTrustAtNextBoot()
			cwd := b.cwd
			if tc.says == "Nothing here is being worked on" {
				cwd = t.TempDir()
			}
			launched := b.NextLaunch()
			request := delegateFrom(string(b.bot.SessionID), cwd, "Migrate the first table", fakeagent.Claude)
			request.Role = protocol.Ptr(tc.role)
			started, err := b.cli.StartDelegation(request)
			if err != nil {
				t.Fatal(err)
			}
			tc.happens(b, launched, started)
			b.settle()
			status, err := b.cli.DelegationStatus(started.OperationID)
			if err != nil {
				t.Fatal(err)
			}
			seed := protocol.Deref(status.SeedID)
			if heard := inboxContents(readInbox(t, b.cli, string(b.bot.SessionID), 0).Items); seed == "" || !strings.Contains(heard, seed+" moved") {
				t.Errorf("the bot heard %q, want news of %q", heard, seed)
			}
			notes, err := b.cli.SeedNotes(b.bot.SessionID, seed, client.SeedNotesQuery{})
			if err != nil || !slices.ContainsFunc(notes.Notes, func(n protocol.SeedNote) bool { return strings.Contains(n.Body, tc.says) }) {
				t.Errorf("the bot reads %+v on the seed (%v), want it to say %q", notes, err, tc.says)
			}
			if worker, err := b.cli.Query(""); err != nil || slices.ContainsFunc(worker, func(s protocol.Session) bool { return s.ID == started.SessionID && protocol.Deref(s.TurnOwed) }) {
				t.Errorf("the worker's turn was opened to the user (%v)", err)
			}
		})
	}
}

func TestASearchFindsTheSeedsOfTheAgentsThatABotOrAnAgentStartedTheLastCreatedFirst(t *testing.T) {
	b := newWorkerWorld(t)
	worker, first := b.sent(fakeagent.Claude, string(b.bot.SessionID), "Draft the letter to the landlord", protocol.SessionKindChat)
	_, below := b.sent(fakeagent.Claude, worker, "Look up the landlord", protocol.SessionKindChat)
	_, last := b.sent(fakeagent.Claude, string(b.bot.SessionID), "Plan the trip", protocol.SessionKindChat)
	unworked, err := b.cli.SeedPlant(b.bot.SessionID, "Nobody works this one", "", "", "")
	if err != nil {
		t.Fatal(err)
	}
	b.sent(fakeagent.Claude, b.userShell(), "Work for the user", protocol.SessionKindChat)
	setSetting(t, b.app, "phone_access_enabled", "true")
	phone := connectPhone(t, b.world, "phone", b.app.SelectedProfile())
	phone.welcomed()

	for _, tc := range []struct {
		name, above string
		terms, ids  []string
		want        []string
	}{
		{"the bot's", b.bot.ID, nil, nil, []string{last, below, first}},
		{"the worker's own", worker, nil, nil, []string{below}},
		{"the bot's with a word", b.bot.ID, []string{"trip"}, nil, []string{last}},
		{"those of a bot that is gone", "bot-gone", nil, nil, nil},
		{"the named ones of the worker", worker, nil, []string{below, last, "s-gone"}, []string{below}},
	} {
		found := testworld.Request(b.app, protocol.GardenSearchMessage{
			Cmd: protocol.CmdGardenSearch, RequestID: tc.name, Is: []string{"any"}, WorkerOf: protocol.Ptr(tc.above), Terms: tc.terms, Ids: tc.ids,
		}, protocol.EventGardenSearchResult, func(m protocol.GardenSearchResultMessage) bool { return m.RequestID == tc.name })
		var got []string
		for _, hit := range found.Hits {
			got = append(got, hit.Seed.ID)
		}
		if !found.Success || !slices.Equal(got, tc.want) || found.Total != len(tc.want) {
			t.Errorf("%s seeds are %q of %d (%s), want %q", tc.name, got, found.Total, protocol.Deref(found.Error), tc.want)
		}
		onPhone := phone.searchGarden(homegateway.HomeGatewayGardenSearch{WorkerOf: protocol.Ptr(tc.above), Search: protocol.Ptr(strings.Join(tc.terms, " "))})
		got = nil
		for _, seed := range onPhone.Seeds {
			got = append(got, seed.ID)
		}
		if !slices.Equal(got, tc.want) || onPhone.Total != len(tc.want) {
			t.Errorf("on the phone %s seeds are %q of %d, want %q", tc.name, got, onPhone.Total, tc.want)
		}
	}

	moveDelegationSeed(t, b.cli, string(b.bot.SessionID), unworked.ID, "harvest", "Not needed after all.")
	closed := phone.searchGarden(homegateway.HomeGatewayGardenSearch{Closed: protocol.Ptr(true)}).Seeds
	if len(closed) != 1 || closed[0].ID != unworked.ID || closed[0].Title != "Nobody works this one" || closed[0].Status != "harvested" || protocol.Deref(closed[0].Reason) != "Not needed after all." || closed[0].CreatedAt == "" || protocol.Deref(closed[0].ClosedAt) == "" {
		t.Errorf("the phone finds the closed seeds %+v, want the harvested %s with its title and reason", closed, unworked.ID)
	}
	open := phone.searchGarden(homegateway.HomeGatewayGardenSearch{Closed: protocol.Ptr(false), Ids: []string{first, last, unworked.ID}}).Seeds
	if len(open) != 2 || slices.ContainsFunc(open, func(seed homegateway.HomeGatewayFoundSeed) bool {
		return protocol.Deref(seed.Agent) == "" || seed.ClosedAt != nil
	}) {
		t.Errorf("the phone finds the open seeds %+v of those it named, want %s and %s with their agents", open, first, last)
	}

	b.restart()
	restarted := testworld.Request(b.App(), protocol.GardenSearchMessage{
		Cmd: protocol.CmdGardenSearch, RequestID: "restarted", Is: []string{"any"}, WorkerOf: protocol.Ptr(b.bot.ID),
	}, protocol.EventGardenSearchResult, func(m protocol.GardenSearchResultMessage) bool { return m.RequestID == "restarted" })
	var kept []string
	for _, hit := range restarted.Hits {
		kept = append(kept, hit.Seed.ID)
	}
	if want := []string{last, below, first}; !slices.Equal(kept, want) {
		t.Errorf("after a restart the bot's seeds are %q (%s), want %q", kept, protocol.Deref(restarted.Error), want)
	}
}
