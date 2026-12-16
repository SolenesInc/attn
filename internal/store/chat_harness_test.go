package store

import (
	"encoding/json"
	"errors"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/launchcontract"
	"github.com/victorarias/attn/internal/protocol"
)

func TestAChatsSwitchReplacesItsWholeLaunchAndATerminalSessionKeepsItsHarness(t *testing.T) {
	s, restart := openProfileStore(t)
	now := string(protocol.TimestampNow())
	for _, session := range []struct {
		id   string
		kind protocol.SessionKind
	}{{"chat", protocol.SessionKindChat}, {"terminal", protocol.SessionKindTerminal}} {
		if err := s.AddChecked(&protocol.Session{ID: protocol.SessionID(session.id), Label: session.id, Agent: "claude", Kind: session.kind, Directory: "/tmp/project", State: protocol.SessionStateIdle, StateSince: now, StateUpdatedAt: now, LastSeen: now}, session.id); err != nil {
			t.Fatal(err)
		}
		launched := LaunchIntent{
			Executable: "/opt/claude/claude-agent-acp", Model: "opus", Effort: "max", AgentTools: true, Asks: true,
			UnattendedLaunch: launchcontract.UnattendedLaunchSpec{Agent: "claude", Model: "opus", Effort: "max", Advisor: "opus", Executable: "/opt/claude/claude-agent-acp", ApprovalProductMode: launchcontract.ApprovalAuto, ApprovalDriverMode: launchcontract.ApprovalAuto, DirectoryTrust: launchcontract.TrustConfiguredDirectory, Recovery: launchcontract.RecoveryAdoptOrRestartFresh},
		}
		if err := s.SetLaunchIntent(protocol.SessionID(session.id), launched); err != nil {
			t.Fatal(err)
		}
	}

	if err := s.SetSessionAgent("chat", ChatHarness{Agent: "pi", Model: "gpt-6.2-astra", Effort: "low"}); err != nil {
		t.Fatal(err)
	}
	s = restart()
	intent, _ := s.LaunchIntent("chat")
	stored, _ := json.Marshal(intent)
	for _, left := range []string{"claude", "opus", "max", "agent_tools"} {
		if strings.Contains(string(stored), left) {
			t.Fatalf("the switched chat's launch is %s, want nothing of the harness that left (%q)", stored, left)
		}
	}
	if launch := intent.UnattendedLaunch; launch.Agent != "pi" || launch.Model != "gpt-6.2-astra" || launch.Effort != "low" || launch.Validate() != nil || intent.Model != "gpt-6.2-astra" || intent.Effort != "low" || !intent.Asks {
		t.Fatalf("the switched chat's launch is %s, want Pi on the pick with its own approvals, trust and recovery kept", stored)
	}
	if got := s.Get("chat"); got == nil || got.Agent != "pi" {
		t.Fatalf("the switched chat's session is %+v, want it on Pi", got)
	}
	if err := s.SetSessionAgent("chat", ChatHarness{Agent: "pi", Model: "stale-model", Effort: "high"}); err != nil {
		t.Fatal(err)
	}
	if intent, _ := s.LaunchIntent("chat"); intent.Model != "gpt-6.2-astra" || intent.Effort != "low" {
		t.Fatalf("re-saving the harness the chat already has changed its intent to %+v, want gpt-6.2-astra at low kept", intent)
	}

	if err := s.SetSessionAgent("terminal", ChatHarness{Agent: "codex"}); !errors.Is(err, ErrTerminalKeepsItsHarness) {
		t.Fatalf("switching a terminal session's harness returned %v, want %v", err, ErrTerminalKeepsItsHarness)
	}
	if intent, _ := s.LaunchIntent("terminal"); s.Get("terminal").Agent != "claude" || intent.Model != "opus" {
		t.Fatalf("the refused terminal session runs %s on %q, want Claude on opus as launched", s.Get("terminal").Agent, intent.Model)
	}
}
