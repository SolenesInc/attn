package main_test

import (
	"fmt"
	"os"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// TestAnOutpostCarriesOnAfterItsBridgeIsCutAnywhere also runs the attn that ATTN_E2E_GO_BIN names on either side, so a
// Rust home meets a Go outpost and a Go home a Rust one.
func TestAnOutpostCarriesOnAfterItsBridgeIsCutAnywhere(t *testing.T) {
	t.Parallel()
	tested, other := testworld.AttnBinary(t), os.Getenv("ATTN_E2E_GO_BIN")
	for _, pair := range []struct{ name, home, outpost string }{{"one build", tested, tested}, {"Go outpost", tested, other}, {"Go home", other, tested}} {
		if pair.home == "" || pair.outpost == "" {
			continue
		}
		t.Run(pair.name, func(t *testing.T) {
			t.Parallel()
			carryOnAfterCuts(t, pair.home, pair.outpost)
		})
	}
}

func carryOnAfterCuts(t *testing.T, homeBinary, outpostBinary string) {
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	home.RunFrom(homeBinary)
	outpost.RunFrom(outpostBinary)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	app := pair.App
	shell := home.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), outpost.Path("shell"), func(m *protocol.SpawnSessionMessage) { m.Host = &pair.Host })
	terminal := protocol.TerminalID(app.Terminal(shell))
	pidPath := outpost.Path("shell.pid")
	app.TypeLine(shell, "echo $$ > "+pidPath+"; echo before-$((1+1)); cat > /dev/null")
	app.AwaitScreen(shell, "before-2")
	before, err := os.ReadFile(pidPath)
	if err != nil {
		t.Fatal(err)
	}
	defer home.FireTimers(bridge.RetryTimer)()

	typed := strings.Repeat(strings.Repeat("x", 1000)+"\r", 16)
	cuts := []int{0, 1, 5, 300, 1200, 1500, 1800, 2500, 3500, 5000, 5600, 6200, 7000, 9000, 15000, 40000}
	for fromHome, cuts := range map[bool][]int{true: append(slices.Clone(cuts), 120000, 400000, 1<<20), false: cuts} {
		for _, after := range cuts {
			label := fmt.Sprintf("fromHome=%v after=%d", fromHome, after)
			cut := pair.SSH.CutNextBridge(pair.Destination, fromHome, after)
			app.Send(protocol.RenameSessionMessage{Cmd: protocol.CmdRenameSession, SessionID: protocol.SessionID(shell), Label: label})
			for n := 0; ; n++ {
				onNextBridge := closed(cut)
				if typedInto(app, terminal, fmt.Sprintf("%s type %d", label, n), typed) && onNextBridge {
					break
				}
			}
		}
	}

	again := home.App()
	awaitMachineNotebook(t, again, pair.Host, protocol.OutpostNotebookStateInSync)
	requireStdout(t, outpost.Attn("seed", "plant", "After the cuts", "-m", "Planted from the outpost"))
	again.Type(shell, "\x04", "user")
	again.TypeLine(shell, "echo $$ > "+pidPath+"; echo after-$((1+1))")
	again.AwaitScreen(shell, "after-2")
	if after, err := os.ReadFile(pidPath); err != nil || string(after) != string(before) {
		t.Fatalf("the shell was process %q before the cuts and %q after them: %v", before, after, err)
	}
}

// typedInto reports whether the terminal took the keys. When its machine is unreachable, it returns once the bridge is back.
func typedInto(app *testworld.Peer, terminal protocol.TerminalID, probe, keys string) bool {
	app.T.Helper()
	mark := len(app.Log())
	app.Send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: terminal, Data: keys, ProbeID: &probe})
	answer := testworld.AwaitEvent(app, "an answer to "+probe, func(e protocol.WebSocketEvent) bool {
		return e.Event == protocol.EventCommandError && protocol.Deref(e.Cmd) == protocol.CmdPtyInput ||
			e.Event == protocol.EventPtyInputProbeResult && protocol.Deref(e.ProbeID) == probe
	})
	if answer.Event == protocol.EventPtyInputProbeResult {
		return true
	}
	testworld.AwaitSince(app, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return m.Outposts[0].State == protocol.OutpostStateConnected
	})
	return false
}

func closed(signal <-chan struct{}) bool {
	select {
	case <-signal:
		return true
	default:
		return false
	}
}
