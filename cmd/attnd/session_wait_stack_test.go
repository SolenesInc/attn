package main_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestSessionWaitPrintsWhereEachSessionStands(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	s.Start()
	app := s.App()
	id := s.Spawn(app, fakeagent.Claude, s.Path("cart"), func(m *protocol.SpawnSessionMessage) { m.Label = protocol.Ptr("Cart") })
	s.Launched(id)
	if err := s.Client().Unregister(protocol.SessionID(id)); err != nil {
		t.Fatal(err)
	}
	waited := s.Attn("session", "wait", id)
	if want := "  Cart  closed\n"; waited.Code != 0 || !strings.HasSuffix(waited.Stdout, want) {
		t.Errorf("session wait exited %d and printed %q (%s), want it to end with %q", waited.Code, waited.Stdout, waited.Stderr, want)
	}
	if answer := s.Attn("ask", "answer", "a-zzzzzz"); answer.Code == 0 || strings.Contains(s.Attn("ask", "--help").Stdout, "answer an open ask") {
		t.Errorf("attn ask offers answer, which only external clients can run: %q", answer.Stderr)
	}
}
