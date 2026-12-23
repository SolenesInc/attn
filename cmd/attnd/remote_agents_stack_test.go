package main_test

import (
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/testworld"
)

func TestOutpostAgentsQueueMessagesOfflineAndRecoverAcrossBothRestarts(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t)
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	shareOutpostCodex(t, pair)
	app := pair.App
	outpost.SetCodexFolderTrust(outpost.Path("agent"), "trusted")
	id := home.Spawn(app, fakeagent.Codex, outpost.Path("agent"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	announcements := []*testworld.Peer{app}
	assertOneLaunch := func() {
		t.Helper()
		count := 0
		for _, peer := range announcements {
			for _, e := range peer.Received() {
				if e.Event == protocol.EventSessionRegistered && e.Session != nil && string(e.Session.ID) == id {
					count++
				}
			}
		}
		if count != 1 {
			t.Fatalf("launch announcements = %d, want exactly one", count)
		}
	}
	terminal := protocol.TerminalID(app.Terminal(id))
	agent := outpost.LaunchedCarrying(string(terminal))
	app.TypeLine(id, "before disconnect")
	agent.Prompted()
	agent.Reply("Ready. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(app, id, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
	url := "https://github.com/example/project/pull/1"
	if err := outpost.Client().RecordPullRequestCreatedFromTerminal(terminal, url); err != nil {
		t.Fatal(err)
	}
	testworld.AwaitSession(app, id, func(s protocol.Session) bool { return len(s.PullRequests) == 1 })
	if err := home.Client().ForgetSessionPullRequest(protocol.SessionID(id), url); err != nil {
		t.Fatal(err)
	}
	testworld.AwaitSession(app, id, func(s protocol.Session) bool { return len(s.PullRequests) == 0 })
	sender := home.Spawn(app, fakeagent.Harness("shell"), home.Path("sender"))
	mark := app.EventCount()
	pair.Disconnect()
	outpostReachSince(app, mark, "outpost", protocol.OutpostReachUnreachable)
	if err := home.Client().SnoozeSession("", protocol.SessionID(id), time.Now().Add(time.Hour)); err == nil || !strings.Contains(err.Error(), "outpost is unreachable") {
		t.Fatalf("offline snooze = %v", err)
	}
	message, err := home.Client().AgentMsg(id, protocol.SessionID(sender), "continue when connected")
	if err != nil || message == nil || !strings.Contains(message.Detail, "outpost, which is unreachable") {
		t.Fatalf("offline message = %+v, %v", message, err)
	}
	t.Logf("offline message: %s", message.Detail)
	mark = app.EventCount()
	pair.Reconnect()
	stopRetries := home.FireTimers(bridge.RetryTimer)
	outpostReachSince(app, mark, "outpost", protocol.OutpostReachReachable)
	stopRetries()
	if prompt := outpost.CodexServer().Prompted(agent.ConversationID); !strings.Contains(prompt, "attn") {
		t.Fatalf("queued inbox ring = %q", prompt)
	}
	outpost.CodexServer().Reply(agent.ConversationID, "Connected. <!-- attn:state=waiting_input -->")
	testworld.AwaitSessionSince(app, mark, id, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
	assertOneLaunch()
	for _, restart := range []struct {
		name  string
		stack *testworld.Stack
	}{{"home", home}, {"outpost", outpost}} {
		mark = app.EventCount()
		restart.stack.Stop()
		if restart.name == "outpost" {
			outpostReachSince(app, mark, "outpost", protocol.OutpostReachUnreachable)
			mark = app.EventCount()
		}
		restart.stack.Start()
		if restart.name == "home" {
			app = home.App()
			announcements = append(announcements, app)
			outpostStateOnConnect(app, "outpost", protocol.OutpostStateConnected)
		} else {
			stopRetries := home.FireTimers(bridge.RetryTimer)
			outpostReachSince(app, mark, "outpost", protocol.OutpostReachReachable)
			stopRetries()
		}
		app.TypeLine(id, "after "+restart.name+" restart")
		agent.Prompted()
		agent.Reply("Still current. <!-- attn:state=waiting_input -->")
		current := testworld.AwaitSession(app, id, func(s protocol.Session) bool {
			return protocol.Deref(s.TurnOwed) && s.State == protocol.SessionStateWaitingInput
		})
		if len(current.PullRequests) != 0 {
			t.Fatalf("%s restart restored a forgotten PR: %+v", restart.name, current.PullRequests)
		}
		assertOneLaunch()
		t.Logf("%s restart: %s is current; forgotten PR stays absent; exactly one launch announcement", restart.name, id)
	}
}

func TestAnOutpostConversationMoveRebindsBeforeReload(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t)
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	app := pair.App
	id := home.Spawn(app, fakeagent.Claude, outpost.Path("agent"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	terminal := app.Terminal(id)
	agent := outpost.LaunchedCarrying(terminal)
	app.TypeLine(id, "before clear")
	agent.Prompted()
	agent.Reply("Ready. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(app, id, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
	app.TypeLine(id, "/clear")
	agent.Prompted()
	opened := testworld.Await(app, protocol.EventSessionRegistered, func(e protocol.WebSocketEvent) bool {
		return e.Session != nil && protocol.Deref(e.Session.Succeeds) == protocol.SessionID(id)
	})
	next := *opened.Session
	app.TypeLine(string(next.ID), "after clear")
	agent.Prompted()
	conversation := agent.ConversationID
	agent.Reply("Switched. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(app, string(next.ID), func(s protocol.Session) bool {
		return protocol.Deref(s.TurnOwed) && s.Usage != nil && s.Usage.TotalTokens > 0
	})
	reloaded := testworld.Request(app, protocol.ReloadSessionMessage{Cmd: protocol.CmdReloadSession, ID: next.ID, Cols: 100, Rows: 30}, protocol.EventReloadSessionResult, func(r protocol.ReloadSessionResultMessage) bool { return r.ID == next.ID })
	if !reloaded.Success {
		t.Fatalf("reload: %s", protocol.Deref(reloaded.Error))
	}
	resumed := outpost.LaunchedCarrying(terminal)
	if resumed.ConversationID != conversation {
		t.Fatalf("reload resumed %s, want %s", resumed.ConversationID, conversation)
	}
	t.Logf("home bound %s -> %s on outpost; reload continues %s", id, next.ID, conversation)
}

func shareOutpostCodex(t *testing.T, pair *testworld.OutpostPair) {
	t.Helper()
	noCodex, err := exec.LookPath("false")
	if err != nil {
		t.Fatal(err)
	}
	if configured := pair.Home.Attn("settings", "set", "codex_terminal_executable", noCodex); configured.Code != 0 {
		t.Fatal(configured)
	}
	pair.Outpost.SetCodexFolderTrust(pair.Outpost.Path("agent"), "trusted")
}

func TestAHiddenOutpostCodexStaysLiveWhileOfflineAndCanBeShownAgain(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t)
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	reported := home.PauseEvery(pausepoint.OutpostRecoveryReported)
	applied := home.PauseEvery(pausepoint.OutpostRecoveryApplied)
	pair.Start()
	reported.Await()
	reported.Release()
	applied.Await()
	applied.Release()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	shareOutpostCodex(t, pair)
	app := pair.App
	id := home.Spawn(app, fakeagent.Codex, outpost.Path("agent"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	agent := outpost.LaunchedCarrying(app.Terminal(id))
	app.TypeLine(id, "before hiding")
	agent.Prompted()
	original := agent.ConversationID
	agent.Reply("Hidden soon. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(app, id, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
	app.TypeLine(id, "/new")
	agent.Prompted()
	testworld.AwaitSession(app, id, func(s protocol.Session) bool { return protocol.Deref(s.Hidden) })
	lost := len(app.Log())
	pair.Disconnect()
	outpostReachSince(app, lost, "outpost", protocol.OutpostReachUnreachable)
	for _, restarted := range []bool{false, true} {
		if restarted {
			home.Stop()
			home.Start()
			app = home.App()
		}
		if err := home.Client().Unregister(protocol.SessionID(id)); err == nil || !strings.Contains(err.Error(), "outpost is unreachable") {
			t.Fatalf("hidden close after restart=%v: %v", restarted, err)
		}
		t.Logf("hidden live session %s refuses offline close (home restarted=%v)", id, restarted)
	}
	mark := len(app.Log())
	pair.Reconnect()
	stopRetries := home.FireTimers(bridge.RetryTimer)
	outpostReachSince(app, mark, "outpost", protocol.OutpostReachReachable)
	stopRetries()
	reported.Await()
	spawned := testworld.Request(app, protocol.SpawnSessionMessage{Cmd: protocol.CmdSpawnSession, ID: "show-hidden", Agent: "codex", Cwd: outpost.Path("agent"), Host: protocol.Ptr(pair.Host), ProfileID: app.SelectedProfile(), ResumeSessionID: protocol.Ptr(original), Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30}, protocol.EventSpawnResult, func(r protocol.SpawnResultMessage) bool { return string(r.ID) == id || r.ID == "show-hidden" })
	if !spawned.Success || string(spawned.ID) != id {
		t.Fatalf("show hidden: %+v, error: %s", spawned, protocol.Deref(spawned.Error))
	}
	reported.Release()
	applied.Await()
	applied.Release()
	testworld.AwaitSession(app, id, func(s protocol.Session) bool { return !protocol.Deref(s.Hidden) })
	shown := outpost.LaunchedCarrying(app.Terminal(id))
	mark = len(app.Log())
	app.TypeLine(id, "after showing")
	shown.Prompted()
	shown.Reply("Visible again. <!-- attn:state=waiting_input -->")
	current := testworld.AwaitSessionSince(app, mark, id, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateWaitingInput && protocol.Deref(s.TurnOwed) && s.Usage != nil && s.Usage.TotalTokens > 0
	})
	t.Logf("shown again: %s reports tokens=%d", id, current.Usage.TotalTokens)
}

func TestOutpostAgentLaunchNamesItsFirstSync(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t)
	syncing := home.PauseAt(pausepoint.NotebookStreamOpen)
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	outpost.Start()
	home.Start()
	own := home.Path("profile-notebook")
	requireStdout(t, home.Attn("settings", "set", "notebook.root", own))
	pair.Connect()
	syncing.Await()
	withHost := func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) }
	early, _, _ := home.RequestSpawn(pair.App, fakeagent.Claude, outpost.Path("agent"), withHost)
	for _, want := range []string{"outpost's first sync of the Notebook folder " + own + " has not completed", "remaining work has not been reported yet"} {
		if early.Success || !strings.Contains(protocol.Deref(early.Error), want) {
			t.Fatalf("first sync gate: success=%v error=%q, want %q", early.Success, protocol.Deref(early.Error), want)
		}
	}
	t.Logf("first sync gate: %s", protocol.Deref(early.Error))
	syncing.Release()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	id := home.Spawn(pair.App, fakeagent.Claude, outpost.Path("agent"), withHost)
	outpost.LaunchedCarrying(pair.App.Terminal(id))
	t.Log("the profile folder's first-sync completion permits Claude")
}

func TestAnOutpostReplaysItsPendingConversationAfterRestart(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t)
	deciding := home.PauseAt(pausepoint.ConversationDecision)
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	app := pair.App
	first := home.Spawn(app, fakeagent.Claude, outpost.Path("agent"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	agent := outpost.LaunchedCarrying(app.Terminal(first))
	app.TypeLine(first, "before switching")
	agent.Prompted()
	agent.Reply("First. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(app, first, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
	app.TypeLine(first, "/clear")
	agent.Prompted()
	deciding.Await()
	mark := len(app.Log())
	outpost.Stop()
	outpostReachSince(app, mark, "outpost", protocol.OutpostReachUnreachable)
	mark = app.EventCount()
	outpost.Start()
	stopRetries := home.FireTimers(bridge.RetryTimer)
	deciding.Release()
	outpostReachSince(app, mark, "outpost", protocol.OutpostReachReachable)
	stopRetries()
	next := testworld.Await(app, protocol.EventSessionRegistered, func(e protocol.WebSocketEvent) bool {
		return e.Session != nil && protocol.Deref(e.Session.Succeeds) == protocol.SessionID(first)
	}).Session
	app.TypeLine(string(next.ID), "after pending restart")
	agent.Prompted()
	reply := "Replayed. <!-- attn:state=waiting_input -->"
	agent.Reply(reply)
	current := testworld.AwaitSession(app, string(next.ID), func(s protocol.Session) bool {
		return protocol.Deref(s.TurnOwed) && s.Usage != nil && s.Usage.TotalTokens == 2*len(reply)
	})
	t.Logf("pending conversation survived outpost restart: %s -> %s, tokens=%d", first, next.ID, current.Usage.TotalTokens)
}

func TestAReplyDuringAnOutpostReconnectKeepsTheSessionWaitingForTheUser(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t)
	applied := home.PauseEvery(pausepoint.OutpostRecoveryApplied)
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	read := outpost.PauseEvery(pausepoint.OutpostMachineRead)
	verdict := outpost.PauseAt(pausepoint.ClassifierVerdictReached)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	read.Await()
	read.Release()
	applied.Await()
	applied.Release()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	app := pair.App
	id := home.Spawn(app, fakeagent.Claude, outpost.Path("agent"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	agent := outpost.LaunchedCarrying(app.Terminal(id))
	app.TypeLine(id, "work")
	agent.Prompted()
	testworld.AwaitSession(app, id, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

	pair.Disconnect()
	outpostReachSince(app, 0, "outpost", protocol.OutpostReachUnreachable)
	pair.Reconnect()
	stopRetries := home.FireTimers(bridge.RetryTimer)
	read.Await()
	stopRetries()
	agent.Reply("Done. <!-- attn:state=waiting_input -->")
	verdict.Await()
	read.Release()
	applied.Await()
	applied.Release()
	verdict.Release()
	testworld.AwaitSession(app, id, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateWaitingInput && protocol.Deref(s.TurnOwed)
	})
}

func TestClosingAnOutpostConversationBeforeItsReplyDoesNotReopenIt(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t)
	outcome := home.PauseAt(pausepoint.ConversationMoveSaved)
	applied := home.PauseEvery(pausepoint.OutpostRecoveryApplied)
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	bound := outpost.PauseAt(pausepoint.ConversationCandidateBound)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	applied.Await()
	applied.Release()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	app := pair.App
	first := home.Spawn(app, fakeagent.Claude, outpost.Path("agent"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	agent := outpost.LaunchedCarrying(app.Terminal(first))
	app.TypeLine(first, "first")
	agent.Prompted()
	agent.Reply("First. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(app, first, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
	app.TypeLine(first, "/clear")
	agent.Prompted()
	outcome.Await()
	bound.Await()
	bound.Release()
	next := testworld.Await(app, protocol.EventSessionRegistered, func(e protocol.WebSocketEvent) bool {
		return e.Session != nil && protocol.Deref(e.Session.Succeeds) == protocol.SessionID(first)
	}).Session
	if err := home.Client().Unregister(next.ID); err != nil {
		t.Fatal(err)
	}
	testworld.Await(app, protocol.EventSessionClosed, func(e protocol.WebSocketEvent) bool {
		return e.SessionLedgerEntry != nil && e.SessionLedgerEntry.ID == next.ID
	})
	outcome.Release()
	outpost.Stop()
	outpost.Start()
	stopRetries := home.FireTimers(bridge.RetryTimer)
	applied.Await()
	stopRetries()
	applied.Release()
	entry, err := home.Client().SessionShow(next.ID)
	if err != nil || entry == nil || protocol.Deref(entry.Entry.ClosedAt) == "" {
		t.Fatalf("late reply reopened %s: %+v, %v", next.ID, entry, err)
	}
	listed, err := home.Client().List("")
	if err != nil || len(listed.Sessions) != 0 {
		t.Fatalf("closed conversations came back: %+v, %v", listed, err)
	}
	t.Logf("outbox bound %s before reply; close and outpost restart leave it closed", next.ID)
}

func TestClosingAnOutpostAgentDrainsItsFinalCostAndLeavesItsTranscriptReadable(t *testing.T) {
	t.Parallel()
	for _, scenario := range []struct {
		name                 string
		harness              fakeagent.Harness
		beforeTranscriptCopy bool
		exitCodes            []int
	}{
		{name: "claude", harness: fakeagent.Claude, exitCodes: []int{0, 1}},
		{name: "codex", harness: fakeagent.Codex, exitCodes: []int{0, 1}},
		{name: "claude-before-transcript-copy", harness: fakeagent.Claude, beforeTranscriptCopy: true},
	} {
		t.Run(scenario.name, func(t *testing.T) {
			harness := scenario.harness
			home := testworld.NewStack(t)
			outpost := testworld.NewStack(t, testworld.WithAgents(harness))
			pair := testworld.PrepareOutpostPair(t, home, outpost)
			var copied *testworld.Pause
			resolved := outpost.PauseAt(pausepoint.TranscriptPageResolved)
			var releasing *testworld.Pause
			if harness == fakeagent.Codex {
				releasing = home.PauseAt(pausepoint.SessionCloseReleasing)
			}
			if scenario.beforeTranscriptCopy {
				copied = outpost.PauseAt(pausepoint.CopyBatchApplied)
			}
			pair.Start()
			if copied != nil {
				requireStdout(t, home.Attn("settings", "set", "queue_quiet_notifications", "true"), "queue_quiet_notifications = true")
				copied.Await()
				defer copied.Release()
			}
			awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
			outpost.SetCodexFolderTrust(outpost.Path("agent"), "trusted")
			id := home.Spawn(pair.App, harness, outpost.Path("agent"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
			agent := outpost.LaunchedCarrying(pair.App.Terminal(id))
			pair.App.TypeLine(id, "final work")
			agent.Prompted()
			reply := "Final remote answer. <!-- attn:state=waiting_input -->"
			if scenario.beforeTranscriptCopy {
				agent.Stream(reply)
			} else {
				agent.ReplyUnheard(reply)
			}
			if err := home.Client().Unregister(protocol.SessionID(id)); err != nil {
				t.Fatal(err)
			}
			closed := testworld.Await(pair.App, protocol.EventSessionClosed, func(e protocol.WebSocketEvent) bool {
				return e.SessionLedgerEntry != nil && string(e.SessionLedgerEntry.ID) == id
			}).SessionLedgerEntry
			if closed.Usage == nil || closed.Usage.TotalTokens != 2*len(reply) {
				t.Fatalf("final cost: %+v", closed.Usage)
			}
			type transcriptRead struct {
				page *protocol.SessionTranscriptResult
				err  error
			}
			read := make(chan transcriptRead, 1)
			go func() {
				page, err := home.Client().SessionTranscript(id, "")
				read <- transcriptRead{page, err}
			}()
			resolved.Await()
			if releasing != nil {
				releasing.Await()
				releasing.Release()
				outpost.CodexServer().AwaitArchived(agent.ConversationID)
			}
			resolved.Release()
			got := <-read
			page, err := got.page, got.err
			if err != nil {
				t.Fatal(err)
			}
			encoded, err := json.Marshal(page)
			if err != nil || !strings.Contains(string(encoded), "Final remote answer.") {
				t.Fatalf("closed remote transcript: %s, %v", encoded, err)
			}
			t.Logf("%s close drains %d tokens; closed transcript is readable from its machine", harness, closed.Usage.TotalTokens)

			for _, code := range scenario.exitCodes {
				exiting := home.Spawn(pair.App, harness, outpost.Path("agent"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
				run := outpost.LaunchedCarrying(pair.App.Terminal(exiting))
				pair.App.TypeLine(exiting, "final work")
				run.Prompted()
				final := "Final answer before exiting. <!-- attn:state=waiting_input -->"
				run.ReplyUnheard(final)
				run.Exit(code)
				if code != 0 {
					testworld.Await(pair.App, protocol.EventSessionExited, func(e protocol.WebSocketEvent) bool {
						return protocol.Deref(e.SessionID) == protocol.SessionID(exiting)
					})
					if err := home.Client().Unregister(protocol.SessionID(exiting)); err != nil {
						t.Fatal(err)
					}
				}
				ended := testworld.Await(pair.App, protocol.EventSessionClosed, func(e protocol.WebSocketEvent) bool {
					return e.SessionLedgerEntry != nil && string(e.SessionLedgerEntry.ID) == exiting
				}).SessionLedgerEntry
				if ended.Usage == nil || ended.Usage.TotalTokens != 2*len(final) {
					t.Fatalf("%s exit %d final usage = %+v, want %d tokens", harness, code, ended.Usage, 2*len(final))
				}
				t.Logf("%s exit %d: ledger keeps %d tokens", harness, code, ended.Usage.TotalTokens)
			}
		})
	}
}

func TestARemoteCodexTakesItsFirstPromptWhenAnOlderCopyOfItsSessionLandsDuringLaunch(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t)
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	linkSetting := home.PauseAt(pausepoint.SessionLinkSetting)
	olderCopyRead := home.PauseAt(pausepoint.OutboxSessionRead)
	launchCopied := outpost.PauseAt(pausepoint.TerminalCopyApplied)
	olderCopyLanded := outpost.PauseAt(pausepoint.OutboxSessionApplied)
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	shareOutpostCodex(t, pair)
	app := pair.App
	outpost.SetCodexFolderTrust(outpost.Path("agent"), "trusted")
	spawned := make(chan protocol.SpawnResultMessage, 1)
	go func() {
		result, _, _ := home.RequestSpawn(app, fakeagent.Codex, outpost.Path("agent"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
		spawned <- result
	}()
	linkSetting.Await()
	olderCopyRead.Await()
	linkSetting.Release()
	launchCopied.Await()
	olderCopyRead.Release()
	olderCopyLanded.Await()
	launchCopied.Release()
	result := <-spawned
	olderCopyLanded.Release()
	if !result.Success {
		t.Fatalf("spawn: %s", protocol.Deref(result.Error))
	}
	id := string(result.ID)
	agent := outpost.LaunchedCarrying(app.Terminal(id))
	app.TypeLine(id, "the first prompt")
	if got := agent.Prompted(); got != "the first prompt" {
		t.Fatalf("prompt = %q", got)
	}
}

func TestOneOfTwoRemoteCodexTerminalsCanExitWhileItsConversationKeepsRunning(t *testing.T) {
	t.Parallel()
	for _, scenario := range []string{"online", "offline-restart", "reload-during-recovery"} {
		t.Run(scenario, func(t *testing.T) {
			offline := scenario != "online"
			reload := scenario == "reload-during-recovery"
			home := testworld.NewStack(t)
			outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
			pair := testworld.PrepareOutpostPair(t, home, outpost)
			var exitHandled *testworld.Pause
			if offline {
				exitHandled = outpost.PauseAt(pausepoint.PtyExitHandled)
			}
			var exitReconciled *testworld.Pause
			if !offline {
				exitReconciled = home.PauseAt(pausepoint.TerminalExitReconciled)
			}
			var reported, applied *testworld.Pause
			if reload {
				reported = home.PauseEvery(pausepoint.OutpostRecoveryReported)
				applied = home.PauseEvery(pausepoint.OutpostRecoveryApplied)
			}
			pair.Start()
			if reload {
				reported.Await()
				reported.Release()
				applied.Await()
				applied.Release()
			}
			awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
			shareOutpostCodex(t, pair)
			app := pair.App
			id := home.Spawn(app, fakeagent.Codex, outpost.Path("agent"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
			firstTerminal := app.Terminal(id)
			first := outpost.LaunchedCarrying(firstTerminal)
			app.TypeLine(id, "before adding a terminal")
			first.Prompted()
			first.Reply("Ready. <!-- attn:state=waiting_input -->")
			testworld.AwaitSession(app, id, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
			nextLaunch := outpost.NextLaunch()
			spawned := testworld.Request(app, protocol.SpawnSessionMessage{Cmd: protocol.CmdSpawnSession, ID: "second-terminal", Agent: "codex", Cwd: outpost.Path("agent"), Host: protocol.Ptr(pair.Host), ProfileID: app.SelectedProfile(), ResumeSessionID: protocol.Ptr(first.ConversationID), Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30}, protocol.EventSpawnResult, func(r protocol.SpawnResultMessage) bool { return string(r.ID) == id || r.ID == "second-terminal" })
			if !spawned.Success || string(spawned.ID) != id {
				t.Fatalf("second terminal: %+v", spawned)
			}
			second := nextLaunch()
			if second.SessionID == firstTerminal {
				t.Fatal("second terminal reused the first")
			}
			if offline {
				lost := len(app.Log())
				pair.Disconnect()
				outpostStateSince(app, "outpost", protocol.OutpostStateLost, lost)
			}
			mark := len(app.Log())
			second.Exit(0)
			if !offline {
				exitReconciled.Await()
				snapshot := home.App()
				bindings := snapshot.Initial.TerminalBindings
				snapshot.Close()
				exitReconciled.Release()
				for _, binding := range bindings {
					if string(binding.TerminalID) == second.SessionID {
						t.Fatalf("home kept exited terminal %s after reconciling its exit", second.SessionID)
					}
				}
			}
			if offline {
				exitHandled.Await()
				exitHandled.Release()
				outpost.Stop()
				outpost.Start()
				pair.Reconnect()
				defer home.FireTimers(bridge.RetryTimer)()
			}
			if reload {
				reported.Await()
				launchedAgain := outpost.NextLaunch()
				result := testworld.Request(app, protocol.ReloadSessionMessage{Cmd: protocol.CmdReloadSession, ID: protocol.SessionID(id), Cols: 100, Rows: 30}, protocol.EventReloadSessionResult, func(r protocol.ReloadSessionResultMessage) bool { return string(r.ID) == id })
				if !result.Success {
					t.Fatalf("reload after exit: %s", protocol.Deref(result.Error))
				}
				reloaded := launchedAgain()
				if reloaded.SessionID != second.SessionID {
					t.Fatalf("reload terminal = %s, want %s", reloaded.SessionID, second.SessionID)
				}
				reported.Release()
				applied.Await()
				applied.Release()
				snapshot := home.App()
				bindings := snapshot.Initial.TerminalBindings
				snapshot.Close()
				kept := false
				for _, binding := range bindings {
					kept = kept || string(binding.TerminalID) == second.SessionID
				}
				if !kept {
					t.Fatalf("old recovery removed successfully reloaded terminal %s", second.SessionID)
				}
			} else {
				testworld.AwaitSince(app, mark, protocol.EventTerminalBindingsUpdated, func(e protocol.TerminalBindingsUpdatedMessage) bool {
					firstAlive := false
					for _, binding := range e.TerminalBindings {
						if string(binding.TerminalID) == second.SessionID {
							return false
						}
						firstAlive = firstAlive || string(binding.TerminalID) == firstTerminal
					}
					return firstAlive
				})
			}
			mark = len(app.Log())
			app.Send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: protocol.TerminalID(firstTerminal), Data: "after the other terminal exits\r"})
			first.Prompted()
			first.Reply("Still running. <!-- attn:state=waiting_input -->")
			current := testworld.AwaitSessionSince(app, mark, id, func(s protocol.Session) bool {
				return protocol.Deref(s.TurnOwed) && s.State == protocol.SessionStateWaitingInput && s.Usage != nil
			})
			t.Logf("terminal %s exited; %s keeps conversation %s at %d tokens", second.SessionID, firstTerminal, first.ConversationID, current.Usage.TotalTokens)
			if err := home.Client().Unregister(protocol.SessionID(id)); err != nil {
				t.Fatal(err)
			}
			testworld.Await(app, protocol.EventSessionClosed, func(e protocol.WebSocketEvent) bool {
				return e.SessionLedgerEntry != nil && string(e.SessionLedgerEntry.ID) == id
			})
		})
	}
}

func TestEnrollmentLeavesHomeJobsIdleUntilTheMachineLeaves(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t)
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost.Vars = append(outpost.Vars, "ATTN_HEADLESS_TASKS=")
	outpost.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
		switch {
		case strings.Contains(task.Prompt, "Classify how this assistant message ends"):
			task.Answer(`{"verdict":"DONE"}`)
		case strings.Contains(strings.Join(task.Argv, " "), "--json-schema"):
			task.Answer(`{"state":"waiting_input"}`)
		case strings.Contains(task.Prompt, "Starting on the local activity."):
			task.Fail("activity provider unavailable")
		default:
			task.Answer("Machine work title")
		}
	})
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	home.Start()
	outpost.Start()
	requireStdout(t, outpost.Attn("settings", "set", "activity.enabled", "true"), "true")
	if cfg := outpost.Attn("settings", "set", "activity.config", `{"agent":"claude"}`); cfg.Code != 0 {
		t.Fatal(cfg)
	}
	app := outpost.App()
	app.Send(protocol.SetClientPresenceMessage{Cmd: protocol.CmdSetClientPresence, Visible: true, DashboardVisible: true, SystemIdleSeconds: protocol.Ptr(0.0)})
	id := outpost.Spawn(app, fakeagent.Claude, outpost.Path("activity-local"), func(m *protocol.SpawnSessionMessage) {
		m.Label = protocol.Ptr("activity-local")
	})
	localAgent := outpost.Launched(id)
	app.TypeLine(id, "start on the local activity")
	localAgent.Prompted()
	localAgent.Reply("Starting on the local activity. <!-- attn:state=idle -->")
	awaitTask := func(kind string, predicate func(protocol.Task) bool) protocol.Task {
		t.Helper()
		for {
			mark := len(app.Log())
			tasks := testworld.Request(app, protocol.TaskListMessage{Cmd: protocol.CmdTaskList, RequestID: protocol.Ptr("local-tasks")}, protocol.EventTaskListResult, func(r protocol.TaskListResultMessage) bool { return r.RequestID == "local-tasks" }).Tasks
			for _, task := range tasks {
				if task.Kind == kind && predicate(task) {
					return task
				}
			}
			testworld.AwaitSince(app, mark, protocol.EventTasksChanged, func(protocol.WebSocketEvent) bool { return true })
		}
	}
	failed := awaitTask("session_activity", func(task protocol.Task) bool { return task.State == "failed" })
	pair.Connect()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	mark := len(pair.App.Log())
	outpost.Stop()
	outpostReachSince(pair.App, mark, "outpost", protocol.OutpostReachUnreachable)
	mark = pair.App.EventCount()
	outpost.Start()
	stopRetries := home.FireTimers(bridge.RetryTimer)
	outpostReachSince(pair.App, mark, "outpost", protocol.OutpostReachReachable)
	stopRetries()
	app = outpost.App()
	retried := testworld.Request(app, protocol.TaskRetryMessage{Cmd: protocol.CmdTaskRetry, TaskID: failed.ID, RequestID: protocol.Ptr("retry-local-activity")}, protocol.EventTaskRetryResult, func(r protocol.TaskRetryResultMessage) bool { return r.RequestID == "retry-local-activity" })
	if !retried.Success || retried.Task == nil || retried.Task.State != "queued" {
		t.Fatalf("retry while enrolled: %+v", retried)
	}
	requireStdout(t, home.Attn("settings", "set", "headless_tasks.enabled", "true"), "true")
	if app.Initial.Settings["headless_tasks.enabled"] != "true" {
		testworld.Await(app, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool { return m.Settings["headless_tasks.enabled"] == "true" })
	}
	local := home.Spawn(pair.App, fakeagent.Claude, outpost.Path("machine-task"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	agent := outpost.LaunchedCarrying(pair.App.Terminal(local))
	pair.App.TypeLine(local, "Give this local machine task a title")
	agent.Prompted()
	agent.Reply("Title work. <!-- attn:state=waiting_input -->")
	awaitTask("session_title", func(task protocol.Task) bool { return task.Attempts > 0 && task.State != "running" })
	testworld.AwaitSession(pair.App, local, func(s protocol.Session) bool { return s.Label == "Machine work title" })
	kept := awaitTask("session_activity", func(task protocol.Task) bool { return task.ID == failed.ID })
	if kept.State != "queued" || kept.Attempts != 0 {
		t.Fatalf("enrolled home job was consumed: %+v", kept)
	}
	pair.Disconnect()
	requireStdout(t, outpost.Attn("enrollment", "leave"), "no longer enrolled")
	ran := awaitTask("session_activity", func(task protocol.Task) bool { return task.ID == failed.ID && task.Attempts > 0 })
	t.Logf("home job %s stayed queued at attempt 0 while a machine job ran; after leave: %s, attempt %d", ran.ID, ran.State, ran.Attempts)
}

func TestLeavingEnrollmentBeforeRecoveryStopsTheOutpostsSharedCodex(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t)
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	shareOutpostCodex(t, pair)
	id := home.Spawn(pair.App, fakeagent.Codex, outpost.Path("agent"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	agent := outpost.LaunchedCarrying(pair.App.Terminal(id))
	pair.App.TypeLine(id, "before leaving")
	agent.Prompted()
	agent.Reply("Ready. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(pair.App, id, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
	server := outpost.CodexServer()
	pair.Disconnect()
	outpost.Stop()
	recovery := outpost.PauseAt(pausepoint.DaemonStartupRecovery)
	outpost.StartHeldAt(recovery)
	requireStdout(t, outpost.Attn("enrollment", "leave"), "no longer enrolled")
	recovery.Release()
	server.AwaitStopped()
	t.Logf("outpost-only shared server stopped after enrollment leave before PTY recovery (conversation %s)", agent.ConversationID)
}

func TestOutpostConversationHistorySurvivesConversationMovesWhileDisconnected(t *testing.T) {
	t.Parallel()
	const (
		restart              = "outpost-restart"
		restartBeforeVerdict = "outpost-restart-before-verdict"
		restartAfterVerdict  = "outpost-restart-after-verdict"
	)
	for _, scenario := range []string{"clear", "resume-closed", "two-clears", restart, restartBeforeVerdict, restartAfterVerdict} {
		t.Run(scenario, func(t *testing.T) {
			restarts := scenario == restart || scenario == restartBeforeVerdict || scenario == restartAfterVerdict
			home := testworld.NewStack(t)
			outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
			pair := testworld.PrepareOutpostPair(t, home, outpost)
			pair.Start()
			awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
			app := pair.App
			first := home.Spawn(app, fakeagent.Claude, outpost.Path("offline-switch"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
			terminal := protocol.TerminalID(app.Terminal(first))
			agent := outpost.LaunchedCarrying(string(terminal))
			app.TypeLine(first, "original work")
			agent.Prompted()
			original := agent.ConversationID
			firstReply := "Original ready. <!-- attn:state=waiting_input -->"
			agent.Reply(firstReply)
			testworld.AwaitSession(app, first, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Usage != nil })
			current := first
			command := "/clear"
			if scenario == "resume-closed" {
				app.TypeLine(first, "/clear")
				agent.Prompted()
				next := testworld.Await(app, protocol.EventSessionRegistered, func(e protocol.WebSocketEvent) bool {
					return e.Session != nil && protocol.Deref(e.Session.Succeeds) == protocol.SessionID(first)
				}).Session
				current = string(next.ID)
				app.TypeLine(current, "second conversation")
				agent.Prompted()
				agent.Reply("Second ready. <!-- attn:state=waiting_input -->")
				testworld.AwaitSession(app, current, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Usage != nil })
				command = "/resume " + original
			}
			restarting := len(app.Log())
			outpost.Stop()
			outpostStateSince(app, "outpost", protocol.OutpostStateLost, restarting)
			observed := outpost.PauseAt(pausepoint.ConversationObserved)
			var judged <-chan struct{}
			if scenario == restartAfterVerdict {
				judged = outpost.PassesOf(pausepoint.ConversationCandidateTurn)
			}
			started := len(app.Log())
			outpost.Start()
			stopRetries := home.FireTimers(bridge.RetryTimer)
			outpostStateSince(app, "outpost", protocol.OutpostStateConnected, started)
			stopRetries()
			input := command + "\roffline work\r"
			mark := len(app.Log())
			app.Send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: terminal, Data: input})
			observed.Await()
			pair.Disconnect()
			outpostStateSince(app, "outpost", protocol.OutpostStateLost, mark)
			pendingAt := time.Now()
			observed.Release()
			agent.Prompted()
			if prompt := agent.Prompted(); prompt != "offline work" {
				t.Fatalf("offline prompt = %q", prompt)
			}
			middleReply := "Offline ready. <!-- attn:state=waiting_input -->"
			switch scenario {
			case restartBeforeVerdict:
				outpost.Stop()
				agent.Reply(middleReply)
				outpost.Advance(time.Minute)
				outpost.Start()
			case restartAfterVerdict:
				agent.Reply(middleReply)
				select {
				case <-judged:
				case <-time.After(fakeagent.HangGuard):
					t.Fatalf("the outpost reached no verdict within %s", fakeagent.HangGuard)
				}
				outpost.Stop()
				agent.ProgramStatus("state=done")
				outpost.Advance(time.Minute)
				outpost.Start()
			default:
				agent.Reply(middleReply)
			}
			lastReply := middleReply
			if scenario == "two-clears" {
				agent.Input("/clear")
				agent.Prompted()
				agent.Input("last offline work")
				if prompt := agent.Prompted(); prompt != "last offline work" {
					t.Fatalf("last prompt = %q", prompt)
				}
				lastReply = "Last offline ready. <!-- attn:state=waiting_input -->"
				agent.Reply(lastReply)
			}
			if scenario == restart {
				outpost.Stop()
				outpost.Start()
			}
			connectionMark := app.EventCount()
			pair.Reconnect()
			stopRetries = home.FireTimers(bridge.RetryTimer)
			outpostReachSince(app, connectionMark, "outpost", protocol.OutpostReachReachable)
			stopRetries()
			var next *protocol.Session
			if scenario == "resume-closed" {
				next = testworld.AwaitSince(app, mark, protocol.EventSessionRegistered, func(e protocol.WebSocketEvent) bool { return e.Session != nil && string(e.Session.ID) == first }).Session
			} else {
				next = testworld.AwaitSince(app, mark, protocol.EventSessionRegistered, func(e protocol.WebSocketEvent) bool {
					return e.Session != nil && protocol.Deref(e.Session.Succeeds) == protocol.SessionID(current)
				}).Session
			}
			if scenario == "two-clears" {
				closed := testworld.AwaitSince(app, mark, protocol.EventSessionClosed, func(e protocol.WebSocketEvent) bool {
					return e.SessionLedgerEntry != nil && e.SessionLedgerEntry.ID == next.ID
				}).SessionLedgerEntry
				if closed.Usage == nil || closed.Usage.TotalTokens != 2*len(middleReply) {
					t.Fatalf("offline intermediate usage = %+v", closed.Usage)
				}
				next = testworld.AwaitSince(app, mark, protocol.EventSessionRegistered, func(e protocol.WebSocketEvent) bool {
					return e.Session != nil && protocol.Deref(e.Session.Succeeds) == next.ID
				}).Session
			}
			want := 2 * len(lastReply)
			if scenario == "resume-closed" {
				want += 2 * len(firstReply)
			}
			counted := func(s protocol.Session) bool { return s.Usage != nil && s.Usage.TotalTokens == want }
			waiting := func(s protocol.Session) bool {
				return counted(s) && s.State == protocol.SessionStateWaitingInput && protocol.Deref(s.TurnOwed)
			}
			var ready protocol.Session
			if restarts {
				ready = testworld.AwaitSessionSince(app, mark, string(next.ID), counted)
				outpost.Advance(sessionmonitor.TranscriptQuietWindow)
			}
			if !waiting(ready) {
				ready = testworld.AwaitSessionSince(app, mark, string(next.ID), waiting)
			}
			closed := testworld.AwaitSince(app, mark, protocol.EventSessionClosed, func(e protocol.WebSocketEvent) bool {
				return e.SessionLedgerEntry != nil && string(e.SessionLedgerEntry.ID) == current
			}).SessionLedgerEntry
			predecessorTokens := 2 * len(firstReply)
			if scenario == "resume-closed" {
				predecessorTokens = 2 * len("Second ready. <!-- attn:state=waiting_input -->")
			}
			if protocol.Deref(closed.ClosedAt) == "" || closed.Usage == nil || closed.Usage.TotalTokens != predecessorTokens {
				t.Fatalf("offline predecessor close: %+v, want tokens=%d", closed, predecessorTokens)
			}
			if app.Terminal(string(ready.ID)) != string(terminal) || protocol.Deref(ready.Host) != pair.Host {
				t.Fatalf("offline successor changed placement: %+v", ready)
			}
			if !restarts {
				opened, err := time.Parse(time.RFC3339Nano, protocol.Deref(ready.TurnOpenedAt))
				if err != nil || opened.Before(pendingAt) {
					t.Fatalf("turn opened %s, want at or after offline conversation move %s: %v", protocol.Deref(ready.TurnOpenedAt), pendingAt, err)
				}
			}
			t.Logf("%s: offline conversation returns in terminal %s, host %s, tokens=%d, turn=%s", scenario, terminal, pair.Host, ready.Usage.TotalTokens, protocol.Deref(ready.TurnOpenedAt))
		})
	}
}

func TestAResumedOutpostConversationSurvivesRecoveryBeforeItsCopyArrives(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t)
	started := home.PauseEvery(pausepoint.OutpostRecoveryStarted)
	applied := home.PauseEvery(pausepoint.OutpostRecoveryApplied)
	decision := home.PauseEvery(pausepoint.ConversationDecision)
	outcome := home.PauseEvery(pausepoint.ConversationMoveSaved)
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	started.Await()
	started.Release()
	applied.Await()
	applied.Release()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	app := pair.App
	first := home.Spawn(app, fakeagent.Claude, outpost.Path("resume-before-copy"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	terminal := app.Terminal(first)
	agent := outpost.LaunchedCarrying(terminal)
	app.TypeLine(first, "original work")
	agent.Prompted()
	original := agent.ConversationID
	reply := "Original ready. <!-- attn:state=waiting_input -->"
	agent.Reply(reply)
	testworld.AwaitSession(app, first, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Usage != nil })
	app.TypeLine(first, "/clear")
	agent.Prompted()
	decision.Await()
	decision.Release()
	outcome.Await()
	outcome.Release()
	second := testworld.Await(app, protocol.EventSessionRegistered, func(e protocol.WebSocketEvent) bool {
		return e.Session != nil && protocol.Deref(e.Session.Succeeds) == protocol.SessionID(first)
	}).Session
	app.TypeLine(string(second.ID), "second work")
	agent.Prompted()
	agent.Reply("Second ready. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(app, string(second.ID), func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Usage != nil })
	mark := len(app.Log())
	pair.Disconnect()
	outpostStateSince(app, "outpost", protocol.OutpostStateLost, mark)
	agent.Input("/resume " + original)
	agent.Prompted()
	agent.Input("offline resumed work")
	agent.Prompted()
	agent.Reply(reply)
	mark = len(app.Log())
	pair.Reconnect()
	defer home.FireTimers(bridge.RetryTimer)()
	started.Await()
	decision.Await()
	decision.Release()
	outcome.Await()
	testworld.AwaitSince(app, mark, protocol.EventSessionRegistered, func(e protocol.WebSocketEvent) bool { return e.Session != nil && string(e.Session.ID) == first })
	started.Release()
	applied.Await()
	applied.Release()
	outcome.Release()
	ready := testworld.AwaitSessionSince(app, mark, first, func(s protocol.Session) bool {
		return protocol.Deref(s.TurnOwed) && s.Usage != nil && s.Usage.TotalTokens == 4*len(reply)
	})
	if app.Terminal(first) != terminal || protocol.Deref(ready.Host) != pair.Host {
		t.Fatalf("resumed placement: %+v", ready)
	}
	t.Logf("recovery kept resumed session %s in live terminal %s before its copy arrived; tokens=%d", first, terminal, ready.Usage.TotalTokens)
}

func TestAnOutpostConversationComesBackOnItsOwnAfterItsMachineReboots(t *testing.T) {
	t.Parallel()
	for _, harness := range []fakeagent.Harness{fakeagent.Claude, fakeagent.Codex} {
		t.Run(string(harness), func(t *testing.T) {
			home := testworld.NewStack(t)
			outpost := testworld.NewStack(t, testworld.WithAgents(harness))
			pair := testworld.PrepareOutpostPair(t, home, outpost)
			pair.Start()
			awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
			app := pair.App
			outpost.SetCodexFolderTrust(outpost.Path("missing-worker"), "trusted")
			id := home.Spawn(app, harness, outpost.Path("missing-worker"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
			terminal := app.Terminal(id)
			agent := outpost.LaunchedCarrying(terminal)
			app.TypeLine(id, "before losing the worker")
			agent.Prompted()
			conversation := agent.ConversationID
			first := "Ready before loss. <!-- attn:state=waiting_input -->"
			agent.Reply(first)
			testworld.AwaitSession(app, id, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Usage != nil })
			mark := len(app.Log())
			outpost.Reboot()
			outpostStateSince(app, "outpost", protocol.OutpostStateLost, mark)
			connectionMark := app.EventCount()
			outpost.Start()
			stopRetries := home.FireTimers(bridge.RetryTimer)
			outpostReachSince(app, connectionMark, "outpost", protocol.OutpostReachReachable)
			stopRetries()
			testworld.AwaitSessionSince(app, mark, id, func(s protocol.Session) bool { return s.State == protocol.SessionStateRecoverable })
			resumed := outpost.LaunchedCarrying(terminal)
			if resumed.ConversationID != conversation {
				t.Fatalf("recovered conversation %s, want %s", resumed.ConversationID, conversation)
			}
			mark = len(app.Log())
			app.TypeLine(id, "after recovering")
			resumed.Prompted()
			second := "Recovered ready. <!-- attn:state=waiting_input -->"
			resumed.Reply(second)
			ready := testworld.AwaitSessionSince(app, mark, id, func(s protocol.Session) bool {
				return protocol.Deref(s.TurnOwed) && s.Usage != nil && s.Usage.TotalTokens == 2*(len(first)+len(second))
			})
			t.Logf("%s remote-only conversation %s came back on its own after the reboot and keeps %d tokens", harness, conversation, ready.Usage.TotalTokens)
		})
	}
}

func TestARemoteReloadHealsItsConversationOnTheNextPrompt(t *testing.T) {
	t.Parallel()
	totals := make(map[string]int)
	for _, reload := range []bool{false, true} {
		name := "control"
		if reload {
			name = "delayed-move-after-reload"
		}
		t.Run(name, func(t *testing.T) {
			home := testworld.NewStack(t)
			var deciding *testworld.Pause
			if reload {
				deciding = home.PauseAt(pausepoint.ConversationDecision)
			}
			outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
			pair := testworld.PrepareOutpostPair(t, home, outpost)
			pair.Start()
			awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
			app := pair.App
			first := home.Spawn(app, fakeagent.Claude, outpost.Path("agent"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
			terminal := app.Terminal(first)
			agent := outpost.LaunchedCarrying(terminal)
			firstReply := "Ready. <!-- attn:state=waiting_input -->"
			app.TypeLine(first, "before reload")
			agent.Prompted()
			conversation := agent.ConversationID
			agent.Reply(firstReply)
			testworld.AwaitSession(app, first, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Usage != nil })
			if reload {
				app.TypeLine(first, "/clear")
				agent.Prompted()
				deciding.Await()
				reloaded := testworld.Request(app, protocol.ReloadSessionMessage{Cmd: protocol.CmdReloadSession, ID: protocol.SessionID(first), Cols: 100, Rows: 30}, protocol.EventReloadSessionResult, func(r protocol.ReloadSessionResultMessage) bool { return string(r.ID) == first })
				if !reloaded.Success {
					t.Fatal(reloaded)
				}
				agent = outpost.LaunchedCarrying(terminal)
				if agent.ConversationID != conversation {
					t.Fatalf("reload resumed %s, want %s", agent.ConversationID, conversation)
				}
			}
			app.Send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: protocol.TerminalID(terminal), Data: "after reload\r"})
			agent.Prompted()
			secondReply := "Replacement ready. <!-- attn:state=waiting_input -->"
			if reload {
				deciding.Release()
			}
			agent.Reply(secondReply)
			mark := len(app.Log())
			app.Send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: protocol.TerminalID(terminal), Data: "after stale commit\r"})
			agent.Prompted()
			thirdReply := "Healed ready. <!-- attn:state=waiting_input -->"
			agent.Reply(thirdReply)
			want := 2 * len(firstReply+secondReply+thirdReply)
			ready := testworld.AwaitSessionSince(app, mark, first, func(s protocol.Session) bool {
				return protocol.Deref(s.TurnOwed) && s.State == protocol.SessionStateWaitingInput && s.Usage != nil && s.Usage.TotalTokens == want
			})
			if app.Terminal(first) != terminal {
				t.Fatal("next prompt moved the original conversation to another terminal")
			}
			for _, raw := range app.Log() {
				var event protocol.WebSocketEvent
				if json.Unmarshal(raw, &event) == nil && event.Event == protocol.EventSessionRegistered && event.Session != nil && protocol.Deref(event.Session.Succeeds) == protocol.SessionID(first) {
					t.Fatalf("a decision from the replaced run opened successor %s", event.Session.ID)
				}
			}
			mark = app.EventCount()
			outpost.Stop()
			outpostReachSince(app, mark, "outpost", protocol.OutpostReachUnreachable)
			mark = app.EventCount()
			outpost.Start()
			stopRetries := home.FireTimers(bridge.RetryTimer)
			outpostReachSince(app, mark, "outpost", protocol.OutpostReachReachable)
			stopRetries()
			mark = len(app.Log())
			app.Send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: protocol.TerminalID(terminal), Data: "after restart\r"})
			agent.Prompted()
			if agent.ConversationID != conversation {
				t.Fatalf("restart changed conversation to %s", agent.ConversationID)
			}
			lastReply := "Still original. <!-- attn:state=waiting_input -->"
			agent.Reply(lastReply)
			final := testworld.AwaitSessionSince(app, mark, first, func(s protocol.Session) bool {
				return protocol.Deref(s.TurnOwed) && s.State == protocol.SessionStateWaitingInput && s.Usage != nil && s.Usage.TotalTokens == ready.Usage.TotalTokens+2*len(lastReply)
			})
			if app.Terminal(first) != terminal {
				t.Fatal("restart moved the original conversation to another terminal")
			}
			totals[name] = final.Usage.TotalTokens
			t.Logf("%s: next-prompt tokens=%d final tokens=%d native=%s terminal=%s", name, ready.Usage.TotalTokens, final.Usage.TotalTokens, conversation, terminal)
		})
	}
	if len(totals) == 2 && totals["control"] != totals["delayed-move-after-reload"] {
		t.Fatalf("reload tokens=%d, control=%d", totals["delayed-move-after-reload"], totals["control"])
	}
}

func TestOutpostClaudeConversationSharingRespectsTheMachine(t *testing.T) {
	t.Parallel()
	for _, crossMachine := range []bool{false, true} {
		name := "same-machine"
		if crossMachine {
			name = "different-machines"
		}
		t.Run(name, func(t *testing.T) {
			home := testworld.NewStack(t)
			outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
			pair := testworld.PrepareOutpostPair(t, home, outpost)
			other := outpost
			if crossMachine {
				other = testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
				pair.SSH.Use(other.World)
				other.Start()
			}
			pair.Start()
			awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
			app := pair.App
			otherHost := pair.Host
			if crossMachine {
				address := bridgeAddress(t)
				pair.SSH.Route(address, other)
				app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "other", Destination: address})
				otherHost = outpostState(app, "other", protocol.OutpostStateConnected).ID
				otherPair := &testworld.OutpostPair{Home: home, Outpost: other, SSH: pair.SSH, App: app, Host: otherHost, Destination: address}
				awaitNotebookState(t, otherPair, protocol.OutpostNotebookStateInSync)
			}
			spawn := func(machine *testworld.Stack, host string) (string, *fakeagent.Run) {
				t.Helper()
				id := home.Spawn(app, fakeagent.Claude, machine.Path("agent"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(host) })
				agent := machine.LaunchedCarrying(app.Terminal(id))
				app.TypeLine(id, "prepare conversation")
				agent.Prompted()
				agent.Reply("Ready. <!-- attn:state=waiting_input -->")
				testworld.AwaitSession(app, id, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
				return id, agent
			}
			first, one := spawn(outpost, pair.Host)
			second, two := spawn(other, otherHost)
			if crossMachine {
				transcript := func(machine *testworld.Stack, native string) string {
					t.Helper()
					files, err := filepath.Glob(filepath.Join(machine.Dir, "toolhome", ".claude", "projects", "*", native+".jsonl"))
					if err != nil || len(files) != 1 {
						t.Fatalf("provider transcript %s: %v %v", native, files, err)
					}
					return files[0]
				}
				data, err := os.ReadFile(transcript(outpost, one.ConversationID))
				if err != nil {
					t.Fatal(err)
				}
				if err = os.WriteFile(filepath.Join(filepath.Dir(transcript(other, two.ConversationID)), one.ConversationID+".jsonl"), data, 0600); err != nil {
					t.Fatal(err)
				}
			}
			mark := len(app.Log())
			app.TypeLine(second, "/resume "+one.ConversationID)
			two.Prompted()
			if crossMachine {
				opened := testworld.Await(app, protocol.EventSessionRegistered, func(e protocol.WebSocketEvent) bool {
					return e.Session != nil && protocol.Deref(e.Session.Succeeds) == protocol.SessionID(second)
				}).Session
				second = string(opened.ID)
			}
			for _, row := range []struct{ id, peer, host string }{{first, second, pair.Host}, {second, first, otherHost}} {
				x := testworld.AwaitSessionSince(app, mark, row.id, func(s protocol.Session) bool {
					return slices.Equal(s.ConversationSharedWith, []protocol.SessionID{protocol.SessionID(row.peer)})
				})
				if protocol.Deref(x.Host) != row.host {
					t.Fatalf("sharing moved %s to host %s", row.id, protocol.Deref(x.Host))
				}
			}
			mark = len(app.Log())
			one.Exit(1)
			testworld.AwaitSessionSince(app, mark, second, func(s protocol.Session) bool { return len(s.ConversationSharedWith) == 0 })
			app.TypeLine(second, "continue after the other terminal exits")
			two.Prompted()
			two.Reply("Survives. <!-- attn:state=waiting_input -->")
			testworld.AwaitSessionSince(app, mark, second, func(s protocol.Session) bool {
				return protocol.Deref(s.TurnOwed) && s.State == protocol.SessionStateWaitingInput
			})
			t.Logf("%s: distinct owners %s/%s retain hosts %s/%s; shared warning clears on exit", name, first, second, pair.Host, otherHost)
		})
	}
}

func TestASteerAndAnInterruptReachACodexRunningOnAnOutpost(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t)
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	shareOutpostCodex(t, pair)
	app := pair.App
	outpost.SetCodexFolderTrust(outpost.Path("agent"), "trusted")
	id := home.Spawn(app, fakeagent.Codex, outpost.Path("agent"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	agent := outpost.LaunchedCarrying(app.Terminal(id))
	sender := home.Spawn(app, fakeagent.Harness("shell"), home.Path("sender"))
	app.TypeLine(id, "fix the flaky checkout test")
	agent.Prompted()
	testworld.AwaitSession(app, id, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

	for _, use := range []struct {
		flag string
		want protocol.AgentMsgStatus
	}{{"steer", protocol.AgentMsgStatusSteered}, {"interrupt", protocol.AgentMsgStatusInterrupted}} {
		text := "Keep to the TTL line, by " + use.flag + "."
		var sent protocol.AgentMsgResult
		if err := home.Client().RunCommand("agent msg", protocol.SessionID(sender), map[string]any{"target": id, "text": text, use.flag: true}, &sent); err != nil {
			t.Fatalf("%s to the outpost's Codex: %v", use.flag, err)
		}
		if sent.Status != use.want {
			t.Fatalf("a %s to the outpost's working Codex = %+v, want %s", use.flag, sent, use.want)
		}
		if got := outpost.CodexServer().Prompted(agent.ConversationID); !strings.Contains(got, text) {
			t.Fatalf("the outpost's Codex took %q, want the %s", got, use.flag)
		}
	}
}

func TestAResumedClosedOutpostSessionOpensAFreshTurnWhenItsStopBeatsTheBind(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t)
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	binding := outpost.PauseEvery(pausepoint.ConversationCandidateStart)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	app := pair.App
	first := home.Spawn(app, fakeagent.Claude, outpost.Path("resume-closed-turn"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	terminal := app.Terminal(first)
	agent := outpost.LaunchedCarrying(terminal)
	app.TypeLine(first, "original work")
	agent.Prompted()
	original := agent.ConversationID
	firstReply := "Original ready. <!-- attn:state=waiting_input -->"
	agent.Reply(firstReply)
	testworld.AwaitSession(app, first, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Usage != nil })
	app.TypeLine(first, "/clear")
	agent.Prompted()
	binding.Await()
	binding.Release()
	second := testworld.Await(app, protocol.EventSessionRegistered, func(e protocol.WebSocketEvent) bool {
		return e.Session != nil && protocol.Deref(e.Session.Succeeds) == protocol.SessionID(first)
	}).Session
	app.TypeLine(string(second.ID), "second work")
	agent.Prompted()
	agent.Reply("Second ready. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(app, string(second.ID), func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) && s.Usage != nil })
	mark := len(app.Log())
	resumedAt := time.Now()
	app.TypeLine(string(second.ID), "/resume "+original)
	agent.Prompted()
	binding.Await()
	app.Send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: protocol.TerminalID(terminal), Data: "back to the original\r"})
	if prompt := agent.Prompted(); prompt != "back to the original" {
		t.Fatalf("resumed prompt = %q", prompt)
	}
	resumedReply := "Back. <!-- attn:state=waiting_input -->"
	agent.Reply(resumedReply)
	binding.Release()
	want := 2*len(firstReply) + 2*len(resumedReply)
	ready := testworld.AwaitSessionSince(app, mark, first, func(s protocol.Session) bool {
		return protocol.Deref(s.TurnOwed) && s.Usage != nil && s.Usage.TotalTokens == want
	})
	if opened, err := time.Parse(time.RFC3339Nano, protocol.Deref(ready.TurnOpenedAt)); err != nil || opened.Before(resumedAt) {
		t.Fatalf("turn opened %s, want at or after the resume %s: %v", protocol.Deref(ready.TurnOpenedAt), resumedAt.UTC().Format(time.RFC3339Nano), err)
	}
	listed, err := outpost.Client().List("")
	if err != nil {
		t.Fatal(err)
	}
	for _, s := range listed.Sessions {
		if string(s.ID) == first && protocol.Deref(s.TurnOpenedAt) != protocol.Deref(ready.TurnOpenedAt) {
			t.Fatalf("outpost turn = %s, home turn = %s", protocol.Deref(s.TurnOpenedAt), protocol.Deref(ready.TurnOpenedAt))
		}
	}
}
