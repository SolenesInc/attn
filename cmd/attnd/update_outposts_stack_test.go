package main

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

type outpostedInstall struct {
	*sourceInstall
	ssh    *testworld.SSH
	remote *testworld.Stack
	host   string
}

const outpostedDestination = "update-outpost"

func newOutpostedInstall(t *testing.T, beforeUpdate func(*outpostedInstall, *testworld.Peer), vars ...string) *outpostedInstall {
	t.Helper()
	return addOutpostToInstall(t, &outpostedInstall{sourceInstall: newSourceInstall(t, vars...), ssh: testworld.NewSSH(t), remote: testworld.NewStack(t)}, beforeUpdate)
}

func addOutpostToInstall(t *testing.T, install *outpostedInstall, beforeUpdate func(*outpostedInstall, *testworld.Peer)) *outpostedInstall {
	t.Helper()
	old := filepath.Join(install.tree, "bin", "attn")
	install.remote.RunFrom(old)
	install.ssh.Use(install.stack.World)
	install.ssh.Route(outpostedDestination, install.remote)
	install.stack.InstallsOnOutposts(old, "")
	install.stack.Start()
	app := install.stack.App()
	app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "outpost", Destination: outpostedDestination})
	row := awaitOutpost(app, func(row protocol.OutpostInfo) bool { return row.State == protocol.OutpostStateConnected })
	install.host = row.ID
	if beforeUpdate != nil {
		beforeUpdate(install, app)
	}
	install.stack.Stop()
	install.stack.InstallsOnOutposts(install.target, "")
	install.expectRestart()
	return install
}

func (i *outpostedInstall) startHome() *testworld.Peer {
	i.stack.Start()
	app := i.stack.App()
	i.stack.FreeWSPort()
	awaitOutpost(app, func(row protocol.OutpostInfo) bool { return row.State == protocol.OutpostStateConnected })
	return app
}

func awaitOutpost(app *testworld.Peer, done func(protocol.OutpostInfo) bool) protocol.OutpostInfo {
	var found protocol.OutpostInfo
	match := func(rows []protocol.OutpostInfo) bool {
		for _, row := range rows {
			if done(row) {
				found = row
				return true
			}
		}
		return false
	}
	if !match(app.Initial.Outposts) {
		testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool { return match(m.Outposts) })
	}
	return found
}

func fileBytes(t *testing.T, path string) []byte {
	t.Helper()
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	return data
}

func TestARunThatFailsWithTheHomeStillUpClearsTheNoticeAndTheMarker(t *testing.T) {
	t.Parallel()
	install := newOutpostedInstall(t, nil, "FAIL_INSTALL=1")
	app := install.startHome()
	started := startUpdate(t, app)
	install.finished.Take()()
	if run := finalRun(app); run.ID != started.ID || run.Phase != protocol.UpdatePhaseFailed {
		t.Fatalf("run: %+v", run)
	}
	if _, err := os.Stat(filepath.Join(install.stack.Dir, "update-restarting")); !os.IsNotExist(err) {
		t.Fatalf("restart marker left behind: %v", err)
	}
	status := install.remote.Attn("update", "status", "--json")
	var answered protocol.UpdateStatus
	if err := json.Unmarshal([]byte(status.Stdout), &answered); err != nil {
		t.Fatalf("status %+v: %v", status, err)
	}
	if answered.Run == nil || answered.Run.Phase != protocol.UpdatePhaseFailed || answered.HomeKind == nil {
		t.Fatalf("outpost status is not the home's failed run: %+v", answered)
	}
}

func TestAnUnreachableOutpostIsSkippedAndTheRunFinishes(t *testing.T) {
	t.Parallel()
	install := newOutpostedInstall(t, nil)
	app := install.startHome()
	installPath := install.ssh.InstallPath(install.remote)
	oldOutpost := fileBytes(t, installPath)
	install.ssh.Fail(outpostedDestination, "no route to host")
	startUpdate(t, app)
	app = install.restarted()
	run := finalRun(app)
	if run.Phase != protocol.UpdatePhaseDone || onlyOutpost(t, run).State != protocol.UpdateOutpostStateSkipped || !strings.Contains(protocol.Deref(run.Outcome), "Skipped outpost") {
		t.Fatalf("run: %+v", run)
	}
	if !bytes.Equal(fileBytes(t, installPath), oldOutpost) {
		t.Fatal("the skipped outpost changed")
	}
}

func TestDuringTheHomeRestartOutpostCallsNameTheUpdateAndAnswerStatusLocally(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	reached, releaseRestart := filepath.Join(dir, "reached"), filepath.Join(dir, "release")
	for _, fifo := range []string{reached, releaseRestart} {
		if err := syscall.Mkfifo(fifo, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	prepared := &outpostedInstall{sourceInstall: newSourceInstall(t, "RESTART_REACHED="+reached, "RESTART_RELEASE="+releaseRestart), ssh: testworld.NewSSH(t), remote: testworld.NewStack(t)}
	install := addOutpostToInstall(t, prepared, func(i *outpostedInstall, app *testworld.Peer) {
		requested := i.remote.Attn("update", "request", "--reason", "from the outpost")
		if requested.Code != 0 {
			t.Fatalf("outpost update request: %+v", requested)
		}
		offered := updateRequestNotifications(app)
		if len(offered) != 1 {
			t.Fatalf("home notification: %+v", offered)
		}
	})
	app := install.startHome()
	startUpdate(t, app)
	if _, err := os.ReadFile(reached); err != nil {
		t.Fatal(err)
	}

	local := install.stack.Attn("seed", "ls")
	if local.Code == 0 || !strings.Contains(local.Stderr, "attn is restarting to apply an update") {
		t.Fatalf("local CLI during its daemon's restart: %+v", local)
	}
	forwarded := install.remote.Attn("seed", "ls")
	if forwarded.Code == 0 || !strings.Contains(forwarded.Stderr, "restarting to update attn to") || !(strings.Contains(forwarded.Stderr, "did not run") || strings.Contains(forwarded.Stderr, "may have run")) {
		t.Fatalf("forwarded call during the restart: %+v", forwarded)
	}
	status := install.remote.Attn("update", "status", "--json")
	if status.Code != 0 {
		t.Fatalf("local status: %+v", status)
	}
	var answered protocol.UpdateStatus
	if err := json.Unmarshal([]byte(status.Stdout), &answered); err != nil {
		t.Fatalf("status %q: %v", status.Stdout, err)
	}
	if answered.Run == nil || !strings.Contains(answered.Run.TargetBuild, "2.0.0") {
		t.Fatalf("status names no update: %+v", answered)
	}

	if err := os.WriteFile(releaseRestart, nil, 0); err != nil {
		t.Fatal(err)
	}
	app = install.restarted()
	if run := finalRun(app); run.Phase != protocol.UpdatePhaseDone {
		t.Fatalf("run: %+v", run)
	}
	outpost := install.remote.App()
	if outpost.Initial.Settings["outpost_state"] != "bridged" {
		testworld.Await(outpost, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool { return m.Settings["outpost_state"] == "bridged" })
	}
	after := install.remote.Run(testworld.Invocation{Binary: install.ssh.InstallPath(install.remote), Args: []string{"seed", "ls"}})
	if after.Code != 0 || strings.Contains(after.Stdout+after.Stderr, "update") {
		t.Fatalf("call after reconnect: %+v", after)
	}
}

func onlyOutpost(t *testing.T, run protocol.UpdateRun) protocol.UpdateOutpostProgress {
	t.Helper()
	if len(run.Outposts) != 1 {
		t.Fatalf("run outposts: %+v", run.Outposts)
	}
	return run.Outposts[0]
}
