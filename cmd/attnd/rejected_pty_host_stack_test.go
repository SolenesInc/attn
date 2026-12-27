package main_test

import (
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAHostThatFailsItsCheckIsReportedAndNewTerminalsSayHowToGetAWorkingOne(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	broken := filepath.Join(s.Dir, "broken-host")
	if err := fakeagent.WriteExecutable(broken, []byte("#!/bin/sh\nexit 1\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	s.UseSharedHostBinary(broken)
	s.Start()
	app := s.App()

	result, _, _ := s.RequestSpawn(app, fakeagent.Harness(protocol.SessionAgentShell), s.Path("refused"))
	refusal := protocol.Deref(result.Error)
	if result.Success || !strings.Contains(refusal, "shared terminal host is unavailable") || !strings.Contains(refusal, "Reinstall attn to restore attn-pty-host.") {
		t.Errorf("a new terminal with a broken host answered %+v, want a refusal that says how to get a working host", result)
	}

	requestID := uuid.NewString()
	listed := testworld.Request(app, protocol.NotificationListMessage{Cmd: protocol.CmdNotificationList, RequestID: protocol.Ptr(requestID)},
		protocol.EventNotificationListResult, func(r protocol.NotificationListResultMessage) bool { return r.RequestID == requestID })
	if len(listed.Notifications) != 1 {
		t.Fatalf("notifications after the refusal = %+v, want one about the host", listed.Notifications)
	}
	told := listed.Notifications[0]
	if told.Kind != "pty_host_rejected" || told.Detail != broken || told.Cause == "" || !strings.Contains(told.Impact, "Reinstall attn to restore attn-pty-host.") {
		t.Errorf("notification = %+v, want the broken host at %s, why it failed and how to replace it", told, broken)
	}
}
