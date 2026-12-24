package main_test

import (
	"crypto/sha256"
	"database/sql"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/ptyhost/ptyhosttest"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/testworld"
)

func awaitOutpostInstall(app *testworld.Peer) protocol.OutpostInfo {
	result := testworld.Await[protocol.OutpostsUpdatedMessage](app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return len(m.Outposts) == 1 && m.Outposts[0].Update != nil && (m.Outposts[0].Update.Phase == protocol.OutpostUpdatePhaseDone || m.Outposts[0].Update.Phase == protocol.OutpostUpdatePhaseFailed)
	})
	return result.Outposts[0]
}

const terminalOwner = `sh -c 'basename "$(ps -o comm= -p $(ps -o ppid= -p $PPID))"'`

func sha256OfFile(t *testing.T, path string) [32]byte {
	t.Helper()
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	return sha256.Sum256(data)
}

func TestOnlyAddAndUpdateInstallOnAnOutpostAndATerminalInTheHostSurvivesTheUpdate(t *testing.T) {
	t.Parallel()
	const beforeFormat, afterFormat = "current", "next"
	before := testworld.AttnUpdateBinaryWithSnapshotFormat(t, "before-update", beforeFormat)
	after := testworld.AttnUpdateBinaryWithSnapshotFormat(t, "after-update", afterFormat)
	hostBefore := ptyhosttest.Variant(t, beforeFormat)
	hostAfter := ptyhosttest.Variant(t, afterFormat)

	ssh := testworld.NewSSH(t)
	remote, home := testworld.NewStack(t), testworld.NewStack(t)
	remote.Vars = append(remote.Vars, "ATTN_PTY_HOST_BINARY=", "ATTN_PTY_SKIP_STARTUP_PROBE=")
	home.RunFrom(before)
	home.InstallsOnOutposts(before, hostBefore)
	ssh.Use(home.World)
	ssh.Route("host-outpost", remote)
	if err := os.Remove(ssh.InstallPath(remote)); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if t.Failed() {
			remote.LogDaemonTail()
		}
	})
	home.Start()
	app := home.App()
	app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "outpost", Destination: "host-outpost"})
	row := awaitOutpostInstall(app)
	if row.Update.Phase != protocol.OutpostUpdatePhaseDone || row.State != protocol.OutpostStateConnected {
		t.Fatalf("Add: %+v %+v", row, row.Update)
	}
	installedHost := filepath.Join(filepath.Dir(ssh.InstallPath(remote)), ptyhost.BinaryName)
	if sha256OfFile(t, installedHost) != sha256OfFile(t, hostBefore) {
		t.Fatal("Add did not install the home's host beside attn")
	}
	remote.RunFrom(ssh.InstallPath(remote))

	host := row.ID
	shell := home.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), remote.Path("shell"), func(m *protocol.SpawnSessionMessage) { m.Host = &host })
	pidPath := filepath.Join(remote.Dir, "shell.pid")
	app.TypeLine(shell, `echo $$ > `+pidPath+`; echo "owner=$(`+terminalOwner+`)"`)
	app.AwaitScreen(shell, "owner="+ptyhost.BinaryName)
	shellBefore, err := os.ReadFile(pidPath)
	if err != nil {
		t.Fatal(err)
	}
	if format := attachedFormat(remote.App(), app.Terminal(shell)); format != beforeFormat {
		t.Fatalf("terminal format before the update = %q, want %q", format, beforeFormat)
	}

	home.Stop()
	home.RunFrom(after)
	home.InstallsOnOutposts(after, hostAfter)
	home.Start()
	app = home.App()
	row = outpostStateOnConnect(app, "outpost", protocol.OutpostStateRefused)
	if sha256OfFile(t, ssh.InstallPath(remote)) != sha256OfFile(t, before) {
		t.Fatal("a reconnect on a newer build changed the installed attn")
	}
	if !strings.Contains(protocol.Deref(row.LastError), "before-update") {
		t.Fatalf("the refusal omits the build it found: %+v", row)
	}
	app.Send(protocol.UpdateOutpostMessage{Cmd: protocol.CmdUpdateOutpost, ID: host})
	row = awaitOutpostInstall(app)
	if row.Update.Phase != protocol.OutpostUpdatePhaseDone || row.State != protocol.OutpostStateConnected || !strings.Contains(protocol.Deref(row.Build), "after-update") {
		t.Fatalf("Update: %+v %+v", row, row.Update)
	}
	if sha256OfFile(t, ssh.InstallPath(remote)+".previous") != sha256OfFile(t, before) {
		t.Fatal("Update did not keep the previous attn")
	}
	if sha256OfFile(t, installedHost) != sha256OfFile(t, hostAfter) {
		t.Fatal("Update did not replace the host beside attn")
	}
	if sha256OfFile(t, installedHost+".previous") != sha256OfFile(t, hostBefore) {
		t.Fatal("Update did not keep the previous host")
	}
	remoteApp := remote.App()
	if came := initialSession(t, remoteApp, shell); protocol.Deref(came.TerminalBuildStale) {
		t.Error("the host terminal came back with the reload notice")
	}
	if format := attachedFormat(remoteApp, app.Terminal(shell)); format != afterFormat {
		t.Errorf("terminal format after the update = %q, want the new build's %q", format, afterFormat)
	}
	app.TypeLine(shell, `echo $$ > `+pidPath+`; echo "still=$(`+terminalOwner+`)-$((2+2))"`)
	app.AwaitScreen(shell, "still="+ptyhost.BinaryName+"-4")
	shellAfter, err := os.ReadFile(pidPath)
	if err != nil || string(shellBefore) != string(shellAfter) {
		t.Fatalf("shell PID changed %s -> %s: %v", shellBefore, shellAfter, err)
	}
	fresh := home.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), remote.Path("fresh"), func(m *protocol.SpawnSessionMessage) { m.Host = &host })
	app.TypeLine(fresh, `echo "fresh=$(`+terminalOwner+`)"`)
	app.AwaitScreen(fresh, "fresh="+ptyhost.BinaryName)
	t.Logf("shell PID %s kept its host across %s -> %s, and a new terminal started in the host", strings.TrimSpace(string(shellAfter)), beforeFormat, afterFormat)

	home.Stop()
	if err := os.Remove(ssh.InstallPath(remote)); err != nil {
		t.Fatal(err)
	}
	home.Start()
	app = home.App()
	row = outpostStateOnConnect(app, "outpost", protocol.OutpostStateRefused)
	if protocol.Deref(row.Build) != "nothing installed" {
		t.Fatalf("a missing install path kept the stale build: %+v", row)
	}
	app.Send(protocol.UpdateOutpostMessage{Cmd: protocol.CmdUpdateOutpost, ID: host})
	row = awaitOutpostInstall(app)
	if row.Update.Phase != protocol.OutpostUpdatePhaseDone {
		t.Fatalf("reinstall: %+v", row.Update)
	}
	if sha256OfFile(t, ssh.InstallPath(remote)+".previous") != sha256OfFile(t, before) {
		t.Fatal("the reinstall lost the previous attn")
	}
	t.Log("a missing install path replaced the stale build label; Update restored it and kept the existing rollback")

	app.Send(protocol.RemoveOutpostMessage{Cmd: protocol.CmdRemoveOutpost, ID: host})
	testworld.Await[protocol.OutpostsUpdatedMessage](app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool { return len(m.Outposts) == 0 })
	for _, kept := range []string{ssh.InstallPath(remote), ssh.InstallPath(remote) + ".previous"} {
		if _, err := os.Stat(kept); err != nil {
			t.Fatal(err)
		}
	}
	if conn, err := remote.DialUnix(); err == nil {
		conn.Close()
		t.Fatal("Remove left the remote daemon socket live")
	}
	t.Log("Remove stopped the remote instance and retained both binaries and its data")
}

func outpostWithMatchingBuild(t *testing.T) (*testworld.SSH, *testworld.Stack, *testworld.Stack) {
	t.Helper()
	const format = "current"
	build := testworld.AttnUpdateBinaryWithSnapshotFormat(t, "matching", format)
	ssh := testworld.NewSSH(t)
	remote, home := testworld.NewStack(t), testworld.NewStack(t)
	remote.Vars = append(remote.Vars, "ATTN_PTY_HOST_BINARY=", "ATTN_PTY_SKIP_STARTUP_PROBE=")
	remote.RunFrom(build)
	home.RunFrom(build)
	home.InstallsOnOutposts(build, ptyhosttest.Variant(t, format))
	ssh.Use(home.World)
	ssh.Route("matching-outpost", remote)
	remote.RunFrom(ssh.InstallPath(remote))
	return ssh, remote, home
}

func awaitTerminalOwner(app *testworld.Peer, shell, label, owner string) {
	app.TypeLine(shell, `echo "`+label+`=$(`+terminalOwner+`)"`)
	app.AwaitScreen(shell, label+"="+owner)
}

func TestAddInstallsTheMissingHostOnAnOutpostAtTheHomeBuild(t *testing.T) {
	t.Parallel()
	ssh, remote, home := outpostWithMatchingBuild(t)
	if err := os.Remove(ssh.HostPath(remote)); err != nil {
		t.Fatal(err)
	}
	home.Start()
	app := home.App()
	app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "outpost", Destination: "matching-outpost"})
	row := awaitOutpostInstall(app)
	if row.Update.Phase != protocol.OutpostUpdatePhaseDone || row.State != protocol.OutpostStateConnected || protocol.Deref(row.HostMissing) {
		t.Fatalf("Add: %+v %+v", row, row.Update)
	}
	if _, err := os.Stat(ssh.HostPath(remote)); err != nil {
		t.Fatalf("Add left the outpost without a host: %v", err)
	}
	host := row.ID
	shell := home.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), remote.Path("shell"), func(m *protocol.SpawnSessionMessage) { m.Host = &host })
	awaitTerminalOwner(app, shell, "owner", ptyhost.BinaryName)
}

func installTheLinuxAppOn(t *testing.T, machine *testworld.Stack) {
	t.Helper()
	dataHome := filepath.Join(machine.Dir, "share")
	bin := filepath.Join(dataHome, "attn", "bin")
	if err := os.MkdirAll(bin, 0o755); err != nil {
		t.Fatal(err)
	}
	host, err := os.ReadFile(testworld.SharedHostBinary(t))
	if err != nil {
		t.Fatal(err)
	}
	if err := fakeagent.WriteExecutable(filepath.Join(bin, ptyhost.BinaryName), host, 0o755); err != nil {
		t.Fatal(err)
	}
	machine.Vars = append(machine.Vars, "XDG_DATA_HOME="+dataHome)
}

func TestAPairedOutpostWithoutTheHostRefusesNewTerminalsUntilUpdateInstallsIt(t *testing.T) {
	t.Parallel()
	ssh, remote, home := outpostWithMatchingBuild(t)
	installTheLinuxAppOn(t, remote)
	home.Start()
	app := home.App()
	app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "outpost", Destination: "matching-outpost"})
	row := awaitOutpostInstall(app)
	if row.Update.Phase != protocol.OutpostUpdatePhaseDone || protocol.Deref(row.HostMissing) {
		t.Fatalf("Add with a host beside attn: %+v %+v", row, row.Update)
	}
	home.Stop()
	remote.Attn("daemon", "stop")
	if err := os.Remove(ssh.HostPath(remote)); err != nil {
		t.Fatal(err)
	}
	home.Start()
	app = home.App()
	connectedWithoutHost := func(outposts []protocol.OutpostInfo) bool {
		return len(outposts) == 1 && outposts[0].State == protocol.OutpostStateConnected && protocol.Deref(outposts[0].HostMissing)
	}
	outposts := app.Initial.Outposts
	if !connectedWithoutHost(outposts) {
		outposts = testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool { return connectedWithoutHost(m.Outposts) }).Outposts
	}
	row = outposts[0]
	if _, err := os.Stat(ssh.HostPath(remote)); !os.IsNotExist(err) {
		t.Fatalf("a reconnect installed the host: %v", err)
	}

	host := row.ID
	result, _, _ := home.RequestSpawn(app, fakeagent.Harness(protocol.SessionAgentShell), remote.Path("shell"), func(m *protocol.SpawnSessionMessage) { m.Host = &host })
	if refusal := protocol.Deref(result.Error); result.Success || !strings.Contains(refusal, "Update this outpost from its home") {
		t.Fatalf("a new terminal before the update answered %+v, want a refusal that says to update the outpost", result)
	}

	app.Send(protocol.UpdateOutpostMessage{Cmd: protocol.CmdUpdateOutpost, ID: host})
	row = awaitOutpostInstall(app)
	if row.Update.Phase != protocol.OutpostUpdatePhaseDone || row.State != protocol.OutpostStateConnected || protocol.Deref(row.HostMissing) {
		t.Fatalf("Update: %+v %+v", row, row.Update)
	}
	app = home.App()
	fresh := home.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), remote.Path("fresh"), func(m *protocol.SpawnSessionMessage) { m.Host = &host })
	awaitTerminalOwner(app, fresh, "fresh", ptyhost.BinaryName)
}

func TestAReleaseHomeDownloadsTheHostWithAttnAndInstallsNothingWithoutIt(t *testing.T) {
	t.Parallel()
	var hostBytes []byte
	assets := http.NewServeMux()
	var homeBinary string
	assets.HandleFunc("/v9.9.9/", func(w http.ResponseWriter, r *http.Request) {
		name := filepath.Base(r.URL.Path)
		switch {
		case strings.HasPrefix(name, "attnd-linux-"):
			http.ServeFile(w, r, filepath.Join(filepath.Dir(homeBinary), "attnd"))
		case strings.HasPrefix(name, "attn-linux-"):
			http.ServeFile(w, r, homeBinary)
		case strings.HasPrefix(name, ptyhost.BinaryName+"-linux-") && hostBytes != nil:
			w.Write(hostBytes)
		default:
			http.NotFound(w, r)
		}
	})
	server := httptest.NewServer(assets)
	t.Cleanup(server.Close)
	homeBinary = testworld.AttnUpdateBinary(t, "9.9.9", "release", server.URL)

	ssh := testworld.NewSSH(t)
	remote, home := testworld.NewStack(t), testworld.NewStack(t)
	home.RunFrom(homeBinary)
	ssh.Use(home.World)
	ssh.Route("release-outpost", remote)
	if err := os.Remove(ssh.InstallPath(remote)); err != nil {
		t.Fatal(err)
	}
	home.Start()
	app := home.App()
	app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "outpost", Destination: "release-outpost"})
	row := awaitOutpostInstall(app)
	outcome := protocol.Deref(row.Update.Outcome)
	if row.Update.Phase != protocol.OutpostUpdatePhaseFailed || !strings.Contains(outcome, ptyhost.BinaryName+"-linux-") || !strings.Contains(outcome, "404") {
		t.Fatalf("Add without a host asset: %+v", row.Update)
	}
	if _, err := os.Stat(ssh.InstallPath(remote)); !os.IsNotExist(err) {
		t.Fatalf("a failed host download installed attn: %v", err)
	}
	t.Log(outcome)

	hostBytes = []byte("the released host")
	app.Send(protocol.UpdateOutpostMessage{Cmd: protocol.CmdUpdateOutpost, ID: row.ID})
	row = awaitOutpostInstall(app)
	if row.Update.Phase != protocol.OutpostUpdatePhaseDone || row.State != protocol.OutpostStateConnected {
		t.Fatalf("Update with both assets: %+v %+v", row, row.Update)
	}
	installed, err := os.ReadFile(filepath.Join(filepath.Dir(ssh.InstallPath(remote)), ptyhost.BinaryName))
	if err != nil || string(installed) != string(hostBytes) {
		t.Fatalf("installed host %q: %v", installed, err)
	}
}

func recordMigrationFromANewerBuild(t *testing.T, dbPath string) {
	t.Helper()
	db, err := sql.Open("sqlite3", dbPath)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	if _, err := db.Exec(`INSERT INTO schema_migrations (version, applied_at) VALUES (?, datetime('now'))`, store.LatestSchemaVersion()+1); err != nil {
		t.Fatal(err)
	}
}

func TestSSHInstallRefusalsKeepTheBinary(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct{ name, reason string }{
		{"platform", "Linux amd64 or arm64"}, {"newer-schema", "contains migration"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			ssh := testworld.NewSSH(t)
			remote, home := testworld.NewStack(t), testworld.NewStack(t)
			remote.RunFrom(testworld.AttnUpdateBinary(t, "before-update", "source", ""))
			if tc.name == "newer-schema" {
				remote.Start()
				remote.Stop()
				remote.LetAHomeStart()
				recordMigrationFromANewerBuild(t, filepath.Join(remote.Dir, "home.db"))
			}
			ssh.Use(home.World)
			ssh.Route("refused-outpost", remote)
			home.InstallsOnOutposts(testworld.AttnBinary(t), "")
			if tc.name == "platform" {
				ssh.MachineCommand(remote, "uname", "echo Darwin arm64")
			}
			before, err := os.ReadFile(ssh.InstallPath(remote))
			if err != nil {
				t.Fatal(err)
			}
			home.Start()
			app := home.App()
			app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "outpost", Destination: "refused-outpost"})
			row := awaitOutpostInstall(app)
			if row.Update.Phase != protocol.OutpostUpdatePhaseFailed || !strings.Contains(protocol.Deref(row.Update.Outcome), tc.reason) {
				t.Fatalf("Add refusal: %+v", row.Update)
			}
			app.Send(protocol.UpdateOutpostMessage{Cmd: protocol.CmdUpdateOutpost, ID: row.ID})
			row = awaitOutpostInstall(app)
			if row.Update.Phase != protocol.OutpostUpdatePhaseFailed || !strings.Contains(protocol.Deref(row.Update.Outcome), tc.reason) {
				t.Fatalf("Update refusal: %+v", row.Update)
			}
			after, err := os.ReadFile(ssh.InstallPath(remote))
			if err != nil || sha256.Sum256(before) != sha256.Sum256(after) {
				t.Fatalf("refusal changed binary: %v", err)
			}
			t.Log(protocol.Deref(row.Update.Outcome))
		})
	}
}

func TestSSHStagedInstallRefusalsKeepTheInstalledBinary(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct{ name, reason string }{
		{"named-instance-at-default-path", "refuses default install path"},
		{"staged-build", "staged build"},
		{"staged-host", ptyhost.BinaryName},
	} {
		t.Run(tc.name, func(t *testing.T) {
			s := testworld.NewStack(t)
			binary := testworld.AttnBinary(t)
			data, err := os.ReadFile(filepath.Join(filepath.Dir(binary), "attnd"))
			if err != nil {
				t.Fatal(err)
			}
			cliBytes, err := os.ReadFile(binary)
			if err != nil {
				t.Fatal(err)
			}
			root := filepath.Join(s.Dir, "install")
			target := filepath.Join(root, ".local", "bin", "attn")
			if err := os.MkdirAll(filepath.Dir(target), 0700); err != nil {
				t.Fatal(err)
			}
			if err := fakeagent.WriteExecutable(target, []byte("preserve default"), 0700); err != nil {
				t.Fatal(err)
			}
			staged := filepath.Join(filepath.Dir(target), ".attn-install-test")
			if err := fakeagent.WriteExecutable(staged, data, 0700); err != nil {
				t.Fatal(err)
			}
			build := s.Run(testworld.Invocation{Args: []string{"--build-info-json"}})
			var info struct {
				Version     string `json:"version"`
				Fingerprint string `json:"sourceFingerprint"`
				Protocol    string `json:"protocolVersion"`
			}
			if err := json.Unmarshal([]byte(build.Stdout), &info); err != nil {
				t.Fatal(err)
			}
			home := bridge.Build{Version: info.Version, SourceFingerprint: info.Fingerprint, ProtocolVersion: info.Protocol}
			env := []string{"ATTN_HARNESS_OUTPOST_INSTALL_ROOT=" + root}
			stagedCLI := filepath.Join(filepath.Dir(target), ".attn-cli-install")
			if err := fakeagent.WriteExecutable(stagedCLI, cliBytes, 0o700); err != nil {
				t.Fatal(err)
			}
			stagedHost := filepath.Join(filepath.Dir(target), ".attn-pty-host-install")
			hostBytes := []byte("the host of this build")
			hostDigest := sha256.Sum256(hostBytes)
			if err := fakeagent.WriteExecutable(stagedHost, hostBytes, 0o700); err != nil {
				t.Fatal(err)
			}
			switch tc.name {
			case "named-instance-at-default-path":
				env = append(env, "ATTN_INSTANCE=install-check")
			case "staged-build":
				home.Version = "home-" + home.Version
			case "staged-host":
				hostDigest = sha256.Sum256([]byte("what the home sent"))
			}
			expected, _ := json.Marshal(home)
			result := s.Run(testworld.Invocation{Binary: staged, Args: []string{"_outpost-install", "--size", fmt.Sprint(len(data)), "--sha256", fmt.Sprintf("%x", sha256.Sum256(data)), "--cli", stagedCLI, "--cli-size", fmt.Sprint(len(cliBytes)), "--cli-sha256", fmt.Sprintf("%x", sha256.Sum256(cliBytes)), "--host", stagedHost, "--host-size", fmt.Sprint(len(hostBytes)), "--host-sha256", fmt.Sprintf("%x", hostDigest), "--build", string(expected), "--target", target}, Env: env})
			if result.Code == 0 || !strings.Contains(result.Stderr, tc.reason) {
				t.Fatalf("install refusal: %+v", result)
			}
			after, err := os.ReadFile(target)
			if err != nil || string(after) != "preserve default" {
				t.Fatalf("installed binary changed: %q %v", after, err)
			}
			if _, err := os.Stat(staged); !os.IsNotExist(err) {
				t.Fatalf("failed staged binary left behind: %v", err)
			}
			if _, err := os.Stat(stagedHost); !os.IsNotExist(err) {
				t.Fatalf("failed staged host left behind: %v", err)
			}
			if _, err := os.Stat(filepath.Join(filepath.Dir(target), ptyhost.BinaryName)); !os.IsNotExist(err) {
				t.Fatalf("refused install placed a host: %v", err)
			}
			t.Log(strings.TrimSpace(result.Stderr))
		})
	}
}

func TestSSHUnpairedAddFinishesAfterAuthentication(t *testing.T) {
	t.Parallel()
	for _, restart := range []bool{false, true} {
		t.Run(fmt.Sprintf("restart=%v", restart), func(t *testing.T) {
			ssh := testworld.NewSSH(t)
			remote, home := testworld.NewStack(t), testworld.NewStack(t)
			ssh.Use(home.World)
			ssh.Route("first-auth", remote)
			if err := os.Remove(ssh.InstallPath(remote)); err != nil {
				t.Fatal(err)
			}
			home.InstallsOnOutposts(testworld.AttnBinary(t), "")
			ssh.Fail("first-auth", "Host key verification failed.")
			home.Start()
			app := home.App()
			app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "outpost", Destination: "first-auth"})
			refused := outpostState(app, "outpost", protocol.OutpostStateRefused)
			if refused.HostKeyFingerprint != nil || refused.DaemonID != nil {
				t.Fatalf("failed ssh pinned a row: %+v", refused)
			}
			if restart {
				home.Stop()
			} else {
				home.AwaitTimer(bridge.RetryTimer)
			}
			ssh.Restore("first-auth")
			ssh.StartMaster(home, refused.ID, "first-auth")
			if restart {
				home.Start()
				app = home.App()
			}
			if !restart {
				home.Advance(bridge.RefusedRetryInterval)
			}
			result := testworld.AwaitSince(app, 0, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
				return len(m.Outposts) == 1 && (m.Outposts[0].State == protocol.OutpostStateConnected || m.Outposts[0].State == protocol.OutpostStateRefused && protocol.Deref(m.Outposts[0].LastError) != protocol.Deref(refused.LastError))
			}).Outposts[0]
			if result.State != protocol.OutpostStateConnected {
				t.Fatalf("answering ssh did not finish Add: %+v", result)
			}
			if _, err := os.Stat(ssh.InstallPath(remote)); err != nil {
				t.Fatal(err)
			}
			t.Logf("restart=%v: ssh refusal -> master created out of band -> installed and paired, no Update", restart)
		})
	}
}
