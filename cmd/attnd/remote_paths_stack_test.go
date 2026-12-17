package main_test

import (
	"maps"
	"os"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// Both daemons share one disk here, so every directory a remote shell uses
// also exists on the home: the case where reading the home's disk would
// find a folder with the same name and act on it.
func TestARemoteShellsDirectoryIsNeverReadOnTheHomesDisk(t *testing.T) {
	t.Parallel()
	a := testworld.NewSSH(t)
	remote, home := testworld.NewStack(t), testworld.NewStack(t)
	recentRecorded := home.PauseEvery(pausepoint.RemoteRecentRecorded)
	for _, s := range []*testworld.Stack{remote, home} {
		a.Use(s.World)
		s.Vars = append(s.Vars, "SHELL=/bin/bash")
		s.Start()
	}
	address := bridgeAddress(t)
	a.Route(address, remote)
	app := home.App()
	app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "outpost", Destination: address})
	host := outpostState(app, "outpost", protocol.OutpostStateConnected).ID
	onOutpost := func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(host) }
	shell := fakeagent.Harness(protocol.SessionAgentShell)

	repo := home.Path("shop")
	gitRepo(t, repo)
	worktree := home.Path("shop--feat")
	created := testworld.Request(app, protocol.CreateWorktreeMessage{Cmd: protocol.CmdCreateWorktree, MainRepo: repo, Branch: "feat", Path: protocol.Ptr(worktree)},
		protocol.EventCreateWorktreeResult, func(r protocol.CreateWorktreeResultMessage) bool { return protocol.Deref(r.Path) == worktree })
	if !created.Success {
		t.Fatalf("create worktree: %s", protocol.Deref(created.Error))
	}
	elsewhere, local := home.Path("remote-only"), home.Path("local")
	spawnOnOutpost := func(cwd string) string {
		id := home.Spawn(app, shell, cwd, onOutpost)
		recentRecorded.Await()
		recentRecorded.Release()
		return id
	}
	remoteInWorktree := spawnOnOutpost(worktree)
	localInWorktree := home.Spawn(app, shell, worktree)
	remoteElsewhere := spawnOnOutpost(elsewhere)
	remoteElsewhereAgain := spawnOnOutpost(elsewhere)
	localElsewhere := home.Spawn(app, shell, local)
	for _, id := range []string{remoteInWorktree, localInWorktree, remoteElsewhere, remoteElsewhereAgain, localElsewhere} {
		app.TypeLine(id, "echo up-$((1+1))")
		app.AwaitScreen(id, "up-2")
	}

	if err := os.RemoveAll(elsewhere); err != nil {
		t.Fatal(err)
	}
	recent := testworld.Request(app, protocol.GetRecentLocationsMessage{Cmd: protocol.CmdGetRecentLocations, RequestID: protocol.Ptr("recent")},
		protocol.EventRecentLocationsResult, func(r protocol.RecentLocationsResultMessage) bool { return protocol.Deref(r.RequestID) == "recent" })
	type machineFolder struct{ host, path, repoRoot string }
	recorded := map[machineFolder]int{}
	for _, location := range recent.RecentLocations {
		recorded[machineFolder{protocol.Deref(location.Host), location.Path, protocol.Deref(location.RepoRoot)}]++
	}
	want := map[machineFolder]int{
		{"", repo, repo}:      1,
		{"", local, ""}:       1,
		{host, repo, repo}:    1,
		{host, elsewhere, ""}: 1,
	}
	if !maps.Equal(recorded, want) {
		t.Errorf("recent locations = %v, want %v: each machine's folders with their host, the worktree folded into its repo, and the remote folder kept though it is gone from the home's disk", recorded, want)
	}
	homeOnly := testworld.Request(app, protocol.GetRecentLocationsMessage{Cmd: protocol.CmdGetRecentLocations, Limit: protocol.Ptr(1), HomeOnly: protocol.Ptr(true), RequestID: protocol.Ptr("home-only")},
		protocol.EventRecentLocationsResult, func(r protocol.RecentLocationsResultMessage) bool { return protocol.Deref(r.RequestID) == "home-only" })
	if len(homeOnly.RecentLocations) != 1 || homeOnly.RecentLocations[0].Host != nil {
		t.Errorf("the home's top recent = %+v, want one home row though the outpost folder used twice outranks it", homeOnly.RecentLocations)
	}

	deleted := testworld.Request(app, protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: worktree, CloseSessions: protocol.Ptr(true)},
		protocol.EventDeleteWorktreeResult, func(r protocol.DeleteWorktreeResultMessage) bool { return r.Path == worktree })
	if !deleted.Success {
		t.Fatalf("delete worktree: %s", protocol.Deref(deleted.Error))
	}
	testworld.Await(app, protocol.EventSessionUnregistered, func(e protocol.WebSocketEvent) bool {
		return e.Session != nil && string(e.Session.ID) == localInWorktree
	})
	sessions, err := home.Client().Query("")
	if err != nil {
		t.Fatal(err)
	}
	if !querySessionsHas(sessions, remoteInWorktree) || querySessionsHas(sessions, localInWorktree) {
		t.Errorf("after deleting the home's worktree, sessions = %+v; want the remote shell kept and the local one closed", sessions)
	} else {
		app.TypeLine(remoteInWorktree, "echo still-$((2+2))")
		app.AwaitScreen(remoteInWorktree, "still-4")
	}

	t.Logf("recent=%v remote kept after worktree delete", recorded)
}

func querySessionsHas(sessions []protocol.Session, id string) bool {
	for _, s := range sessions {
		if string(s.ID) == id {
			return true
		}
	}
	return false
}
