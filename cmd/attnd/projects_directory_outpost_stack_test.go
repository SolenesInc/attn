package main_test

import (
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func awaitConnectedOutpostProjectsDirectory(t *testing.T, pair *testworld.OutpostPair, mark int, folder string) protocol.OutpostInfo {
	t.Helper()
	var outpost protocol.OutpostInfo
	testworld.AwaitSince(pair.App, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		for _, row := range m.Outposts {
			if row.ID == pair.Host && row.State == protocol.OutpostStateConnected && protocol.Deref(row.ProjectsDirectory) == folder {
				outpost = row
				return true
			}
		}
		return false
	})
	return outpost
}

func TestEachMachineKeepsItsOwnProjectsFolderAndTheHomeShowsAndSetsAnOutposts(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t)
	outpost := testworld.NewStack(t)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	homeFolder, outpostFolder := home.Path("code"), outpost.Path("work")

	requireStdout(t, home.Attn("settings", "set", "projects_directory", homeFolder), homeFolder)
	requireStdout(t, outpost.Attn("settings", "get", "projects_directory"), "~/projects")
	requireStdout(t, outpost.Attn("settings", "set", "projects_directory", outpostFolder), outpostFolder)
	requireStdout(t, home.Attn("settings", "get", "projects_directory"), homeFolder)

	routed := outpost.Path("routed")
	mark := pair.App.EventCount()
	set := testworld.Request(pair.App, protocol.SetSettingMessage{Cmd: protocol.CmdSetSetting, RequestID: protocol.Ptr("routed"), Key: "projects_directory", Value: routed, Machine: protocol.Ptr(pair.Host)},
		protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool { return protocol.Deref(m.RequestID) == "routed" })
	if !protocol.Deref(set.Success) {
		t.Fatalf("the home's set of the outpost's projects folder: %+v", set)
	}
	awaitConnectedOutpostProjectsDirectory(t, pair, mark, routed)
	requireStdout(t, outpost.Attn("settings", "get", "projects_directory"), routed)
	requireStdout(t, home.Attn("settings", "get", "projects_directory"), homeFolder)

	refused := testworld.Request(pair.App, protocol.SetSettingMessage{Cmd: protocol.CmdSetSetting, RequestID: protocol.Ptr("home-setting"), Key: "theme", Value: "light", Machine: protocol.Ptr(pair.Host)},
		protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool { return protocol.Deref(m.RequestID) == "home-setting" })
	if protocol.Deref(refused.Success) {
		t.Fatalf("a home setting set for one machine was accepted: %+v", refused)
	}

	mark = pair.App.EventCount()
	pair.Disconnect()
	testworld.AwaitSince(pair.App, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		for _, row := range m.Outposts {
			if row.ID == pair.Host && row.State != protocol.OutpostStateConnected && protocol.Deref(row.ProjectsDirectory) == routed {
				return true
			}
		}
		return false
	})
	requireStdout(t, outpost.Attn("settings", "set", "projects_directory", outpostFolder), outpostFolder)
	mark = pair.App.EventCount()
	pair.Reconnect()
	stopRetries := home.FireTimers(bridge.RetryTimer)
	reconnected := awaitConnectedOutpostProjectsDirectory(t, pair, mark, outpostFolder)
	stopRetries()
	t.Logf("home %s, outpost %s; while lost the home showed %s, and after reconnecting %s", homeFolder, outpostFolder, routed, protocol.Deref(reconnected.ProjectsDirectory))

	mark = pair.App.EventCount()
	set = testworld.Request(pair.App, protocol.SetSettingMessage{Cmd: protocol.CmdSetSetting, RequestID: protocol.Ptr("routed-again"), Key: "projects_directory", Value: routed, Machine: protocol.Ptr(pair.Host)},
		protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool { return protocol.Deref(m.RequestID) == "routed-again" })
	if !protocol.Deref(set.Success) {
		t.Fatalf("the home's set of the reconnected outpost's projects folder: %+v", set)
	}
	awaitConnectedOutpostProjectsDirectory(t, pair, mark, routed)
	pair.Disconnect()
	requireStdout(t, outpost.Attn("settings", "set", "projects_directory", outpostFolder), outpostFolder)
	mark = pair.App.EventCount()
	pair.Reconnect()
	stopRetries = home.FireTimers(bridge.RetryTimer)
	awaitConnectedOutpostProjectsDirectory(t, pair, mark, outpostFolder)
	stopRetries()
}
