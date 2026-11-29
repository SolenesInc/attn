package main

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/testworld"
)

// stagedCheckout is a checkout after make build-app: its Makefile beside the new build's attn and attnd.
func stagedCheckout(t *testing.T, install *sourceInstall) string {
	t.Helper()
	dir := filepath.Join(install.stack.Dir, "staged-checkout")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	writeFixtureFile(t, filepath.Join(dir, "Makefile"), updateFixtureMakefile, 0o644)
	for _, name := range []string{"attn", "attnd"} {
		writeFixtureFile(t, filepath.Join(dir, name), string(fileBytes(t, filepath.Join(filepath.Dir(install.target), name))), 0o755)
	}
	return dir
}

func startStagedUpdate(install *sourceInstall, checkout string, args ...string) *testworld.Running {
	return install.stack.Launch(testworld.Invocation{Binary: filepath.Join(checkout, "attnd"), Args: append([]string{"update", "start", "--staged", checkout}, args...)})
}

func homeVersion(t *testing.T, stack *testworld.Stack) string {
	t.Helper()
	result := stack.Attn("update", "status", "--json")
	var status protocol.UpdateStatus
	if result.Code != 0 || json.Unmarshal([]byte(result.Stdout), &status) != nil {
		t.Fatalf("update status: %+v", result)
	}
	return status.Version
}

func shellPID(t *testing.T, app *testworld.Peer, shell, pidPath, marker string) []byte {
	t.Helper()
	app.TypeLine(shell, "echo $$ > "+pidPath+"; echo "+marker+"-$((1+1))")
	app.AwaitScreen(shell, marker+"-2")
	return fileBytes(t, pidPath)
}

func TestAStagedTreeStagesTheOutpostWhileTheHomeRunsTheOldBuildThenSwitchesBothKeepingShells(t *testing.T) {
	var homeShell, outpostShell string
	install := newOutpostedInstall(t, func(i *outpostedInstall, app *testworld.Peer) {
		host := i.host
		homeShell = i.stack.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), i.stack.Path("shell"))
		outpostShell = i.stack.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), i.remote.Path("shell"), func(m *protocol.SpawnSessionMessage) { m.Host = &host })
	})
	staged := install.stack.PauseAt(pausepoint.UpdateOutpostsStaged)
	app := install.startHome()
	homePIDPath, outpostPIDPath := filepath.Join(install.stack.Dir, "home-shell.pid"), filepath.Join(install.remote.Dir, "outpost-shell.pid")
	homeBefore := shellPID(t, app, homeShell, homePIDPath, "home-before")
	outpostBefore := shellPID(t, app, outpostShell, outpostPIDPath, "outpost-before")
	installPath := install.ssh.InstallPath(install.remote)
	oldOutpost := fileBytes(t, installPath)

	update := startStagedUpdate(install.sourceInstall, stagedCheckout(t, install.sourceInstall))
	release := staged.Take()
	if version := homeVersion(t, install.stack); version != "1.0.0" {
		t.Fatalf("the home answered on %s while the outpost staged", version)
	}
	if !bytes.Equal(fileBytes(t, installPath), oldOutpost) {
		t.Fatal("the outpost switched before the home restarted")
	}
	if stagedAttnd, err := filepath.Glob(filepath.Join(filepath.Dir(installPath), ".attnd-install-*")); err != nil || len(stagedAttnd) != 1 {
		t.Fatalf("staged attnd on the outpost: %v %v", stagedAttnd, err)
	}
	release()

	app = install.restarted()
	result := update.Wait()
	if result.Code != 0 || !strings.Contains(result.Stdout, "Update run: done") || !strings.Contains(result.Stdout, "outpost     outpost: done") {
		t.Fatalf("update start: %+v", result)
	}
	if version := homeVersion(t, install.stack); version != "2.0.0" {
		t.Fatalf("the home runs %s after the run", version)
	}
	if !bytes.Equal(fileBytes(t, installPath), fileBytes(t, install.target)) {
		t.Fatal("the outpost is not on the staged build")
	}
	awaitOutpost(app, func(row protocol.OutpostInfo) bool {
		return row.State == protocol.OutpostStateConnected && strings.Contains(protocol.Deref(row.Build), "2.0.0")
	})
	if after := shellPID(t, app, homeShell, homePIDPath, "home-after"); !bytes.Equal(homeBefore, after) {
		t.Fatalf("home shell PID changed %s -> %s", homeBefore, after)
	}
	if after := shellPID(t, app, outpostShell, outpostPIDPath, "outpost-after"); !bytes.Equal(outpostBefore, after) {
		t.Fatalf("outpost shell PID changed %s -> %s", outpostBefore, after)
	}
	t.Logf("update start printed:\n%s", result.Stdout)
}

func TestAStagedTreeWithNoDaemonOrSelfUpdateOffExitsThreeAndChangesNothing(t *testing.T) {
	install := newSourceInstall(t)
	oldHome := fileBytes(t, filepath.Join(install.tree, "bin", "attnd"))
	checkout := stagedCheckout(t, install)
	if result := startStagedUpdate(install, checkout).Wait(); result.Code != 3 {
		t.Fatalf("update start with no daemon: %+v", result)
	}

	install.stack.Start()
	result := startStagedUpdate(install, checkout).Wait()
	if result.Code != 3 || !strings.Contains(result.Stderr, setting.SelfUpdateEnabled.Key) {
		t.Fatalf("update start with %s off: %+v", setting.SelfUpdateEnabled.Key, result)
	}
	if !bytes.Equal(fileBytes(t, filepath.Join(install.tree, "bin", "attnd")), oldHome) {
		t.Fatal("the install changed")
	}
	if turnedOn := install.stack.Attn("settings", "set", setting.SelfUpdateEnabled.Key, "true"); turnedOn.Code != 0 {
		t.Fatalf("turn on self-update: %+v", turnedOn)
	}
	if status := updateStatus(t, install.stack); status.Run != nil || status.Version != "1.0.0" {
		t.Fatalf("status after the refused start: %+v", status)
	}
}

func TestAStagedTreeOfTheRunningDaemonExitsThreeAndStartsNoRun(t *testing.T) {
	install := newSourceInstall(t)
	install.start(t)
	checkout := stagedCheckout(t, install)
	for _, name := range []string{"attn", "attnd"} {
		writeFixtureFile(t, filepath.Join(checkout, name), string(fileBytes(t, filepath.Join(install.tree, "bin", name))), 0o755)
	}

	result := startStagedUpdate(install, checkout).Wait()
	if result.Code != 3 || !strings.Contains(result.Stderr, "already runs") {
		t.Fatalf("update start of the running build: %+v", result)
	}
	if status := updateStatus(t, install.stack); status.Run != nil {
		t.Fatalf("a run started for the running build: %+v", status.Run)
	}
}

func TestAStagedTreeTheOutpostRefusesExitsOneAndTheHomeKeepsItsBuildUntilLeftOut(t *testing.T) {
	install := newOutpostedInstall(t, nil)
	install.stack.InstallsOnOutposts(filepath.Join(install.tree, "bin", "attn"), "")
	app := install.startHome()
	installPath := install.ssh.InstallPath(install.remote)
	oldOutpost := fileBytes(t, installPath)
	oldHome := fileBytes(t, filepath.Join(install.tree, "bin", "attnd"))
	checkout := stagedCheckout(t, install.sourceInstall)

	result := startStagedUpdate(install.sourceInstall, checkout).Wait()
	if result.Code != 1 || !strings.Contains(result.Stdout, "Update run: failed") || !strings.Contains(result.Stdout, "outpost     outpost: failed") || !strings.Contains(result.Stdout, "did not restart") {
		t.Fatalf("update start: %+v", result)
	}
	if !bytes.Equal(fileBytes(t, filepath.Join(install.tree, "bin", "attnd")), oldHome) || homeVersion(t, install.stack) != "1.0.0" {
		t.Fatal("the home left its build after the outpost refused")
	}
	if !bytes.Equal(fileBytes(t, installPath), oldOutpost) {
		t.Fatal("the refusing outpost changed")
	}
	awaitOutpost(app, func(row protocol.OutpostInfo) bool { return row.State == protocol.OutpostStateConnected })
	t.Logf("update start printed:\n%s", result.Stdout)

	leftOut := startStagedUpdate(install.sourceInstall, checkout, "--without", "outpost")
	install.restarted()
	if result := leftOut.Wait(); result.Code != 0 || !strings.Contains(result.Stdout, "outpost     outpost: skipped") {
		t.Fatalf("update start --without outpost: %+v", result)
	}
	if version := homeVersion(t, install.stack); version != "2.0.0" {
		t.Fatalf("the home runs %s after the run without the outpost", version)
	}
	if !bytes.Equal(fileBytes(t, installPath), oldOutpost) {
		t.Fatal("the left-out outpost changed")
	}
}
