package main_test

import (
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAnAttnxChatOnAnOutpostRunsWithTheHomesKeyWhichTheOutpostKeepsNowhere(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t), testworld.NewStack(t, testworld.WithAgents(fakeagent.Attnx))
	home.ServeAttnxProviders(nil)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	const ofHome, ofOutpost = "sk-home-3f9a1c7e5d", "sk-outpost-8b2d4e6f0a"
	key := setting.AttnxOpenAIKey.Key
	setKey := func(s *testworld.Stack, value string) {
		t.Helper()
		requireStdout(t, s.Run(testworld.Invocation{Args: []string{"settings", "set", key, "-"}, Stdin: value + "\n"}), key+" = "+setting.SecretInDatabase)
	}
	requireStdout(t, home.Attn("settings", "set", "chat_agents_enabled", "true"), "true")
	requireStdout(t, home.Attn("settings", "set", setting.AttnxChatEnabled.Key, "true"), "true")
	setKey(outpost, ofOutpost)
	setKey(home, ofHome)
	awaitAgentAvailable(outpost.App(), fakeagent.Attnx)

	app := pair.App
	session := home.Spawn(app, fakeagent.Attnx, outpost.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) {
		m.Host = protocol.Ptr(pair.Host)
		m.Model = protocol.Ptr("openai/gpt-6.1-terra")
	})
	idle := func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle }
	settled := testworld.AwaitSession(app, session, idle)
	screen := watchCourier(t, app, session, "screen-1", nil)
	sendToChat(t, app, session, "words-1", "hello")
	screen.awaitRows(countTag("assistant", 1))
	testworld.AwaitStateAfter(app, settled, idle)
	if opened := outpost.AwaitACPRead(fakeagent.AttnxOpen); !slices.Contains(opened.Env, "OPENAI_API_KEY="+ofHome) {
		t.Fatal("on the outpost attnx runs without the key that the home holds")
	}

	outpost.AwaitJobsSettled()
	there := outpost.App()
	mark := there.EventCount()
	const replaced = "sk-replacement-3fe82a"
	setKey(home, replaced)
	changed := func(m protocol.HarnessModelsChangedMessage) bool {
		return m.Harness == string(fakeagent.Attnx) && m.Kind == protocol.SessionKindChat
	}
	testworld.AwaitSince(there, mark, protocol.EventHarnessModelsChanged, changed)
	sendToChat(t, app, session, "after-replacement", "again")
	screen.awaitRows(countTag("assistant", 2))
	if opened := outpost.AwaitACPRead(fakeagent.AttnxOpen); !slices.Contains(opened.Env, "OPENAI_API_KEY="+replaced) {
		t.Fatal("the open chat kept the old key")
	}
	outpost.AwaitJobsSettled()
	mark = there.EventCount()
	requireStdout(t, home.Attn("settings", "set", key, ""), key+" =")
	testworld.AwaitSince(there, mark, protocol.EventHarnessModelsChanged, changed)
	refused := testworld.Request(app, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "after-removal", SessionID: protocol.SessionID(session), Text: "do not send"}, protocol.EventChatResult, func(r protocol.ChatResultMessage) bool { return r.RequestID == "after-removal" })
	if refused.Success || !strings.Contains(testworld.Refusal(refused), key) || outpost.ACPReadCount(fakeagent.AttnxPrompt) != 2 {
		t.Fatalf("after removal: %+v, %q", refused, testworld.Refusal(refused))
	}
	setKey(home, ofHome)
	home.Stop()
	outpost.Stop()
	if held := filesHolding(t, outpost.Dir, ofHome, ofOutpost, replaced); len(held) != 0 {
		t.Fatalf("the outpost holds a key in %v", held)
	}
	if held := filesHolding(t, home.Dir, ofHome, replaced); len(held) == 0 || !onlyTheDatabase(held) {
		t.Fatalf("the home holds its key in %v, want only its database", held)
	}
}

func TestSettingsSetChecksTheAttnxKeyBeforeSavingAndConnectionsNamesOnlyThePayer(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Attnx, fakeagent.Claude, fakeagent.Codex))
	s.Start()
	key := setting.AttnxOpenCodeKey.Key
	set := func(value string) testworld.Result {
		return s.Run(testworld.Invocation{Args: []string{"settings", "set", key, "-"}, Stdin: value + "\n"})
	}
	for value, why := range map[string]string{"wrong": "OpenCode refused this key: Invalid credential. Nothing is saved.", "offline": " cannot reach OpenCode. Nothing is saved."} {
		result := set(value)
		if result.Code == 0 || !strings.Contains(result.Stderr, why) || strings.Contains(result.Stderr+result.Stdout, value) {
			t.Fatalf("setting a bad key: %+v, want %q", result, why)
		}
	}
	if read := s.Attn("settings", "get", key); read.Code != 0 || strings.Contains(read.Stdout, setting.SecretInDatabase) {
		t.Fatalf("after two bad keys: %+v", read)
	}
	if accepted := set("balance"); accepted.Code != 0 || !strings.Contains(accepted.Stderr, "OpenCode accepted the key. It has no Go plan. Its models are paid from your balance, and only an answer shows if there is credit.") {
		t.Fatalf("balance: %+v", accepted)
	}
	requireStdout(t, s.Attn("settings", "set", "chat_agents_enabled", "true"), "true")
	requireStdout(t, s.Attn("settings", "set", setting.AttnxChatEnabled.Key, "true"), "true")
	if accepted := set("oc_sk_made_up"); accepted.Code != 0 || !strings.Contains(accepted.Stderr, "OpenCode accepted the key. It has a Go plan.") {
		t.Fatalf("Go: %+v", accepted)
	}
	rows := s.Attn("connections")
	if rows.Code != 0 || !strings.HasPrefix(rows.Stdout, "AGENT") || !strings.Contains(rows.Stdout, "OpenCode Go") || strings.Contains(rows.Stdout, "oc_sk_") {
		t.Fatalf("connections: %+v", rows)
	}
	var listed protocol.ConnectionsResult
	s.Attn("connections", "--json").JSON(t, &listed)
	if !slices.ContainsFunc(listed.Connections, func(c protocol.ConnectionRow) bool {
		return c.Agent == "Attnx" && c.Provider == "OpenCode" && c.Machine != "" && c.State == "connected" && protocol.Deref(c.Payer) == "OpenCode Go"
	}) || !slices.ContainsFunc(listed.Connections, func(c protocol.ConnectionRow) bool {
		return c.Agent == "OpenCode" && c.Provider == "OpenCode" && c.Payer == nil
	}) {
		t.Fatalf("connections: %+v", listed)
	}
}

func TestTheHomeAndAnOutpostCanPayForAttnxDifferentlyAndRenewOnlyOneList(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Attnx, fakeagent.Claude, fakeagent.Codex))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Attnx, fakeagent.Claude, fakeagent.Codex))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	app := pair.App
	requireStdout(t, home.Attn("settings", "set", "chat_agents_enabled", "true"), "true")
	requireStdout(t, home.Attn("settings", "set", setting.AttnxChatEnabled.Key, "true"), "true")
	key := setting.AttnxOpenAIKey.Key
	requireStdout(t, home.Run(testworld.Invocation{Args: []string{"settings", "set", key, "-"}, Stdin: "sk-for-both"}), setting.SecretInDatabase)
	awaitAgentAvailable(outpost.App(), fakeagent.Attnx)
	agent := string(fakeagent.Attnx)
	in := testworld.StartChatSignIn(app, pair.Host, agent).SignIn
	if in == nil || len(in.Command) != 2 || filepath.Dir(in.Command[0]) != filepath.Join(outpost.Dir, "bin") {
		t.Fatalf("the outpost did not ask for its test agent: %+v", in)
	}
	if output, err := exec.Command(in.Command[0], in.Command[1]).CombinedOutput(); err != nil {
		t.Fatalf("sign-in: %v: %s", err, output)
	}
	home.AwaitJobsSettled()
	outpost.AwaitJobsSettled()
	app.Sync()
	signedIn := app.EventCount()
	if reply := testworld.AnswerChatSignIn(app, protocol.ChatSignInAnswerMessage{Host: pair.Host, Agent: agent, Flow: in.Flow, Exited: protocol.Ptr(true)}); !reply.Success {
		t.Fatalf("sign-in: %q", protocol.Deref(reply.Error))
	}
	testworld.AwaitSince(app, signedIn, protocol.EventHarnessModelsChanged, func(m protocol.HarnessModelsChangedMessage) bool {
		return m.Harness == agent && m.Kind == protocol.SessionKindChat
	})
	rows := home.Attn("connections")
	if rows.Code != 0 || !strings.Contains(rows.Stdout, " ChatGPT (API)\n") || !strings.Contains(rows.Stdout, " ChatGPT\n") || strings.Contains(rows.Stdout, fakeagent.AttnxAccount) || strings.Contains(rows.Stdout, "sk-for-both") {
		t.Fatalf("connections: %+v", rows)
	}
	list := func(host, id string, renew bool, model string, want bool) {
		t.Helper()
		cmd := protocol.AgentCatalogMessage{Cmd: protocol.CmdAgentCatalog, RequestID: protocol.Ptr(id), Host: host, ModelsFor: &agent, ModelsKind: protocol.Ptr(protocol.SessionKindChat), RenewModels: protocol.Ptr(renew)}
		answer := testworld.Request(app, cmd, protocol.EventAgentCatalogResult, func(m protocol.AgentCatalogResultMessage) bool { return protocol.Deref(m.RequestID) == id })
		if !answer.Success || answer.Catalog == nil || slices.ContainsFunc(answer.Catalog.Models, func(m protocol.HarnessModel) bool { return m.ID == model && m.Access == "supported" }) != want {
			t.Fatalf("%s: %v, %q", id, answer.Catalog, protocol.Deref(answer.Error))
		}
	}
	home.AwaitJobsSettled()
	outpost.AwaitJobsSettled()
	const plan = "openai/gpt-6.2-sol"
	list("", "key", false, "openai/gpt-6.1-terra", true)
	list(pair.Host, "plan", false, plan, true)
	if err := os.WriteFile(filepath.Join(outpost.Dir, "bin", "attnx-next"), []byte(plan), 0600); err != nil {
		t.Fatal(err)
	}
	before := home.ACPReadCount(fakeagent.AttnxRefresh)
	mark := app.EventCount()
	list(pair.Host, "renew", true, plan, true)
	testworld.AwaitSince(app, mark, protocol.EventHarnessModelsChanged, func(m protocol.HarnessModelsChangedMessage) bool { return m.Harness == agent })
	list(pair.Host, "gone", false, plan, false)
	list("", "unchanged", false, "openai/gpt-6.1-terra", true)
	if home.ACPReadCount(fakeagent.AttnxRefresh) != before {
		t.Fatal("renewing the outpost asked the home too")
	}

	mark = app.EventCount()
	pair.Disconnect()
	outpostReachSince(app, mark, "outpost", protocol.OutpostReachUnreachable)
	var disconnected protocol.ConnectionsResult
	home.Attn("connections", "--json").JSON(t, &disconnected)
	if !slices.ContainsFunc(disconnected.Connections, func(row protocol.ConnectionRow) bool {
		return row.Machine == "outpost" && row.State == "unreachable" && row.Payer == nil
	}) || !slices.ContainsFunc(disconnected.Connections, func(row protocol.ConnectionRow) bool {
		return row.Machine != "outpost" && protocol.Deref(row.Payer) == "ChatGPT (API)"
	}) {
		t.Fatalf("after the outpost disconnected, want an unreachable row and the home's payer: %+v", disconnected)
	}
}
