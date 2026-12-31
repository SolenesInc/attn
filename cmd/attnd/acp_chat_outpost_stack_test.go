package main_test

import (
	"database/sql"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/testworld"
)

func inChat(m *protocol.SpawnSessionMessage) { m.Kind = protocol.Ptr(protocol.SessionKindChat) }

func acpChatOutpostPair(t *testing.T, beforeStart ...func(*testworld.OutpostPair)) *testworld.OutpostPair {
	t.Helper()
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	for _, fn := range beforeStart {
		fn(pair)
	}
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	requireStdout(t, home.Attn("settings", "set", "chat_agents_enabled", "true"), "true")
	awaitAgentAvailable(outpost.App(), fakeagent.Codex)
	return pair
}

func acpGate(t *testing.T) (string, func()) {
	t.Helper()
	gate := filepath.Join(t.TempDir(), "gate")
	if err := syscall.Mkfifo(gate, 0o600); err != nil {
		t.Fatal(err)
	}
	return "gate " + gate, func() {
		f, err := os.OpenFile(gate, os.O_WRONLY, 0)
		if err != nil {
			t.Fatal(err)
		}
		f.Close()
	}
}

func sendToChat(t *testing.T, app *testworld.Peer, session, request, text string) {
	t.Helper()
	r := testworld.Request(app, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: text},
		protocol.EventChatResult, func(r protocol.ChatResultMessage) bool { return r.RequestID == request })
	if !r.Success {
		t.Fatalf("sending %q to the chat on the outpost: %s", text, testworld.Refusal(r))
	}
}

func requireOutpostCopyIsAChat(t *testing.T, pair *testworld.OutpostPair, session string) {
	t.Helper()
	listed, err := pair.Outpost.Client().Query("")
	if err != nil {
		t.Fatalf("query the outpost's sessions: %v", err)
	}
	for _, s := range listed {
		if string(s.ID) == session {
			if s.Kind != protocol.SessionKindChat {
				t.Fatalf("the outpost's copy of the chat has kind %q, want chat", s.Kind)
			}
			return
		}
	}
	t.Fatalf("the outpost holds no copy of the chat %s", session)
}

func (s *courierScreen) awaitState(match func(protocol.ChatState) bool) protocol.ChatState {
	s.t.Helper()
	for !match(s.state) {
		s.next()
		s.ack()
	}
	return s.state
}

func (s *courierScreen) awaitRows(match func([]courierRow) bool) {
	s.t.Helper()
	for !match(s.rows) {
		s.next()
		s.ack()
	}
	s.requireInOrder()
}

func countTag(tag string, want int) func([]courierRow) bool {
	return func(rows []courierRow) bool {
		return len(slices.DeleteFunc(slices.Clone(rows), func(r courierRow) bool { return r.Tag != tag })) >= want
	}
}

func TestAnACPChatOnAnOutpostStreamsToTheHomeAndLosesNoRowWhenItsBridgeDropsOrItsDaemonRestartsInATurn(t *testing.T) {
	t.Parallel()
	pair := acpChatOutpostPair(t)
	app := pair.App
	session := pair.Home.Spawn(app, fakeagent.Codex, pair.Outpost.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	requireOutpostCopyIsAChat(t, pair, session)
	if hosts, _ := filepath.Glob(filepath.Join(pair.Home.Dir, "harness-hosts", "*")); len(hosts) != 0 {
		t.Fatalf("the home started harness hosts %v for a chat on the outpost", hosts)
	}

	screen := watchCourier(t, app, session, "screen-1", nil)
	if first := screen.next(); first.N != 1 || !first.Fresh {
		t.Fatalf("the first message from the outpost was n %d fresh %v, want a fresh n 1", first.N, first.Fresh)
	}
	screen.ack()
	first, releaseFirst := acpGate(t)
	sendToChat(t, app, session, "words-1", first)
	if got := pair.Outpost.AwaitACPRead(acpPrompt).Text; got != first {
		t.Fatalf("the outpost's agent took %q, want %q", got, first)
	}
	screen.awaitRows(countTag("call", 1))
	t.Logf("(1) the home's app started the chat on the outpost and its courier streamed the held turn up to its call, n %d", screen.n)

	mark := app.EventCount()
	pair.Disconnect()
	testworld.Await(app, protocol.EventCourierEnded, func(e protocol.CourierEndedEvent) bool { return e.Courier == screen.courier })
	outpostReachSince(app, mark, "outpost", protocol.OutpostReachUnreachable)
	releaseFirst()
	mark = app.EventCount()
	pair.Reconnect()
	stopRetries := pair.Home.FireTimers(bridge.RetryTimer)
	outpostReachSince(app, mark, "outpost", protocol.OutpostReachReachable)
	stopRetries()
	back := screen.resumeOn(app, session)
	if gap := back.next(); gap.Fresh || gap.N != screen.n+1 {
		t.Fatalf("after the bridge returned the courier sent n %d fresh %v, want only the gap from n %d", gap.N, gap.Fresh, screen.n+1)
	}
	back.ack()
	back.awaitRows(countTag("assistant", 2))
	t.Logf("(2) the turn was let go while the bridge was down, and the courier resumed with only the gap and ran on to the turn's end, n %d", back.n)

	second, releaseSecond := acpGate(t)
	sendToChat(t, app, session, "words-2", second)
	if got := pair.Outpost.AwaitACPRead(acpPrompt).Text; got != second {
		t.Fatalf("the outpost's agent took %q, want %q", got, second)
	}
	back.awaitRows(countTag("call", 2))
	mark = app.EventCount()
	pair.Outpost.Signal(syscall.SIGKILL)
	pair.Outpost.AwaitCrash()
	restarted := testworld.Await(app, protocol.EventCourierEnded, func(e protocol.CourierEndedEvent) bool { return e.Courier == back.courier })
	outpostReachSince(app, mark, "outpost", protocol.OutpostReachUnreachable)
	releaseSecond()
	mark = app.EventCount()
	pair.Outpost.Start()
	stopRetries = pair.Home.FireTimers(bridge.RetryTimer)
	defer stopRetries()
	returned := outpostReachSince(app, mark, "outpost", protocol.OutpostReachReachable)
	if away := protocol.Deref(restarted.Outpost); away != returned.ID {
		t.Fatalf("the outpost's restart ended the courier with %q naming outpost %q, want %q, whose return lets the app watch again", restarted.Reason, away, returned.ID)
	}
	testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	again := back.resumeOn(app, session)
	if fresh := again.next(); !fresh.Fresh {
		t.Fatalf("after the outpost's daemon restarted the courier sent n %d, want a fresh timeline", fresh.N)
	}
	again.ack()
	again.awaitRows(countTag("assistant", 4))
	t.Logf("(3) the outpost's daemon was killed in the second turn, which ran on in its harness host; the courier came back fresh at n %d", again.n)

	raw, failure := testworld.ChatRows(app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)})
	if failure != "" {
		t.Fatalf("chat_rows for the chat on the outpost failed: %s", failure)
	}
	var page struct {
		Rows []struct {
			courierRow
			Text string `json:"text"`
		} `json:"rows"`
	}
	if err := json.Unmarshal(raw, &page); err != nil {
		t.Fatalf("chat_rows page: %v: %s", err, raw)
	}
	var texts []string
	var rows []courierRow
	for _, r := range page.Rows {
		if r.Tag == "turn" {
			continue
		}
		texts = append(texts, r.Tag+": "+r.Text)
		rows = append(rows, r.courierRow)
	}
	want := []string{"user: " + first, "assistant: before the gate", "call: ", "assistant: after the gate", "user: " + second, "assistant: before the gate", "call: ", "assistant: after the gate"}
	if !slices.Equal(texts, want) {
		t.Fatalf("the chat on the outpost reads %q, want each row of both turns once: %q", texts, want)
	}
	if held := drawnRows(again.rows); !slices.Equal(held, rows) {
		t.Fatalf("the courier holds rows %v, chat_rows reads %v", held, rows)
	}
	t.Log("(4) chat_rows across the bridge reads both turns, each row once and in order, as the courier holds them")

	if err := pair.Home.Client().Unregister(protocol.SessionID(session)); err != nil {
		t.Fatal(err)
	}
	pair.Outpost.AwaitACPRead(fakeagent.ACPStopped)
	t.Log("(5) closing the chat at the home stopped its agent on the outpost")
}

func chatTexts(t *testing.T, app *testworld.Peer, session string) []string {
	t.Helper()
	raw, failure := testworld.ChatRows(app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)})
	if failure != "" {
		t.Fatalf("chat_rows: %s", failure)
	}
	var page struct {
		Rows []struct {
			courierRow
			Text string `json:"text"`
		} `json:"rows"`
	}
	if err := json.Unmarshal(raw, &page); err != nil {
		t.Fatalf("chat_rows page: %v: %s", err, raw)
	}
	var texts []string
	for _, r := range page.Rows {
		if r.Tag != "turn" {
			texts = append(texts, r.Tag+": "+r.Text)
		}
	}
	return texts
}

func requireRowsName(t *testing.T, pair *testworld.OutpostPair, session string, agent fakeagent.Harness, when string) {
	t.Helper()
	for _, side := range []struct {
		name  string
		stack *testworld.Stack
	}{{"the home's session row", pair.Home}, {"the outpost's copy", pair.Outpost}} {
		listed, err := side.stack.Client().Query("")
		if err != nil {
			t.Fatalf("query %s: %v", side.name, err)
		}
		i := slices.IndexFunc(listed, func(s protocol.Session) bool { return string(s.ID) == session })
		if i < 0 || listed[i].Agent != string(agent) {
			t.Fatalf("%s %s lists the chat as %+v, want it on %s", when, side.name, listed, agent)
		}
	}
}

func TestAChatOnAnOutpostSwitchesHarnessAndEveryRowOfItNamesTheNewOneAlsoAfterTheHomeCopiesItAgain(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude, fakeagent.Codex))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude, fakeagent.Codex))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	requireStdout(t, home.Attn("settings", "set", "chat_agents_enabled", "true"), "true")
	awaitAgentAvailable(outpost.App(), fakeagent.Codex)
	app := pair.App
	session := pair.Home.Spawn(app, fakeagent.Claude, pair.Outpost.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	mark := app.EventCount()
	picked := testworld.Request(app, protocol.ChatModelMessage{Cmd: protocol.CmdChatModel, RequestID: "model-1", SessionID: protocol.SessionID(session), Harness: protocol.Ptr(string(fakeagent.Codex)), Model: "gpt-6.2-astra"},
		protocol.EventChatResult, func(r protocol.ChatResultMessage) bool { return r.RequestID == "model-1" })
	if !picked.Success {
		t.Fatalf("picking Codex's Astra in the chat on the outpost: %s", testworld.Refusal(picked))
	}
	switched := testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.Agent == string(fakeagent.Codex) })
	requireRowsName(t, pair, session, fakeagent.Codex, "after the switch")

	renamed := testworld.Request(app, protocol.RenameSessionMessage{Cmd: protocol.CmdRenameSession, SessionID: protocol.SessionID(session), Label: "Flaky test"},
		protocol.EventRenameResult, func(r protocol.RenameResultMessage) bool { return string(r.ID) == session })
	if !renamed.Success {
		t.Fatalf("renaming the chat on the outpost: %+v", renamed)
	}
	sendToChat(t, app, session, "words-1", "model")
	listed := testworld.AwaitStateAfter(app, switched, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if listed.Agent != string(fakeagent.Codex) || listed.Label != "Flaky test" {
		t.Fatalf("the app lists the chat as %+v, want the renamed chat on Codex", listed)
	}
	requireRowsName(t, pair, session, fakeagent.Codex, "after the home copied the renamed row again")
	if rows := chatTexts(t, app, session); rows[len(rows)-1] != "assistant: on gpt-6.2-astra at low" {
		t.Fatalf("the chat on the outpost reads %q, want its turn after the switch and a rename answered by Codex's Astra", rows)
	}
}

func TestAClaudeChatOnAnOutpostRunsTheOutpostsClaudeAndStreamsItsTurnToTheHome(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	requireStdout(t, home.Attn("settings", "set", "chat_agents_enabled", "true"), "true")
	awaitAgentAvailable(outpost.App(), fakeagent.Claude)
	app := pair.App
	session := pair.Home.Spawn(app, fakeagent.Claude, pair.Outpost.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	screen := watchCourier(t, app, session, "screen-1", nil)
	sendToChat(t, app, session, "words-1", "find the flaky test")
	task := pair.Outpost.HeadlessTask()
	if !strings.HasPrefix(task.Argv[0], pair.Outpost.Dir) || task.Prompt != "find the flaky test" {
		t.Fatalf("the chat's turn ran %q with %q, want the outpost's claude taking the words", task.Argv, task.Prompt)
	}
	task.Answer("found it")
	for !slices.ContainsFunc(screen.rows, func(r courierRow) bool { return r.Tag == "assistant" }) {
		screen.next()
		screen.ack()
	}
	if got, want := strings.Join(chatTexts(t, app, session), " | "), "user: find the flaky test | assistant: found it"; got != want {
		t.Fatalf("the home reads the chat on the outpost as %q, want %q", got, want)
	}
	if hosts, _ := filepath.Glob(filepath.Join(pair.Home.Dir, "harness-hosts", "*")); len(hosts) != 0 {
		t.Fatalf("the home runs harness hosts %q for a chat on the outpost, want none", hosts)
	}
}

const acpPrompt = "session/prompt"

func TestAChatOnAnOutpostGoesIdleWithItsAnswerWhenACopyOfItStartsItsMonitorDuringItsLaunch(t *testing.T) {
	t.Parallel()
	var starting, binding, activating *testworld.Pause
	var applied <-chan struct{}
	pair := acpChatOutpostPair(t, func(p *testworld.OutpostPair) {
		starting = p.Outpost.PauseAt(pausepoint.TerminalStarting)
		binding = p.Outpost.PauseAt(pausepoint.MonitorStartBinding)
		applied = p.Outpost.PassesOf(pausepoint.OutboxSessionApplied)
		activating = p.Outpost.PauseAt(pausepoint.AgentLaunchActivating)
	})
	app := pair.App
	dir := pair.Outpost.Path("agent")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	session := protocol.SessionID(uuid.NewString())
	app.Send(protocol.SpawnSessionMessage{
		Cmd: protocol.CmdSpawnSession, ID: session, Agent: string(fakeagent.Codex), Cwd: dir, ProfileID: protocol.ProfileID(app.SelectedProfile()),
		Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30, Host: protocol.Ptr(pair.Host),
		Kind: protocol.Ptr(protocol.SessionKindChat), InitialPrompt: protocol.Ptr("find the flaky test"),
	})
	starting.Await()
	binding.Await()
	starting.Release()
	activating.Await()
	select {
	case <-applied:
	default:
	}
	binding.Release()
	select {
	case <-applied:
	case <-time.After(fakeagent.HangGuard):
		t.Fatalf("the copy that started the chat's monitor was not applied within %s", fakeagent.HangGuard)
	}
	activating.Release()
	if r := testworld.Await(app, protocol.EventSpawnResult, func(r protocol.SpawnResultMessage) bool { return r.ID == session }); !r.Success {
		t.Fatalf("spawn the chat on the outpost: %s", protocol.Deref(r.Error))
	}

	testworld.AwaitSession(app, string(session), func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	raw, failure := testworld.ChatRows(app, protocol.ChatRowsMessage{SessionID: session})
	if failure != "" {
		t.Fatalf("chat_rows for the chat on the outpost failed: %s", failure)
	}
	if want := "you said: find the flaky test"; !strings.Contains(string(raw), want) {
		t.Fatalf("the chat on the outpost reads %s, want %q", raw, want)
	}
}

func TestAnAlwaysAnsweredInAChatOnAnOutpostIsKeptAtTheHomeAndHoldsInEveryChatOfTheProfileUntilRevoked(t *testing.T) {
	t.Parallel()
	var rulesCopied <-chan struct{}
	pair := acpChatOutpostPair(t, func(p *testworld.OutpostPair) {
		rulesCopied = p.Outpost.PassesOf(pausepoint.OutboxApprovalRulesApplied)
	})
	app := pair.App
	awaitAgentAvailable(app, fakeagent.Codex)
	onOutpost := pair.Home.Spawn(app, fakeagent.Codex, pair.Outpost.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	atHome := pair.Home.Spawn(app, fakeagent.Codex, pair.Home.Path("shop"), inChat)
	for _, session := range []string{onOutpost, atHome} {
		testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
		request := uuid.NewString()
		if switched := testworld.Request(app, protocol.ChatPermissionModeMessage{Cmd: protocol.CmdChatPermissionMode, RequestID: request, SessionID: protocol.SessionID(session), Mode: protocol.ChatPermissionModeAcceptEdits},
			protocol.EventChatResult, func(r protocol.ChatResultMessage) bool { return r.RequestID == request }); !switched.Success {
			t.Fatalf("switch chat %s to accept edits: %s", session, testworld.Refusal(switched))
		}
	}
	outpostScreen, homeScreen := watchCourier(t, app, onOutpost, "outpost-screen", nil), watchCourier(t, app, atHome, "home-screen", nil)

	calls := map[*courierScreen]int{}
	ask := func(screen *courierScreen, session, command string, settled func(courierRow) bool) courierRow {
		t.Helper()
		screen.awaitState(func(s protocol.ChatState) bool { return s.Status == protocol.ChatStatusIdle })
		sendToChat(t, app, session, uuid.NewString(), "ask "+command)
		calls[screen]++
		var call courierRow
		screen.awaitRows(func(rows []courierRow) bool {
			seen := slices.DeleteFunc(slices.Clone(rows), func(r courierRow) bool { return r.Tag != "call" || r.Approval == nil })
			if len(seen) < calls[screen] || !settled(seen[calls[screen]-1]) {
				return false
			}
			call = seen[calls[screen]-1]
			return true
		})
		return call
	}
	waits := func(r courierRow) bool { return r.Approval.State == "waiting" }
	answered := func(r courierRow) bool { return r.Approval.State != "waiting" }
	requireAllowedOnce := func(world *testworld.Stack, what string) {
		t.Helper()
		var answer struct {
			Outcome struct {
				OptionID string `json:"optionId"`
			} `json:"outcome"`
		}
		if read := world.AwaitACPRead(fakeagent.ACPPermission); json.Unmarshal([]byte(read.Text), &answer) != nil || answer.Outcome.OptionID != "once" {
			t.Fatalf("%s: the agent read %q, want its call allowed once", what, read.Text)
		}
	}
	approve := func(session string, call courierRow, choice protocol.ChatApprovalChoice, patterns ...string) protocol.ChatResultMessage {
		request := uuid.NewString()
		return testworld.Request(app, protocol.ChatApproveMessage{Cmd: protocol.CmdChatApprove, RequestID: request, SessionID: protocol.SessionID(session), Call: call.ID, Choice: choice, Patterns: patterns},
			protocol.EventChatResult, func(r protocol.ChatResultMessage) bool { return r.RequestID == request })
	}
	rulesAtHome := func() []protocol.ApprovalRule {
		request := uuid.NewString()
		return testworld.Request(app, protocol.ApprovalRulesMessage{Cmd: protocol.CmdApprovalRules, RequestID: request},
			protocol.EventChatResult, func(r protocol.ChatResultMessage) bool { return r.RequestID == request }).Rules
	}

	push := ask(outpostScreen, onOutpost, "git push origin main", waits)
	if want := [][]string{{"git", "push", "origin", "main"}}; fmt.Sprint(push.Approval.Commands) != fmt.Sprint(want) || len(push.Approval.Choices) < 2 {
		t.Fatalf("the card on the outpost offers commands %q with choices %v, want the push with a choice of patterns", push.Approval.Commands, push.Approval.Choices)
	}
	if r := approve(onOutpost, push, protocol.ChatApprovalChoiceAlways, "git push *"); !r.Success {
		t.Fatalf("always on the outpost's card: %s", testworld.Refusal(r))
	}
	requireAllowedOnce(pair.Outpost, "after always")
	kept := rulesAtHome()
	if len(kept) != 1 || kept[0].Tool != "shell" || kept[0].Pattern != "git push *" || kept[0].Scope != protocol.ApprovalRuleScopeAlways || string(kept[0].MadeIn) != onOutpost {
		t.Fatalf("after always on the outpost the home keeps rules %+v, want the one git push * rule made in the outpost's chat", kept)
	}
	<-rulesCopied
	t.Logf("(1) always on the outpost's card kept rule %s at the home, and the outpost holds its copy", kept[0].ID)

	for _, next := range []struct {
		where   string
		world   *testworld.Stack
		screen  *courierScreen
		session string
	}{{"the outpost's chat", pair.Outpost, outpostScreen, onOutpost}, {"a chat at the home", pair.Home, homeScreen, atHome}} {
		call := ask(next.screen, next.session, "git push origin other", answered)
		if call.Approval.State != "allowed" || call.Approval.Rule == nil || *call.Approval.Rule != kept[0] {
			t.Fatalf("git push origin other in %s shows %+v, want it allowed with no card by %+v", next.where, *call.Approval, kept[0])
		}
		requireAllowedOnce(next.world, "git push origin other in "+next.where)
	}
	t.Log("(2) the next push ran with no card in the outpost's chat and in a chat at the home")

	request := uuid.NewString()
	if r := testworld.Request(app, protocol.ApprovalRuleRevokeMessage{Cmd: protocol.CmdApprovalRuleRevoke, RequestID: request, ID: kept[0].ID},
		protocol.EventChatResult, func(r protocol.ChatResultMessage) bool { return r.RequestID == request }); !r.Success {
		t.Fatalf("revoke at the home: %s", testworld.Refusal(r))
	}
	<-rulesCopied
	again := ask(outpostScreen, onOutpost, "git push origin again", func(r courierRow) bool { return true })
	if again.Approval.State != "waiting" {
		t.Fatalf("after the revoke at the home, git push origin again in the outpost's chat shows %+v, want it waiting on its card", *again.Approval)
	}
	t.Log("(3) after the revoke at the home the outpost's next push waits on its card")
}

func changeMirror(t *testing.T, outpost *testworld.Stack, change string) {
	t.Helper()
	db, err := sql.Open("sqlite3", filepath.Join(outpost.Dir, store.MirrorDBFileName))
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	if _, err := db.Exec(change); err != nil {
		t.Fatal(err)
	}
}

func answerAnAskAcrossAnUpdateFrom(t *testing.T, pair *testworld.OutpostPair, session, earlierMirror string) {
	t.Helper()
	app := pair.App
	requireStdout(t, pair.Home.Attn("settings", "set", "asks_enabled", "true"), "asks_enabled = true")
	asked, err := pair.Home.Client().AskOpen(protocol.SessionID(session), "", "Deploys empty the cache.\n\n:::question\nWhich store should keep the cache?\n- [ ] Postgres\n- [ ] Redis\n:::\n", "", pair.Home.Path())
	if err != nil {
		t.Fatalf("ask from the chat on the outpost: %v", err)
	}
	mark := app.EventCount()
	pair.Disconnect()
	outpostReachSince(app, mark, "outpost", protocol.OutpostReachUnreachable)
	pair.Outpost.Stop()
	changeMirror(t, pair.Outpost, earlierMirror)
	pair.Outpost.Start()
	mark = app.EventCount()
	pair.Reconnect()
	stopRetries := pair.Home.FireTimers(bridge.RetryTimer)
	outpostReachSince(app, mark, "outpost", protocol.OutpostReachReachable)
	stopRetries()
	app.Send(protocol.AskAnswerMessage{Cmd: protocol.CmdAskAnswer, RequestID: "answer", AskID: asked.ID, Answers: []protocol.AskAnswer{{Key: "q1", Picked: []string{"Postgres"}}}})
}

const mirrorThatLostWhatChatsWereDoing = `DELETE FROM session_runtime`

func TestAnAnswerReachesAChatOnAnOutpostAfterAnUpdate(t *testing.T) {
	t.Parallel()
	for name, earlierMirror := range map[string]string{
		"from a build whose mirror had another schema":   `DROP INDEX idx_sessions_member_key; DROP INDEX idx_sessions_succeeds`,
		"from a build that lost what the chat was doing": mirrorThatLostWhatChatsWereDoing,
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			pair := acpChatOutpostPair(t)
			session := pair.Home.Spawn(pair.App, fakeagent.Codex, pair.Outpost.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
			testworld.AwaitSession(pair.App, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			answerAnAskAcrossAnUpdateFrom(t, pair, session, earlierMirror)
			if got := pair.Outpost.AwaitACPRead(acpPrompt).Text; !strings.Contains(got, "Answer: Postgres") {
				t.Fatalf("after the update the outpost's agent took %q, want a turn that starts with the answer", got)
			}
		})
	}
}

func TestAnAnswerStartsARestedClaudeChatOnAnOutpostAfterAnUpdateFromABuildThatLostWhatTheChatWasDoing(t *testing.T) {
	t.Parallel()
	pair := testworld.PrepareOutpostPair(t, testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude)), testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude)))
	rested := pair.Outpost.PassesOf(pausepoint.ChatAgentEndHandled)
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	requireStdout(t, pair.Home.Attn("settings", "set", "chat_agents_enabled", "true"), "true")
	awaitAgentAvailable(pair.Outpost.App(), fakeagent.Claude)
	session := pair.Home.Spawn(pair.App, fakeagent.Claude, pair.Outpost.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	testworld.AwaitSession(pair.App, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	sendToChat(t, pair.App, session, "words-1", "find the flaky test")
	pair.Outpost.HeadlessTask().Answer("found it")
	pair.Outpost.AwaitArmed(harness.ChatIdleTimer)
	lost := pair.App.EventCount()
	pair.Disconnect()
	outpostReachSince(pair.App, lost, "outpost", protocol.OutpostReachUnreachable)
	pair.Outpost.Advance(15 * time.Minute)
	<-rested
	back := pair.App.EventCount()
	pair.Reconnect()
	redialed := pair.Home.FireTimers(bridge.RetryTimer)
	outpostReachSince(pair.App, back, "outpost", protocol.OutpostReachReachable)
	redialed()

	answerAnAskAcrossAnUpdateFrom(t, pair, session, mirrorThatLostWhatChatsWereDoing)
	if got := pair.Outpost.HeadlessTask().Prompt; !strings.Contains(got, "Answer: Postgres") {
		t.Fatalf("after the update the rested chat's Claude took %q, want a turn that starts with the answer", got)
	}
}
