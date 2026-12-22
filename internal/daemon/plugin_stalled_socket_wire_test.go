package daemon_test

import (
	"bufio"
	"encoding/json"
	"errors"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAPluginThatStopsReadingItsSocketIsDroppedWhenItsCallTimesOutWithoutStallingTheDaemon(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app := w.App()
		installPluginTheTestPlays(t, w, "stalled-provider")
		conn, err := w.DialUnix()
		if err != nil {
			t.Fatal(err)
		}
		defer conn.Close()
		hello, err := json.Marshal(map[string]any{"jsonrpc": "2.0", "id": 1, "method": "hello",
			"params": pluginHelloParams("stalled-provider", pluginWireAPIVersion, 1, "worktree.create")})
		if err != nil {
			t.Fatal(err)
		}
		if _, err := conn.Write(append(hello, '\n')); err != nil {
			t.Fatal(err)
		}
		reader := bufio.NewReader(conn)
		if answer, err := reader.ReadString('\n'); err != nil || !strings.Contains(answer, `"ok":true`) {
			t.Fatalf("the hello was answered %q (%v), want ok", answer, err)
		}
		awaitPluginShown(app, "stalled-provider", func(p protocol.PluginInfo) bool { return p.Connected })

		moreThanASocketHolds := strings.Repeat("x", 1<<20)
		app.Send(protocol.CreateWorktreeMessage{Cmd: protocol.CmdCreateWorktree, MainRepo: newRepo(t, "shop"), Branch: "feat/stalled",
			StartingFrom: protocol.Ptr(moreThanASocketHolds)})
		for {
			if _, err := reader.ReadSlice('\n'); errors.Is(err, bufio.ErrBufferFull) {
				break
			} else if err != nil {
				t.Fatalf("read the start of the worktree call: %v", err)
			}
		}

		if listed, ok := pluginNamed(listPlugins(app).Plugins, "stalled-provider"); !ok || !listed.Connected {
			t.Fatalf("while the daemon's worktree call sat unread the plugins listed %+v, want the daemon answering and the plugin still connected", listed)
		}
		w.elapse(2 * time.Minute)
		awaitPluginShown(app, "stalled-provider", func(p protocol.PluginInfo) bool { return !p.Connected })
		if created := testworld.Await(app, protocol.EventCreateWorktreeResult, func(protocol.CreateWorktreeResultMessage) bool { return true }); created.Success {
			t.Fatalf("the worktree whose provider was dropped was created: %+v", created)
		}
	})
}
