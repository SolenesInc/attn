package main_test

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestTerminalRunWaitsForTheFirstPromptAfterReload(t *testing.T) {
	t.Parallel()
	for _, placement := range []string{"local", "outpost"} {
		t.Run(placement, func(t *testing.T) {
			home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
			machine := home
			if placement == "outpost" {
				machine = testworld.NewStack(t)
			}
			realBash, err := exec.LookPath("bash")
			if err != nil || runtime.GOOS == "darwin" && realBash == "/bin/bash" {
				t.Skip("the wrapper needs a bash that reads ENV in POSIX mode, and macOS /bin/bash 3.2 does not")
			}
			waiting := machine.PauseEvery(pausepoint.PtyWaitBlock)
			gate, release, ready := machine.Path("hold"), machine.Path("release"), machine.Path("ready")
			shell := machine.Path("bin", "bash")
			if err := os.MkdirAll(filepath.Dir(shell), 0o700); err != nil {
				t.Fatal(err)
			}
			for _, fifo := range []string{release, ready} {
				if err := syscall.Mkfifo(fifo, 0o600); err != nil {
					t.Fatal(err)
				}
			}
			unblock, err := os.OpenFile(release, os.O_RDWR, 0o600)
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { _, _ = unblock.WriteString("go\n"); _ = unblock.Close() })
			script := fmt.Sprintf("#!/bin/sh\ncase \" $* \" in *\" -c \"*) ;; *) if [ -f %q ]; then printf ready >%q; read hold <%q; fi ;; esac\nexec %q \"$@\"\n", gate, ready, release, realBash)
			if err := fakeagent.WriteExecutable(shell, []byte(script), 0o700); err != nil {
				t.Fatal(err)
			}
			machine.Vars = append(machine.Vars, "SHELL="+shell)
			var host string
			var app *testworld.Peer
			var reports *testworld.Pause
			if placement == "outpost" {
				reports = machine.PauseAt(pausepoint.OutpostViewsSending)
				agent := testworld.NewSSH(t)
				for _, stack := range []*testworld.Stack{machine, home} {
					agent.Use(stack.World)
					stack.Start()
				}
				address := bridgeAddress(t)
				agent.Route(address, machine)
				app = home.App()
				app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "outpost", Destination: address})
				host = outpostState(app, "outpost", protocol.OutpostStateConnected).ID
			} else {
				home.Start()
				app = home.App()
			}
			caller := home.Spawn(app, fakeagent.Claude, home.Path("caller"))
			home.Launched(caller)
			id := home.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), machine.Path("shell"), func(m *protocol.SpawnSessionMessage) {
				if host != "" {
					m.Host = &host
				}
			})
			app.TypeLine(id, "printf 'initial-%s\\n' ready")
			app.AwaitScreen(id, "initial-ready")
			if err := os.WriteFile(gate, nil, 0o600); err != nil {
				t.Fatal(err)
			}
			if reports != nil {
				reports.Await()
			}
			result := testworld.Request(app, protocol.ReloadSessionMessage{Cmd: protocol.CmdReloadSession, ID: protocol.SessionID(id), Cols: 80, Rows: 24}, protocol.EventReloadSessionResult, func(r protocol.ReloadSessionResultMessage) bool { return string(r.ID) == id })
			if !result.Success {
				t.Fatalf("reload: %s", protocol.Deref(result.Error))
			}
			if reports != nil {
				reports.Release()
			}
			held := openHeldPipe(t, ready)
			readyText := make([]byte, len("ready"))
			if _, err := held.Read(readyText); err != nil {
				t.Fatal(err)
			}
			_ = held.Close()
			run := home.Launch(testworld.Invocation{Session: caller, Args: []string{"terminal", "run", id, "printf 'after-%s\\n' reload; (exit 7)", "--wait"}})
			waiting.Await()
			waiting.Release()
			if _, err := unblock.WriteString("go\n"); err != nil {
				t.Fatal(err)
			}
			waiting.Await()
			waiting.Release()
			if got := run.Wait(); got.Code != 7 || strings.TrimSpace(got.Stdout) != "after-reload" {
				t.Fatalf("run after reload: %+v", got)
			}
			t.Log("reload returned before the first prompt; run --wait waited and returned output with exit code 7")
		})
	}
}
