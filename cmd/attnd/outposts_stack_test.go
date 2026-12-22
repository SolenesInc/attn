package main_test

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func outpostsShownAt(p *testworld.Peer, mark int) []protocol.OutpostInfo {
	rows := p.Initial.Outposts
	for _, raw := range p.Log()[:mark] {
		var update protocol.OutpostsUpdatedMessage
		if json.Unmarshal(raw, &update) == nil && update.Event == protocol.EventOutpostsUpdated {
			rows = update.Outposts
		}
	}
	return rows
}

func outpostState(p *testworld.Peer, name string, state protocol.OutpostState) protocol.OutpostInfo {
	var found protocol.OutpostInfo
	testworld.Await[protocol.OutpostsUpdatedMessage](p, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		for _, row := range m.Outposts {
			if row.Name == name && row.State == state {
				found = row
				return true
			}
		}
		return false
	})
	return found
}

func outpostStateOnConnect(p *testworld.Peer, name string, state protocol.OutpostState) protocol.OutpostInfo {
	p.T.Helper()
	for _, row := range p.Initial.Outposts {
		if row.Name == name && row.State == state {
			return row
		}
	}
	return outpostState(p, name, state)
}

func TestOutpostsPairRestartRefuseSecondHomeAndRelease(t *testing.T) {
	t.Parallel()
	ssh := testworld.NewSSH(t)
	remote, home, second := testworld.NewStack(t), testworld.NewStack(t), testworld.NewStack(t)
	other := testworld.AttnUpdateBinary(t, "second-home", "source", "")
	second.RunFrom(other)
	second.InstallsOnOutposts(other, "")
	for _, s := range []*testworld.Stack{remote, home, second} {
		ssh.Use(s.World)
		s.Start()
	}
	address := bridgeAddress(t)
	ssh.Route(address, remote)
	installed, err := os.ReadFile(ssh.InstallPath(remote))
	if err != nil {
		t.Fatal(err)
	}
	p := home.App()
	t.Cleanup(func() {
		if t.Failed() {
			for _, r := range home.App().Initial.Outposts {
				t.Logf("outpost state=%s error=%s", r.State, protocol.Deref(r.LastError))
			}
		}
	})
	p.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "outpost", Destination: address})
	first := outpostState(p, "outpost", protocol.OutpostStateConnected)
	if first.DaemonID == nil || first.HostKeyFingerprint == nil || first.Build == nil {
		t.Fatalf("unpaired connected row: %+v", first)
	}
	mark := p.EventCount()
	remote.Stop()
	outpostStateSince(p, "outpost", protocol.OutpostStateLost, mark)
	mark = p.EventCount()
	remote.Start()
	stopRetries := home.FireTimers(bridge.RetryTimer)
	again := outpostStateSince(p, "outpost", protocol.OutpostStateConnected, mark)
	stopRetries()
	if protocol.Deref(again.DaemonID) != protocol.Deref(first.DaemonID) || protocol.Deref(again.HostKeyFingerprint) != protocol.Deref(first.HostKeyFingerprint) {
		t.Fatalf("restart changed pins: %+v -> %+v", first, again)
	}
	shell := home.Spawn(p, fakeagent.Harness(protocol.SessionAgentShell), remote.Path("shell"), func(m *protocol.SpawnSessionMessage) { m.Host = &first.ID })
	pidPath := remote.Path("shell.pid")
	p.TypeLine(shell, "echo $$ > "+pidPath+"; echo before-$((1+1))")
	p.AwaitScreen(shell, "before-2")
	before, err := os.ReadFile(pidPath)
	if err != nil {
		t.Fatal(err)
	}

	q := second.App()
	q.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "taken", Destination: address})
	taken := outpostState(q, "taken", protocol.OutpostStateRefused)
	for _, word := range []string{"paired to home", homeID(t, home), homeID(t, second), "attn enrollment leave"} {
		if !strings.Contains(protocol.Deref(taken.LastError), word) {
			t.Fatalf("refusal omits %q: %+v", word, taken)
		}
	}
	if after, err := os.ReadFile(ssh.InstallPath(remote)); err != nil || !bytes.Equal(after, installed) {
		t.Fatalf("the second home's Add replaced the first home's outpost binary: %v", err)
	}
	q.Send(protocol.RemoveOutpostMessage{Cmd: protocol.CmdRemoveOutpost, ID: taken.ID})
	testworld.Await[protocol.OutpostsUpdatedMessage](q, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool { return len(m.Outposts) == 0 })
	requireStdout(t, remote.Attn("enrollment", "status"), "enrolled to ", homeID(t, home))
	p.TypeLine(shell, "echo $$ > "+pidPath+"; echo after-$((2+2))")
	p.AwaitScreen(shell, "after-4")
	after, err := os.ReadFile(pidPath)
	if err != nil || string(before) != string(after) {
		t.Fatalf("shell PID changed %s -> %s: %v", before, after, err)
	}
	if rows := home.App().Initial.Outposts; len(rows) != 1 || rows[0].ID != first.ID || rows[0].State != protocol.OutpostStateConnected || protocol.Deref(rows[0].Build) != protocol.Deref(first.Build) {
		t.Fatalf("first home's outpost after the second home's Add and Remove: %+v", rows)
	}
	t.Logf("second home %s was refused before installing and removed its row; first home stayed on %s with shell PID %s", protocol.Deref(q.Initial.DaemonInstanceID), protocol.Deref(first.Build), strings.TrimSpace(string(after)))

	q.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "same outpost", Destination: address})
	refused := outpostState(q, "same outpost", protocol.OutpostStateRefused)
	p.Send(protocol.RemoveOutpostMessage{Cmd: protocol.CmdRemoveOutpost, ID: first.ID})
	testworld.Await[protocol.OutpostsUpdatedMessage](p, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool { return len(m.Outposts) == 0 })
	remote.AwaitStopped()
	requireStdout(t, remote.Attn("enrollment", "status"), "home")
	remote.Start()
	q.Send(protocol.RepairOutpostMessage{Cmd: protocol.CmdRepairOutpost, ID: refused.ID})
	reconnected := outpostState(q, "same outpost", protocol.OutpostStateConnected)
	if reconnected.ID != first.ID {
		t.Fatalf("outpost machine id changed across leave and re-enrollment: %s -> %s", first.ID, reconnected.ID)
	}
	q.Send(protocol.RemoveOutpostMessage{Cmd: protocol.CmdRemoveOutpost, ID: reconnected.ID})
	testworld.Await[protocol.OutpostsUpdatedMessage](q, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool { return len(m.Outposts) == 0 })
	remote.AwaitStopped()
	second.Stop()
	second.Start()
	if got := second.App().Initial.Outposts; len(got) != 0 {
		t.Fatalf("removed outpost resurrected: %+v", got)
	}
}

func TestOutpostsAddInstallsOverAnotherBuild(t *testing.T) {
	t.Parallel()
	ssh := testworld.NewSSH(t)
	remote, home := testworld.NewStack(t), testworld.NewStack(t)
	old := testworld.AttnUpdateBinary(t, "before-add", "source", "")
	next := testworld.AttnUpdateBinary(t, "after-add", "source", "")
	remote.RunFrom(old)
	home.RunFrom(next)
	home.InstallsOnOutposts(next, "")
	ssh.Use(home.World)
	remote.Start()
	ssh.Route("other-build", remote)
	home.Start()
	app := home.App()
	app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "outpost", Destination: "other-build"})
	row := outpostState(app, "outpost", protocol.OutpostStateConnected)
	if !strings.Contains(protocol.Deref(row.Build), "after-add") {
		t.Fatalf("Add retained old build: %+v", row)
	}
	remote.AwaitStopped()
	t.Log("Add replaced an older build and restarted its daemon onto the home build")
}

func TestOutpostsChangedIdentityRequiresRepair(t *testing.T) {
	t.Parallel()
	for _, sameKey := range []bool{false, true} {
		name := "new host key"
		if sameKey {
			name = "same key new id"
		}
		t.Run(name, func(t *testing.T) {
			a := testworld.NewSSH(t)
			old, home, replacement := testworld.NewStack(t), testworld.NewStack(t), testworld.NewStack(t)
			for _, s := range []*testworld.Stack{old, home, replacement} {
				a.Use(s.World)
			}
			old.Start()
			home.Start()
			address := bridgeAddress(t)
			a.Route(address, old)
			p := home.App()
			p.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "replaced", Destination: address})
			first := outpostState(p, "replaced", protocol.OutpostStateConnected)
			shellDir := old.Path("shell")
			shell := home.Spawn(p, fakeagent.Harness(protocol.SessionAgentShell), shellDir, func(m *protocol.SpawnSessionMessage) { m.Host = &first.ID })
			p.TypeLine(shell, "echo ready-$((1+1))")
			p.AwaitScreen(shell, "ready-2")
			old.Stop()
			if sameKey {
				key, err := os.ReadFile(filepath.Join(old.Dir, "bridge_host_key"))
				if err != nil {
					t.Fatal(err)
				}
				if err := os.WriteFile(filepath.Join(replacement.Dir, "bridge_host_key"), key, 0600); err != nil {
					t.Fatal(err)
				}
			}
			replacement.Start()
			remote := replacement.App()
			a.Route(address, replacement)
			stopRetries := home.FireTimers(bridge.RetryTimer)
			refused := outpostState(p, "replaced", protocol.OutpostStateRefused)
			stopRetries()
			words := []string{address, protocol.Deref(first.DaemonID), "re-pair it in Settings → Machines"}
			if sameKey {
				words = append(words, protocol.Deref(remote.Initial.DaemonInstanceID))
			} else {
				words = append(words, protocol.Deref(first.HostKeyFingerprint), "received SHA256:")
			}
			for _, word := range words {
				if !strings.Contains(protocol.Deref(refused.LastError), word) {
					t.Fatalf("refusal omits %q: %+v", word, refused)
				}
			}
			p.Close()
			p = home.App()
			resume := a.Pause(address)
			defer resume()
			mark := p.EventCount()
			p.Send(protocol.RepairOutpostMessage{Cmd: protocol.CmdRepairOutpost, ID: first.ID})
			connecting := outpostStateSince(p, "replaced", protocol.OutpostStateConnecting, mark)
			if protocol.Deref(connecting.LastError) != protocol.Deref(refused.LastError) || protocol.Deref(connecting.LastErrorAt) != protocol.Deref(refused.LastErrorAt) {
				t.Fatalf("repair cleared the last error before success: before=%+v after=%+v", refused, connecting)
			}
			mark = p.EventCount()
			resume()
			repaired := outpostStateSince(p, "replaced", protocol.OutpostStateConnected, mark)
			if protocol.Deref(repaired.DaemonID) != protocol.Deref(remote.Initial.DaemonInstanceID) {
				t.Fatalf("repair kept old pin: %+v", repaired)
			}
			if repaired.ID == first.ID {
				t.Fatalf("rebuilt outpost unexpectedly reused old machine id %s", first.ID)
			}
			testworld.AwaitSessionSince(p, mark, shell, func(s protocol.Session) bool {
				return protocol.Deref(s.Host) == repaired.ID && s.State == protocol.SessionStateRecoverable
			})
			recent := testworld.Request(p, protocol.GetRecentLocationsMessage{
				Cmd: protocol.CmdGetRecentLocations, RequestID: protocol.Ptr("after-repair"),
			}, protocol.EventRecentLocationsResult, func(m protocol.RecentLocationsResultMessage) bool {
				return protocol.Deref(m.RequestID) == "after-repair"
			})
			if !recent.Success {
				t.Fatalf("get_recent_locations after repair: %+v", recent)
			}
			foundRepairedDir := false
			for _, loc := range recent.RecentLocations {
				if protocol.Deref(loc.Host) == first.ID {
					t.Fatalf("recent location still references old outpost id %s: %+v", first.ID, loc)
				}
				if protocol.Deref(loc.Host) == repaired.ID && loc.Path == shellDir {
					foundRepairedDir = true
				}
			}
			if !foundRepairedDir {
				t.Fatalf("recent locations after repair %+v missing (%s, %s)", recent.RecentLocations, repaired.ID, shellDir)
			}
			mark = p.EventCount()
			if !sameKey {
				p.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(shell)})
				testworld.AwaitSince(p, mark, protocol.EventSessionUnregistered, func(m protocol.SessionUnregisteredMessage) bool {
					return string(m.Session.ID) == shell
				})
				return
			}
			p.Send(protocol.RemoveOutpostMessage{Cmd: protocol.CmdRemoveOutpost, ID: repaired.ID})
			testworld.AwaitSince(p, mark, protocol.EventSessionUnregistered, func(m protocol.SessionUnregisteredMessage) bool {
				return string(m.Session.ID) == shell
			})
			testworld.AwaitSince(p, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
				return len(m.Outposts) == 0
			})
			replacement.AwaitStopped()
			afterRemove := testworld.Request(p, protocol.GetRecentLocationsMessage{
				Cmd: protocol.CmdGetRecentLocations, RequestID: protocol.Ptr("after-remove"),
			}, protocol.EventRecentLocationsResult, func(m protocol.RecentLocationsResultMessage) bool {
				return protocol.Deref(m.RequestID) == "after-remove"
			})
			if !afterRemove.Success {
				t.Fatalf("get_recent_locations after remove: %+v", afterRemove)
			}
			for _, loc := range afterRemove.RecentLocations {
				if h := protocol.Deref(loc.Host); h == first.ID || h == repaired.ID {
					t.Fatalf("removed outpost left orphaned recent location: %+v", loc)
				}
			}
		})
	}
}

func TestOutpostsAddressAliasDoesNotReplaceTheWorkingBridge(t *testing.T) {
	t.Parallel()
	a := testworld.NewSSH(t)
	remote, home := testworld.NewStack(t), testworld.NewStack(t)
	for _, s := range []*testworld.Stack{remote, home} {
		a.Use(s.World)
		s.Start()
	}
	address := bridgeAddress(t)
	a.Route(address, remote)
	p := home.App()
	p.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "original", Destination: address})
	first := outpostState(p, "original", protocol.OutpostStateConnected)
	shell := home.Spawn(p, fakeagent.Harness(protocol.SessionAgentShell), remote.Path("shell"), func(m *protocol.SpawnSessionMessage) { m.Host = &first.ID })
	p.TypeLine(shell, "alias_token=kept; echo alias-ready-$((1+1))")
	p.AwaitScreen(shell, "alias-ready-2")
	a.Route("alias", remote)
	p.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "alias", Destination: "alias"})
	refused := outpostState(p, "alias", protocol.OutpostStateRefused)
	if !strings.Contains(protocol.Deref(refused.LastError), "same outpost as original ("+address+")") {
		t.Fatalf("alias refusal: %+v", refused)
	}
	for _, row := range home.App().Initial.Outposts {
		if row.ID == first.ID && (row.State != protocol.OutpostStateConnected || row.StateSince != first.StateSince) {
			t.Fatalf("alias replaced the working bridge: before=%+v after=%+v", first, row)
		}
	}
	mark := p.EventCount()
	p.Send(protocol.RemoveOutpostMessage{Cmd: protocol.CmdRemoveOutpost, ID: refused.ID})
	testworld.AwaitSince[protocol.OutpostsUpdatedMessage](p, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return len(m.Outposts) == 1 && m.Outposts[0].ID == first.ID
	})
	requireStdout(t, remote.Attn("enrollment", "status"), homeID(t, home))
	p.TypeLine(shell, "echo alias-survived-$alias_token")
	p.AwaitScreen(shell, "alias-survived-kept")
	for _, row := range home.App().Initial.Outposts {
		if row.ID == first.ID && (row.State != protocol.OutpostStateConnected || row.StateSince != first.StateSince) {
			t.Fatalf("removing the alias interrupted the working bridge: before=%+v after=%+v", first, row)
		}
	}
}

func TestAShellFromBeforeTheHomeAddedItsMachineTakesInputThereWithoutTheBridgeAndAcrossARestart(t *testing.T) {
	t.Parallel()
	ssh := testworld.NewSSH(t)
	remote, home := testworld.NewStack(t), testworld.NewStack(t)
	for _, s := range []*testworld.Stack{remote, home} {
		ssh.Use(s.World)
		s.Vars = append(s.Vars, "SHELL=/bin/bash")
		s.Start()
	}
	address := bridgeAddress(t)
	ssh.Route(address, remote)
	direct := remote.App()
	shell := remote.Spawn(direct, fakeagent.Harness(protocol.SessionAgentShell), remote.Path("shell"))
	direct.AwaitScreen(shell, "$")

	app := home.App()
	app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "outpost", Destination: address})
	connected := outpostState(app, "outpost", protocol.OutpostStateConnected)
	mark := len(app.Log())

	direct.Type(shell, "echo after-$((1+1))\r", "keyboard")
	direct.AwaitScreen(shell, "after-2")
	terminal := protocol.TerminalID(direct.Terminal(shell))
	snapshot := testworld.Request(direct, protocol.GetScreenSnapshotMessage{Cmd: protocol.CmdGetScreenSnapshot, ID: terminal},
		protocol.EventGetScreenSnapshotResult, func(r protocol.GetScreenSnapshotResultMessage) bool { return r.ID == terminal })
	if !snapshot.Success {
		t.Fatalf("the screen of a shell on this machine: %+v", snapshot)
	}

	gone := "no-such-terminal"
	missing := testworld.Request(direct, protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: protocol.TerminalID(gone), Data: "x", ProbeID: &gone},
		protocol.EventPtyInputProbeResult, func(r protocol.PtyInputProbeResultMessage) bool { return r.ProbeID == gone })
	if missing.Success || protocol.Deref(missing.Error) == bridge.ErrUnanswered.Error() {
		t.Fatalf("input for a terminal this machine does not run went to the home: %+v", missing)
	}

	host := connected.ID
	fresh := home.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), remote.Path("fresh"), func(m *protocol.SpawnSessionMessage) { m.Host = &host })
	app.TypeLine(fresh, "echo fresh-$((2+2))")
	app.AwaitScreen(fresh, "fresh-4")
	for _, raw := range app.Log()[mark:] {
		var update protocol.OutpostsUpdatedMessage
		if json.Unmarshal(raw, &update) != nil || update.Event != protocol.EventOutpostsUpdated {
			continue
		}
		for _, row := range update.Outposts {
			if row.State != protocol.OutpostStateConnected {
				t.Fatalf("typing on the outpost dropped its bridge: %+v", row)
			}
		}
	}

	remote.Stop()
	remote.Start()
	direct = remote.App()
	for _, session := range direct.Initial.Sessions {
		if string(session.ID) == shell && session.Host != nil {
			t.Fatalf("the shell from before the home added this machine reads as on %q after a restart, want this machine", *session.Host)
		}
	}
	direct.Type(shell, "echo after-$((3+3))\r", "keyboard")
	direct.AwaitScreen(shell, "after-6")
}

func TestOutpostsFrozenPeerStallsLosesAndRecovers(t *testing.T) {
	t.Parallel()
	a := testworld.NewSSH(t)
	remote, home := testworld.NewStack(t), testworld.NewStack(t)
	for _, s := range []*testworld.Stack{remote, home} {
		a.Use(s.World)
		s.Start()
	}
	address := bridgeAddress(t)
	a.Route(address, remote)
	p := home.App()
	p.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "frozen", Destination: address})
	first := outpostState(p, "frozen", protocol.OutpostStateConnected)
	mark := p.EventCount()
	resume := a.Pause(address)
	defer resume()
	home.Advance(bridge.StallAfter)
	stalled := outpostStateSince(p, "frozen", protocol.OutpostStateStalled, mark)
	if stalled.LastError != nil {
		t.Fatalf("stall invents an error: %+v", stalled)
	}
	home.Advance(bridge.LostAfter - bridge.StallAfter)
	lost := outpostStateSince(p, "frozen", protocol.OutpostStateLost, mark)
	if !strings.Contains(protocol.Deref(lost.LastError), "1m0s") {
		t.Fatalf("loss omits threshold: %+v", lost)
	}
	mark = p.EventCount()
	resume()
	stopRetries := home.FireTimers(bridge.RetryTimer)
	again := outpostStateSince(p, "frozen", protocol.OutpostStateConnected, mark)
	stopRetries()
	if again.LastError != nil || again.LastErrorAt != nil || protocol.Deref(again.DaemonID) != protocol.Deref(first.DaemonID) {
		t.Fatalf("recovery: %+v", again)
	}
}
