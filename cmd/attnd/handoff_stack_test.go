package main_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func startMember(t *testing.T, s *testworld.Stack, name string) string {
	t.Helper()
	if protocol.Deref(crewRoster(t, s)[strings.ToLower(name)].Agent) == "" {
		giveMemberClaude(t, s, name)
	}
	var woken protocol.CrewStartResult
	s.Attn("crew", "start", name, "--json").JSON(t, &woken)
	s.Launched(string(woken.SessionID)).Prompted()
	return string(woken.SessionID)
}
