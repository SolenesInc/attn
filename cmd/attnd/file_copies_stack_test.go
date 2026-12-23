package main_test

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func byAsk(id string) protocol.FileOwner { return protocol.FileOwner{AskID: &id} }

func byChat(session string) protocol.FileOwner {
	return protocol.FileOwner{SessionID: protocol.Ptr(protocol.SessionID(session))}
}

func requireLive(t *testing.T, s *testworld.Stack, app *testworld.Peer, owner protocol.FileOwner, address protocol.FileAddress, want string) {
	t.Helper()
	opened := testworld.OpenFileShownBy(app, owner, address)
	if !opened.Success {
		t.Fatalf("open %s: %s", address.Path.Path, protocol.Deref(opened.Error))
	}
	if opened.File.CopyMadeAt != nil {
		t.Fatalf("%s opened a copy made %s, want the file itself", address.Path.Path, *opened.File.CopyMadeAt)
	}
	if got := s.ReadOpened(*opened.File); string(got) != want {
		t.Fatalf("%s reads %q, want %q", address.Path.Path, got, want)
	}
}

func requireCopy(t *testing.T, s *testworld.Stack, app *testworld.Peer, owner protocol.FileOwner, address protocol.FileAddress, want string) time.Time {
	t.Helper()
	opened := testworld.OpenFileShownBy(app, owner, address)
	if !opened.Success {
		t.Fatalf("open the copy of %s: %s", address.Path.Path, protocol.Deref(opened.Error))
	}
	made, err := time.Parse(time.RFC3339Nano, protocol.Deref(opened.File.CopyMadeAt))
	if err != nil {
		t.Fatalf("%s opened without the time its copy was made: %v", address.Path.Path, err)
	}
	if got := s.ReadOpened(*opened.File); string(got) != want {
		t.Fatalf("the copy of %s reads %q, want %q", address.Path.Path, got, want)
	}
	return made
}

func onOutpost(pair *testworld.OutpostPair) func(*protocol.SpawnSessionMessage) {
	return func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) }
}

func TestAFileLinkedInAnAskAnAmendmentOrAChatOpensFromItsCopyWhileItsOutpostIsStopped(t *testing.T) {
	t.Parallel()
	var kept <-chan struct{}
	pair := acpChatOutpostPair(t, func(pair *testworld.OutpostPair) { kept = pair.Home.EveryPassOf(pausepoint.FileCopyKept) })
	app := pair.Home.TrustedApp()
	turnAsksOn(app)
	shop := t.TempDir()
	chat := pair.Home.Spawn(pair.App, fakeagent.Codex, shop, inChat, onOutpost(pair))
	testworld.AwaitSession(pair.App, chat, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	at := func(name string) protocol.FileAddress { return testworld.PathOn(pair.Host, filepath.Join(shop, name)) }
	for _, name := range []string{"asked.pdf", "amended.go", "said.go"} {
		writeAskFile(t, filepath.Join(shop, name), "first "+name)
	}

	started := pair.Home.Clock().Wall()
	asked, err := pair.Home.Client().AskOpen(protocol.SessionID(chat), "", "Read [the report](asked.pdf).\n", "", shop)
	if err != nil {
		t.Fatal(err)
	}
	<-kept
	if _, err := pair.Home.Client().AskAmend(protocol.SessionID(chat), asked.ID, "And [the notes](amended.go:12).", shop); err != nil {
		t.Fatal(err)
	}
	<-kept
	<-kept
	sendToChat(t, pair.App, chat, "recording", "[the recording](said.go:141:7)")
	<-kept

	linked := []struct {
		name  string
		owner protocol.FileOwner
	}{{"asked.pdf", byAsk(asked.ID)}, {"amended.go", byAsk(asked.ID)}, {"said.go", byChat(chat)}}
	for _, link := range linked {
		writeAskFile(t, filepath.Join(shop, link.name), "changed "+link.name)
		requireLive(t, pair.Home, app, link.owner, at(link.name), "changed "+link.name)
	}

	mark := pair.App.EventCount()
	pair.Outpost.Stop()
	outpostReachSince(pair.App, mark, "outpost", protocol.OutpostReachUnreachable)
	for _, link := range linked {
		if made := requireCopy(t, pair.Home, app, link.owner, at(link.name), "first "+link.name); made.Before(started) || made.After(pair.Home.Clock().Wall()) {
			t.Errorf("the copy of %s says it was made %s, outside the test's own time from %s", link.name, made, started)
		}
	}
	if opened := testworld.OpenFile(app, at("asked.pdf")); opened.Success {
		t.Error("a link that no ask or chat shows opened a copy")
	}
}

func TestARestartWhileAnAsksFileIsCopiedStillEndsInACopyThatLaterRestartsKeep(t *testing.T) {
	t.Parallel()
	pair := testworld.PrepareOutpostPair(t, testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude)), testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude)))
	staged := pair.Home.PauseAt(pausepoint.FileStaged)
	kept := pair.Home.EveryPassOf(pausepoint.FileCopyKept)
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	turnAsksOn(pair.App)
	shop := t.TempDir()
	asker := pair.Home.Spawn(pair.App, fakeagent.Claude, shop, onOutpost(pair))
	pair.Outpost.LaunchedCarrying(pair.App.Terminal(asker))
	report, atHome := filepath.Join(shop, "report.pdf"), filepath.Join(t.TempDir(), "home.pdf")
	writeAskFile(t, report, "the report")
	writeAskFile(t, atHome, "the home's report")
	words := fmt.Sprintf("Read [the report](report.pdf) and [the home's](home:%s).\n", atHome)
	asked, err := pair.Home.Client().AskOpen(protocol.SessionID(asker), "", words, "", shop)
	if err != nil {
		t.Fatal(err)
	}
	staged.Await()
	pair.Home.Kill()

	pair.Home.Start()
	staged.Await()
	staged.Release()
	<-kept
	<-kept
	if err := errors.Join(os.Remove(report), os.Remove(atHome)); err != nil {
		t.Fatal(err)
	}
	requireCopy(t, pair.Home, pair.Home.TrustedApp(), byAsk(asked.ID), testworld.PathOn("", atHome), "the home's report")
	made := requireCopy(t, pair.Home, pair.Home.TrustedApp(), byAsk(asked.ID), testworld.PathOn(pair.Host, report), "the report")
	pair.Home.Stop()
	pair.Outpost.Stop()
	pair.Home.Start()
	if again := requireCopy(t, pair.Home, pair.Home.TrustedApp(), byAsk(asked.ID), testworld.PathOn(pair.Host, report), "the report"); !again.Equal(made) {
		t.Errorf("after a restart the copy says it was made %s, want %s", again, made)
	}
}
