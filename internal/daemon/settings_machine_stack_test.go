package daemon_test

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func readSettingsOn(app *testworld.Peer, machine, key string) protocol.SettingsReadResultMessage {
	request := uuid.NewString()
	msg := protocol.GetSettingsMessage{Cmd: protocol.CmdGetSettings, RequestID: protocol.Ptr(request), Machine: protocol.Ptr(machine)}
	if key != "" {
		msg.Key = protocol.Ptr(key)
	}
	return testworld.Request(app, msg, protocol.EventSettingsReadResult, func(m protocol.SettingsReadResultMessage) bool { return m.RequestID == request })
}

func settingIn(t *testing.T, read protocol.SettingsReadResultMessage, key string) string {
	t.Helper()
	if !read.Success || read.Settings == nil {
		t.Fatalf("reading %s on %s: %s", key, read.Machine, protocol.Deref(read.Error))
	}
	for _, entry := range read.Settings.Entries {
		if entry.Key == key {
			return protocol.Deref(entry.Value)
		}
	}
	return ""
}

func TestAMachineSettingSetOnAnOutpostReadsBackFromThatMachineAlone(t *testing.T) {
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	app := pair.App
	program := filepath.Join(t.TempDir(), "claude-agent-acp")
	if err := os.WriteFile(program, []byte("#!/bin/sh\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	const key = "claude_chat_executable"

	request := uuid.NewString()
	set := testworld.Request(app, protocol.SetSettingMessage{Cmd: protocol.CmdSetSetting, RequestID: protocol.Ptr(request), Key: key, Value: program, Machine: protocol.Ptr(pair.Host)},
		protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool { return protocol.Deref(m.RequestID) == request })
	if !protocol.Deref(set.Success) {
		t.Fatalf("setting %s on the outpost: %s", key, protocol.Deref(set.Error))
	}

	if got := settingIn(t, readSettingsOn(app, pair.Host, key), key); got != program {
		t.Errorf("get_settings %s on the outpost = %q, want the program set there", key, got)
	}
	if got := settingIn(t, readSettingsOn(app, pair.Host, ""), key); got != program {
		t.Errorf("the outpost's settings list %s = %q, want the program set there", key, got)
	}
	homeSettings := testworld.Request(app, protocol.GetSettingsMessage{Cmd: protocol.CmdGetSettings}, protocol.EventSettingsUpdated,
		func(m protocol.SettingsUpdatedMessage) bool { return m.RequestID == nil && m.Settings != nil })
	if got := homeSettings.Settings[key]; got == program {
		t.Errorf("the home's own %s = %q, want the outpost's program kept on the outpost", key, got)
	}
}
