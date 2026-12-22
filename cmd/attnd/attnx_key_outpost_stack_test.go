package main_test

import (
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAnAttnxChatOnAnOutpostRunsWithTheHomesKeyWhichTheOutpostKeepsNowhere(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t), testworld.NewStack(t, testworld.WithAgents(fakeagent.Attnx))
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
	session := home.Spawn(app, fakeagent.Attnx, outpost.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	screen := watchCourier(t, app, session, "screen-1", nil)
	sendToChat(t, app, session, "words-1", "hello")
	screen.awaitRows(countTag("assistant", 1))
	if opened := outpost.AwaitACPRead(fakeagent.AttnxOpen); !slices.Contains(opened.Env, "OPENAI_API_KEY="+ofHome) {
		t.Fatal("on the outpost attnx runs without the key that the home holds")
	}

	home.Stop()
	outpost.Stop()
	if held := filesHolding(t, outpost.Dir, ofHome, ofOutpost); len(held) != 0 {
		t.Fatalf("the outpost holds a key in %v", held)
	}
	if held := filesHolding(t, home.Dir, ofHome); len(held) == 0 || !onlyTheDatabase(held) {
		t.Fatalf("the home holds its key in %v, want only its database", held)
	}
}
